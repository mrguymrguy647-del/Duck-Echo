//! Drive the actual timeline DragValue twice before the writer can reply.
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

fn drag(h: &mut Harness<'_, StudioApp>, target: f32) -> egui::Pos2 {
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
    let to = from + egui::vec2((target - start) * 100.0, 0.0);
    h.hover_at(from);
    h.run_steps(1);
    h.drag_at(from);
    h.run_steps(1);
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
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("echo-drag-{}-{stamp}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = "song.toml";
    let text = r#"version = 0
tempo = 300
beats_per_bar = 1
[[tracks]]
name = "lead"
instrument = "piano"
volume = 1.0
notes = [{ beat = 0, note = "E5" }]
"#;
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
