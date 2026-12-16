//! Measure the real Studio frame handler with a stalled project writer.
//! No window, sound card, network, production delay hook or test-only
//! storage implementation. Run with --nocapture for the raw samples.

use duck_echo_live::{Config, Sound, live};
use duck_echo_tools::{commands, history::Who, project::Project, root::Root};
use eframe::egui;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};
use studio_app::{AppMenu, StudioApp, editor::Live, settings::Settings, theme};

const DELAY: Duration = Duration::from_millis(750);

fn display(name: &str, times: &[u128]) {
    assert!(!times.is_empty(), "expected samples for {name}");
    let mut sorted = times.to_vec();
    sorted.sort_unstable();
    let percentile = |p: usize| sorted[(p * sorted.len()).div_ceil(100) - 1];
    println!(
        "{name} count={} p50_us={} p95_us={} p99_us={} max_us={} samples_us={times:?}",
        times.len(),
        percentile(50),
        percentile(95),
        percentile(99),
        percentile(100)
    );
}

fn writer_lock(dir: &Path) -> fs::File {
    let writer = fs::File::options()
        .read(true)
        .write(true)
        .open(dir.join(".duck-echo/writer"))
        .unwrap();
    writer.lock().unwrap();
    writer
}

fn hold_writer(dir: &Path) -> thread::JoinHandle<Instant> {
    let writer = writer_lock(dir);
    thread::spawn(move || {
        thread::sleep(DELAY);
        let released = Instant::now();
        drop(writer);
        released
    })
}

fn studio(dir: &Path) -> Harness<'static, StudioApp> {
    let settings = Settings {
        project_folder: Some(dir.to_owned()),
        check_for_updates: false,
        ..Settings::default()
    };
    let mut app = StudioApp::new(settings, AppMenu::none());
    assert_eq!(app.project, dir);
    app.make_copy("preset:coin", "coin");
    app.open_sound("coin.toml");
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 960.0))
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(theme::apply_brand)
        .build_eframe(|_| app);
    let start = Instant::now();
    while !h.state().editor.as_ref().is_some_and(|e| e.heard.is_some()) {
        assert!(start.elapsed() < Duration::from_secs(15));
        h.run_steps(1);
        thread::sleep(Duration::from_millis(10));
    }
    h.run_steps(5);
    h
}

fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "duck-echo-frames-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    dir
}

fn wait_for_storage(h: &mut Harness<'_, StudioApp>) {
    let started = Instant::now();
    while h.state().storage_busy() || h.state().editor.as_ref().is_some_and(|e| e.unsaved()) {
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "storage did not finish: {:?}",
            h.state().note
        );
        h.run_steps(1);
        thread::sleep(Duration::from_millis(10));
    }
}

fn slider(h: &Harness<'_, StudioApp>) -> egui::Rect {
    h.query_all_by_label("volume")
        .find(|n| n.accesskit_node().role() == egui::Role::Slider)
        .unwrap()
        .rect()
}

fn displayed_volume(h: &Harness<'_, StudioApp>) -> Value {
    let volume = h.state().editor.as_ref().unwrap().doc().unwrap()["layers"][0]["volume"].clone();
    assert!(
        volume.as_f64().unwrap() > 1.45,
        "slider did not reach its endpoint"
    );
    volume
}

fn saved_doc(dir: &Path) -> Value {
    let text = fs::read_to_string(dir.join("coin.toml")).unwrap();
    duck_echo_core::tree::parse_toml(&text)
        .unwrap()
        .to_json()
        .unwrap()
}

#[test]
fn a_delayed_writer_during_a_drag_and_live_playback() {
    let dir = folder();
    let mut h = studio(&dir);
    let slider = slider(&h);
    let from = slider.lerp_inside(egui::vec2(0.2, 0.5));
    let to = slider.lerp_inside(egui::vec2(0.81, 0.5));
    h.hover_at(from);
    h.run_steps(1);
    // Run the same voice, live parameter updates and mixer as the sound
    // editor. Keep timing and the mock sound-card cadence outside process().
    let heard = h.state().editor.as_ref().unwrap().heard.as_ref().unwrap();
    let mut playing = Live::default();
    playing.started(heard);
    let (mut player, mut mixer) = live(Config {
        sample_rate: 44_100,
        channels: 1,
        fade_seconds: 0.01,
    });
    let sound = Sound::from_recipe_mastered(&heard.recipe, &heard.mastering).unwrap();
    player.play(0, sound, true).unwrap();
    let finished = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&finished);
    let playback = thread::spawn(move || {
        let mut out = [0.0f32; 1024];
        let mut blocks = Vec::with_capacity(500);
        let mut audible = false;
        while !stop.load(Ordering::Relaxed) && blocks.len() < 500 {
            let start = Instant::now();
            mixer.process(&mut out);
            blocks.push(start.elapsed().as_micros());
            audible |= out.iter().any(|sample| *sample != 0.);
            thread::sleep(Duration::from_secs_f64(1024. / 44_100.).saturating_sub(start.elapsed()));
        }
        assert!(audible);
        blocks
    });

    // The shared writer lock blocks both a Studio save and an independent
    // edit of another field through the command API used by MCP.
    let root = Root::new(&dir).unwrap();
    let writer = hold_writer(&dir);
    let agent = thread::spawn(move || {
        let args = json!({"file":"coin.toml","path":"master.gain","value":0.72});
        let command = commands::parse("sound_set", &args, "").unwrap();
        commands::run(&Project::new(&root), command, Who::Agent, None, "").unwrap()
    });
    let mut frames = Vec::new();
    let mut ack = Vec::new();
    let mut last_value = None;
    let mut completed = Vec::new();
    let mut updates = 0;
    let start = Instant::now();
    for i in 0..=121 {
        let event = Instant::now();
        match i {
            0 => h.drag_at(from),
            121 => h.drop_at(to),
            _ => h.hover_at(from + (to - from) * (i as f32 / 120.0)),
        }
        let tick = Instant::now();
        h.run_steps(1);
        frames.push(tick.elapsed().as_micros());
        // Time to a changed value on the drawn slider's accessibility
        // node, including pointer dispatch. No physical display latency.
        let visible = h
            .query_all_by_label("volume")
            .find(|n| n.accesskit_node().role() == egui::Role::Slider)
            .and_then(|n| n.accesskit_node().numeric_value());
        if visible != last_value {
            ack.push(event.elapsed().as_micros());
            last_value = visible;
        }
        let recipe = h.state().editor.as_ref().unwrap().recipe().unwrap();
        for update in playing.changed(recipe) {
            player.update(0, update).unwrap();
            updates += 1;
        }
        completed.push(Instant::now());
        thread::sleep(Duration::from_millis(5));
    }
    let released = writer.join().unwrap();
    let progress = completed.iter().filter(|t| **t < released).count();
    display("slider_frames", &frames);
    display("pointer_to_slider_change", &ack);
    println!(
        "writer_delay_ms={} frames_during_lock={progress} live_updates={updates}",
        (released - start).as_millis()
    );
    let revision = agent.join().unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_string();
    let desired = displayed_volume(&h);
    wait_for_storage(&mut h);
    finished.store(true, Ordering::Relaxed);
    display("mixer_blocks", &playback.join().unwrap());
    // Check actual progress while storage is stalled, without relying
    // on an absolute frame budget or a particular CPU speed.
    assert!(progress > 2, "drag stalled behind the writer lock");
    assert_eq!(player.status().refused(), 0);
    assert!(updates > 1);
    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);
    let list = project.history_list(20).unwrap();
    assert!(list.steps.iter().any(|s| s.revision == revision));
    let doc = saved_doc(&dir);
    assert_eq!(doc["layers"][0]["volume"], desired);
    assert_eq!(doc["master"]["gain"], 0.72);
    println!("final_volume={desired} history_steps={}", list.steps.len());
    drop(h);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn home_refresh_during_a_delayed_writer() {
    let dir = folder();
    let mut h = studio(&dir);
    h.state_mut().close_editor();
    h.run_steps(5);
    fs::copy(dir.join("coin.toml"), dir.join("other.toml")).unwrap();
    let writer = hold_writer(&dir);
    h.state_mut().last_scan = None;
    let mut frames = Vec::new();
    let mut completed = Vec::new();
    for _ in 0..=120 {
        let tick = Instant::now();
        h.run_steps(1);
        frames.push(tick.elapsed().as_micros());
        completed.push(Instant::now());
        thread::sleep(Duration::from_millis(5));
    }
    let released = writer.join().unwrap();
    let progress = completed.iter().filter(|t| **t < released).count();
    display("home_frames", &frames);
    println!("home_frames_during_lock={progress}");
    assert!(progress > 2, "Home stalled behind the writer lock");
    let wait = Instant::now();
    while !h.state().files.iter().any(|f| f.rel == "other.toml") {
        assert!(wait.elapsed() < Duration::from_secs(15));
        h.run_steps(1);
        thread::sleep(Duration::from_millis(10));
    }
    drop(h);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn release_while_a_slider_save_waits_preserves_the_endpoint_and_one_undo_step() {
    let dir = folder();
    let mut h = studio(&dir);
    let path = dir.join("coin.toml");
    let original = fs::read(&path).unwrap();
    let slider = slider(&h);
    let from = slider.lerp_inside(egui::vec2(0.15, 0.5));
    let to = slider.lerp_inside(egui::vec2(0.8, 0.5));
    h.hover_at(from);
    h.run_steps(1);

    // Hold the lock until the UI has processed the release. A watchdog
    // allows a regression to fail without waiting out a project timeout.
    let writer = writer_lock(&dir);
    let (release, wait) = std::sync::mpsc::sync_channel(1);
    let guard = thread::spawn(move || {
        let done = wait.recv_timeout(Duration::from_secs(5));
        drop(writer);
        done
    });
    h.drag_at(from);
    h.run_steps(1);
    for i in 1..=10 {
        h.hover_at(from + (to - from) * (i as f32 / 10.0));
        h.run_steps(1);
    }
    h.drop_at(to);
    h.run_steps(3);
    let desired = displayed_volume(&h);
    assert!(h.state().storage_busy());
    assert_eq!(fs::read(&path).unwrap(), original);
    release.send(()).unwrap();
    guard.join().unwrap().unwrap();
    wait_for_storage(&mut h);

    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);
    let list = project.history_list(10).unwrap();
    assert_eq!(list.steps.len(), 2, "copy and one drag");
    assert_eq!(saved_doc(&dir)["layers"][0]["volume"], desired);
    project
        .undo_if(Who::Person, Some(&list.steps[0].revision))
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    drop(h);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_large_timeline_keeps_drawing_while_an_agent_change_waits_for_the_reader() {
    let dir = folder();
    let mut h = studio(&dir);
    h.state_mut().close_editor();
    let mut text = String::from("version = 0\ntempo = 120\nbars = 32\n");
    for track in 0..8 {
        text.push_str(&format!(
            "[[tracks]]\nname = \"Track {track}\"\ninstrument = \"piano\"\nnotes = [\n"
        ));
        for i in 0..128 {
            text.push_str(&format!(
                "{{bar={}, beat={}, note=\"C4\"}},\n",
                1 + i / 4,
                i % 4
            ));
        }
        text.push_str("]\n");
    }
    let rel = "score.toml";
    fs::write(dir.join(rel), text).unwrap();
    h.state_mut().open_song(rel);
    let view = h.state().song_view.as_ref().unwrap();
    assert_eq!(
        view.lanes.iter().map(|l| l.blocks.len()).sum::<usize>(),
        1024
    );
    let root = Root::new(&dir).unwrap();
    let args = json!({"file":rel,"path":"tempo","value":125});
    let command = commands::parse("song_set", &args, "").unwrap();
    let done = commands::run(&Project::new(&root), command, Who::Agent, None, "").unwrap();
    // Force a poll on the first measured frame. Check that the same
    // project lock that delays the read does not delay timeline drawing.
    thread::sleep(studio_app::song_view::LOOK_EVERY);
    let writer = hold_writer(&dir);
    let mut completed = Vec::new();
    let mut frames = Vec::new();
    let start = Instant::now();
    loop {
        let tick = Instant::now();
        h.run_steps(1);
        frames.push(tick.elapsed().as_micros());
        completed.push(Instant::now());
        let view = h.state().song_view.as_ref().unwrap();
        if view.loaded.as_ref().unwrap().0.tempo == 125.0 {
            assert_eq!(view.history[0].revision, done["revision"]);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        thread::sleep(Duration::from_millis(5));
    }
    let released = writer.join().unwrap();
    let progress = completed.iter().filter(|t| **t < released).count();
    display("timeline_frames", &frames);
    println!("timeline_frames_during_lock={progress}");
    assert!(progress > 2, "timeline stalled behind the writer lock");
    drop(h);
    fs::remove_dir_all(dir).unwrap();
}
