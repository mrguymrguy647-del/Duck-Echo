use super::*;
const NAME: &str = "Speaker One";
pub(super) fn fixture(seconds: u32, channels: u16, amp: i16) -> Vec<u8> {
    let bytes = seconds * 16000 * 2 * u32::from(channels);
    let mut b = b"RIFF".to_vec();
    b.extend_from_slice(&(36 + bytes).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0");
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&16000u32.to_le_bytes());
    b.extend_from_slice(&(32000 * u32::from(channels)).to_le_bytes());
    b.extend_from_slice(&(channels * 2).to_le_bytes());
    b.extend_from_slice(b"\x10\0data");
    b.extend_from_slice(&bytes.to_le_bytes());
    for i in 0..seconds * 16000 {
        for _ in 0..channels {
            b.extend_from_slice(&(if i % 80 < 40 { amp } else { -amp }).to_le_bytes());
        }
    }
    b
}
fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("private");
    fs::create_dir(&home).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let wav = t.path().join("private-name.wav");
    fs::write(&wav, fixture(6, 2, 440)).unwrap();
    (t, home, wav)
}
fn grant(project: &str, agent: bool) -> Grant {
    Grant {
        project: project.into(),
        purpose: Purpose::Audition,
        agent,
    }
}
fn enrolled(home: &Path, wav: &Path) -> String {
    let (data, rate, frames) = wav::check(&fs::read(wav).unwrap(), true).unwrap();
    Store(home)
        .enroll(
            Enrollment {
                name: NAME.into(),
                permission: Permission::SelfVoice,
                grant: grant("first", true),
                exact_transcript: Some("Operator private line.".into()),
            },
            data,
            rate,
            frames,
        )
        .unwrap()["pin"]["id"]
        .as_str()
        .unwrap()
        .into()
}
fn pin(id: &str) -> Pin {
    Pin {
        id: id.into(),
        revision: 1,
    }
}
fn plan(id: &str, text: &str, direction: Direction) -> client::Job {
    client::Job {
        pin: pin(id),
        purpose: Purpose::Audition,
        project: "first".into(),
        local: false,
        transcript_assisted: false,
        lines: vec![Line {
            text: text.into(),
            direction,
        }],
    }
}
fn output(bytes: Vec<u8>) -> worker::Output {
    worker::Output {
        wavs: vec![bytes],
        metrics: Value::Null,
    }
}
impl Store<'_> {
    // Apply the prototype provider assertions through the actual publication gate.
    fn speak(
        &self,
        id: &str,
        text: &str,
        direction: Direction,
        render: impl FnOnce(&Path, String, &Path) -> Result<()>,
    ) -> Result<Value> {
        let job = plan(id, text, direction);
        job.validate()?;
        let (profile, reference) = self.authorize(&job.pin, &job.project, job.purpose, false)?;
        let t = tempfile::tempdir_in(self.0).unwrap();
        let path = t.path().join("output.wav");
        render(&reference, direction.prompt(text), &path)?;
        self.finish(
            &job,
            &profile,
            output(fs::read(path).unwrap()),
            &Default::default(),
        )
    }
}
fn code(v: &Value) -> &str {
    v["errors"][0]["code"].as_str().unwrap()
}

#[test]
fn no_consent_no_storage() {
    let (_t, h, path) = setup();
    let v=operator(&h,json!({"action":"enroll","name":NAME,"wav":path,"permission":"speaker_authorized","purpose":"audition","allow_agent":false,"confirm_private_local_use":false}).to_string().as_bytes());
    assert_eq!(code(&v), "permission_required");
    assert_eq!(fs::read_dir(h).unwrap().count(), 0);
}
#[test]
fn strict_operator_request() {
    let (_t, h, _) = setup();
    for s in [
        r#"{"action":"speak","id":"oops","direction":"neutral","text":"X","wav":"oops"}"#,
        r#"{"action":"enroll","name":"X","wav":"x"}"#,
        r#"{"action":"list","model":"remote"}"#,
    ] {
        assert_eq!(code(&operator(&h, s.as_bytes())), "invalid_request");
    }
    assert_eq!(code(&operator(&h, &[0u8; 8193])), "invalid_request");
    assert_eq!(
        code(&operator(Path::new("."), br#"{"action":"list"}"#)),
        "unsafe_home"
    );
}
#[test]
fn malformed_audio() {
    let mut b = fixture(6, 1, 1400);
    for n in 0..=44 {
        assert!(wav::check(&b[..n], true).is_err());
    }
    b[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(wav::check(&b, true).is_err());
    let mut b = fixture(6, 1, 1400);
    b[22] = 0;
    assert!(wav::check(&b, true).is_err());
    let mut b = fixture(6, 1, 1400);
    b[34] = 24;
    assert!(wav::check(&b, true).is_err());
}
#[test]
fn reference_quality_limits() {
    for (sec, level, expected) in [
        (4, 2000, "duration"),
        (16, 2000, "duration"),
        (5, 0, "quiet"),
        (5, 32767, "clipping"),
    ] {
        assert_eq!(
            code(&wav::check(&fixture(sec, 1, level), true).unwrap_err()),
            expected
        );
    }
    for sec in [5, 15] {
        assert!(wav::check(&fixture(sec, 1, 500), true).is_ok());
    }
}
#[test]
fn canonical_downmix_strips_tags() {
    let mut b = fixture(6, 2, 1300);
    b.extend_from_slice(b"LIST\x06\0\0\0secret");
    let size = b.len() as u32 - 8;
    b[4..8].copy_from_slice(&size.to_le_bytes());
    assert_eq!(wav::check(&b, true).unwrap().0, fixture(6, 1, 1300));
}
#[test]
fn persistence_revocation_and_redaction() {
    let (_t, h, p) = setup();
    let id = enrolled(&h, &p);
    let s = Store(&h);
    let list = s.list("first", false).unwrap();
    assert_eq!(list["voices"][0]["pin"]["id"], id);
    assert!(!list.to_string().contains("private-name"));
    assert!(!list.to_string().contains("sha256"));
    assert!(!fs::read_to_string(h.join(&id).join("active.json"))
        .unwrap()
        .contains("private-name"));
    s.verify(&pin(&id)).unwrap();
    s.revoke(&id).unwrap();
    s.revoke(&id).unwrap();
    assert!(p.exists());
    assert!(!h.join(&id).join("reference.wav").exists());
    assert!(h.join(&id).join("revoked").exists());
    assert!(s.verify(&pin(&id)).is_err());
    assert_eq!(s.list("first", false).unwrap()["voices"], json!([]));
}
#[test]
fn tampered_recording_fails_before_generation() {
    let (_t, h, p) = setup();
    let id = enrolled(&h, &p);
    fs::write(h.join(&id).join("reference.wav"), fixture(6, 1, 880)).unwrap();
    let result = Store(&h)
        .speak(&id, "Hello", Direction::Neutral, |_, _, _| panic!())
        .unwrap_err();
    assert_eq!(code(&result), "integrity");
}
#[test]
fn invalid_ids_and_injected_cues() {
    let (_t, h, p) = setup();
    let id = enrolled(&h, &p);
    for wrong in ["../escape", "C:\\test", "123", ""] {
        assert!(Store(&h).verify(&pin(wrong)).is_err());
        assert!(Store(&h).revoke(wrong).is_err());
    }
    for text in ["(laugh)Hello", "", "text\nline", &"x".repeat(241)] {
        assert_eq!(
            code(
                &Store(&h)
                    .speak(&id, text, Direction::Urgent, |_, _, _| panic!())
                    .unwrap_err()
            ),
            "invalid_line"
        );
    }
}
#[test]
fn fake_provider_success_uses_private_path_and_requested_cue() {
    let (_t, h, p) = setup();
    let id = enrolled(&h, &p);
    let v = Store(&h)
        .speak(
            &id,
            "Wait for me.",
            Direction::Urgent,
            |reference, line, out| {
                assert_eq!(reference, h.join(&id).join("reference.wav"));
                assert_eq!(line, "(urgent and tense, speak quickly)Wait for me.");
                save(out, &fixture(2, 1, 500))
            },
        )
        .unwrap();
    let take = h.join(v["take"].as_str().unwrap());
    let rec = fs::read_to_string(take.join("receipt.json")).unwrap();
    assert!(!rec.contains("Wait for me") && !rec.contains(NAME));
    assert_eq!(
        v["receipt"]["lines"][0]["sha256"],
        sha256_hex(&fs::read(take.join("line-0.wav")).unwrap())
    );
    assert_eq!(v["receipt"]["lines"][0]["requested_direction"], "urgent");
    assert_eq!(Direction::Neutral.prompt("Hello"), "Hello");
    Store(&h).revoke(&id).unwrap();
    assert!(take.join("line-0.wav").is_file());
}
#[test]
fn revocation_while_rendering_prevents_publication() {
    let (_t, h, p) = setup();
    let id = enrolled(&h, &p);
    let s = Store(&h);
    let result = s
        .speak(&id, "Stop now.", Direction::Calm, |_, _, out| {
            save(out, &fixture(2, 1, 400))?;
            s.revoke(&id)?;
            Ok(())
        })
        .unwrap_err();
    assert_eq!(code(&result), "unavailable");
    assert_eq!(
        fs::read_dir(&h)
            .unwrap()
            .filter(|f| f.as_ref().unwrap().file_name() != "publishing.lock")
            .count(),
        1
    );
}
#[test]
fn invalid_takes_are_discarded() {
    let (_t, h, p) = setup();
    let id = enrolled(&h, &p);
    for (b, c) in [
        (vec![1; 500], "bad_wav"),
        (fixture(6, 1, 440), "replay"),
        (fixture(1, 1, 0), "quiet"),
    ] {
        let e = Store(&h)
            .speak(&id, "Stop now.", Direction::Calm, |_, _, out| save(out, &b))
            .unwrap_err();
        assert_eq!(code(&e), c);
        assert_eq!(
            fs::read_dir(&h)
                .unwrap()
                .filter(|f| f.as_ref().unwrap().file_name() != "publishing.lock")
                .count(),
            1
        );
    }
}
#[test]
fn busy_store_blocks_mutations() {
    let (_t, h, p) = setup();
    let id = enrolled(&h, &p);
    let s = Store(&h);
    let _g = s.gate().unwrap();
    assert_eq!(code(&s.revoke(&id).unwrap_err()), "busy");
    s.verify(&pin(&id)).unwrap();
}
#[test]
fn hash_matches_known_value() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn two_readings_keep_the_spoken_line_intact() {
    let line = "This is my perfect plan, L!";
    let a = Direction::Restrained.prompt(line);
    let b = Direction::Triumphant.prompt(line);
    assert!(a.ends_with(line) && b.ends_with(line));
    assert_ne!(a, b);
}

pub(super) fn interrupt(home: &Path, point: &str) {
    if std::env::var_os("DUCK_TEST_INTERRUPT").as_deref() == Some(home.as_os_str())
        && std::env::var("DUCK_TEST_POINT").as_deref() == Ok(point)
    {
        std::process::exit(42);
    }
}
#[test]
fn termination_before_activation_and_after_disable() {
    if let Some(dir) = std::env::var_os("DUCK_TEST_INTERRUPT") {
        let h = PathBuf::from(dir);
        if std::env::var("DUCK_TEST_POINT").unwrap() == "pending" {
            enrolled(&h, &h.parent().unwrap().join("private-name.wav"));
        } else {
            Store(&h)
                .revoke(&std::env::var("DUCK_TEST_ID").unwrap())
                .unwrap();
        }
        panic!("injection missed")
    }
    let (_t, h, path) = setup();
    let s = Store(&h);
    for point in ["pending", "revoked"] {
        let id = if point == "revoked" {
            enrolled(&h, &path)
        } else {
            String::new()
        };
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "models::reference::tests::termination_before_activation_and_after_disable",
            ])
            .env("DUCK_TEST_INTERRUPT", &h)
            .env("DUCK_TEST_POINT", point)
            .env("DUCK_TEST_ID", id)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(42));
        assert_eq!(s.list("first", false).unwrap()["voices"], json!([]));
        let v = s.list("first", true).unwrap();
        let id = v["needs_cleanup"][0].as_str().unwrap();
        assert!(s.verify(&pin(id)).is_err());
        s.revoke(id).unwrap();
        assert!(!h.join(id).join("reference.wav").exists());
    }
}
#[test]
fn grant_changed_during_generation_cancel_and_corruption() {
    let (_t, h, path) = setup();
    let s = Store(&h);
    let id = enrolled(&h, &path);
    let mut job = plan(&id, "Stay.", Direction::Neutral);
    let (p, _) = s.verify(&job.pin).unwrap();
    let c = crate::ear_net::Cancel::new();
    c.cancel();
    assert_eq!(
        code(
            &s.finish(&job, &p, output(fixture(1, 1, 440)), &c)
                .unwrap_err()
        ),
        "cancelled"
    );
    assert!(s
        .authorize(&job.pin, "second", Purpose::Audition, false)
        .is_err());
    assert!(s
        .authorize(&job.pin, "first", Purpose::GamePreview, false)
        .is_err());
    s.approve(&job.pin, grant("second", false)).unwrap();
    assert_eq!(
        code(
            &s.finish(&job, &p, output(fixture(1, 1, 440)), &Default::default())
                .unwrap_err()
        ),
        "conflict"
    );
    assert!(s.approve(&job.pin, grant("third", true)).is_err());
    job.pin.revision = 2;
    assert!(s
        .authorize(&job.pin, "second", Purpose::Audition, false)
        .is_err());
    s.authorize(&job.pin, "second", Purpose::Audition, true)
        .unwrap();
    s.authorize(&job.pin, "first", Purpose::Audition, false)
        .unwrap();
    assert!(!s
        .list("first", false)
        .unwrap()
        .to_string()
        .contains("Operator private"));
    let active = h.join(id).join("active.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&active).unwrap()).unwrap();
    v["profile"]["grants"][1]["agent"] = true.into();
    fs::write(active, v.to_string()).unwrap();
    assert!(s
        .authorize(&job.pin, "second", Purpose::Audition, false)
        .is_err());
    assert!(fs::read_dir(h).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("synthetic-")));
}
#[test]
fn cannot_select_files_or_promote_through_client() {
    for bad in [
        json!({"action":"list","wav":"secret"}),
        json!({"action":"revoke","id":"x"}),
        json!({"action":"approve"}),
        json!({"action":"enroll"}),
        json!({"action":"get","pin":{"id":"x","revision":1,"grant":true}}),
    ] {
        let root = Root::new(Path::new(".")).unwrap();
        assert_eq!(
            code(&execute(&root, bad.to_string().as_bytes(), None)),
            "invalid_request"
        );
    }
}
#[cfg(unix)]
#[test]
fn symlink_and_hardlink_entries_are_rejected() {
    let (t, h, path) = setup();
    let id = enrolled(&h, &path);
    let p = h.join(&id).join("reference.wav");
    let original = t.path().join("copy.wav");
    fs::rename(&p, &original).unwrap();
    std::os::unix::fs::symlink(&original, &p).unwrap();
    assert!(Store(&h).verify(&pin(&id)).is_err());
    fs::remove_file(&p).unwrap();
    fs::hard_link(original, &p).unwrap();
    assert!(Store(&h).verify(&pin(&id)).is_err());
    let alias = t.path().join("alias");
    std::os::unix::fs::symlink(&h, &alias).unwrap();
    assert!(Store(&alias).gate().is_err());
}
#[cfg(windows)]
#[test]
fn junction_is_not_a_private_store() {
    let (t, h, _) = setup();
    let alias = t.path().join("alias");
    assert!(std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&alias)
        .arg(&h)
        .status()
        .unwrap()
        .success());
    assert!(Store(&alias).gate().is_err());
    fs::remove_dir(alias).unwrap();
}

#[test]
fn reject_real_worktree_markers_but_allow_empty_placeholders() {
    let (tmp, h, path) = setup();
    let marker = tmp.path().join(".git");
    fs::create_dir(&marker).unwrap();
    assert!(!inside_checkout(&h));
    assert!(!inside_checkout(&path));
    fs::write(marker.join("HEAD"), "ref: refs/heads/main").unwrap();
    assert!(inside_checkout(&h));
    assert!(inside_checkout(&path));
}
