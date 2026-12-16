use super::*;

fn example() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../examples/song-preview/vocal.json"
    ))
    .unwrap()
}

fn plan(value: Value, timeout: Option<u64>) -> Result<Plan> {
    Plan::new(ID, serde_json::from_value(value).unwrap(), timeout)
}

#[test]
fn modes_are_exclusive_and_have_no_path_seed_or_external_options() {
    let mut example = example();
    for field in [
        "seed",
        "voice",
        "reference_audio",
        "path",
        "url",
        "program",
        "fault",
        "model",
        "extra",
    ] {
        let mut bad = example.clone();
        bad[field] = 42.into();
        assert!(serde_json::from_value::<Request>(bad).is_err());
    }
    example["mode"] = "instrumental".into();
    assert!(serde_json::from_value::<Request>(example.clone()).is_err());
    example["lyrics"] = Value::Null;
    assert!(serde_json::from_value::<Request>(example.clone()).is_err());
    example.as_object_mut().unwrap().remove("lyrics");
    assert!(!plan(example.clone(), None).unwrap().vocal);
    example["mode"] = "vocal".into();
    assert!(serde_json::from_value::<Request>(example).is_err());
}

#[test]
fn reject_bad_meter_length_and_deadline_before_admission() {
    for x in [
        "",
        "hi",
        "bad\n\nb\nc\nd\ne",
        "a\nb\nc\nd\ne\nref.wav",
        "a\nb\nc\nd\ne\nhttps://x",
        "a\nb\nc\nd\ne\nhey 42",
        "a\nb\nc\nd\ne\na b c d e f g h i j",
        "a\nb\nc\nd\ne\n''",
    ] {
        let mut v = example();
        v["lyrics"] = x.into();
        assert!(plan(v, None).is_err(), "{x}");
    }
    for ms in [29990, 30001, 35010, u32::MAX] {
        let mut v = example();
        v["duration_ms"] = ms.into();
        assert!(plan(v, None).is_err());
    }
    for ms in [30000, 35000] {
        let mut v = example();
        v["duration_ms"] = ms.into();
        assert_eq!(plan(v, Some(MAX_MS)).unwrap().frames, ms * 441 / 10);
    }
    for timeout in [0, MAX_MS + 1, u64::MAX] {
        assert!(plan(example(), Some(timeout)).is_err());
    }
    let mut bad = example();
    bad["description"] = "https://example.com".into();
    assert!(plan(bad, None).is_err());
    assert!(Plan::new("other", serde_json::from_value(example()).unwrap(), None).is_err());
    assert!(super::super::timeout(Some(30001)).is_err());
}

#[test]
fn immutable_catalog_and_windows_command_are_bounded() {
    let pins: Vec<Pin> = serde_json::from_str(PINS).unwrap();
    let mut names = std::collections::HashSet::new();
    let mut roles = std::collections::HashSet::new();
    for p in &pins {
        assert!(names.insert(p.file) && roles.insert(p.key));
        assert!(p
            .file
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c == b'-' || c == b'.'));
        assert!(p.sha256.len() == 64 && p.sha256.bytes().all(|c| c.is_ascii_hexdigit()));
    }
    assert_eq!(pins.len(), 10);
    assert_eq!(pins.iter().map(|p| p.bytes).sum::<usize>(), 417721539);
    assert!(ADAPTER.escape_debug().count() < 30000);
}

#[test]
fn song_rejects_early_exit_wrong_session_count_bad_progress_and_lengths() {
    let mut p = plan(example(), None).unwrap();
    p.frames = 1; // private protocol test, no encoder or publication
    let budget = Budget {
        deadline: p.deadline,
        cancel: Cancel::new(),
    };
    let read = |b: &[u8]| receive(&mut &b[..], &p, &AtomicUsize::new(0), &budget);
    let mut data = String::from("{\"loaded\":4,\"load_ms\":34.0}\n");
    for i in 1..=6 {
        data.push_str(&format!("{{\"phrases\":{i}}}\n"));
    }
    data.push_str("{\"frames\":1,\"sample_rate\":44100,\"channels\":2,\"generation_ms\":20,\"syllables\":[8,8,8,8,8,6]}\n");
    let valid = [data.as_bytes(), &[0; 8]].concat();
    assert!(read(&valid).is_ok());
    for (a, b) in [
        ("loaded\":4", "loaded\":5"),
        ("44100", "24000"),
        ("frames\":1", "frames\":12345"),
        ("phrases\":4", "phrases\":1"),
        ("channels\":2", "channels\":1"),
        ("8,6]", "8,10]"),
        ("34.0", "-42"),
    ] {
        let changed = data.replace(a, b);
        assert_ne!(changed, data);
        assert!(read(&[changed.as_bytes(), &[0; 8]].concat()).is_err());
    }
    assert!(read(&valid[..valid.len() - 1]).is_err());
    assert!(read(&[valid.as_slice(), &[0]].concat()).is_err());
    assert!(read(b"{\"loaded\":4,\"load_ms\":0}\n{\"error\":\"inference\"}\n").is_err());
    budget.cancel.cancel();
    assert!(read(&valid).is_err());
}

#[test]
fn reject_clipping_invalid_samples_dead_channels_and_sudden_cuts() {
    let frames = 30 * 44100;
    let validate = |samples: &[u8]| audio::validate(samples, frames);
    assert!(validate(&[]).is_err());
    let mut pcm = vec![0u8; frames * 8];
    assert!(validate(&pcm).is_err());
    for f in pcm.chunks_exact_mut(8).skip(100).take(frames - 200) {
        f[..4].copy_from_slice(&0.15f32.to_le_bytes());
    }
    assert!(validate(&pcm).is_err());
    for f in pcm.chunks_exact_mut(8).skip(100).take(frames - 200) {
        f[4..].copy_from_slice(&(-0.15f32).to_le_bytes());
    }
    let (_, facts) = validate(&pcm).unwrap();
    assert_eq!(facts["channels"], 2);
    for (i, v) in [
        (0, 0.3f32),
        (pcm.len() - 4, 0.1),
        (1000, f32::NAN),
        (4000, 1.),
        (12000, -1.),
    ] {
        let old = pcm[i..i + 4].to_vec();
        pcm[i..i + 4].copy_from_slice(&v.to_le_bytes());
        assert!(validate(&pcm).is_err());
        pcm[i..i + 4].copy_from_slice(&old);
    }
}
