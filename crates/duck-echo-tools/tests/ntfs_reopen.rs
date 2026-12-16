//! Windows NTFS checks for the Duck Echo Task 2 project API.
//! Run in a disposable checkout with cargo test -p duck-echo-tools --release --test ntfs_reopen -- --nocapture --test-threads=1
#![cfg(windows)]
use duck_echo_tools::history::Who;
use duck_echo_tools::project::{Plan, Project};
use duck_echo_tools::root::Root;
use std::{
    fs,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
const MODE: &str = "DUCK_ECHO_NTFS_PROBE";
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir =
            std::env::temp_dir().join(format!("echo-ntfs-test-{:016x}", getrandom::u64().unwrap()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn pair(dir: &Path, prefix: &str) {
    let r = Root::new(dir).unwrap();
    Project::new(&r)
        .apply(&["a.txt".into(), "b.txt".into()], Who::Person, None, |_| {
            Ok(Plan {
                title: prefix.into(),
                writes: vec![
                    ("a.txt".into(), Some(format!("{prefix} a"))),
                    ("b.txt".into(), Some(format!("{prefix} b"))),
                ],
            })
        })
        .unwrap();
}
fn locked(path: PathBuf) -> fs::File {
    fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(path)
        .unwrap()
}
fn stop_while_blocked(d: &Path, mode: &str) {
    let target = if mode == "write" { "b.txt" } else { "a.txt" };
    let held = locked(d.join(target));
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "restart_after_forced_exit"])
        .env(MODE, mode)
        .current_dir(d)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(6);
    let prefix = format!(".{target}.{}.", child.id());
    let mut ready = false;
    while Instant::now() < until {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        let staging = fs::read_dir(d)
            .unwrap()
            .flatten()
            .any(|v| v.file_name().to_string_lossy().starts_with(&prefix));
        if staging
            && d.join(".duck-echo/pending.json").is_file()
            && fs::read(d.join("a.txt")).ok().as_deref() == Some(b"new a")
        {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
    }
    let status = child.wait().unwrap();
    drop(held);
    assert!(
        ready && !status.success(),
        "did not observe live partial edit during {mode}"
    );
    assert_eq!(fs::read(d.join("a.txt")).unwrap(), b"new a");
    assert_eq!(fs::read(d.join("b.txt")).unwrap(), b"old b");
}
#[test]
fn restart_after_forced_exit() {
    if let Ok(mode) = std::env::var(MODE) {
        let d = std::env::current_dir().unwrap();
        assert!(d
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("echo-ntfs-test-"));
        if mode == "write" {
            pair(&d, "new")
        } else {
            let r = Root::new(&d).unwrap();
            Project::new(&r).recover().unwrap();
        }
        return;
    }
    for n in 0..12 {
        let dir = Temp::new();
        let d = &dir.0;
        pair(d, "old");
        let r = Root::new(d).unwrap();
        let before = Project::new(&r).history_list(10).unwrap();
        stop_while_blocked(d, "write");
        if n % 2 == 0 {
            stop_while_blocked(d, "recover");
        }
        let root = Root::new(d).unwrap();
        let p = Project::new(&root);
        if n % 3 == 0 {
            fs::write(d.join("a.txt"), "outside edit").unwrap();
            assert!(p.recover().is_err());
            assert!(p
                .apply(&["unrelated.txt".into()], Who::Agent, None, |_| Ok(Plan {
                    title: "unrelated".into(),
                    writes: vec![("unrelated.txt".into(), Some("x".into()))]
                }))
                .is_err());
            assert!(!d.join("unrelated.txt").exists());
            assert_eq!(fs::read(d.join("a.txt")).unwrap(), b"outside edit");
            assert!(d.join(".duck-echo/pending.json").is_file());
            fs::rename(d.join("a.txt"), d.join("outside-copy.txt")).unwrap();
            fs::write(d.join("a.txt"), "new a").unwrap();
        }
        assert_eq!(p.history_list(10).unwrap(), before);
        p.recover().unwrap();
        assert_eq!(p.history_list(10).unwrap(), before);
        assert_eq!(fs::read(d.join("a.txt")).unwrap(), b"old a");
        assert_eq!(fs::read(d.join("b.txt")).unwrap(), b"old b");
        if n % 3 == 0 {
            assert_eq!(
                fs::read(d.join("outside-copy.txt")).unwrap(),
                b"outside edit"
            );
        }
        assert!(!d.join(".duck-echo/pending.json").exists());
        let stale = fs::read_dir(d)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        eprintln!(
            "trial={} restored=true recovery_interrupted={} outside_edit={} remaining_tmp={}",
            n + 1,
            n % 2 == 0,
            n % 3 == 0,
            stale
        );
    }
}
