//! Measure replacing a full Redo stack and exercise a shared read under contention.
//! cargo test -p duck-echo-tools --release --test ntfs_large -- --ignored --nocapture --test-threads=1

use duck_echo_tools::history::Who;
use duck_echo_tools::project::{Plan, Project};
use duck_echo_tools::root::Root;
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn body(i: usize) -> String {
    format!("version = 0\n# {:05}\n#{}\n", i, ".".repeat(382))
}
fn write(p: &Project<'_>, i: usize) -> String {
    let txt = body(i);
    p.apply(&["test.toml".into()], Who::Person, None, |_| {
        Ok(Plan {
            title: "Test edit".into(),
            writes: vec![("test.toml".into(), Some(txt.clone()))],
        })
    })
    .unwrap()
    .revision
    .unwrap()
}
#[test]
#[ignore]
fn many_redos() {
    let dir = Folder(std::env::temp_dir().join(format!(
        "echo-ntfs-large-{:016x}",
        getrandom::u64().unwrap()
    )));
    fs::create_dir(&dir.0).unwrap();
    let root = Root::new(&dir.0).unwrap();
    let p = Project::new(&root);
    let path = dir.0.join("test.toml");
    fs::write(&path, body(0)).unwrap();
    let revisions: Vec<_> = (1..=500).map(|i| write(&p, i)).collect();
    for rev in revisions.iter().rev() {
        p.undo_if(Who::Person, Some(rev)).unwrap();
    }
    let before = p.history_list(501).unwrap();
    assert!(before.steps.is_empty());
    assert_eq!(before.undone.len(), 500);
    assert_eq!(fs::read_to_string(&path).unwrap(), body(0));
    let start = Instant::now();
    let new = write(&p, 501);
    let elapsed = start.elapsed();
    let after = p.history_list(501).unwrap();
    assert!(after.undone.is_empty());
    assert_eq!(after.steps.len(), 1);
    assert_eq!(after.steps[0].revision, new);
    assert_eq!(fs::read_to_string(&path).unwrap(), body(501));
    assert!(p.redo(Who::Person).is_err());
    p.undo_if(Who::Person, Some(&new)).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), body(0));
    eprintln!("replace_500_redos_ms={:.3}", elapsed.as_secs_f64() * 1000.0);
}
#[test]
#[ignore]
#[cfg(windows)]
fn contention() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = Folder(
        std::env::temp_dir().join(format!("echo-ntfs-read-{:016x}", getrandom::u64().unwrap())),
    );
    fs::create_dir(&dir.0).unwrap();
    let root = Root::new(&dir.0).unwrap();
    let p = Project::new(&root);
    write(&p, 0);
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(dir.0.join("test.toml"))
        .unwrap();
    std::thread::scope(|scope| {
        let d = dir.0.clone();
        let writer = scope.spawn(move || {
            let r = Root::new(&d).unwrap();
            write(&Project::new(&r), 1)
        });
        let until = Instant::now() + Duration::from_secs(5);
        while !dir.0.join(".duck-echo/pending.json").exists() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(1));
        }
        scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(350));
            drop(held)
        });
        let start = Instant::now();
        let list = p.history_list(2).unwrap();
        let elapsed = start.elapsed();
        let rev = writer.join().unwrap();
        assert_eq!(list.steps[0].revision, rev);
        eprintln!(
            "history_read_with_350ms_sharing_delay_ms={:.3}",
            elapsed.as_secs_f64() * 1000.0
        );
    });
}

// On Unix, an open file does not deny delete sharing. Hold the same
// exclusive OS writer lock as the production writer and check that the
// reader waits for its release before returning committed history.
#[cfg(unix)]
#[test]
#[ignore]
fn contention() {
    let dir =
        Folder(std::env::temp_dir().join(format!("echo-read-{:016x}", getrandom::u64().unwrap())));
    fs::create_dir(&dir.0).unwrap();
    let root = Root::new(&dir.0).unwrap();
    let project = Project::new(&root);
    let revision = write(&project, 0);
    let writer = fs::File::options()
        .read(true)
        .write(true)
        .open(dir.0.join(".duck-echo/writer"))
        .unwrap();
    fs4::FileExt::lock(&writer).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(350));
            drop(writer);
        });
        let start = Instant::now();
        let list = project.history_list(2).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(list.steps[0].revision, revision);
        eprintln!(
            "history_read_with_350ms_writer_delay_ms={:.3}",
            elapsed.as_secs_f64() * 1000.0
        );
    });
}
