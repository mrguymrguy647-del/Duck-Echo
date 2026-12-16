//! Drive the actual timeline DragValue across local replies and external changes.
mod common;

use eframe::egui;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use std::{
    fs, thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use studio_app::{AppMenu, StudioApp, settings::Settings, song_view::SongView, theme};

fn press_volume(h: &mut Harness<'_, StudioApp>) -> (egui::Pos2, f32) {
    let (from, start) = {
        let node = h
            .query_all_by_role(egui::Role::SpinButton)
            .find(|n| n.accesskit_node().numeric_value_step() == Some(0.01))
            .expect("track volume");
        (
            node.rect().center(),
            node.accesskit_node().numeric_value().unwrap() as f32,
        )
    };
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
    (from, start)
}

fn drag(h: &mut Harness<'_, StudioApp>, target: f32) -> egui::Pos2 {
    let (from, start) = press_volume(h);
    let to = from + egui::vec2((target - start) * 100.0, 0.0);
    h.hover_at(to);
    h.run_steps(2);
    let drag = h.state().song_view.as_ref().unwrap().volume_drag;
    eprintln!("pointer start={start} requested={target} dragging={drag:?}");
    assert_eq!(drag, Some((0, target)));
    to
}

fn release(h: &mut Harness<'_, StudioApp>, target: f32) {
    let to = drag(h, target);
    h.drop_at(to);
    h.run_steps(2);
    assert!(h.state().song_view.as_ref().unwrap().volume_drag.is_none());
}

fn locked_timeline() -> (std::path::PathBuf, Harness<'static, StudioApp>, fs::File) {
    let text = r#"version = 0
tempo = 300
beats_per_bar = 1
[[tracks]]
name = "lead"
instrument = "piano"
volume = 1.0
notes = [{ beat = 0, note = "E5" }]
"#;
    locked_timeline_with_text(text)
}

fn locked_timeline_with_text(
    text: &str,
) -> (std::path::PathBuf, Harness<'static, StudioApp>, fs::File) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("echo-drag-{}-{stamp}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = "song.toml";
    fs::write(dir.join(file), text).unwrap();
    let mut app = StudioApp::new(
        Settings {
            project_folder: Some(dir.clone()),
            check_for_updates: false,
            ..Settings::default()
        },
        AppMenu::none(),
    );
    app.open_song(file);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200., 960.))
        .with_context_setup(theme::apply_brand)
        .build_eframe(|_| app);
    h.run_steps(6);
    let meta = h.state().root.as_ref().unwrap().own_dir();
    fs::create_dir_all(&meta).unwrap();
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(meta.join("writer"))
        .unwrap();
    lock.lock().unwrap();
    (dir, h, lock)
}

#[test]
fn first_reply_during_the_second_drag_keeps_the_value_under_the_pointer() {
    let (dir, mut h, lock) = locked_timeline();
    release(&mut h, 0.5);
    let to = drag(&mut h, 0.75);
    drop(lock);
    common::wait_for_storage(&mut h);
    let view = h.state().song_view.as_ref().unwrap();
    assert_eq!(view.lanes[0].volume, 0.5);
    assert_eq!(view.volume_drag, Some((0, 0.75)));
    h.drop_at(to);
    h.run_steps(2);
    common::wait_for_storage(&mut h);
    let reopened = SongView::open(h.state().root.as_ref().unwrap(), "song.toml").unwrap();
    assert_eq!(reopened.lanes[0].volume, 0.75);
    assert_eq!(reopened.history.len(), 2);
    drop(reopened);
    drop(h);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn two_pointer_releases_during_a_slow_write() {
    let (dir, mut h, lock) = locked_timeline();
    let file = "song.toml";
    let text = fs::read_to_string(dir.join(file)).unwrap();
    let start = Instant::now();
    let writer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(750));
        let end = Instant::now();
        drop(lock);
        end
    });
    release(&mut h, 0.5);
    assert!(h.state().storage_busy());
    release(&mut h, 0.75);
    let sent = Instant::now();
    assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), text);
    let mut frames = Vec::new();
    while !writer.is_finished() {
        let at = Instant::now();
        h.run_steps(1);
        frames.push((Instant::now(), at.elapsed().as_micros()));
        thread::sleep(Duration::from_millis(5));
    }
    let end = writer.join().unwrap();
    let times: Vec<_> = frames
        .iter()
        .filter(|(t, _)| *t < end)
        .map(|(_, us)| *us)
        .collect();
    eprintln!(
        "lock_ms={} releases_ms={} completed_frames={} samples_us={times:?}",
        (end - start).as_millis(),
        (sent - start).as_millis(),
        times.len()
    );
    assert!(sent < end && times.len() > 2);
    common::wait_for_storage(&mut h);
    let view = h.state().song_view.as_ref().unwrap();
    let reopened = SongView::open(h.state().root.as_ref().unwrap(), file).unwrap();
    let displayed = view.lanes[0].volume;
    let persisted = reopened.lanes[0].volume;
    let warning = h.state().note_is_problem;
    eprintln!(
        "displayed={displayed} reopened={persisted} warning={warning} note={:?} history={:?}",
        h.state().note,
        reopened.history
    );
    assert_eq!(view.history, reopened.history);
    let steps = reopened.history.len();
    drop(reopened);
    drop(h);
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        (displayed, persisted, warning, steps),
        (0.75, 0.75, false, 2)
    );
}

// No local command has been released when another writer changes the song.
// Exercise the actual file watcher and egui's ongoing pointer capture.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    Swap,
    Volume,
    Insert,
    Delete,
    Replace,
    Tempo,
    OutsideSwap,
    OutsideVolume,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Release {
    BeforeRefresh,
    PressOnly,
    NoMovement,
    Continue,
}

fn lanes(view: &SongView) -> Vec<(&str, f32)> {
    view.lanes
        .iter()
        .map(|lane| (lane.name.as_str(), lane.volume))
        .collect()
}

fn held_volume(change: Change, release_mode: Release) {
    use Change::*;
    use duck_echo_tools::{commands, history::Who, project::Project};
    let header = "version = 0\ntempo = 200\nbars = 2\n";
    let lead = "[[tracks]]\nname = \"lead\"\ninstrument = \"piano\"\nvolume = 1.0\nnotes = [{beat = 0, note = \"E5\"}]\n";
    let bass = "[[tracks]]\nname = \"bass\"\ninstrument = \"piano\"\nvolume = 0.25\nnotes = [{beat = 0, note = \"E3\"}]\n";
    let original = format!("{header}{lead}{bass}");
    let changed = match change {
        Swap | OutsideSwap => format!("{header}{bass}{lead}"),
        Volume | OutsideVolume => original.replace("volume = 1.0", "volume = 0.35"),
        Insert => format!("{header}{}{lead}{bass}", bass.replace("bass", "intro")),
        Delete => format!("{header}{bass}"),
        // Keep the name and volume to catch an unsafe match by label.
        Replace => original.replacen("E5", "G4", 1),
        Tempo => original.replace("tempo = 200", "tempo = 180"),
    };
    let (dir, mut h, writer) = locked_timeline_with_text(&original);
    drop(writer);
    common::wait_for_storage(&mut h);
    let root = h.state().root.as_ref().unwrap().clone();
    let project = Project::new(&root);
    let file = "song.toml";
    let path = dir.join(file);
    let to = if release_mode == Release::PressOnly {
        let (from, _) = press_volume(&mut h);
        assert!(h.state().song_view.as_ref().unwrap().volume_drag.is_none());
        from
    } else {
        drag(&mut h, 0.50)
    };
    let before = h.state().song_view.as_ref().unwrap();
    eprintln!(
        "case={change:?} release={release_mode:?} original={:?}",
        lanes(before)
    );
    assert_eq!(before.lanes[0].name, "lead");
    let outside = matches!(change, OutsideSwap | OutsideVolume);
    if outside {
        fs::write(&path, &changed).unwrap();
    } else {
        let args = serde_json::json!({"file":file, "text":changed, "expected_text":original});
        let cmd = commands::parse("file_set_text", &args, "").unwrap();
        commands::run(&project, cmd, Who::Agent, None, "").unwrap();
    }
    let saved = fs::read_to_string(&path).unwrap();
    assert_eq!(saved, changed);
    let agent_history = project.history_list(10).unwrap().steps;
    if !outside {
        assert_eq!(agent_history.len(), 1);
        assert_eq!(agent_history[0].by, Who::Agent);
    }

    let wait = release_mode != Release::BeforeRefresh;
    let expected = SongView::open(&root, file).unwrap();
    let refreshed = |h: &Harness<'_, StudioApp>| {
        let view = h.state().song_view.as_ref().unwrap();
        view.loaded.as_ref().unwrap().0 == expected.loaded.as_ref().unwrap().0
    };
    if wait {
        let start = Instant::now();
        while !refreshed(&h) && start.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(8));
            h.run_steps(1);
        }
        h.run_steps(2);
    }
    let next = if release_mode == Release::NoMovement {
        to
    } else {
        to + egui::vec2(10.0, 0.0)
    };
    h.hover_at(next);
    h.run_steps(2);
    let seen = h.state().song_view.as_ref().unwrap();
    let control = h
        .query_all_by_role(egui::Role::SpinButton)
        .find(|n| n.accesskit_node().numeric_value_step() == Some(0.01))
        .unwrap()
        .accesskit_node()
        .numeric_value();
    eprintln!(
        "refreshed={} current={:?} control={control:?} drag={:?} saved={saved:?}",
        refreshed(&h),
        lanes(seen),
        seen.volume_drag
    );
    assert_eq!(refreshed(&h), wait, "wrong watcher timing");
    if wait {
        assert!(seen.volume_drag.is_none());
        assert_eq!(control.map(|v| v as f32), Some(seen.lanes[0].volume));
    } else {
        assert_eq!(seen.volume_drag, Some((0, 0.60)));
    }
    let prior = project.history_list(10).unwrap().steps;
    h.drop_at(next);
    h.run_steps(2);
    common::wait_for_storage(&mut h);
    let disk = fs::read_to_string(&path).unwrap();
    let reopened = SongView::open(&root, file).unwrap();
    eprintln!(
        "disk={disk:?} reopened={:?} warning={} note={:?} history={:?}",
        lanes(&reopened),
        h.state().note_is_problem,
        h.state().note,
        reopened.history
    );
    let history = reopened.history.clone();
    assert_eq!(disk, saved, "A held drag changed the agent's document");
    assert_eq!(lanes(&reopened), lanes(&expected));
    assert_eq!(history, prior, "Unexpected history from stale gesture");
    if !outside {
        assert_eq!(history, agent_history);
    }
    if release_mode == Release::PressOnly {
        assert!(!h.state().note_is_problem);
        assert!(h.query_by_label("Dismiss unsaved changes").is_none());
    } else {
        assert!(h.state().note_is_problem);
        // Cancellation captures the last value on the original track.
        // A release before polling reaches the document guard at 0.60.
        let retry = if wait {
            "lead at 0.50"
        } else {
            "lead volume 0.60"
        };
        h.get_by_label_contains(retry);
        eprintln!("retry panel contains {retry:?}");
        h.get_by_label("Dismiss unsaved changes").click();
        h.run_steps(3);
    }
    // A fresh gesture may deliberately change the new first lane.
    release(&mut h, 0.8);
    common::wait_for_storage(&mut h);
    let fresh = SongView::open(&root, file).unwrap();
    assert_eq!(fresh.lanes[0].volume, 0.8);
    assert_eq!(fresh.lanes[0].name, expected.lanes[0].name);
    assert_eq!(fresh.history[0].by, Who::Person);
    assert_eq!(&fresh.history[1..], history.as_slice());
    assert_eq!(
        fresh.loaded.as_ref().unwrap().0.tempo,
        expected.loaded.as_ref().unwrap().0.tempo
    );
    assert!(!h.state().note_is_problem);
    eprintln!(
        "fresh gesture={:?} steps={}",
        lanes(&fresh),
        fresh.history.len()
    );
    drop(fresh);
    drop(expected);
    drop(reopened);
    drop(h);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn held_volume_drag_must_not_follow_a_reordered_track_slot() {
    held_volume(Change::Swap, Release::Continue);
}

#[test]
fn held_volume_drag_must_not_overwrite_an_agent_volume_change() {
    held_volume(Change::Volume, Release::Continue);
}

#[test]
fn release_before_the_watcher_checks_the_original_document() {
    held_volume(Change::Swap, Release::BeforeRefresh);
}

#[test]
fn release_without_further_movement_after_refresh() {
    held_volume(Change::Swap, Release::NoMovement);
}

#[test]
fn press_before_refresh_cannot_start_a_drag_on_the_replacement() {
    held_volume(Change::Swap, Release::PressOnly);
}

#[test]
fn held_volume_with_a_new_first_track() {
    held_volume(Change::Insert, Release::Continue);
}

#[test]
fn held_volume_with_a_deleted_track() {
    held_volume(Change::Delete, Release::Continue);
}

#[test]
fn held_volume_with_a_same_name_replacement() {
    held_volume(Change::Replace, Release::Continue);
}

#[test]
fn held_volume_during_a_tempo_change() {
    held_volume(Change::Tempo, Release::Continue);
}

#[test]
fn held_volume_with_an_outside_swap() {
    held_volume(Change::OutsideSwap, Release::Continue);
}

#[test]
fn held_volume_with_an_outside_volume_edit() {
    held_volume(Change::OutsideVolume, Release::Continue);
}

#[test]
fn held_volume_control_return_to_original_is_a_real_second_release() {
    let (dir, mut h, writer) = locked_timeline();
    release(&mut h, 0.50);
    release(&mut h, 1.00);
    drop(writer);
    common::wait_for_storage(&mut h);
    let reopened = SongView::open(h.state().root.as_ref().unwrap(), "song.toml").unwrap();
    assert_eq!(reopened.lanes[0].volume, 1.0);
    assert_eq!(reopened.history.len(), 2);
    assert!(!h.state().note_is_problem);
    drop(reopened);
    drop(h);
    fs::remove_dir_all(dir).unwrap();
}
