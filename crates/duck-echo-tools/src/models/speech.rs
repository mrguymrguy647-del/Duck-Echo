//! One preview per supervised child. The fixture registry stays independent.
mod audio;
mod scene;
pub(super) use scene::{Plan, Scene};

use super::{failure, preview, worker, Result};
use crate::ear_net::Cancel;
use preview::{capacity, crashed, line, Budget};
use serde_json::{json, Value};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout};
use std::sync::atomic::AtomicUsize;
use std::time::Instant;

const ID: &str = "kokoro-v1";
const PYTHON: &str = "DUCK_ECHO_SPEECH_PYTHON";
const EXCLUSIVE: &str = "DUCK_ECHO_SPEECH_EXCLUSIVE";
pub(super) const FILES: [(&str, usize, &str); 2] = [
    (
        "kokoro-v1.0.onnx",
        325505369,
        "beb0d1848dee9a49da392cc3df26958d46cfa35d321edf434f52949153f0df3a",
    ),
    (
        "voices-v1.0.bin",
        28214398,
        "bca610b8308e8d99f32e6fe4197e7ec01679264efed0cac9140fe9c29f1fbf7d",
    ),
];

pub(super) fn identity() -> Value {
    json!({"id":ID,"provider":"Kokoro-82M","revision":"v1.0 / model-files-v1.1",
        "graph_sha256":FILES[0].2,"styles_sha256":FILES[1].2,"runtime":"onnxruntime 1.23.2 CPU"})
}

pub(super) fn validate(id: &str, text: &str) -> Result<()> {
    if id != ID {
        return Err(failure(
            "unsupported_model",
            "arguments.id",
            "Unknown speech model.",
            "Use kokoro-v1.",
        ));
    }
    if text.len() > 180
        || !text.bytes().any(|b| b.is_ascii_alphabetic())
        || !text
            .bytes()
            .all(|b| b.is_ascii_alphabetic() || b" '-.,!?".contains(&b))
    {
        return Err(failure("invalid_text","arguments.text","Expected short English text.",
            "Use up to 180 ASCII letters, spaces, apostrophes, hyphens and . , ! ? Spell out numbers."));
    }
    Ok(())
}

fn runtime_error() -> Value {
    failure("speech_runtime",PYTHON,"CPU speech runtime unavailable.",
        "Set an absolute trusted virtual environment Python path and install the pinned dependencies.")
}

struct Output {
    report: Value,
    samples: Vec<u8>,
    segments: Vec<Value>,
}

fn exchange(
    home: &Path,
    plan: &Plan,
    completed: &AtomicUsize,
    budget: &Budget,
    mut input: ChildStdin,
    output: ChildStdout,
) -> Result<Output> {
    let mut out = BufReader::new(output);
    input.write_all(b"?").map_err(|_| crashed())?;
    let free = capacity(line(&mut out)?)?;
    writeln!(input, "{}", json!(FILES.map(|f| f.1))).map_err(|_| crashed())?;
    let start = Instant::now();
    let mut verified = 0;
    for asset in FILES {
        preview::send_asset(home, &mut input, asset, budget)?;
        verified += 1;
    }
    budget.check()?;
    let verify_ms = start.elapsed().as_secs_f64() * 1000.0;
    // Only this final message authorizes parsing the two immutable byte strings.
    let instructions = if plan.scene {
        plan.settings.clone()
    } else {
        json!({"lines":[plan.settings]})
    };
    writeln!(input, "{instructions}").map_err(|_| crashed())?;
    drop(input);
    let mut result = plan.receive(&mut out, budget, completed)?;
    result.report["available_mib"] = free.into();
    result.report["verify_transfer_ms"] = verify_ms.into();
    result.report["verified_files"] = verified.into();
    Ok(result)
}

pub(super) fn run(
    home: &Path,
    projects: &[PathBuf],
    plan: Plan,
    completed: &AtomicUsize,
    cancel: Cancel,
    deadline: Instant,
) -> Result<Value> {
    let budget = Budget { cancel, deadline };
    budget.check()?;
    if std::env::var_os(EXCLUSIVE).as_deref() != Some(std::ffi::OsStr::new("1")) {
        return Err(failure("exclusive_required",EXCLUSIVE,"Speech preview requires exclusive local use.",
            "Stop Duck Ear and other heavy workloads, use one model home and set DUCK_ECHO_SPEECH_EXCLUSIVE=1."));
    }
    let _lease = worker::lease(home)?;
    let start = Instant::now();
    let runtime = preview::Runtime {
        python: PYTHON,
        adapter: concat!(
            include_str!("bootstrap.py"),
            "\n",
            include_str!("kokoro.py")
        ),
        unavailable: runtime_error,
    };
    let (pid, result) = preview::supervise(home, projects, &runtime, &budget, |input, output| {
        exchange(home, &plan, completed, &budget, input, output)
    })?;
    let mut reply = audio::publish(home, &result.samples, &plan.text, &budget)?;
    if plan.scene {
        reply["lines"] = result.segments.into();
        reply["completion_ms"] = (start.elapsed().as_secs_f64() * 1000.).into();
    }
    reply["model"] = identity();
    reply["settings"] = plan.settings;
    reply["review"] = super::review::reference(&reply);
    reply["worker"] = result.report;
    reply["released_pid"] = pid.into();
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::sha256_hex;
    use preview::transfer;
    use std::time::Duration;

    #[test]
    fn only_the_pinned_id_and_bounded_english_are_accepted() {
        validate(ID, "At seven forty-five, who's there?").unwrap();
        assert!(validate("a", "Hello.").is_err());
        for text in [
            "",
            "....",
            "wave.wav/other",
            "A\nB",
            "Hi: 123",
            &"x".repeat(181),
        ] {
            assert!(validate(ID, text).is_err());
        }
        for field in [
            "path",
            "voice",
            "seed",
            "executable",
            "url",
            "reference_audio",
            "fault",
        ] {
            let mut args = json!({"action":"speech_preview","id":ID,"text":"Hello."});
            args[field] = "anything".into();
            assert!(serde_json::from_value::<super::super::Request>(args).is_err());
        }
    }

    #[test]
    fn insufficient_and_unknown_memory_are_refused() {
        for free in [None, Some(0), Some(4095)] {
            assert_eq!(capacity(free).unwrap_err()["errors"][0]["code"], "capacity");
        }
        assert_eq!(capacity(Some(4096)).unwrap(), 4096);
    }

    #[test]
    fn transfer_detects_changes_short_reads_extra_bytes_and_cancellation() {
        let original = vec![42u8; 131073];
        let digest = sha256_hex(&original);
        let spec = ("data", original.len(), digest.as_str());
        let budget = Budget {
            cancel: Cancel::new(),
            deadline: Instant::now() + Duration::from_secs(5),
        };
        let mut received = Vec::new();
        transfer(&original[..], &mut received, spec, &budget).unwrap();
        assert_eq!(original, received);
        for size in [131072, 131073, 131074] {
            let mut changed = vec![42u8; size];
            if size == 131073 {
                changed[70000] ^= 1;
            }
            let err = transfer(&changed[..], &mut Vec::new(), spec, &budget).unwrap_err();
            assert_eq!(err["errors"][0]["code"], "integrity");
        }
        budget.cancel.cancel();
        let mut empty = Vec::new();
        assert!(transfer(&original[..], &mut empty, spec, &budget).is_err());
        assert!(empty.is_empty());
    }
}
