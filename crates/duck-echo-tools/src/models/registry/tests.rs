//! Exercise the commit boundary with already validated snapshots. The CLI
//! and MCP tests cover loading and validation through the public interface.
use super::*;
use std::process::Command;
use std::sync::Barrier;

fn model() -> Manifest {
    serde_json::from_str(include_str!(
        "../../../../../examples/models/model-a/manifest.json"
    ))
    .unwrap()
}

fn bytes(m: &Manifest) -> Vec<u8> {
    serde_json::to_vec(m).unwrap()
}

#[test]
fn publication_denied_after_sync_cleans_only_owned_staging() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let foreign = home.join("register-someone-else.tmp");
    fs::write(&foreign, b"keep").unwrap();
    let m = model();
    let error = m
        .register_with(home, |stage, target| {
            assert_eq!(stage.parent(), target.parent());
            assert_eq!(fs::read(&stage).unwrap(), bytes(&m));
            assert!(!target.exists());
            assert_eq!(list(home).unwrap()["models"], json!([]));
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        })
        .unwrap_err();
    assert_eq!(error["errors"][0]["code"], "registry_io");
    assert_eq!(error["errors"][0]["operation"], "publish record");
    assert!(error["errors"][0]["message"]
        .as_str()
        .unwrap()
        .contains("PermissionDenied"));
    assert!(!error.to_string().contains(&*home.to_string_lossy()));
    assert_eq!(fs::read(&foreign).unwrap(), b"keep");
    assert_eq!(fs::read_dir(home).unwrap().count(), 1);
    m.register(home).unwrap();
    assert_eq!(fs::read(record(home, "a")).unwrap(), bytes(&m));
}

#[test]
fn concurrent_identical_and_conflicting_writers_preserve_winning_bytes() {
    for same in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let start = Barrier::new(8);
        let start = &start;
        std::thread::scope(|scope| {
            let writers: Vec<_> = (0..8)
                .map(|i| {
                    scope.spawn(move || {
                        let mut candidate = model();
                        if !same {
                            candidate.version = i.to_string();
                        }
                        start.wait();
                        let outcome = candidate.register(home);
                        let observed = fs::read(record(home, "a")).unwrap();
                        (candidate, outcome, observed)
                    })
                })
                .collect();
            let mut successes = 0;
            for writer in writers {
                let (candidate, result, seen) = writer.join().unwrap();
                let current = fs::read(record(home, "a")).unwrap();
                assert_eq!(seen, current);
                if let Err(error) = result {
                    assert_ne!(current, bytes(&candidate));
                    assert_eq!(error["errors"][0]["code"], "id_conflict");
                } else {
                    successes += 1;
                    assert_eq!(current, bytes(&candidate));
                }
            }
            assert_eq!(successes, if same { 8 } else { 1 });
        });
        assert_eq!(fs::read_dir(home).unwrap().count(), 1);
    }
}

#[test]
fn equivalent_legacy_record_is_never_rewritten() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let file = record(home, "a");
    let mut m = model();
    let original = serde_json::to_vec_pretty(&m).unwrap();
    fs::write(&file, &original).unwrap();
    m.register(home).unwrap();
    m.version = "other".into();
    assert_eq!(
        m.register(home).unwrap_err()["errors"][0]["code"],
        "id_conflict"
    );
    assert_eq!(fs::read(file).unwrap(), original);
}

#[test]
fn process_exit_at_publication_never_exposes_partial_record() {
    // Run this one test in a subprocess. Exit bypasses TempPath::drop.
    // The parent owns this unique directory and checks both cut points.
    const CUT: &str = "DUCK_ECHO_TEST_REGISTRATION_CUT";
    if let Ok(cut) = std::env::var(CUT) {
        let home = std::env::current_dir().unwrap();
        model()
            .register_with(&home, |stage, target| {
                if cut == "after" {
                    publish(stage, target).unwrap();
                }
                std::process::exit(77);
            })
            .unwrap();
    }
    for cut in ["before", "after"] {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "models::registry::tests::process_exit_at_publication_never_exposes_partial_record",
            ])
            .env(CUT, cut)
            .current_dir(home)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(77));
        let path = record(home, "a");
        let m = model();
        if cut == "before" {
            assert!(!path.exists());
            assert_eq!(list(home).unwrap()["models"], json!([]));
        } else {
            assert_eq!(fs::read(&path).unwrap(), bytes(&m));
        }
        m.register(home).unwrap();
        assert_eq!(fs::read(path).unwrap(), bytes(&m));
    }
}
