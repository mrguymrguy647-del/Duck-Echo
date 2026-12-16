//! Stop the real writer at a chosen boundary, then reopen its project.
//! Only the child exits without unwinding. Other tests, even in parallel,
//! cannot trigger a fault armed on this thread.

use crate::history::Who;
use crate::project::{HistoryList, Plan, Project, Recycle};
use crate::root::Root;
use crate::ToolError;
use duck_echo_core::Code;
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

struct Fault {
    point: String,
    index: usize,
    crash: bool,
}

thread_local! {
    static FAULT: RefCell<Option<Fault>> = const { RefCell::new(None) };
}

pub(crate) fn fault(point: &str, index: usize) -> Result<(), ToolError> {
    FAULT.with_borrow_mut(|slot| {
        let Some(f) = slot
            .as_ref()
            .filter(|f| f.point == point && f.index == index)
        else {
            return Ok(());
        };
        if f.crash {
            std::process::exit(77);
        }
        // A one-shot I/O failure allows normal rollback to run.
        *slot = None;
        Err(ToolError::failed(
            Code::Io,
            format!("injected {point} {index}"),
        ))
    })
}

// Going from base to any other version replaces one file and creates
// the other. Undoing that change tests a replacement and a deletion.
fn pair(project: &Project, version: &str) -> Result<(), ToolError> {
    project.apply(&["a.txt".into(), "b.txt".into()], Who::Agent, None, |_| {
        Ok(Plan {
            title: version.into(),
            writes: vec![
                ("a.txt".into(), Some(format!("{version} A"))),
                (
                    "b.txt".into(),
                    (version != "base").then(|| format!("{version} B")),
                ),
            ],
        })
    })?;
    Ok(())
}

fn check_pair(dir: &Path, version: &str) {
    assert_eq!(
        fs::read_to_string(dir.join("a.txt")).unwrap(),
        format!("{version} A")
    );
    let b = dir.join("b.txt");
    if version == "base" {
        assert!(!b.try_exists().unwrap());
    } else {
        assert_eq!(fs::read_to_string(b).unwrap(), format!("{version} B"));
    }
}

fn run(project: &Project, operation: &str) -> Result<(), ToolError> {
    match operation {
        "branch" => pair(project, "new")?,
        "delete" => {
            project.apply_inner(
                &["a.txt".into()],
                Who::Person,
                None,
                Recycle::Delete,
                |_| {
                    Ok(Plan {
                        title: "remove".into(),
                        writes: vec![("a.txt".into(), None)],
                    })
                },
            )?;
        }
        "undo" => {
            let history = project.history_list(1)?;
            project.undo_if(Who::Agent, Some(&history.steps[0].revision))?;
        }
        "redo" => {
            project.redo(Who::Person)?;
        }
        "recover" => {
            project.recover()?;
        }
        _ => panic!("unknown operation {operation}"),
    }
    Ok(())
}

const CHILD: &str = "DUCK_ECHO_RECOVERY_TEST_CHILD";
const PENDING: &str = ".duck-echo/pending.json";

struct Case {
    dir: PathBuf,
    before: HistoryList,
}

impl Case {
    fn new(operation: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "duck-echo-recovery-{:016x}",
            getrandom::u64().unwrap()
        ));
        fs::create_dir(&dir).unwrap();
        let root = Root::new(&dir).unwrap();
        let project = Project::new(&root);
        for version in ["base", "old", "later"] {
            pair(&project, version).unwrap();
        }
        project.undo(Who::Person).unwrap();
        if operation != "undo" {
            project.undo(Who::Person).unwrap();
        }
        Self {
            dir,
            before: project.history_list(10).unwrap(),
        }
    }

    fn root(&self) -> Root {
        Root::new(&self.dir).unwrap()
    }

    fn crash(&self, operation: &str, point: &str, index: usize) {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "recovery_tests::process_exit_at_each_boundary",
                "--nocapture",
            ])
            .current_dir(&self.dir)
            .env(CHILD, format!("{operation} {point} {index}"))
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(77),
            "missed {operation} {point} {index}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        eprintln!("exit 77 confirmed: {operation} {point} {index}");
    }

    fn check_original(&self) {
        let root = self.root();
        let project = Project::new(&root);
        // Listing history is deliberately the first operation after restart.
        assert_eq!(project.history_list(10).unwrap(), self.before);
        project.recover().unwrap();
        assert_eq!(project.history_list(10).unwrap(), self.before);
        assert!(!self.dir.join(PENDING).try_exists().unwrap());
        check_pair(&self.dir, &self.before.steps[0].title);
        assert_eq!(project.recycled_locked("a.txt").unwrap(), None);
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

// Branch writes two documents, invalidates two Redos and records the
// new step. Delete replaces the two document writes with one deletion
// and a recycle entry. Undo/Redo write the two documents and move one history file.
fn boundaries(mut check: impl FnMut(&str, &str, usize)) {
    for (operation, writes) in [("branch", 5), ("delete", 5), ("undo", 4), ("redo", 4)] {
        check(operation, "prepared", 0);
        for i in 0..writes {
            check(operation, "before_write", i);
            check(operation, "after_write", i);
        }
        // One barrier per changed directory (documents, history,
        // undone, and the recycle bin when deleting).
        #[cfg(unix)]
        for i in 0..if operation == "delete" { 4 } else { 3 } {
            check(operation, "write_sync", i);
        }
        check(operation, "before_commit", 0);
    }
}

#[cfg(unix)]
#[test]
fn interrupted_directory_sync_is_retried_even_after_all_bytes_are_restored() {
    let case = Case::new("branch");
    case.crash("branch", "before_commit", 0);
    case.crash("recover", "restore_sync", 1);
    check_pair(&case.dir, "base");
    assert!(case.dir.join(PENDING).is_file());

    // A subsequent sync failure must keep the journal too, even though
    // this retry starts with every target in its exact original state.
    FAULT.set(Some(Fault {
        point: "restore_sync".into(),
        index: 2,
        crash: false,
    }));
    let error = Project::new(&case.root())
        .recover()
        .unwrap_err()
        .into_report();
    assert!(FAULT.take().is_none());
    assert_eq!(error.errors[0].code, Code::Io);
    assert!(case.dir.join(PENDING).is_file());
    case.check_original();
}

#[test]
fn io_failure_at_each_boundary_rolls_back() {
    boundaries(|operation, point, index| {
        let case = Case::new(operation);
        let root = case.root();
        FAULT.set(Some(Fault {
            point: point.into(),
            index,
            crash: false,
        }));
        let error = run(&Project::new(&root), operation).unwrap_err();
        assert!(
            FAULT.take().is_none(),
            "missed {operation} {point} {index}: {error}"
        );
        // Check before doing anything that might trigger startup recovery.
        check_pair(&case.dir, &case.before.steps[0].title);
        case.check_original();
        eprintln!("I/O failure rolled back: {operation} {point} {index}");
    });
}

#[test]
fn process_exit_at_each_boundary() {
    if let Ok(args) = std::env::var(CHILD) {
        let mut args = args.split_whitespace();
        let operation = args.next().unwrap();
        let root = Root::new(Path::new(".")).unwrap();
        assert!(root
            .dir()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("duck-echo-recovery-"));
        FAULT.set(Some(Fault {
            point: args.next().unwrap().into(),
            index: args.next().unwrap().parse().unwrap(),
            crash: true,
        }));
        run(&Project::new(&root), operation).unwrap();
        panic!("child never reached the interruption");
    }
    boundaries(|operation, point, index| {
        let case = Case::new(operation);
        case.crash(operation, point, index);
        assert!(case.dir.join(PENDING).is_file());
        case.check_original();
    });
}

#[test]
fn process_exit_after_commit_preserves_the_new_state() {
    for operation in ["branch", "delete", "undo", "redo"] {
        let case = Case::new(operation);
        case.crash(operation, "after_commit", 0);
        let root = case.root();
        let project = Project::new(&root);
        project.recover().unwrap();
        let actual = project.history_list(10).unwrap();
        let mut expected = case.before.clone();
        match operation {
            "branch" | "delete" => {
                let old = &expected.undone[0];
                let new = &actual.steps[0];
                assert_eq!(
                    new.title,
                    if operation == "branch" {
                        "new"
                    } else {
                        "remove"
                    }
                );
                assert_eq!(new.step, old.step);
                assert_ne!(new.revision, old.revision);
                let err = project
                    .undo_if(Who::Agent, Some(&old.revision))
                    .unwrap_err();
                assert_eq!(err.into_report().errors[0].code, Code::Conflict);
                assert!(project.redo(Who::Person).is_err());
                expected.steps.insert(0, new.clone());
                expected.undone.clear();
            }
            "undo" => expected.undone.insert(0, expected.steps.remove(0)),
            "redo" => expected.steps.insert(0, expected.undone.remove(0)),
            _ => unreachable!(),
        }
        assert_eq!(actual, expected);
        project.recover().unwrap();
        assert_eq!(project.history_list(10).unwrap(), expected);
        if operation == "delete" {
            assert!(!case.dir.join("a.txt").exists());
            assert_eq!(project.recycled("a.txt").as_deref(), Some("base A"));
        } else {
            check_pair(&case.dir, &expected.steps[0].title);
        }
    }
}

#[test]
fn interrupted_rollback_can_resume_even_with_two_openers() {
    for operation in ["branch", "delete", "undo", "redo"] {
        let case = Case::new(operation);
        case.crash(operation, "before_commit", 0);
        // Reverse order. Leave the first two document writes to restore.
        case.crash("recover", "after_restore", 2);
        // Interrupt recovery again with a recoverable I/O failure.
        FAULT.set(Some(Fault {
            point: "after_restore".into(),
            index: 1,
            crash: false,
        }));
        let err = Project::new(&case.root())
            .recover()
            .unwrap_err()
            .into_report();
        assert!(FAULT.take().is_none());
        assert_eq!(err.errors[0].code, Code::Io);
        assert_eq!(err.errors[0].path, PENDING);
        eprintln!("I/O failure retained journal: {operation} after_restore 1");
        assert!(case.dir.join(PENDING).is_file());
        let ready = std::sync::Barrier::new(2);
        let open = || {
            let root = case.root();
            ready.wait();
            Project::new(&root).recover().unwrap();
        };
        std::thread::scope(|s| {
            s.spawn(open);
            open();
        });
        case.check_original();
    }
}

#[test]
fn damaged_journal_or_intervening_change_blocks_recovery_and_new_writes() {
    for target in [PENDING, "a.txt", ".duck-echo/history/000002.json"] {
        let case = Case::new("branch");
        case.crash("branch", "before_commit", 0);
        let path = case.dir.join(target);
        let original = fs::read(&path).unwrap();
        fs::write(&path, "other contents").unwrap();
        let root = case.root();
        let project = Project::new(&root);
        assert!(project.recover().is_err(), "{target}");
        assert!(pair(&project, "another").is_err(), "{target}");
        assert!(project.undo(Who::Person).is_err(), "{target}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "other contents");
        // No partial rollback of later entries before the conflict is detected.
        assert!(case.dir.join(".duck-echo/history/000002.json").is_file());
        assert!(!case
            .dir
            .join(".duck-echo/history/undone/000003.json")
            .is_file());
        assert!(case.dir.join(PENDING).is_file());
        if target == PENDING {
            // Even valid JSON cannot be used when the checksum no longer matches.
            let mut damaged: serde_json::Value = serde_json::from_slice(&original).unwrap();
            damaged["changes"][0]["before"] = "wrong original".into();
            fs::write(&path, damaged.to_string()).unwrap();
            assert!(project.recover().is_err());
            check_pair(&case.dir, "new");
        }
        // Restore the missing evidence and the same journal can recover.
        fs::write(path, original).unwrap();
        case.check_original();
    }
}

#[test]
fn a_legacy_step_keeps_its_exact_bytes_through_a_crash_and_redo() {
    let case = Case::new("undo");
    let root = case.root();
    let project = Project::new(&root);
    let file = case.dir.join(".duck-echo/history/000002.json");
    let mut step: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    step.as_object_mut().unwrap().remove("revision");
    let raw = format!("  {step}\r\n");
    fs::write(&file, &raw).unwrap();
    let list = project.history_list(10).unwrap();
    let revision = &list.steps[0].revision;
    assert!(revision.starts_with("legacy-"));
    case.crash("undo", "after_write", 2);
    assert!(!file.exists());
    assert_eq!(project.history_list(10).unwrap(), list);
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    project.undo_if(Who::Person, Some(revision)).unwrap();
    assert_eq!(
        project.redo(Who::Agent).unwrap().revision.as_ref(),
        Some(revision)
    );
    assert_eq!(fs::read_to_string(file).unwrap(), raw);
}

#[test]
fn an_edit_outside_the_transaction_survives_recovery_and_a_new_writer() {
    let case = Case::new("branch");
    case.crash("branch", "after_write", 1);
    let unrelated = case.dir.join("notes.txt");
    fs::write(&unrelated, "my notes").unwrap();
    // A new write is the very first operation, without a History read.
    let root = case.root();
    let project = Project::new(&root);
    project
        .apply(&["notes.txt".into()], Who::Person, None, |texts| {
            assert_eq!(texts[0].as_deref(), Some("my notes"));
            check_pair(&case.dir, "base");
            Ok(Plan {
                title: "typing".into(),
                writes: vec![("notes.txt".into(), Some("more notes".into()))],
            })
        })
        .unwrap();
    assert_eq!(project.history_list(1).unwrap().steps[0].title, "typing");
    project.undo(Who::Person).unwrap();
    assert_eq!(fs::read_to_string(unrelated).unwrap(), "my notes");
    check_pair(&case.dir, "base");
}

#[test]
fn a_preexisting_redo_collision_cannot_replace_an_active_step() {
    let case = Case::new("undo");
    let history = case.dir.join(".duck-echo/history");
    let active = history.join("000002.json");
    let kept = fs::read(&active).unwrap();
    fs::copy(
        history.join("undone/000003.json"),
        history.join("undone/000002.json"),
    )
    .unwrap();
    let root = case.root();
    let project = Project::new(&root);
    let prior = project.history_list(10).unwrap();
    for result in [project.redo(Who::Person), project.undo(Who::Agent)] {
        assert_eq!(
            result.unwrap_err().into_report().errors[0].code,
            Code::Conflict
        );
        assert_eq!(project.history_list(10).unwrap(), prior);
        assert_eq!(fs::read(&active).unwrap(), kept);
        check_pair(&case.dir, "old");
    }
}

#[test]
fn recovery_refuses_damaged_paths_and_missing_fields_even_with_a_new_checksum() {
    let case = Case::new("branch");
    case.crash("branch", "before_commit", 0);
    let path = case.dir.join(PENDING);
    let original = fs::read(&path).unwrap();
    let root = case.root();
    for problem in [
        "version",
        "missing",
        "duplicate",
        "parent",
        "private",
        "empty",
    ] {
        let mut value: serde_json::Value = serde_json::from_slice(&original).unwrap();
        let writes = value["changes"].as_array_mut().unwrap();
        match problem {
            "version" => value["version"] = 999.into(),
            "missing" => {
                writes[0].as_object_mut().unwrap().remove("after");
            }
            "duplicate" => writes.push(writes[0].clone()),
            "parent" => writes[0]["target"]["document"] = "../elsewhere".into(),
            "private" => writes[0]["target"]["document"] = ".duck-echo/writer".into(),
            "empty" => writes.clear(),
            _ => unreachable!(),
        }
        value["sha256"] = journal_digest(&value).into();
        fs::write(&path, value.to_string()).unwrap();
        let issue = Project::new(&root)
            .recover()
            .unwrap_err()
            .into_report()
            .errors
            .remove(0);
        assert_eq!(issue.path, PENDING, "{problem}");
        assert!(!issue.message.contains("checksum mismatch"), "{problem}");
        assert!(path.exists());
        check_pair(&case.dir, "new");
    }
    fs::write(path, original).unwrap();
    case.check_original();
}

#[cfg(unix)]
#[test]
fn a_redirected_document_never_receives_a_recovery_write() {
    let case = Case::new("branch");
    case.crash("branch", "after_write", 1);
    let file = case.dir.join("a.txt");
    let other = case.dir.join("other.txt");
    fs::rename(&file, &other).unwrap();
    std::os::unix::fs::symlink(&other, &file).unwrap();
    assert!(Project::new(&case.root()).recover().is_err());
    assert_eq!(fs::read_to_string(&other).unwrap(), "new A");
    assert!(case.dir.join(PENDING).exists());
    fs::remove_file(&file).unwrap();
    fs::rename(other, file).unwrap();
    case.check_original();
}

#[test]
fn missing_history_text_cannot_authorize_deletion() {
    let case = Case::new("undo");
    let root = case.root();
    let project = Project::new(&root);
    let file = case.dir.join(".duck-echo/history/000002.json");
    let original = fs::read(&file).unwrap();
    for field in ["before", "after"] {
        let mut value: serde_json::Value = serde_json::from_slice(&original).unwrap();
        value["files"][0].as_object_mut().unwrap().remove(field);
        fs::write(&file, value.to_string()).unwrap();
        let error = project.undo(Who::Agent).unwrap_err().into_report();
        assert_eq!(error.errors[0].code, Code::Invalid);
        check_pair(&case.dir, "old");
        assert!(!case.dir.join(PENDING).exists());
    }
    fs::write(file, original).unwrap();
    case.check_original();
}

// Compute this independently of the production serializer for both versions.
fn journal_digest(value: &serde_json::Value) -> String {
    // Re-hash using the struct field order in the published journal.
    // Change serializes target, before and after in that order.
    let list = value["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            format!(
                r#"{{"target":{},"before":{},"after":{}}}"#,
                c["target"], c["before"], c["after"]
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let payload = match value.get("nonce") {
        Some(id) => format!("[{id},[{list}]]"),
        None => format!("[{list}]"),
    };
    crate::asset::sha256_hex(payload.as_bytes())
}

fn stage_in(dir: &Path, target: &str) -> PathBuf {
    let prefix = format!(".{target}.");
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&prefix)
        })
        .expect("the child stopped after staging the replacement")
}

#[test]
fn a_second_crash_cleans_only_the_two_identified_stages() {
    let case = Case::new("branch");
    case.crash("branch", "staged", 1);
    let first = stage_in(&case.dir, "b.txt");
    assert_eq!(fs::read(&first).unwrap(), b"new B");
    let name = first.file_name().unwrap().to_str().unwrap();
    let unrelated = [
        case.dir.join("notes.tmp"),
        case.dir.join(".b.txt.123.5.tmp"),
        case.dir.join(name.replacen(".b.txt.", ".other.txt.", 1)),
        case.dir.join(name.replacen(".w1.", ".w0.", 1)),
        case.dir.join(".duck-echo/history").join(name),
    ];
    for file in &unrelated {
        fs::copy(&first, file).unwrap();
    }
    case.crash("recover", "restore_staged", 0);
    assert!(!first.exists());
    let second = stage_in(&case.dir, "a.txt");
    assert_eq!(fs::read(&second).unwrap(), b"base A");
    case.check_original();
    assert!(!second.exists());
    for file in unrelated {
        assert_eq!(fs::read(file).unwrap(), b"new B");
    }
}

#[test]
fn recovery_leaves_changed_partial_or_busy_staging_files_alone() {
    for bytes in [b"other".as_slice(), b"ne", b"new B"] {
        let case = Case::new("branch");
        case.crash("branch", "staged", 1);
        let stage = stage_in(&case.dir, "b.txt");
        fs::write(&stage, bytes).unwrap();
        let held = (bytes == b"new B").then(|| {
            let file = fs::File::open(&stage).unwrap();
            fs4::FileExt::try_lock(&file).unwrap();
            file
        });
        case.check_original();
        drop(held);
        assert_eq!(fs::read(&stage).unwrap(), bytes);
    }
}

#[cfg(unix)]
#[test]
fn recovery_never_follows_a_redirected_stage() {
    let case = Case::new("branch");
    case.crash("branch", "staged", 1);
    let stage = stage_in(&case.dir, "b.txt");
    let other = case.dir.join("other.txt");
    fs::rename(&stage, &other).unwrap();
    std::os::unix::fs::symlink(&other, &stage).unwrap();
    case.check_original();
    assert!(stage.is_symlink());
    assert_eq!(fs::read(&other).unwrap(), b"new B");
}

#[test]
fn a_damaged_nonce_blocks_cleanup_and_a_v1_journal_recovers_without_it() {
    let case = Case::new("branch");
    case.crash("branch", "staged", 1);
    let stage = stage_in(&case.dir, "b.txt");
    let path = case.dir.join(PENDING);
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(value["version"], 2);
    assert_eq!(value["sha256"], journal_digest(&value));
    value["nonce"][0] = (value["nonce"][0].as_u64().unwrap() ^ 1).into();
    fs::write(&path, value.to_string()).unwrap();
    assert!(Project::new(&case.root()).recover().is_err());
    assert_eq!(fs::read(&stage).unwrap(), b"new B");
    assert_eq!(fs::read(case.dir.join("a.txt")).unwrap(), b"new A");
    value["version"] = 1.into();
    value.as_object_mut().unwrap().remove("nonce");
    value["sha256"] = journal_digest(&value).into();
    fs::write(path, value.to_string()).unwrap();
    case.check_original();
    assert_eq!(fs::read(stage).unwrap(), b"new B");
}
