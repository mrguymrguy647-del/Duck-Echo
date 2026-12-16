//! Filesystem cases use a private library, never the operator's model store.
use super::*;
use crate::history::Who;
use crate::models::voice::{scene, Delivery, Scene};
use crate::project::Project;
use std::process::Command;

fn fixture(lib: &Library) -> Pin {
    let data = lib
        .keep(&Design::propose("A warm voice.".into()), b"test-only bytes")
        .unwrap();
    let value = lib
        .save(
            "Fixture".into(),
            data["take"].as_str().unwrap().to_string(),
            None,
        )
        .unwrap();
    serde_json::from_value(value["pin"].clone()).unwrap()
}

pub(super) fn interrupt(dir: &Path, point: &str) {
    if std::env::var_os("ECHO_TEST_INTERRUPT_HOME").as_deref() == Some(dir.as_os_str())
        && std::env::var("ECHO_TEST_INTERRUPT_POINT").as_deref() == Ok(point)
    {
        std::process::exit(77);
    }
}

#[test]
fn interrupted_publication_is_absent_or_complete_and_the_lock_is_released() {
    if let Some(path) = std::env::var_os("ECHO_TEST_INTERRUPT_HOME") {
        let lib = Library(path.into());
        let first = lib.entries().unwrap()[0].profile().pin();
        let _ = lib.copy(&first, "Revised".into(), true);
        panic!("expected process termination");
    }
    for point in ["staged", "committed"] {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library(tmp.path().into());
        let first = fixture(&lib);
        let before = fs::read(lib.0.join(first.file())).unwrap();
        let status=Command::new(std::env::current_exe().unwrap())
            .args(["--exact","models::voice::library::tests::interrupted_publication_is_absent_or_complete_and_the_lock_is_released"])
            .env("ECHO_TEST_INTERRUPT_HOME",&lib.0).env("ECHO_TEST_INTERRUPT_POINT",point).status().unwrap();
        assert_eq!(status.code(), Some(77));
        assert_eq!(before, fs::read(lib.0.join(first.file())).unwrap());
        let count = if point == "staged" { 1 } else { 2 };
        assert_eq!(lib.entries().unwrap().len(), count);
        let retry = lib.copy(&first, "Revised".into(), true);
        assert_eq!(retry.is_ok(), point == "staged");
        assert_eq!(lib.entries().unwrap().len(), 2);
        assert_eq!(lib.get(&first).unwrap().profile().name, "Fixture");
    }
}

#[test]
fn two_publishers_cannot_replace_a_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library(tmp.path().into());
    let first = fixture(&lib);
    let start = std::sync::Barrier::new(2);
    let run = |name: &str| {
        start.wait();
        lib.copy(&first, name.into(), true)
    };
    let (a, b) = std::thread::scope(|s| {
        let a = s.spawn(|| run("Agent"));
        let b = run("Studio");
        (a.join().unwrap(), b)
    });
    assert_ne!(a.is_ok(), b.is_ok());
    let err = a.err().or_else(|| b.err()).unwrap();
    assert!(matches!(
        err["errors"][0]["code"].as_str(),
        Some("busy" | "conflict")
    ));
    assert_eq!(lib.entries().unwrap().len(), 2);
    assert_eq!(lib.get(&first).unwrap().profile().name, "Fixture");
}

#[test]
fn only_exact_revisions_import_and_duplicate_names_are_safe() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library(tmp.path().into());
    let pin = fixture(&lib);
    let export = lib.get(&pin).unwrap().package;
    let mut forged = export.clone();
    forged.profile.name = "Forged".into();
    assert_eq!(
        lib.import(forged.clone(), false).unwrap_err()["errors"][0]["code"],
        "integrity"
    );
    forged.sha256 = hash(&forged.profile);
    assert_eq!(
        lib.import(forged.clone(), false).unwrap_err()["errors"][0]["code"],
        "conflict"
    );
    let alt = lib.import(forged, true).unwrap();
    assert_ne!(alt["pin"]["id"], pin.id);
    let mut bad = export.clone();
    bad.profile.provider["graph_sha256"] = "bad".into();
    bad.sha256 = hash(&bad.profile);
    assert_eq!(
        lib.import(bad, false).unwrap_err()["errors"][0]["code"],
        "unsupported_provider"
    );
    let mut changed = export.clone();
    changed.profile.weights_bp = json!({"custom":10000});
    changed.sha256 = hash(&changed.profile);
    assert!(lib.import(changed, false).is_err());
    assert!(lib.import(export, false).unwrap()["reused"]
        .as_bool()
        .unwrap());
    let dup = lib.copy(&pin, "Fixture".into(), false).unwrap();
    assert_ne!(dup["pin"]["id"], pin.id);
    assert_eq!(lib.entries().unwrap().len(), 3);
    assert!(lib.copy(&pin, "C:/private".into(), false).is_err());
}

#[test]
fn damaged_preview_or_revision_cannot_be_silently_substituted() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Library(tmp.path().into());
    let pin = fixture(&lib);
    let t = lib.get(&pin).unwrap().take.unwrap();
    assert!(lib.take("../preview").is_err());
    fs::write(lib.0.join(format!("auditions/take-{t}.wav")), b"replaced").unwrap();
    assert_eq!(lib.take(&t).unwrap_err()["errors"][0]["code"], "integrity");
    assert!(lib.save("Wrong".into(), t, None).is_err());
    fs::write(lib.0.join(pin.file()), vec![0; LIMIT as usize + 1]).unwrap();
    assert_eq!(lib.get(&pin).unwrap_err()["errors"][0]["code"], "too_large");
    assert!(lib.entries().is_err());
}

#[cfg(unix)]
#[test]
fn a_link_cannot_redirect_a_preview_or_writer() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let lib = Library(tmp.path().into());
    let pin = fixture(&lib);
    let key = lib.get(&pin).unwrap().take.unwrap();
    fs::rename(lib.0.join("auditions"), lib.0.join("safe")).unwrap();
    symlink(outside.path(), lib.0.join("auditions")).unwrap();
    assert!(lib.take(&key).is_err());
    assert!(lib.keep(&Scene::default().design, b"test").is_err());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    assert!(check_separate(tmp.path(), tmp.path()).is_err());
    assert!(check_separate(&tmp.path().join("project"), tmp.path()).is_err());
}

#[test]
fn scene_guard_covers_directions_and_pins_without_revising_the_library() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = Root::new(dir.path()).unwrap();
    let lib = Library(tmp.path().into());
    let first = fixture(&lib);
    let v1 = Scene {
        pin: Some(first.clone()),
        ..Default::default()
    };
    let written = scene::write(&root, &lib, Who::Agent, "new", v1.clone()).unwrap();
    let token = written["token"].as_str().unwrap();
    let mut changed = v1.clone();
    changed.lines[0].delivery = Delivery::Calm;
    let edit = scene::write(&root, &lib, Who::Person, token, changed.clone()).unwrap();
    let stale = scene::write(&root, &lib, Who::Agent, token, v1.clone()).unwrap_err();
    assert_eq!(stale["errors"][0]["code"], "conflict");
    assert_eq!(scene::load(&root, None).unwrap().0, changed);
    let project = Project::new(&root);
    assert!(project
        .undo_if(Who::Agent, written["revision"].as_str())
        .is_err());
    project
        .undo_if(Who::Person, edit["revision"].as_str())
        .unwrap();
    assert_eq!(scene::load(&root, None).unwrap().0, v1);
    project.redo(Who::Person).unwrap();
    assert_eq!(scene::load(&root, None).unwrap().0, changed);
    assert_eq!(lib.entries().unwrap().len(), 1);
    assert_eq!(lib.get(&first).unwrap().profile().pin(), first);
}

#[test]
fn invalid_directions_and_unbound_scene_changes_are_rejected() {
    let mut s = Scene::default();
    s.lines[0].pause_after_ms = 1;
    assert!(s.validate().is_err());
    s.lines[0].pause_after_ms = 0;
    s.lines[0].pace_percent = Some(131);
    assert!(s.validate().is_err());
    s.lines[0].pace_percent = Some(70);
    s.validate().unwrap();
    let mut raw = json!(s);
    raw["lines"][0]["emotion"] = "sing".into();
    assert!(serde_json::from_value::<Scene>(raw).is_err());
    let mut raw = json!(s);
    raw.as_object_mut().unwrap().remove("pin");
    assert!(serde_json::from_value::<Scene>(raw).is_err());
    s.design.texture = 101;
    assert!(s.validate().is_err());
}

#[test]
fn three_distinct_blends_are_reproducible_at_control_extremes() {
    for w in [0, 49, 50, 100] {
        for t in [0, 49, 50, 100] {
            let base = Design {
                warmth: w,
                texture: t,
                ..Scene::default().design
            };
            let [a, b, c] = base.candidates();
            for d in [&a, &b, &c] {
                assert_eq!(d.weights().values().sum::<u16>(), 10000);
            }
            assert_eq!(a, base);
            assert_ne!(a.weights(), b.weights());
            assert_ne!(a.weights(), c.weights());
            assert_ne!(b.weights(), c.weights());
            assert_eq!(b.texture, a.texture);
            assert_eq!(c.warmth, a.warmth);
        }
    }
}
