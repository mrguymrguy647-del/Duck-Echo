//! A release-mode microbenchmark of the project storage API. Uses disposable projects.
//! cargo test -p duck-echo-tools --release --test ntfs_latency -- --ignored --nocapture --test-threads=1

use duck_echo_tools::history::Who;
use duck_echo_tools::project::{Plan, Project};
use duck_echo_tools::root::Root;
use std::{fs, path::PathBuf, time::Instant};
struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn body(i: usize) -> String {
    format!("version = 0\n# {:05}\n#{}\n", i, ".".repeat(382))
}
fn write(p: &Project<'_>, i: usize, drag: Option<u64>) -> String {
    let txt = body(i);
    p.apply(&["test.toml".into()], Who::Person, drag, |_| {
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
fn storage_latency() {
    let dir = Folder(std::env::temp_dir().join(format!(
        "echo-ntfs-bench-{:016x}",
        getrandom::u64().unwrap()
    )));
    fs::create_dir(&dir.0).unwrap();
    let root = Root::new(&dir.0).unwrap();
    let p = Project::new(&root);
    let path = dir.0.join("test.toml");
    let mut data = vec![];
    write(&p, 0, None);
    for i in 1..=55 {
        let a = Instant::now();
        let rev = write(&p, i, None);
        let save = a.elapsed().as_nanos();
        let b = Instant::now();
        p.undo_if(Who::Person, Some(&rev)).unwrap();
        let undo = b.elapsed().as_nanos();
        assert_eq!(fs::read_to_string(&path).unwrap(), body(i - 1));
        let c = Instant::now();
        let redone = p.redo(Who::Person).unwrap();
        let redo = c.elapsed().as_nanos();
        assert_eq!(redone.revision, Some(rev));
        assert_eq!(fs::read_to_string(&path).unwrap(), body(i));
        if i > 5 {
            data.push((save, undo, redo));
        }
    }
    let mut drags = vec![];
    for i in 56..=155 {
        let a = Instant::now();
        write(&p, i, Some(198));
        drags.push(a.elapsed().as_nanos());
    }
    assert_eq!(p.history_list(100).unwrap().steps.len(), 57);
    p.undo(Who::Person).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), body(55));
    assert!(!dir.0.join(".duck-echo/pending.json").exists());
    println!(
        "\nbytes={}\nsamples={:?}\ndrags={:?}",
        body(0).len(),
        data,
        drags
    );
}
