//! Exercise the same nonblocking reply and navigation path as a frame.
//! Hold the real writer lock to choose when a pending save can commit.

use super::*;
use crate::{AppMenu, settings::Settings};
use duck_echo_tools::{commands, history::Who, project::Project};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const SOUND: &str = "coin.toml";

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn studio() -> (Folder, StudioApp) {
    let dir = std::env::temp_dir().join(format!(
        "duck-echo-storage-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let settings = Settings {
        project_folder: Some(dir.clone()),
        check_for_updates: false,
        ..Settings::default()
    };
    let mut app = StudioApp::new(settings, AppMenu::none());
    assert_eq!(app.project, dir);
    app.make_copy("preset:coin", "coin");
    app.open_sound(SOUND);
    (Folder(dir), app)
}

fn finish(app: &mut StudioApp) {
    let start = Instant::now();
    while app.storage_busy() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "stuck at {:?}, {:?}",
            app.storage.label(),
            app.note
        );
        app.receive_storage(false);
        app.advance_intent();
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn type_comment(app: &mut StudioApp, comment: &str) -> String {
    let editor = app.editor.as_mut().unwrap();
    editor.text.push_str(&format!("\n# {comment}\n"));
    editor.typed(Instant::now());
    assert!(editor.works());
    editor.text.clone()
}

fn pending_save(app: &mut StudioApp) -> fs::File {
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(app.project.join(".duck-echo/writer"))
        .unwrap();
    lock.lock().unwrap();
    type_comment(app, "first");
    let mut editor = app.editor.take().unwrap();
    editor.drive(app, Instant::now(), true);
    app.editor = Some(editor);
    assert!(app.storage.running());
    lock
}

#[test]
fn home_and_close_wait_for_the_latest_valid_draft() {
    for action in [Intent::Home, Intent::Close] {
        let (_folder, mut app) = studio();
        let path = app.project.join(SOUND);
        let original = fs::read_to_string(&path).unwrap();
        let lock = pending_save(&mut app);
        let latest = type_comment(&mut app, "latest");
        let close = matches!(action, Intent::Close);
        app.request(action);
        app.receive_storage(false);
        app.advance_intent();
        assert!(app.storage.intent.is_some());
        assert!(!app.storage.closing);
        assert_eq!(app.editor.as_ref().unwrap().text, latest);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);

        drop(lock);
        finish(&mut app);
        assert_eq!(fs::read_to_string(&path).unwrap(), latest);
        assert_eq!(app.storage.closing, close);
        assert_eq!(app.editor.is_some(), close);
        if let Some(editor) = &app.editor {
            assert_eq!(editor.saves, 2);
            assert!(!editor.has_local_edits());
        }
    }
}

#[test]
fn a_conflicting_save_keeps_the_latest_draft_and_cancels_home_or_close() {
    for action in [Intent::Home, Intent::Close] {
        let (_folder, mut app) = studio();
        let path = app.project.join(SOUND);
        let other = format!("{}\n# external\n", fs::read_to_string(&path).unwrap());
        let lock = pending_save(&mut app);
        let latest = type_comment(&mut app, "latest");
        app.request(action);
        fs::write(&path, &other).unwrap();
        drop(lock);
        finish(&mut app);
        assert!(!app.storage.closing);
        assert!(app.note_is_problem, "{:?}", app.note);
        let editor = app.editor.as_ref().unwrap();
        assert_eq!(editor.text, latest);
        assert_eq!(editor.conflict.as_ref(), Some(&other));
        assert_eq!(editor.saves, 0);
        assert_eq!(fs::read_to_string(&path).unwrap(), other);
    }
}

#[test]
fn queued_undo_of_a_sound_save_refuses_an_intervening_agent_edit() {
    let (_folder, mut app) = studio();
    let lock = pending_save(&mut app);
    app.request(Intent::Undo(None));
    // Serialize the agent command after our save but before dispatch of
    // the pending Undo, independent of worker scheduling.
    assert!(app.submit(
        "Agent changing gain",
        |root| {
            let args = serde_json::json!({"file":SOUND,"path":"master.gain","value":0.72});
            let cmd = commands::parse("sound_set", &args, "").unwrap();
            commands::run(&Project::new(root), cmd, Who::Agent, None, "")
        },
        |_, result| {
            result.unwrap();
        },
    ));
    drop(lock);
    finish(&mut app);
    assert!(app.note_is_problem, "{:?}", app.note);
    let editor = app.editor.as_ref().unwrap();
    assert_eq!(editor.history[0].by, Who::Agent);
    assert_eq!(editor.history[1].by, Who::Person);
    assert_eq!(
        editor.text,
        fs::read_to_string(app.project.join(SOUND)).unwrap()
    );
    assert!(editor.text.contains("# first"));
    assert!(editor.text.contains("0.72"));
}

#[test]
fn queue_bounds_include_uncollected_replies_and_ignore_them_after_a_project_change() {
    let (_folder, mut app) = studio();
    let original = app.project.canonicalize().unwrap();
    let (sent, finished) = mpsc::sync_channel(LIMIT);
    for _ in 0..LIMIT {
        let sent = sent.clone();
        assert!(app.submit(
            "Read",
            move |root| sent.send(root.dir().to_owned()).unwrap(),
            |_, _| panic!("reply delivered to the wrong project"),
        ));
    }
    for _ in 0..LIMIT {
        assert_eq!(
            finished.recv_timeout(Duration::from_secs(5)).unwrap(),
            original
        );
    }
    assert!(!app.submit("Overflow", |_| (), |_, _| ()));
    assert!(app.note_is_problem);
    assert_eq!(app.storage.labels.len(), LIMIT);
    app.undo();
    app.project = original.join("other");
    fs::create_dir(&app.project).unwrap();
    app.root = Some(Root::new(&app.project).unwrap());
    finish(&mut app);
    assert!(app.storage.intent.is_none());
    assert!(app.note.as_ref().unwrap().contains("Storage is busy"));
    // The old replies have freed all slots and the new binding works.
    assert!(app.submit(
        "New project",
        |root| root.dir().to_owned(),
        |app, dir| {
            assert_eq!(dir, app.project.canonicalize().unwrap());
            app.say("Ready".into());
        },
    ));
    finish(&mut app);
    assert_eq!(app.note.as_deref(), Some("Ready"));
}

#[test]
fn a_notification_clicked_during_a_panel_edit_keeps_its_own_revision() {
    let (_folder, mut app) = studio();
    let mut editor = app.editor.take().unwrap();
    let old = editor.history[0].revision.clone();
    editor
        .ui_edit(&mut app, crate::controls::Edit::AddLayer)
        .unwrap();
    app.editor = Some(editor);
    // Even if a notification is still visible as the new edit goes
    // through, its Undo cannot be rebound to the person's pending edit.
    app.request_undo_visit(&old);
    finish(&mut app);
    assert!(app.note_is_problem, "{:?}", app.note);
    let editor = app.editor.as_ref().unwrap();
    assert_eq!(editor.history.len(), 2);
    assert_eq!(editor.history[1].revision, old);
    assert_eq!(editor.doc().unwrap()["layers"].as_array().unwrap().len(), 2);
}

#[test]
fn undo_during_a_no_op_first_sample_waits_for_the_real_slider_change() {
    let (_folder, mut app) = studio();
    let original = fs::read(app.project.join(SOUND)).unwrap();
    let mut editor = app.editor.take().unwrap();
    let first = editor.doc().unwrap()["layers"][0]["envelope"]["decay"].clone();
    assert!(first.is_number());
    for value in [first, serde_json::json!(0.4)] {
        let set = crate::controls::Edit::Set {
            path: "layers[0].envelope.decay".into(),
            value,
            held: true,
        };
        editor.ui_edit(&mut app, set).unwrap();
        editor.drive(&mut app, Instant::now(), false);
    }
    app.editor = Some(editor);
    assert!(app.storage_busy());
    app.undo();
    finish(&mut app);
    assert_eq!(fs::read(app.project.join(SOUND)).unwrap(), original);
    let history = Project::new(app.root.as_ref().unwrap())
        .history_list(10)
        .unwrap();
    assert_eq!(history.steps.len(), 1);
    assert_eq!(history.undone.len(), 1);
}

mod timeline;
