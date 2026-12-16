//! Every command that changes files, undone and redone, gives back the
//! exact text of every file in the project.

use duck_echo_tools::commands::{self, Command};
use duck_echo_tools::history::Who;
use duck_echo_tools::project::Project;
use duck_echo_tools::root::Root;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn project_folder(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("duck-echo-commands-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Every file in the project and its text, leaving out Duck Echo's own
/// `.duck-echo` folder.
fn snapshot(dir: &Path) -> BTreeMap<String, String> {
    fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if rel == ".duck-echo" {
                continue;
            }
            if path.is_dir() {
                walk(&path, base, out);
            } else {
                out.insert(rel, std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn command(name: &str, args: Value) -> Command {
    commands::parse(name, &args, "").unwrap_or_else(|e| panic!("{name}: {:?}", e.into_report()))
}

fn run(project: &Project, by: Who, name: &str, args: Value) -> Value {
    commands::run(project, command(name, args), by, None, "")
        .unwrap_or_else(|e| panic!("{name}: {:?}", e.into_report()))
}

fn revision(answer: &Value) -> &str {
    answer["revision"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| panic!("missing revision in {answer}"))
}

fn undo(project: &Project, by: Who, expected: &str) {
    let answer = run(
        project,
        by,
        "edit_undo",
        json!({"expected_revision": expected}),
    );
    assert_eq!(revision(&answer), expected);
}

/// A stale request must leave both stacks alone, even if the current step
/// touches the same file or an outside edit is waiting to be noticed.
fn assert_stale(project: &Project, expected: &str) {
    let files = snapshot(project.root().dir());
    let history = project.history_list(100).unwrap();
    let err = commands::run(
        project,
        command("edit_undo", json!({"expected_revision": expected})),
        Who::Agent,
        None,
        "",
    )
    .unwrap_err()
    .into_report();
    assert_eq!(err.errors[0].code.to_string(), "conflict", "{err:?}");
    assert_eq!(err.errors[0].path, "expected_revision", "{err:?}");
    assert_eq!(snapshot(project.root().dir()), files);
    assert_eq!(project.history_list(100).unwrap(), history);
}

#[test]
fn every_command_undone_and_redone_gives_back_the_exact_files() {
    let dir = project_folder("all");
    std::fs::create_dir_all(dir.join("music")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/songs/four_bars.toml"),
        dir.join("music/tune.toml"),
    )
    .unwrap();
    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);

    let script: Vec<(&str, Value)> = vec![
        ("file_new_sound", json!({"file": "sfx/beep.toml"})),
        ("file_new_sound", json!({"file": "sfx/beep.json"})),
        ("file_new_song", json!({"file": "music/new.toml"})),
        (
            "file_copy_from",
            json!({"from": "preset:coin", "to": "sfx/coin.toml"}),
        ),
        (
            "file_copy_from",
            json!({"from": "instrument:piano", "to": "sfx/piano.json"}),
        ),
        (
            "file_copy_from",
            json!({"from": "example:duck_craft_day", "to": "music/day.toml"}),
        ),
        (
            "file_copy_from",
            json!({"from": "sfx/coin.toml", "to": "sfx/coin2.toml"}),
        ),
        (
            "file_rename",
            json!({"file": "sfx/coin2.toml", "to": "sfx/other/coin3.toml"}),
        ),
        (
            "file_duplicate",
            json!({"file": "sfx/beep.toml", "to": "sfx/beep2.toml"}),
        ),
        ("file_delete", json!({"file": "sfx/beep2.toml"})),
        ("file_restore", json!({"file": "sfx/beep2.toml"})),
        (
            "file_set_text",
            json!({"file": "sfx/beep2.toml", "text": "# Mine.\nversion = 0\nname = \"beep2\"\n\n[[layers]]\nsource = \"square\"\n"}),
        ),
        (
            "sound_set",
            json!({"file": "sfx/coin.toml", "path": "layers[0].volume", "value": 0.4}),
        ),
        (
            "sound_set",
            json!({"file": "sfx/beep.json", "path": "master.normalize_lufs", "value": -18}),
        ),
        (
            "sound_remove",
            json!({"file": "sfx/beep.json", "path": "master"}),
        ),
        ("sound_add_layer", json!({"file": "sfx/beep.toml"})),
        (
            "sound_add_layer",
            json!({"file": "sfx/beep.toml", "layer": {"source": "noise", "volume": 0.2}, "at": 0}),
        ),
        (
            "sound_move_layer",
            json!({"file": "sfx/beep.toml", "from": 0, "to": 2}),
        ),
        (
            "sound_remove_layer",
            json!({"file": "sfx/beep.toml", "index": 1}),
        ),
        (
            "sound_add_effect",
            json!({"file": "sfx/beep.toml", "effect": {"type": "reverb", "mix": 0.3}}),
        ),
        (
            "sound_add_effect",
            json!({"file": "sfx/beep.toml", "layer": 0, "effect": {"type": "bitcrush", "bits": 6}}),
        ),
        (
            "sound_remove_effect",
            json!({"file": "sfx/beep.toml", "layer": 0, "index": 0}),
        ),
        (
            "sound_remove_effect",
            json!({"file": "sfx/beep.toml", "index": 0}),
        ),
        (
            "song_set",
            json!({"file": "music/tune.toml", "path": "tempo", "value": 100}),
        ),
        (
            "song_remove",
            json!({"file": "music/tune.toml", "path": "tracks[1].pan"}),
        ),
        (
            "song_add_track",
            json!({"file": "music/tune.toml", "name": "keys", "instrument": "piano"}),
        ),
        (
            "song_add_note",
            json!({"file": "music/tune.toml", "track": "keys", "bar": 2, "beat": 1, "note": ["C4", "E4"], "length": 2}),
        ),
        (
            "song_move_note",
            json!({"file": "music/tune.toml", "track": "lead", "index": 0, "beat": 0.5, "note": "D5"}),
        ),
        (
            "song_resize_note",
            json!({"file": "music/tune.toml", "track": "lead", "index": 1, "length": 0.5}),
        ),
        (
            "song_remove_note",
            json!({"file": "music/tune.toml", "track": "lead", "index": 2}),
        ),
        (
            "song_place_pattern",
            json!({"file": "music/tune.toml", "track": "keys", "pattern": "walk", "bars": [3], "transpose": 12}),
        ),
        (
            "song_move_pattern",
            json!({"file": "music/tune.toml", "track": "bass", "index": 1, "bars": [3, 4]}),
        ),
        (
            "song_remove_pattern",
            json!({"file": "music/tune.toml", "track": "bass", "index": 0}),
        ),
        (
            "song_set_loop",
            json!({"file": "music/tune.toml", "loop": true, "bars": 4}),
        ),
        (
            "song_remove_track",
            json!({"file": "music/tune.toml", "track": "keys"}),
        ),
    ];

    // Every command that changes files is in the script.
    for entry in commands::TABLE.iter().filter(|e| e.changes_files) {
        assert!(
            script.iter().any(|(name, _)| *name == entry.name),
            "{} is not tested",
            entry.name
        );
    }

    let mut snapshots = vec![snapshot(&dir)];
    let mut revisions = Vec::new();
    for (name, args) in &script {
        let answer = commands::run(&project, command(name, args.clone()), Who::Person, None, "")
            .unwrap_or_else(|e| panic!("{name} {args}: {:?}", e.into_report()));
        assert_eq!(answer["ok"], true, "{name}");
        revisions.push(revision(&answer).to_owned());
        let now = snapshot(&dir);
        assert_ne!(&now, snapshots.last().unwrap(), "{name} changed nothing");
        snapshots.push(now);
    }
    // The comments of the preset copy and of the song are still there.
    let coin = std::fs::read_to_string(dir.join("sfx/coin.toml")).unwrap();
    assert!(coin.contains("name = \"coin\""), "{coin}");
    assert!(
        coin.contains("description = \"Copy of the coin preset.\""),
        "{coin}"
    );
    // `sound_set` changed the coin, and its comments stayed.
    assert!(coin.contains("volume = 0.4"), "{coin}");
    let preset = duck_echo_tools::presets::get("coin").unwrap().source;
    let first_comment = preset.lines().find(|l| l.starts_with('#')).unwrap();
    assert!(coin.contains(first_comment), "{coin}");
    let tune = std::fs::read_to_string(dir.join("music/tune.toml")).unwrap();
    assert!(tune.contains("loop = true"), "{tune}");
    // The song's own comments survived eleven song commands.
    let example = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/songs/four_bars.toml"),
    )
    .unwrap();
    let comment = example.lines().find(|l| l.starts_with('#')).unwrap();
    assert!(tune.contains(comment), "{tune}");

    let history = commands::run(
        &project,
        command("edit_history", json!({"limit": 100})),
        Who::Person,
        None,
        "",
    )
    .unwrap();
    assert_eq!(history["steps"].as_array().unwrap().len(), script.len());
    for (i, expected) in revisions.iter().rev().enumerate() {
        assert_eq!(revision(&history["steps"][i]), expected);
    }

    // Undo everything, checking each step on the way back.
    for i in (0..script.len()).rev() {
        commands::run(
            &project,
            Command::EditUndo(Default::default()),
            Who::Agent,
            None,
            "",
        )
        .unwrap_or_else(|e| panic!("undo {}: {:?}", script[i].0, e.into_report()));
        assert_eq!(snapshot(&dir), snapshots[i], "undo of {}", script[i].0);
    }
    assert!(commands::run(
        &project,
        Command::EditUndo(Default::default()),
        Who::Agent,
        None,
        ""
    )
    .is_err());

    // And redo it all.
    for (i, (name, _)) in script.iter().enumerate() {
        commands::run(
            &project,
            Command::EditRedo(Default::default()),
            Who::Person,
            None,
            "",
        )
        .unwrap_or_else(|e| panic!("redo {name}: {:?}", e.into_report()));
        assert_eq!(snapshot(&dir), snapshots[i + 1], "redo of {name}");
    }
    assert!(commands::run(
        &project,
        Command::EditRedo(Default::default()),
        Who::Person,
        None,
        ""
    )
    .is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_command_that_would_break_the_file_changes_nothing() {
    let dir = project_folder("broken");
    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);
    commands::run(
        &project,
        command("file_new_sound", json!({"file": "a.toml"})),
        Who::Person,
        None,
        "",
    )
    .unwrap();
    let before = snapshot(&dir);
    let err = commands::run(
        &project,
        command(
            "sound_set",
            json!({"file": "a.toml", "path": "layers[0].volume", "value": 7}),
        ),
        Who::Agent,
        None,
        "arguments.",
    )
    .unwrap_err()
    .into_report();
    assert_eq!(err.errors[0].path, "layers[0].volume", "{err:?}");
    assert_eq!(snapshot(&dir), before);
    // A sound command on a song is refused with the argument's path.
    commands::run(
        &project,
        command("file_new_song", json!({"file": "s.toml"})),
        Who::Person,
        None,
        "",
    )
    .unwrap();
    let err = commands::run(
        &project,
        command("sound_add_layer", json!({"file": "s.toml"})),
        Who::Agent,
        None,
        "arguments.",
    )
    .unwrap_err()
    .into_report();
    assert_eq!(err.errors[0].path, "arguments.file", "{err:?}");
    // Making a file that exists is refused.
    let err = commands::run(
        &project,
        command("file_new_sound", json!({"file": "a.toml"})),
        Who::Person,
        None,
        "",
    )
    .unwrap_err()
    .into_report();
    assert!(err.errors[0].message.contains("already exists"), "{err:?}");
    // The project's own folder cannot be touched.
    let err = commands::run(
        &project,
        command(
            "file_new_sound",
            json!({"file": ".duck-echo/history/x.toml"}),
        ),
        Who::Agent,
        None,
        "",
    )
    .unwrap_err()
    .into_report();
    assert!(err.errors[0].message.contains("edit_undo"), "{err:?}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn slider_strokes_join_one_step() {
    let dir = project_folder("stroke");
    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);
    commands::run(
        &project,
        command("file_new_sound", json!({"file": "a.toml"})),
        Who::Person,
        None,
        "",
    )
    .unwrap();
    let start = snapshot(&dir);
    let mut revisions = Vec::new();
    // Drag back to the first value. Even two identical positions in one
    // stroke are separate writes to the same history step.
    for v in [0.1, 0.2, 0.3, 0.1] {
        let answer = commands::run(
            &project,
            command(
                "sound_set",
                json!({"file": "a.toml", "path": "layers[0].volume", "value": v}),
            ),
            Who::Person,
            Some(7),
            "",
        )
        .unwrap();
        assert_eq!(answer["step"], 2);
        revisions.push(revision(&answer).to_owned());
    }
    let history = run(&project, Who::Person, "edit_history", json!({}));
    assert_eq!(history["steps"].as_array().unwrap().len(), 2);
    let latest = revisions.pop().unwrap();
    assert_eq!(revision(&history["steps"][0]), latest);
    for earlier in revisions {
        assert_stale(&project, &earlier);
    }
    undo(&project, Who::Person, &latest);
    assert_eq!(snapshot(&dir), start);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn guarded_undo_preserves_a_newer_human_edit_anywhere_in_the_project() {
    for file in ["coin.toml", "other.toml"] {
        let dir = project_folder("shared");
        let root = Root::new(&dir).unwrap();
        let project = Project::new(&root);
        for to in ["coin.toml", "other.toml"] {
            run(
                &project,
                Who::Person,
                "file_copy_from",
                json!({"from": "preset:coin", "to": to}),
            );
        }
        let start = snapshot(&dir);
        let pitch = run(
            &project,
            Who::Agent,
            "sound_set",
            json!({"file": "coin.toml", "path": "layers[0].pitch.start", "value": "C6"}),
        );
        let pitched = snapshot(&dir);
        let volume = run(
            &project,
            Who::Person,
            "sound_set",
            json!({"file": file, "path": "layers[0].volume", "value": 0.6}),
        );
        let both = snapshot(&dir);
        assert!(both["coin.toml"].contains("start = \"C6\""));
        assert!(both[file].contains("volume = 0.6"));
        assert_stale(&project, revision(&pitch));

        // Ordinary Undo still takes back the newest edit. Asking for that
        // same edit again must leave it available for Redo.
        run(&project, Who::Person, "edit_undo", json!({}));
        assert_eq!(snapshot(&dir), pitched);
        assert_stale(&project, revision(&volume));
        undo(&project, Who::Agent, revision(&pitch));
        assert_eq!(snapshot(&dir), start);
        let history = run(&project, Who::Agent, "edit_history", json!({}));
        assert_eq!(revision(&history["undone"][0]), revision(&pitch));
        assert_eq!(revision(&history["undone"][1]), revision(&volume));
        let redone = run(&project, Who::Person, "edit_redo", json!({}));
        assert_eq!(revision(&redone), revision(&pitch));
        assert_eq!(snapshot(&dir), pitched);
        let redone = run(&project, Who::Person, "edit_redo", json!({}));
        assert_eq!(revision(&redone), revision(&volume));
        assert_eq!(snapshot(&dir), both);
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn reusing_a_step_number_for_the_exact_same_edit_after_restart_is_safe() {
    let dir = project_folder("reuse");
    let args = json!({"file": "a.toml"});
    let old = {
        let root = Root::new(&dir).unwrap();
        let project = Project::new(&root);
        let made = run(&project, Who::Agent, "file_new_sound", args.clone());
        undo(&project, Who::Agent, revision(&made));
        assert!(snapshot(&dir).is_empty());
        assert_stale(&project, revision(&made)); // Empty Undo stack, pending Redo.
        made
    };
    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);
    let new = run(&project, Who::Agent, "file_new_sound", args);
    assert_eq!(new["step"], old["step"]);
    assert_ne!(revision(&new), revision(&old));
    assert_stale(&project, revision(&old));
    let reopened = Root::new(&dir).unwrap();
    let project = Project::new(&reopened);
    let history = run(&project, Who::Agent, "edit_history", json!({}));
    assert_eq!(revision(&history["steps"][0]), revision(&new));
    assert_eq!(history["undone"], json!([]));
    undo(&project, Who::Agent, revision(&new));
    assert!(snapshot(&dir).is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_no_op_has_no_revision_and_bad_guards_never_mean_ordinary_undo() {
    let dir = project_folder("bad-guard");
    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);
    run(
        &project,
        Who::Person,
        "file_new_sound",
        json!({"file": "a.toml"}),
    );
    let args = json!({"file": "a.toml", "path": "layers[0].volume", "value": 0.6});
    run(&project, Who::Person, "sound_set", args.clone());
    let history = project.history_list(10).unwrap();
    let files = snapshot(&dir);
    let unchanged = run(&project, Who::Agent, "sound_set", args);
    assert!(unchanged["step"].is_null());
    assert!(unchanged["revision"].is_null());
    for invalid in [
        Value::Null,
        json!(2),
        json!(false),
        json!(""),
        json!("  "),
        json!("2"),
    ] {
        let code = if invalid.is_string() {
            "conflict"
        } else {
            "type_mismatch"
        };
        let args = json!({"expected_revision": invalid});
        let err = commands::parse("edit_undo", &args, "arguments.")
            .and_then(|cmd| commands::run(&project, cmd, Who::Agent, None, "arguments."))
            .unwrap_err()
            .into_report();
        assert_eq!(err.errors[0].code.to_string(), code, "{err:?}");
        assert_eq!(err.errors[0].path, "arguments.expected_revision", "{err:?}");
        assert_eq!(project.history_list(10).unwrap(), history);
        assert_eq!(snapshot(&dir), files);
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn even_a_legacy_whole_text_save_cannot_write_over_a_change_during_lock_wait() {
    let dir = project_folder("typing");
    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);
    let coin = duck_echo_tools::presets::get("coin").unwrap().source;
    let file = dir.join("coin.toml");
    std::fs::write(&file, coin).unwrap();
    let history = dir.join(".duck-echo");
    std::fs::create_dir(&history).unwrap();
    let marker = history.join("lock");
    std::fs::write(&marker, "").unwrap();
    let draft = format!("{coin}\n# typed in Studio\n");
    let other = format!("{coin}\n# saved meanwhile\n");
    let save = command("file_set_text", json!({"file":"coin.toml", "text":draft}));
    let err = std::thread::scope(|scope| {
        let writer = scope.spawn(|| commands::run(&project, save, Who::Person, None, ""));
        // On a fresh project this file appears after the first plan.
        // The legacy marker keeps the command from committing it yet.
        let started = std::time::Instant::now();
        while !history.join("writer").exists() && !writer.is_finished() {
            assert!(started.elapsed().as_secs() < 8);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        std::fs::write(&file, &other).unwrap();
        std::fs::remove_file(marker).unwrap();
        writer.join().unwrap().unwrap_err().into_report()
    });
    assert_eq!(err.errors[0].code.to_string(), "conflict");
    assert_eq!(std::fs::read_to_string(file).unwrap(), other);
    assert!(project.history_list(10).unwrap().steps.is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_queued_edit_cannot_remove_a_different_note_after_a_lock_wait() {
    let dir = project_folder("note-guard");
    let own = dir.join(".duck-echo");
    std::fs::create_dir_all(&own).unwrap();
    let marker = own.join("lock");
    std::fs::write(&marker, "").unwrap();
    let file = dir.join("song.toml");
    let original = duck_echo_tools::examples::get("four_bars").unwrap().source;
    let newer = original.replace("note = \"E5\"", "note = \"F5\"");
    assert_ne!(newer, original);
    std::fs::write(&file, original).unwrap();
    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);
    let edit = command(
        "song_remove_note",
        json!({"file": "song.toml", "track": "lead", "index": 0}),
    );
    let remove =
        |expected: &str| commands::run_document_edit(&project, edit.clone(), Who::Person, expected);
    let error = std::thread::scope(|scope| {
        let task = scope.spawn(|| remove(original));
        // The writer file is created after planning, before the old
        // marker can be acquired. Change the note during that wait.
        let start = std::time::Instant::now();
        while !own.join("writer").exists() && !task.is_finished() {
            assert!(start.elapsed().as_secs() < 8);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        std::fs::write(&file, &newer).unwrap();
        std::fs::remove_file(marker).unwrap();
        task.join().unwrap().unwrap_err()
    });
    assert_eq!(
        error.into_report().errors[0].code,
        duck_echo_core::Code::Conflict
    );
    assert!(remove(original).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), newer);
    assert!(project.history_list(1).unwrap().steps.is_empty());
    remove(&newer).unwrap();
    assert_ne!(std::fs::read_to_string(&file).unwrap(), newer);
    let undo = command("edit_undo", json!({}));
    assert!(commands::run_document_edit(&project, undo, Who::Person, &newer).is_err());
    project.undo(Who::Person).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), newer);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_matching_guard_still_checks_for_outside_changes() {
    let dir = project_folder("guard-outside");
    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);
    let made = run(
        &project,
        Who::Person,
        "file_new_sound",
        json!({"file": "a.toml"}),
    );
    let renamed = run(
        &project,
        Who::Agent,
        "file_rename",
        json!({"file": "a.toml", "to": "b.toml"}),
    );
    let before = snapshot(&dir);
    std::fs::write(
        dir.join("b.toml"),
        format!("{}\n# by hand\n", before["b.toml"]),
    )
    .unwrap();
    let changed = snapshot(&dir);
    assert_stale(&project, revision(&made));
    let cmd = command(
        "edit_undo",
        json!({"expected_revision": revision(&renamed)}),
    );
    commands::run(&project, cmd, Who::Agent, None, "").unwrap_err();
    assert_eq!(snapshot(&dir), changed);
    let history = run(&project, Who::Agent, "edit_history", json!({}));
    assert_eq!(history["steps"][0]["by"], "outside");
    assert_eq!(revision(&history["steps"][1]), revision(&renamed));
    assert_stale(&project, revision(&renamed));
    undo(&project, Who::Person, revision(&history["steps"][0]));
    assert_eq!(snapshot(&dir), before);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn old_undo_and_redo_files_without_revisions_work_after_reopening() {
    let dir = project_folder("legacy");
    let history = dir.join(".duck-echo/history");
    std::fs::create_dir_all(history.join("undone")).unwrap();
    let coin = duck_echo_tools::presets::get("coin").unwrap().source;
    let edited = format!("{coin}\n# by hand\n");
    std::fs::write(dir.join("coin.toml"), coin).unwrap();
    let made = json!({
        "title": "Copy coin", "by": "person", "time": 123,
        "files": [{"path": "coin.toml", "before": null, "after": coin}]
    });
    let changed = json!({
        "title": "Edit the text of coin.toml", "by": "agent", "time": 123,
        "files": [{"path": "coin.toml", "before": coin, "after": edited}]
    });
    std::fs::write(history.join("000001.json"), made.to_string()).unwrap();
    std::fs::write(history.join("undone/000002.json"), changed.to_string()).unwrap();
    let old = {
        let root = Root::new(&dir).unwrap();
        run(&Project::new(&root), Who::Agent, "edit_history", json!({}))
    };
    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);
    let first = revision(&old["steps"][0]);
    let second = revision(&old["undone"][0]);
    assert_stale(&project, second);
    undo(&project, Who::Person, first);
    assert!(snapshot(&dir).is_empty());
    run(&project, Who::Person, "edit_redo", json!({}));
    assert_eq!(run(&project, Who::Agent, "edit_history", json!({})), old);
    run(&project, Who::Person, "edit_redo", json!({}));
    assert_eq!(snapshot(&dir)["coin.toml"], edited);
    undo(&project, Who::Agent, second);
    assert_eq!(snapshot(&dir)["coin.toml"], coin);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn delayed_slider_merges_independent_changes_but_refuses_a_replaced_field_or_index() {
    let dir = project_folder("pending-slider");
    let root = Root::new(&dir).unwrap();
    let project = Project::new(&root);
    let file = "coin.toml";
    run(
        &project,
        Who::Agent,
        "file_copy_from",
        json!({"from":"preset:coin","to":file}),
    );
    let slider = |old: &str| {
        commands::run_slider(
            &project,
            command(
                "sound_set",
                json!({"file":file,"path":"layers[0].volume","value":0.71}),
            ),
            Who::Person,
            9,
            old,
        )
    };
    let original = snapshot(&dir);
    run(
        &project,
        Who::Agent,
        "sound_set",
        json!({"file":file,"path":"layers[0].pitch.start","value":"C6"}),
    );
    let saved = slider(&original[file]).unwrap();
    let (text, history) = project.document_history(file, 2).unwrap();
    let text = text.unwrap();
    assert!(text.contains("C6") && text.contains("0.71"));
    assert_eq!(history.steps[0].revision, revision(&saved));

    run(
        &project,
        Who::Agent,
        "sound_set",
        json!({"file":file,"path":"layers[0].volume","value":0.5}),
    );
    let changed = project.document_history(file, 10).unwrap();
    assert!(slider(&text).is_err());
    assert_eq!(project.document_history(file, 10).unwrap(), changed);
    run(
        &project,
        Who::Agent,
        "sound_add_layer",
        json!({"file":file,"layer":{"source":"noise","volume":0.5},"at":0}),
    );
    let inserted = project.document_history(file, 10).unwrap();
    assert!(slider(changed.0.as_ref().unwrap()).is_err());
    assert_eq!(project.document_history(file, 10).unwrap(), inserted);
    run(
        &project,
        Who::Agent,
        "sound_move_layer",
        json!({"file":file,"from":0,"to":1}),
    );
    let reordered = project.document_history(file, 10).unwrap();
    assert!(slider(inserted.0.as_ref().unwrap()).is_err());
    assert_eq!(project.document_history(file, 10).unwrap(), reordered);
    std::fs::remove_dir_all(dir).unwrap();
}
