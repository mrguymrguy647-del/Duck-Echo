//! Regression probes for Duck Echo's shared history. Run with
//! cargo test -p duck-echo-tools --test history_recovery -- --nocapture
//! The Windows cases use real sharing conflicts in disposable projects.
//! These assertions describe desired behavior and can fail on Task 1.

use duck_echo_tools::history::Who;
use duck_echo_tools::project::{Plan, Project};
use duck_echo_tools::root::Root;
use std::fs;
use std::path::PathBuf;

struct Scratch(PathBuf);
impl Scratch {
    fn new(case: &str) -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "echo-review-{}-{case}-{unique}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    // Unix permits renaming open files. Deny directory updates for
    // the target instead, and restore its permissions before inspection.
    #[cfg(unix)]
    fn hold(&self, name: &str) -> Held {
        use std::os::unix::fs::PermissionsExt;
        let dir = self.0.join(name).parent().unwrap().to_owned();
        let original = fs::metadata(&dir).unwrap().permissions();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        Held(dir, original)
    }
    fn root(&self) -> Root {
        Root::new(&self.0).unwrap()
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }
    #[cfg(windows)]
    fn hold(&self, name: &str) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ | FILE_SHARE_WRITE intentionally excludes FILE_SHARE_DELETE.
        fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(self.0.join(name))
            .unwrap()
    }
}
#[cfg(unix)]
struct Held(PathBuf, fs::Permissions);
#[cfg(unix)]
impl Drop for Held {
    fn drop(&mut self) {
        fs::set_permissions(&self.0, self.1.clone()).unwrap();
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn save(p: &Project<'_>, file: &str, value: &str, by: Who, stroke: Option<u64>) -> Option<String> {
    p.apply(&[file.to_string()], by, stroke, |_| {
        Ok(Plan {
            title: format!("Save {file}"),
            writes: vec![(file.to_string(), Some(value.to_string()))],
        })
    })
    .unwrap()
    .revision
}

#[test]
fn guard_keeps_a_newer_human_edit_in_another_file() {
    let d = Scratch::new("control");
    let root = d.root();
    let p = Project::new(&root);
    let first = save(&p, "a.txt", "C6", Who::Agent, None).unwrap();
    let latest = save(&p, "b.txt", "0.6", Who::Person, None).unwrap();
    let before = p.history_list(10).unwrap();
    assert!(p.undo_if(Who::Agent, Some(&first)).is_err());
    assert_eq!(before, p.history_list(10).unwrap());
    assert_eq!(d.read("a.txt"), "C6");
    assert_eq!(d.read("b.txt"), "0.6");
    p.undo_if(Who::Person, Some(&latest)).unwrap();
    p.undo_if(Who::Agent, Some(&first)).unwrap();
    assert!(!d.0.join("a.txt").exists());
    assert!(!d.0.join("b.txt").exists());
}

#[test]
fn a_drag_back_to_its_start_should_not_leave_an_empty_undo() {
    let d = Scratch::new("slider");
    let root = d.root();
    let p = Project::new(&root);
    let initial = save(&p, "a.txt", "0.6", Who::Agent, None).unwrap();
    save(&p, "a.txt", "0.7", Who::Person, Some(7));
    let returned = save(&p, "a.txt", "0.6", Who::Person, Some(7));
    let list = p.history_list(10).unwrap();
    eprintln!(
        "Net-zero drag: returning a revision = {}, steps = {}, files on top step = {:?}",
        returned.is_some(),
        list.steps.len(),
        list.steps[0].files
    );
    assert_eq!(d.read("a.txt"), "0.6");
    assert_eq!(
        list.steps[0].revision, initial,
        "An empty step hides the last real edit"
    );
}

#[cfg(any(windows, unix))]
#[test]
fn failed_second_replacement_should_not_leave_half_an_edit() {
    let d = Scratch::new("pair");
    fs::write(d.0.join("a.txt"), "old A").unwrap();
    fs::create_dir(d.0.join("second")).unwrap();
    fs::write(d.0.join("second/b.txt"), "old B").unwrap();
    let root = d.root();
    let p = Project::new(&root);
    let held = d.hold("second/b.txt");
    let result = p.apply(
        &["a.txt".into(), "second/b.txt".into()],
        Who::Person,
        None,
        |_| {
            Ok(Plan {
                title: "Update pair".into(),
                writes: vec![
                    ("a.txt".into(), Some("new A".into())),
                    ("second/b.txt".into(), Some("new B".into())),
                ],
            })
        },
    );
    drop(held);
    assert!(result.is_err());
    let reopened = d.root();
    let steps = Project::new(&reopened).history_list(10).unwrap().steps;
    eprintln!(
        "Failed pair save: A = {}, B = {}, history length = {}",
        d.read("a.txt"),
        d.read("second/b.txt"),
        steps.len()
    );
    assert_eq!(
        (d.read("a.txt"), d.read("second/b.txt")),
        ("old A".to_owned(), "old B".to_owned())
    );
}

#[cfg(any(windows, unix))]
#[test]
fn failed_move_to_undone_should_not_silently_change_the_file() {
    let d = Scratch::new("undo");
    fs::write(d.0.join("a.txt"), "B5").unwrap();
    let root = d.root();
    let p = Project::new(&root);
    let rev = save(&p, "a.txt", "C6", Who::Agent, None).unwrap();
    fs::create_dir_all(d.0.join(".duck-echo/history/undone")).unwrap();
    let held = d.hold(".duck-echo/history/000001.json");
    let result = p.undo_if(Who::Agent, Some(&rev));
    drop(held);
    assert!(result.is_err());
    let reopened = d.root();
    let list = Project::new(&reopened).history_list(10).unwrap();
    eprintln!(
        "Failed guarded Undo: pitch = {}, still on Undo stack = {}, Redo count = {}",
        d.read("a.txt"),
        list.steps.iter().any(|s| s.revision == rev),
        list.undone.len()
    );
    assert_eq!(
        d.read("a.txt"),
        "C6",
        "Failed Undo changed the file without moving its history record"
    );
    assert_eq!(list.steps[0].revision, rev);
}

#[cfg(any(windows, unix))]
#[test]
fn a_locked_old_redo_must_not_replace_a_new_steps_history() {
    let d = Scratch::new("redo");
    let root = d.root();
    let p = Project::new(&root);
    let old = save(&p, "a.txt", "C6", Who::Agent, None).unwrap();
    p.undo_if(Who::Agent, Some(&old)).unwrap();
    let held = d.hold(".duck-echo/history/undone/000001.json");
    let result = p.apply(&["b.txt".into()], Who::Person, None, |_| {
        Ok(Plan {
            title: "Save volume".into(),
            writes: vec![("b.txt".into(), Some("0.6".into()))],
        })
    });
    drop(held);
    let Ok(done) = result else {
        assert!(
            !d.0.join("b.txt").exists(),
            "Rejected edit leaked onto disk"
        );
        return;
    };
    let fresh = done.revision.unwrap();
    let redo = p.redo(Who::Person);
    let list = p.history_list(10).unwrap();
    let kept = list.steps.iter().any(|s| s.revision == fresh);
    eprintln!("After new save: old Redo succeeded = {}, new step still in history = {}, old file restored = {}",redo.is_ok(),kept,d.0.join("a.txt").exists());
    assert!(kept, "Redo displaced the new edit's history");
    assert!(redo.is_err());
    assert!(!d.0.join("a.txt").exists());
    assert_eq!(d.read("b.txt"), "0.6");
}
#[test]
fn stale_guard_preserves_pitch_and_volume_in_one_file_after_reopening() {
    let d = Scratch::new("single");
    fs::write(d.0.join("coin.txt"), "B5,1.0").unwrap();
    let root = d.root();
    let p = Project::new(&root);
    let pitch = save(&p, "coin.txt", "C6,1.0", Who::Agent, None).unwrap();
    let volume = save(&p, "coin.txt", "C6,0.6", Who::Person, None).unwrap();
    let reopened = d.root();
    let q = Project::new(&reopened);
    let before = q.history_list(10).unwrap();
    let err = q
        .undo_if(Who::Agent, Some(&pitch))
        .unwrap_err()
        .into_report();
    assert_eq!(format!("{:?}", err.errors[0].code), "Conflict");
    assert_eq!(before, q.history_list(10).unwrap());
    assert_eq!(d.read("coin.txt"), "C6,0.6");
    q.undo_if(Who::Person, Some(&volume)).unwrap();
    q.undo_if(Who::Agent, Some(&pitch)).unwrap();
    assert_eq!(d.read("coin.txt"), "B5,1.0");
    q.redo(Who::Person).unwrap();
    q.redo(Who::Person).unwrap();
    assert_eq!(d.read("coin.txt"), "C6,0.6");
}
