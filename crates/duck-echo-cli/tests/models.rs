//! Drive the real one-shot command with private, disposable test packages.
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Demo {
    project: PathBuf,
    home: PathBuf,
}

impl Demo {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&root);
        let project = root.join("song");
        let home = root.join("model store");
        fs::create_dir_all(&project).unwrap();
        for id in ["model-a", "model-b"] {
            let folder = home.join(id);
            fs::create_dir_all(&folder).unwrap();
            for source in fs::read_dir(Path::new("../../examples/models").join(id)).unwrap() {
                let source = source.unwrap();
                fs::copy(source.path(), folder.join(source.file_name())).unwrap();
            }
        }
        Self { project, home }
    }

    fn call(&self, args: &[&str], ok: bool) -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_duck-echo"))
            .arg("model")
            .args(args)
            .env("DUCK_ECHO_MODEL_HOME", &self.home)
            .current_dir(&self.project)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(reply["ok"], ok, "{reply}");
        assert_eq!(out.status.success(), ok);
        if !ok {
            assert!(reply["errors"][0]["suggestion"].is_string());
        }
        reply
    }

    fn error(&self, args: &[&str], code: &str) {
        let reply = self.call(args, false);
        assert_eq!(reply["errors"][0]["code"], code, "{reply}");
    }
}

#[test]
fn cli_restarts_unloaded_and_switches_in_order() {
    let d = Demo::new("model-cli");
    assert_eq!(d.call(&["list"], true)["models"], json!([]));
    for id in ["b", "a", "a"] {
        d.call(&["register", id], true);
    }
    assert_eq!(d.call(&["list"], true)["models"][0]["id"], "a");
    let p = d.call(&["probe", "a"], true);
    assert_eq!(
        p["probe_sha256"],
        "2c985e99e04194ad48ec932279b9eb79f397210af54824cd3c42dedb962d19a4"
    );
    assert_eq!(p["initial_load"]["worker_pid"], p["released_on_exit"]);
    let s = d.call(&["switch", "a", "b"], true);
    assert_eq!(s["released_pid"], s["initial_load"]["worker_pid"]);
    assert_eq!(s["worker_pid"], s["released_on_exit"]);
    assert_eq!(s["state"], "unloaded");
    assert_eq!(d.call(&["status"], true)["state"], "unloaded");
    assert_eq!(fs::read_dir(&d.project).unwrap().count(), 0);
}

#[test]
fn records_are_pinned_and_loaded_bytes_are_checked_again() {
    let d = Demo::new("model-pin");
    let manifest = d.home.join("model-b/manifest.json");
    let mut m: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    d.call(&["register", "b"], true);
    m["version"] = "changed".into();
    fs::write(&manifest, m.to_string()).unwrap();
    d.error(&["register", "b"], "id_conflict");
    assert_eq!(
        d.call(&["inspect", "b"], true)["manifest"]["version"],
        "1.0"
    );
    let data = d.home.join("model-b/data-1.txt");
    fs::write(&data, vec![1; 13]).unwrap();
    d.error(&["load", "b"], "checksum_mismatch");
    fs::write(&data, b"x").unwrap();
    d.error(&["verify", "b"], "size_mismatch");
    fs::remove_file(data).unwrap();
    d.error(&["load", "b"], "missing_file");
    fs::write(d.home.join("registered-b.json"), b"{").unwrap();
    d.error(&["load", "b"], "invalid_manifest");
}

#[test]
fn schema_provider_resource_and_boundary_checks() {
    let mut d = Demo::new("model-validation");
    let manifest = d.home.join("model-a/manifest.json");
    let original: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    for (key, value, code) in [
        ("executable", json!("run"), "invalid_manifest"),
        ("provider", json!("uninstalled"), "provider_unavailable"),
        ("schema", json!(2), "invalid_manifest"),
        ("operations", json!(["speak"]), "invalid_manifest"),
        ("id", json!("b"), "invalid_manifest"),
        ("license", json!(""), "invalid_manifest"),
    ] {
        let mut m = original.clone();
        m[key] = value;
        fs::write(&manifest, m.to_string()).unwrap();
        d.error(&["register", "a"], code);
    }
    for name in ["../file", "data-../etc", "data-x:y", "data-x\\y", "/file"] {
        let mut m = original.clone();
        m["files"][0]["name"] = name.into();
        fs::write(&manifest, m.to_string()).unwrap();
        d.error(&["register", "a"], "invalid_manifest");
    }
    assert_eq!(d.call(&["list"], true)["models"], json!([]));
    for id in ["../a", "A", "x:y", "a/b", "a\\b"] {
        d.error(&["register", id], "invalid_id");
    }
    let mut m = original;
    m.as_object_mut().unwrap().remove("ram_mib");
    fs::write(&manifest, m.to_string()).unwrap();
    d.call(&["register", "a"], true);
    let view = d.call(&["inspect", "a"], true);
    assert!(view["manifest"]["ram_mib"].is_null());
    assert_eq!(view["manifest"]["vram_mib"], 0);
    assert_eq!(view["admissible"], false);
    d.error(&["load", "a"], "unknown_resources");
    d.home = d.project.clone();
    d.error(&["list"], "not_configured");
}

#[cfg(unix)]
#[test]
fn no_symbolic_links_in_package_record_or_lock() {
    use std::os::unix::fs::symlink;
    let d = Demo::new("model-links");
    symlink(d.home.join("model-a"), d.home.join("model-x")).unwrap();
    d.error(&["register", "x"], "path_refused");
    d.call(&["register", "a"], true);
    symlink(
        d.home.join("registered-a.json"),
        d.home.join("registered-b.json"),
    )
    .unwrap();
    d.error(&["inspect", "b"], "path_refused");
    symlink(d.home.join("registered-a.json"), d.home.join("worker.lock")).unwrap();
    d.error(&["load", "a"], "path_refused");
    let data = d.home.join("model-a/data-0.txt");
    fs::rename(&data, d.project.join("outside")).unwrap();
    symlink(d.project.join("outside"), &data).unwrap();
    d.error(&["verify", "a"], "path_refused");
}

#[test]
fn verified_files_still_need_both_resource_checks() {
    let d = Demo::new("model-memory");
    for (id, key, n) in [("a", "ram_mib", 65), ("b", "vram_mib", 1)] {
        let path = d.home.join(format!("model-{id}/manifest.json"));
        let mut m: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        m[key] = n.into();
        fs::write(&path, m.to_string()).unwrap();
        d.call(&["register", id], true);
        let reply = d.call(&["verify", id], true);
        assert_eq!(reply["verified"], true);
        assert_eq!(reply["admissible"], false);
        let error = d.call(&["load", id], false);
        assert_eq!(error["errors"][0]["code"], "insufficient_resources");
        assert_eq!(error["errors"][0]["path"], key);
        assert_eq!(error["state"], "unloaded");
        assert!(!d.home.join("worker.lock").exists());
    }
}

#[test]
fn speech_uses_the_same_contract_and_requires_opt_in() {
    let d = Demo::new("speech-cli");
    d.error(&["speech-preview", "other", "Hello."], "unsupported_model");
    d.error(
        &["speech-preview", "kokoro-v1", "https://example.invalid"],
        "invalid_text",
    );
    let out = Command::new(env!("CARGO_BIN_EXE_duck-echo"))
        .args(["model", "speech-preview", "kokoro-v1", "Hello."])
        .env("DUCK_ECHO_MODEL_HOME", &d.home)
        .env_remove("DUCK_ECHO_SPEECH_EXCLUSIVE")
        .current_dir(&d.project)
        .output()
        .unwrap();
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(value["errors"][0]["code"], "exclusive_required");
    assert_eq!(value["state"], "unloaded");
    assert_eq!(value["target"]["model"]["id"], "kokoro-v1");
    assert_eq!(fs::read_dir(&d.project).unwrap().count(), 0);
}

#[test]
fn scene_json_is_bounded_and_requires_explicit_speech_access() {
    let d = Demo::new("scene-cli");
    for arg in [
        r#"{"lines":[{"text":"Hi","speed":NaN}]}"#,
        r#"{"lines":[{"text":"Hi","speed":1e999}]}"#,
        r#"{"lines":[{"text":"Hi","reference_audio":"file"}]}"#,
        r#"{"lines":[{"text":"Hi","pause_after_ms":1}]}"#,
        r#"{"text":"Hi","lines":[{"text":"Bye"}]}"#,
        r#"{"lines":[]}"#,
    ] {
        d.error(&["speech-scene", "kokoro-v1", arg], "invalid_argument");
    }
    let scene = include_str!("../../../examples/speech/directed.json");
    d.error(
        &["speech-scene", "kokoro-v1", scene, "--timeout-ms", "30001"],
        "invalid_argument",
    );
    d.error(&["speech-scene", "other", scene], "unsupported_model");
    let out = Command::new(env!("CARGO_BIN_EXE_duck-echo"))
        .args(["model", "speech-scene", "kokoro-v1", scene])
        .env_remove("DUCK_ECHO_SPEECH_EXCLUSIVE")
        .env("DUCK_ECHO_MODEL_HOME", &d.home)
        .current_dir(&d.project)
        .output()
        .unwrap();
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(value["errors"][0]["code"], "exclusive_required");
    assert_eq!(value["target"]["line_count"], 3);
    assert_eq!(fs::read_dir(&d.project).unwrap().count(), 0);
}

#[test]
fn song_both_modes_require_opt_in_and_only_allow_song_options() {
    let d = Demo::new("cli-song");
    for input in [
        include_str!("../../../examples/song-preview/vocal.json"),
        include_str!("../../../examples/song-preview/instrumental.json"),
    ] {
        let mut song: Value = serde_json::from_str(input).unwrap();
        d.error(&["song-preview", "other", input], "unsupported_model");
        d.error(
            &[
                "song-preview",
                "night-pop-v1",
                input,
                "--timeout-ms",
                "180001",
            ],
            "invalid_argument",
        );
        let out = Command::new(env!("CARGO_BIN_EXE_duck-echo"))
            .args(["model", "song-preview", "night-pop-v1", input])
            .env_remove("DUCK_ECHO_SONG_EXCLUSIVE")
            .env("DUCK_ECHO_MODEL_HOME", &d.home)
            .current_dir(&d.project)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(reply["errors"][0]["code"], "exclusive_required");
        assert_eq!(reply["target"]["mode"], song["mode"]);
        assert_eq!(reply["outcome"], "failed");
        song["seed"] = 1.into();
        d.error(
            &["song-preview", "night-pop-v1", &song.to_string()],
            "invalid_argument",
        );
    }
    d.error(&["song-preview", "night-pop-v1", "{"], "invalid_argument");
    assert_eq!(fs::read_dir(&d.project).unwrap().count(), 0);
}

#[test]
fn inspect_song_timing_without_a_runtime_and_reject_unknown_note_options() {
    let d = Demo::new("cli-song-plan");
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/song-preview/turns.json")).unwrap();
    input["mode"] = "instrumental".into();
    input.as_object_mut().unwrap().remove("lyrics");
    let out = Command::new(env!("CARGO_BIN_EXE_duck-echo"))
        .args([
            "model",
            "song-preview",
            "night-pop-v1",
            &input.to_string(),
            "--plan-only",
        ])
        .env_remove("DUCK_ECHO_SONG_PYTHON")
        .env("DUCK_ECHO_SONG_EXCLUSIVE", "1")
        .env("DUCK_ECHO_MODEL_HOME", &d.home)
        .current_dir(&d.project)
        .output()
        .unwrap();
    let plan: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(out.status.success(), "{plan}");
    assert_eq!(plan["score"], input["score"]);
    assert_eq!(plan["grid"]["octave_offset_semitones"], 12);
    assert_eq!(plan["lines"][4]["notes"][5]["start_frame"], 992250);
    assert!(plan.get("preview").is_none() && plan.get("worker").is_none());
    input["score"]["notes"][37]["file"] = "test.wav".into();
    let bad = d.call(&["song-preview", "night-pop-v1", &input.to_string()], false);
    assert_eq!(
        bad["errors"][0]["path"],
        "arguments.song.score.notes[37].file"
    );
    assert_eq!(fs::read_dir(&d.project).unwrap().count(), 0);
}

#[test]
fn review_is_read_only_bounded_and_cannot_guess_intent() {
    use duck_echo_audio::{encode_wav, AudioBuffer, WavFormat};
    use duck_echo_tools::asset::sha256_hex;
    let d = Demo::new("model-review");
    let file = "preview-1234567890abcdef1234567890abcdef.wav";
    let path = d.home.join(file);
    let mut clip = AudioBuffer::mono(24000);
    clip.samples = vec![0.; 24000];
    clip.samples[6000..6010].fill(1.);
    let bytes = encode_wav(&clip, WavFormat::Pcm16).unwrap();
    let request = json!({"file":file,"sha256":sha256_hex(&bytes)});
    let arg = request.to_string();
    d.error(&["review", &arg], "missing_file");
    fs::write(&path, &bytes).unwrap();
    let a = d.call(&["review", &arg], true);
    let r = &a["report"];
    assert_eq!(r["version"], 1);
    assert_eq!(
        r["integrity"][0]["events"][0]["region"]["frames"],
        json!([6000, 6010])
    );
    assert_eq!(r["words"]["status"], "unavailable");
    assert_eq!(r["source"]["intent"], "missing");
    assert_eq!(&d.call(&["review", &arg], true)["report"], r);
    for name in [
        "../other.wav",
        "https://example.org/preview.wav",
        "song-parts-abc/lead.wav",
        "worker.lock",
    ] {
        let mut bad = request.clone();
        bad["file"] = name.into();
        d.error(&["review", &bad.to_string()], "invalid_reference");
    }
    for bad in [
        "null",
        "{}",
        "[]",
        "wrong",
        "{\"file\":null}",
        &"x".repeat(32769),
    ] {
        // Windows has a shorter OS command line limit than the parser.
        if bad.len() < 32000 || cfg!(unix) {
            d.error(&["review", bad], "invalid_reference");
        }
    }
    assert_eq!(fs::read(&path).unwrap(), bytes);
    fs::write(&path, &bytes[..42]).unwrap();
    d.error(&["review", &arg], "integrity");
    d.error(
        &[
            "review",
            &json!({"file":file,"sha256":sha256_hex(&bytes[..42])}).to_string(),
        ],
        "invalid_audio",
    );
    assert_eq!(fs::read_dir(&d.project).unwrap().count(), 0);
}
