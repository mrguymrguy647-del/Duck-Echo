use super::*;
use crate::{AppMenu, settings::Settings};
use egui_kittest::{Harness, kittest::Queryable};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn window(dir: PathBuf) -> Harness<'static, StudioApp> {
    let settings = Settings {
        project_folder: Some(dir),
        check_for_updates: false,
        ..Default::default()
    };
    let app = StudioApp::new(settings, AppMenu::none());
    let builder = Harness::builder()
        .with_size(egui::vec2(1120., 800.))
        .with_step_dt(1. / 60.)
        .with_context_setup(theme::apply_brand);
    let builder = if std::env::var_os("ECHO_VOICE_SHOTS").is_some() {
        builder.wgpu()
    } else {
        builder
    };
    builder.build_eframe(|_| app)
}

fn screenshot(h: &mut Harness<'_, StudioApp>, name: &str) {
    if let Some(dir) = std::env::var_os("ECHO_VOICE_SHOTS") {
        h.run_steps(3);
        h.render()
            .unwrap()
            .save(PathBuf::from(dir).join(format!("{name}.png")))
            .unwrap();
    }
}

fn click(h: &mut Harness<'_, StudioApp>, label: &str) {
    h.get_by_label(label).click();
    wait(h);
}
fn wait(h: &mut Harness<'_, StudioApp>) {
    h.run_steps(3);
    let start = Instant::now();
    while h.state().storage_busy() {
        assert!(start.elapsed() < Duration::from_secs(45));
        std::thread::sleep(Duration::from_millis(12));
        h.run_steps(1);
    }
    h.run_steps(3);
}

#[test]
fn design_screen_and_unsaved_draft_guard() {
    let dir = std::env::temp_dir().join(format!("duck-voice-screen-{}", std::process::id()));
    let mut h = window(dir);
    click(&mut h, "Voice Designer");
    assert!(h.state().designer.open);
    click(&mut h, "Direct");
    click(&mut h, "Add line");
    assert_eq!(h.state().designer.scene.lines.len(), 2);
    assert!(h.state().designer.dirty());
    h.state_mut().undo();
    assert!(h.state().note.as_ref().unwrap().contains("Voice Designer"));
    click(&mut h, "Back to sounds");
    assert!(h.state().designer.open);
    click(&mut h, "Transfer");
    h.get_by_label("Check package");
    // A failed reload must never trap the user inside the designer.
    h.state_mut().designer.token.clear();
    click(&mut h, "Discard local edits");
    assert!(!h.state().designer.dirty());
    assert_eq!(h.state().designer.scene.lines.len(), 1);
    click(&mut h, "Back to sounds");
    assert!(!h.state().designer.open);
}

#[test]
fn conflicting_save_keeps_the_local_direction() {
    let mut d = Designer {
        open: true,
        ..Default::default()
    };
    d.scene.lines[0].delivery = Delivery::Urgent;
    d.reply(
        "write",
        json!({"ok":false,"errors":[{"code":"conflict","message":"Read again."}]}),
    );
    assert!(d.dirty());
    assert!(d.note.contains("conflict"));
    assert_eq!(d.scene.lines[0].delivery, Delivery::Urgent);
}

// Run in a fresh test process from scripts/offline-voice-demo.py. The harness
// edits text fields via app state and clicks the actual Studio action buttons.
#[test]
#[ignore = "opt-in offline Voice Designer exercise with a private test library"]
fn real_handoff() {
    let dir = PathBuf::from(std::env::var_os("ECHO_TEST_PROJECT").unwrap());
    let case = std::env::var("ECHO_TEST_CASE").unwrap();
    assert!(dir.is_absolute() && dir.join("test-only").is_file());
    let mut h = window(dir);
    click(&mut h, "Voice Designer");
    assert!(
        !h.state().designer.token.is_empty(),
        "{}",
        h.state().designer.note
    );
    if case == "create" {
        let d = &mut h.state_mut().designer;
        assert_eq!(d.token, "new");
        d.scene.design.description="An adult adventurer with a warm midrange, a light rasp and an energetic conversational rhythm. Relaxed around friends and quick to react.".into();
        click(&mut h, "Suggest blend");
        assert_eq!(h.state().designer.scene.design.texture, 72);
        click(&mut h, "Save shared scene");
        assert!(!h.state().designer.dirty(), "{}", h.state().designer.note);
        click(&mut h, "Audition three");
        assert_eq!(
            h.state().designer.takes.len(),
            3,
            "{}",
            h.state().designer.note
        );
        click(&mut h, "Take 1");
        h.state_mut().designer.name = "Rowan Pike".into();
        screenshot(&mut h, "create");
        click(&mut h, "Save new voice");
        assert!(
            h.state().designer.selected.is_object(),
            "{}",
            h.state().designer.note
        );
        click(&mut h, "Use in scene");
        click(&mut h, "Save shared scene");
        assert!(h.state().designer.saved.pin.is_some());
    } else {
        assert_eq!(case, "recall");
        click(&mut h, "Library");
        let row = h.state().designer.page["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["profile"]["name"] == "Iris Bell")
            .unwrap();
        let button = title(row);
        click(&mut h, &button);
        screenshot(&mut h, "library");
        click(&mut h, "Export JSON");
        click(&mut h, "Check package");
        assert!(h.state().designer.checked.is_some());
        screenshot(&mut h, "transfer");
        let selected = h.state().designer.selected["pin"].clone();
        click(&mut h, "Import");
        assert_eq!(h.state().designer.selected["pin"], selected);
        assert_eq!(h.state().designer.selected["reused"], true);
        click(&mut h, "Use in scene");
        let mut expected = h.state().designer.saved.clone();
        expected.lines[1].delivery = Delivery::Urgent;
        h.query_all_by_label("Urgent").nth(1).unwrap().click();
        wait(&mut h);
        click(&mut h, "Save shared scene");
        assert_eq!(h.state().designer.saved, expected);
        screenshot(&mut h, "direct");
        click(&mut h, "Perform saved scene");
        assert!(
            h.state().designer.latest.is_object(),
            "{}",
            h.state().designer.note
        );
    }
    let d = &h.state().designer;
    println!(
        "STUDIO {}",
        json!({"scene":d.saved,"pin":d.selected["pin"],"takes":d.takes,"preview":d.latest,"token":d.token})
    );
}
