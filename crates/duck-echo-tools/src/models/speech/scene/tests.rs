//! Synthetic byte streams exercise the private protocol, never the listening examples.
use super::*;
use crate::ear_net::Cancel;
use std::time::{Duration, Instant};

fn plan(value: Value) -> Plan {
    Plan::scene("kokoro-v1", serde_json::from_value(value).unwrap()).unwrap()
}

#[test]
fn defaults_preserve_single_and_override_only_the_selected_line() {
    let single = Plan::single("kokoro-v1", "Hi.".to_owned()).unwrap();
    let original = plan(json!({"lines":[{"text":"Hi."}]}));
    let first = &original.settings["lines"][0];
    for key in ["speed", "blend", "text"] {
        assert_eq!(first[key], single.settings[key]);
    }
    assert_eq!(first["speed"], 0.96);
    assert_eq!(
        first["blend"],
        json!({"af_heart":0.52,"af_bella":0.31,"af_sarah":0.17})
    );
    assert_eq!(first["pause_after_ms"], 0);
    let alt = plan(
        json!({"style":"alternate","lines":[{"text":"One.","speed":0.7,"pause_after_ms":2000},{"text":"Two.","style":"original","speed":1.3},{"text":"Three."}]}),
    );
    let lines = &alt.settings["lines"];
    assert_ne!(lines[0]["blend"], first["blend"]);
    assert_eq!(lines[1]["blend"], first["blend"]);
    assert_eq!(lines[2]["blend"], lines[0]["blend"]);
    assert_eq!(lines[2]["speed"], 0.96);
}

#[test]
fn reject_conflicting_fields_bad_types_and_unsupported_directions() {
    for value in [
        json!({"text":"Hi","lines":[]}),
        json!({"lines":null}),
        json!({"lines":[{"text":"Hi","emotion":"fear"}]}),
        json!({"lines":[{"text":"Hi","style":null}]}),
        json!({"lines":[{"text":"Hi","speed":null}]}),
        json!({"lines":[{"text":"Hi","speed":"NaN"}]}),
        json!({"lines":[{"text":"Hi","style":"other"}]}),
        json!({"style":"other","lines":[{"text":"Hi"}]}),
        json!({"lines":[{"text":"Hi","pause_after_ms":-1}]}),
        json!({"lines":[{"text":"Hi","pause_after_ms":1.5}]}),
        json!({"lines":[{"text":"Hi","blend":{"user":1}}]}),
        json!({"lines":[{"text":"Hi","path":"a.wav"}]}),
    ] {
        assert!(
            serde_json::from_value::<Scene>(value.clone()).is_err(),
            "{value}"
        );
    }
}

#[test]
fn scene_bounds_fail_before_worker_admission() {
    for lines in [
        json!([]),
        json!(vec![json!({"text":"Hi"}); 7]),
        json!([{"text":""}]),
        json!([{"text":"Hi"},{"text":"   "}]),
        json!([{"text":"Hi"},{"text":"hello!" ,"speed":1.301}]),
        json!([{"text":"Hi","speed":0.699}]),
        json!([{"text":"Hi","pause_after_ms":2001},{"text":"Hi"}]),
        json!([{"text":"Hi","pause_after_ms":1}]),
        json!([{"text":"a".repeat(179)},{"text":"b"}]),
    ] {
        let scene = serde_json::from_value(json!({"lines":lines})).unwrap();
        assert!(Plan::scene("kokoro-v1", scene).is_err(), "{lines}");
    }
    plan(json!({"lines":[{"text":"a".repeat(178)},{"text":"b"}]}));
    plan(json!({"lines":vec![json!({"text":"Hi"});6]}));
    for speed in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut scene: Scene = serde_json::from_value(json!({"lines":[{"text":"Hi"}]})).unwrap();
        scene.lines[0].speed = speed;
        assert!(Plan::scene("kokoro-v1", scene).is_err());
    }
}

fn header(index: usize, frames: usize) -> Value {
    json!({"index":index,"frames":frames,"tokens":5,"duration_ticks":frames/600,
        "load_ms":1.0,"load_count":1,"inference_ms":2.5})
}
fn stream(header: Value, frames: usize) -> Vec<u8> {
    let mut bytes = format!("{header}\n").into_bytes();
    for i in 0..frames {
        let x = if (240..frames - 240).contains(&i) {
            0.25f32
        } else {
            0.
        };
        bytes.extend(x.to_le_bytes());
    }
    bytes
}

fn receive(plan: &Plan, bytes: &[u8]) -> Result<Output> {
    let budget = Budget {
        cancel: Cancel::new(),
        deadline: Instant::now() + Duration::from_secs(10),
    };
    plan.receive(&mut &bytes[..], &budget, &AtomicUsize::new(0))
}

#[test]
fn rejects_malformed_headers_short_or_extra_data_and_second_line_failure() {
    let single = plan(json!({"lines":[{"text":"Hello."}]}));
    for change in [
        json!({"index":1}),
        json!({"tokens":0}),
        json!({"tokens":241}),
        json!({"duration_ticks":1}),
        json!({"load_count":2}),
        json!({"inference_ms":-1}),
        json!({"frames":"6000"}),
        json!({"extra":true}),
        json!({"error":"load"}),
    ] {
        let mut h = header(0, 6000);
        h.as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        assert!(receive(&single, &stream(h, 6000)).is_err(), "{change}");
    }
    let good = stream(header(0, 6000), 6000);
    for bytes in [
        b"bad\n".to_vec(),
        vec![32; 1025],
        good[1..].to_vec(),
        good[..good.len() - 1].to_vec(),
        [&good[..], b"x"].concat(),
    ] {
        assert!(receive(&single, &bytes).is_err());
    }
    let two = plan(json!({"lines":[{"text":"One."},{"text":"Two."}]}));
    let mut reply = good.clone();
    reply.extend(b"{\"error\":\"inference\",\"index\":1}\n");
    let err = receive(&two, &reply).err().unwrap();
    assert_eq!(err["line_index"], 1);
    assert_eq!(err["errors"][0]["code"], "inference");
    for x in [f32::NAN, 1., -1.] {
        let mut bad = stream(header(1, 6000), 6000);
        let pos = bad.len() - 4000;
        bad[pos..pos + 4].copy_from_slice(&x.to_le_bytes());
        let error = receive(&two, &[good.clone(), bad].concat()).err().unwrap();
        assert_eq!(error["errors"][0]["code"], "invalid_audio");
        assert_eq!(error["line_index"], 1);
    }
}

#[test]
fn exact_pause_and_total_duration_limit_include_all_native_frames() {
    let two = plan(json!({"lines":[{"text":"One.","pause_after_ms":125},{"text":"Two."}]}));
    let first = stream(header(0, 6000), 6000);
    let second = stream(header(1, 12000), 12000);
    let output = receive(&two, &[first.clone(), second.clone()].concat()).unwrap();
    assert_eq!(output.samples.len(), 21000 * 4);
    assert_eq!(output.segments[0]["end_frame"], 6000);
    assert_eq!(output.segments[0]["inserted_frames"], 3000);
    assert_eq!(output.segments[1]["start_frame"], 9000);
    assert_eq!(
        &output.samples[..6000 * 4],
        &first[first.len() - 6000 * 4..]
    );
    assert!(output.samples[6000 * 4..9000 * 4].iter().all(|&b| b == 0));
    assert_eq!(
        &output.samples[9000 * 4..],
        &second[second.len() - 12000 * 4..]
    );
    let over = format!("{}\n", header(1, 711600));
    let err = receive(&two, &[first.clone(), over.into_bytes()].concat())
        .err()
        .unwrap();
    assert_eq!(err["errors"][0]["code"], "duration_limit");
    assert!(receive(&two, &[first, stream(header(1, 711000), 711000)].concat()).is_ok());
}
