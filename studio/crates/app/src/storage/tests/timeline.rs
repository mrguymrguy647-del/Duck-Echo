//! Keep replies on the UI side until all actions in the burst are submitted.
use super::*;
use crate::{song_edit, song_view::SongView};
use serde_json::json;

const FILE: &str = "score.toml";
const HEADER: &str = "version = 0\ntempo = 200\nbars = 2\n";
const LEAD: &str = "[[tracks]]\nname = \"lead\"\ninstrument = \"piano\"\nvolume = 1.0\nnotes = [{beat = 0, note = \"E5\"}]\n";
const BASS: &str = "[[tracks]]\nname = \"bass\"\ninstrument = \"piano\"\nvolume = 0.25\nnotes = [{beat = 0, note = \"E3\"}]\n";

fn timeline() -> (Folder, StudioApp) {
    let (folder, mut app) = studio();
    app.close_editor();
    fs::write(folder.0.join(FILE), format!("{HEADER}{LEAD}{BASS}")).unwrap();
    app.open_song(FILE);
    assert_eq!(app.song_view.as_ref().unwrap().lanes.len(), 2);
    (folder, app)
}

fn volume(app: &mut StudioApp, track: usize, value: f32) {
    app.enqueue_song((
        song_edit::set_volume(FILE, track, value),
        format!("Track {track} volume {value}"),
    ));
}

fn reopen(app: &StudioApp) -> SongView {
    let song = SongView::open(app.root.as_ref().unwrap(), FILE).unwrap();
    if let Some(view) = &app.song_view {
        assert_eq!(view.history, song.history);
        assert_eq!(view.lanes, song.lanes);
    }
    song
}

#[test]
fn separate_tracks_and_duplicate_values_keep_exact_history_order() {
    let (_folder, mut app) = timeline();
    volume(&mut app, 0, 0.5);
    volume(&mut app, 1, 0.4);
    volume(&mut app, 0, 0.75);
    volume(&mut app, 0, 0.75);
    finish(&mut app);
    let song = reopen(&app);
    assert_eq!((song.lanes[0].volume, song.lanes[1].volume), (0.75, 0.4));
    assert_eq!(song.history.len(), 4); // includes the initial coin copy
    assert!(song.history[0].title.contains("tracks[0].volume to 0.75"));
    assert!(song.history[1].title.contains("tracks[1].volume to 0.4"));
    assert!(song.history[2].title.contains("tracks[0].volume to 0.5"));
    assert!(!app.note_is_problem);
}

#[test]
fn rapid_note_additions_and_moves_keep_the_original_indexes() {
    let (_folder, mut app) = timeline();
    for beat in [1, 2] {
        app.enqueue_song((
            (
                "song_add_note",
                json!({"file":FILE,"track":"lead","note":"D5","beat":beat,"length":1}),
            ),
            format!("Add at {beat}"),
        ));
    }
    for beat in [3, 4] {
        let song = &app.song_view.as_ref().unwrap().loaded.as_ref().unwrap().0;
        let edit = song_edit::move_note(FILE, song, 0, 0, f64::from(beat), 0, None).unwrap();
        app.enqueue_song((edit, format!("Move to {beat}")));
    }
    finish(&mut app);
    let view = reopen(&app);
    assert_eq!(view.history.len(), 5, "{:?}", app.note);
    let blocks = &view.lanes[0].blocks;
    assert_eq!(blocks.len(), 3);
    for (index, beat) in [(0, 4.0), (1, 1.0), (2, 2.0)] {
        assert!(
            blocks
                .iter()
                .any(|b| b.index == Some(index) && b.beat == beat)
        );
    }
}

#[test]
fn an_intervening_agent_or_external_writer_stops_the_second_request() {
    for kind in ["tempo", "volume", "insert", "delete", "reorder", "external"] {
        let (_folder, mut app) = timeline();
        volume(&mut app, 0, 0.5);
        volume(&mut app, 0, 0.75);
        // The storage worker executes this after the first guarded commit,
        // before the UI can dispatch the second one. No timing sleeps.
        assert!(app.submit(
            "Other writer",
            move |root| {
                let file = root.dir().join(FILE);
                let before = fs::read_to_string(&file).unwrap();
                assert!(before.contains("volume = 0.5"));
                let new = match kind {
                    "tempo" => before.replace("tempo = 200", "tempo = 220"),
                    "volume" => before.replace("volume = 0.5", "volume = 0.35"),
                    "insert" => format!(
                        "{HEADER}{}{}{}",
                        BASS.replace("bass", "other"),
                        LEAD.replace("1.0", "0.5"),
                        BASS
                    ),
                    "delete" => format!("{HEADER}{BASS}"),
                    "reorder" => format!("{HEADER}{BASS}{}", LEAD.replace("1.0", "0.5")),
                    _ => format!("{before}# external\n"),
                };
                if kind == "external" {
                    fs::write(&file, &new).unwrap();
                } else {
                    let args = json!({"file":FILE,"text":new,"expected_text":before});
                    let cmd = commands::parse("file_set_text", &args, "").unwrap();
                    commands::run(&Project::new(root), cmd, Who::Agent, None, "").unwrap();
                }
                new
            },
            |app, new| assert_eq!(fs::read_to_string(app.project.join(FILE)).unwrap(), new)
        ));
        app.undo();
        finish(&mut app);
        let view = reopen(&app);
        eprintln!(
            "{kind} warning={:?} newest={} history={}",
            app.note,
            view.history[0].title,
            view.history.len()
        );
        assert!(app.note_is_problem);
        assert!(
            app.song_view
                .as_ref()
                .unwrap()
                .edits
                .unsaved
                .as_ref()
                .unwrap()
                .contains("0.75")
        );
        assert_eq!(view.history.len(), 3);
        assert_eq!(
            view.history[0].by,
            if kind == "external" {
                Who::Outside
            } else {
                Who::Agent
            }
        );
        assert!(view.history[1].title.contains("volume to 0.5"));
        assert!(
            !fs::read_to_string(app.project.join(FILE))
                .unwrap()
                .contains("0.75")
        );
    }
}

#[test]
fn failed_first_save_cancels_navigation_and_retains_both_values() {
    for action in [Intent::Home, Intent::Close] {
        let (_folder, mut app) = timeline();
        let path = app.project.join(FILE);
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .open(app.project.join(".duck-echo/writer"))
            .unwrap();
        lock.lock().unwrap();
        volume(&mut app, 0, 0.5);
        volume(&mut app, 0, 0.75);
        app.request(action);
        let outside = format!("{HEADER}{BASS}{LEAD}");
        fs::write(&path, &outside).unwrap();
        drop(lock);
        finish(&mut app);
        assert!(!app.storage.closing);
        assert!(app.note_is_problem);
        let missed = app
            .song_view
            .as_ref()
            .unwrap()
            .edits
            .unsaved
            .as_ref()
            .unwrap();
        assert!(missed.contains("0.5") && missed.contains("0.75"));
        assert_eq!(fs::read_to_string(path).unwrap(), outside);
        assert_eq!(reopen(&app).lanes[0].name, "bass");
    }
}

#[test]
fn pending_undo_reverses_only_the_last_release_and_redo_restores_it() {
    let (_folder, mut app) = timeline();
    volume(&mut app, 0, 0.5);
    volume(&mut app, 0, 0.75);
    app.undo();
    finish(&mut app);
    assert_eq!(reopen(&app).lanes[0].volume, 0.5);
    let list = Project::new(app.root.as_ref().unwrap())
        .history_list(10)
        .unwrap();
    assert_eq!((list.steps.len(), list.undone.len()), (2, 1));
    app.redo();
    finish(&mut app);
    let view = reopen(&app);
    assert_eq!(view.lanes[0].volume, 0.75);
    assert_eq!(view.history[0].revision, list.undone[0].revision);
}

#[test]
fn home_and_close_wait_for_the_last_queued_release() {
    for action in [Intent::Home, Intent::Close] {
        let (_folder, mut app) = timeline();
        volume(&mut app, 0, 0.5);
        volume(&mut app, 0, 0.75);
        let close = matches!(action, Intent::Close);
        app.request(action);
        assert!(app.storage.intent.is_some() && !app.storage.closing);
        assert!(app.song_view.is_some());
        finish(&mut app);
        assert_eq!(app.storage.closing, close);
        assert_eq!(app.song_view.is_some(), close);
        let song = reopen(&app);
        assert_eq!(song.lanes[0].volume, 0.75);
        assert_eq!(song.history.len(), 3);
    }
}

#[test]
fn full_or_structurally_unsafe_queue_refuses_immediately_with_retry_details() {
    for full in [true, false] {
        let (_folder, mut app) = timeline();
        if full {
            for value in [0.1, 0.2, 0.3, 0.4] {
                volume(&mut app, 0, value);
            }
        } else {
            let song = &app.song_view.as_ref().unwrap().loaded.as_ref().unwrap().0;
            let edit = song_edit::remove_note(FILE, song, 0, 0).unwrap();
            app.enqueue_song((edit, "Remove note".into()));
        }
        volume(&mut app, 0, 0.92);
        assert!(app.note_is_problem);
        assert!(
            app.song_view
                .as_ref()
                .unwrap()
                .edits
                .unsaved
                .as_ref()
                .unwrap()
                .contains("0.92")
        );
        finish(&mut app);
        let view = reopen(&app);
        assert_eq!(view.lanes[0].volume, if full { 0.4 } else { 1.0 });
        assert!(app.song_view.as_ref().unwrap().edits.unsaved.is_some());
    }
}

#[test]
fn a_failed_first_write_keeps_both_intentions_out_of_history() {
    let (_folder, mut app) = timeline();
    let original = fs::read(app.project.join(FILE)).unwrap();
    let history = app.project.join(".duck-echo/history");
    // A directory occupying the next record cannot be atomically replaced.
    let blocked = history.join("000002.json");
    fs::create_dir(&blocked).unwrap();
    volume(&mut app, 0, 0.5);
    volume(&mut app, 0, 0.75);
    app.request(Intent::Close);
    finish(&mut app);
    assert!(!app.storage.closing && app.note_is_problem);
    let detail = app
        .song_view
        .as_ref()
        .unwrap()
        .edits
        .unsaved
        .as_ref()
        .unwrap();
    assert!(detail.contains("0.5") && detail.contains("0.75"));
    assert_eq!(fs::read(app.project.join(FILE)).unwrap(), original);
    assert!(!app.project.join(".duck-echo/pending.json").exists());
    fs::remove_dir(blocked).unwrap();
    assert_eq!(reopen(&app).history.len(), 1);
    app.request_home();
    assert!(app.song_view.is_some());
    // Explicit acknowledgement followed by a fresh request on the current song.
    app.song_view.as_mut().unwrap().edits.unsaved = None;
    app.rescan();
    volume(&mut app, 0, 0.75);
    finish(&mut app);
    assert_eq!(reopen(&app).lanes[0].volume, 0.75);
    assert_eq!(reopen(&app).history.len(), 2);
}

#[test]
fn snapshot_after_an_outside_edit_is_not_local_even_if_the_revision_still_matches() {
    let (_folder, app) = timeline();
    let root = app.root.as_ref().unwrap();
    let project = Project::new(root);
    let view = app.song_view.as_ref().unwrap();
    let (name, args) = song_edit::set_volume(FILE, 0, 0.5);
    let cmd = commands::parse(name, &args, "").unwrap();
    let done =
        commands::run_document_edit(&project, cmd, Who::Person, &view.request().text).unwrap();
    let rev = done["revision"].as_str().unwrap();
    let committed = view.request().read(root, true).unwrap();
    assert!(committed.confirms(&project, Some(rev)));
    assert!(!committed.confirms(&project, Some("wrong revision")));
    // Simulate a writer that ignores Duck Echo's lock between commit and reload.
    fs::write(app.project.join(FILE), format!("{HEADER}{BASS}{LEAD}")).unwrap();
    let refreshed = view.request().read(root, true).unwrap();
    assert_eq!(refreshed.history.as_ref().unwrap().steps[0].revision, rev);
    assert!(!refreshed.confirms(&project, Some(rev)));
}
