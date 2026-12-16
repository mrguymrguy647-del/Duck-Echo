//! One preview per supervised child. The fixture registry stays independent.
mod audio;

use super::{failure, registry, worker, Result};
use crate::asset::Sha256;
use crate::ear_net::Cancel;
use serde_json::{json, Value};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

const ID: &str = "kokoro-v1";
const PYTHON: &str = "DUCK_ECHO_SPEECH_PYTHON";
const EXCLUSIVE: &str = "DUCK_ECHO_SPEECH_EXCLUSIVE";
const MIN_MIB: u64 = 4096;
const FILES: [(&str, usize, &str); 2] = [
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

struct Budget {
    cancel: Cancel,
    deadline: Instant,
}

impl Budget {
    fn check(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            Err(failure(
                "cancelled",
                "job",
                "Preview cancelled.",
                "Submit a new preview when ready.",
            ))
        } else if Instant::now() >= self.deadline {
            Err(failure(
                "timeout",
                "arguments.timeout_ms",
                "Preview deadline expired.",
                "Shorten the text or allow up to 30000 ms.",
            ))
        } else {
            Ok(())
        }
    }
}

fn capacity(mib: Option<u64>) -> Result<u64> {
    mib.filter(|&m| m >= MIN_MIB).ok_or_else(|| {
        let mut e = failure(
            "capacity",
            "ram_mib",
            "Available RAM unknown or below 4096 MiB.",
            "Close other heavy applications and check OS memory reporting and container limits.",
        );
        e["available_mib"] = json!(mib);
        e
    })
}

fn runtime_error() -> Value {
    failure("speech_runtime",PYTHON,"CPU speech runtime unavailable.",
        "Set an absolute trusted virtual environment Python path and install the pinned dependencies.")
}

fn crashed() -> Value {
    failure(
        "worker_crash",
        "worker",
        "Speech worker exited early or returned invalid data.",
        "Check the isolated runtime, memory and installed versions.",
    )
}

// Child is held until exit even on deadline, pipe failure or thread setup error.
struct Process {
    child: Child,
    #[cfg(windows)]
    _job: duck_echo_ear::WindowsJob,
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Process {
    fn start(home: &Path, projects: &[PathBuf]) -> Result<Self> {
        let python = std::env::var_os(PYTHON)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file())
            .ok_or_else(runtime_error)?;
        let dir = python
            .parent()
            .ok_or_else(runtime_error)?
            .canonicalize()
            .map_err(|_| runtime_error())?;
        let executable = python.canonicalize().map_err(|_| runtime_error())?;
        for root in std::iter::once(home).chain(projects.iter().map(PathBuf::as_path)) {
            let root = root.canonicalize().map_err(|_| runtime_error())?;
            if dir.starts_with(&root) || executable.starts_with(&root) {
                return Err(runtime_error());
            }
        }
        let mut command = Command::new(&python);
        command
            .current_dir(dir)
            .env_clear()
            .env("OPENBLAS_NUM_THREADS", "1")
            .env("OMP_NUM_THREADS", "1")
            .args(["-I", "-B", "-c", include_str!("kokoro.py")])
            .arg(std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        let job = {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
            if let Some(root) = std::env::var_os("SystemRoot") {
                command.env("SystemRoot", root);
            }
            duck_echo_ear::WindowsJob::new().map_err(|_| runtime_error())?
        };
        let child = command.spawn().map_err(|_| runtime_error())?;
        let process = Self {
            child,
            #[cfg(windows)]
            _job: job,
        };
        #[cfg(windows)]
        process
            ._job
            .assign(&process.child)
            .map_err(|_| runtime_error())?;
        Ok(process)
    }
}

fn line<T: serde::de::DeserializeOwned>(out: &mut impl BufRead) -> Result<T> {
    let mut buf = Vec::new();
    out.take(1024)
        .read_until(b'\n', &mut buf)
        .map_err(|_| crashed())?;
    if !buf.ends_with(b"\n") {
        return Err(crashed());
    }
    serde_json::from_slice(&buf).map_err(|_| crashed())
}

fn damaged(name: &str) -> Value {
    failure(
        "integrity",
        name,
        "Speech file does not match the pinned size or SHA-256.",
        "Restore the exact model-files-v1.1 asset from a trusted source.",
    )
}

// Hash the very chunks sent down the pipe. Never reopen by name after checking.
fn transfer(
    mut file: impl Read,
    input: &mut impl Write,
    asset: (&str, usize, &str),
    budget: &Budget,
) -> Result<()> {
    let (name, mut left, digest) = asset;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 65536];
    while left > 0 {
        budget.check()?;
        let n = left.min(buf.len());
        file.read_exact(&mut buf[..n]).map_err(|_| damaged(name))?;
        hash.update(&buf[..n]);
        input.write_all(&buf[..n]).map_err(|_| crashed())?;
        left -= n;
    }
    if file.read(&mut buf[..1]).ok() != Some(0) || hash.finish() != digest {
        return Err(damaged(name));
    }
    Ok(())
}

struct Output {
    report: Value,
    samples: Vec<u8>,
}

fn exchange(
    home: &Path,
    recipe: &Value,
    budget: &Budget,
    mut input: ChildStdin,
    output: ChildStdout,
) -> Result<Output> {
    let mut out = BufReader::new(output);
    input.write_all(b"?").map_err(|_| crashed())?;
    let free = capacity(line(&mut out)?)?;
    writeln!(input, "{}", json!(FILES.map(|f| f.1))).map_err(|_| crashed())?;
    let start = Instant::now();
    for asset in FILES {
        let path = home.join(asset.0);
        registry::regular(&path, asset.0, false)?;
        let file = File::open(path).map_err(|_| damaged(asset.0))?;
        if file.metadata().map_err(|_| damaged(asset.0))?.len() != asset.1 as u64 {
            return Err(damaged(asset.0));
        }
        transfer(file, &mut input, asset, budget)?;
    }
    budget.check()?;
    let verify_ms = start.elapsed().as_secs_f64() * 1000.0;
    // Only this final message authorizes parsing the two immutable byte strings.
    writeln!(input, "{recipe}").map_err(|_| crashed())?;
    drop(input);
    let mut report: Value = line(&mut out)?;
    if let Some(error) = report.get("error") {
        return Err(match error.as_str() {
            Some("runtime") => runtime_error(),
            Some("pronunciation") => failure(
                "pronunciation",
                "arguments.text",
                "Unsupported pronunciation or more than 240 tokens.",
                "Try shorter, plain English words.",
            ),
            Some(stage @ ("load" | "inference" | "style")) => failure(
                "inference",
                stage,
                "Kokoro could not complete the preview.",
                "Check CPU runtime and memory or shorten the text.",
            ),
            _ => crashed(),
        });
    }
    let frames = report["frames"]
        .as_u64()
        .filter(|n| (1..=720000).contains(n))
        .ok_or_else(crashed)?;
    // The pinned export uses 40 duration ticks per second at 24 kHz.
    if report["duration_ticks"]
        .as_u64()
        .and_then(|ticks| ticks.checked_mul(600))
        != Some(frames)
    {
        return Err(crashed());
    }
    let mut samples = Vec::new();
    out.take(frames * 4 + 1)
        .read_to_end(&mut samples)
        .map_err(|_| crashed())?;
    if samples.len() as u64 != frames * 4 {
        return Err(crashed());
    }
    report["available_mib"] = free.into();
    report["verify_transfer_ms"] = verify_ms.into();
    Ok(Output { report, samples })
}

pub(super) fn run(
    home: &Path,
    projects: &[PathBuf],
    text: &str,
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
    let recipe = json!({"text":text,"speed":0.96,"blend":{"af_heart":0.52,"af_bella":0.31,"af_sarah":0.17},"seed":null});
    let mut process = Process::start(home, projects)?;
    let pid = process.child.id();
    let input = process.child.stdin.take().expect("piped");
    let output = process.child.stdout.take().expect("piped");
    // Never supervise deadlines on the thread doing blocking pipe I/O.
    let result = std::thread::scope(|scope| {
        let io = std::thread::Builder::new()
            .spawn_scoped(scope, || exchange(home, &recipe, &budget, input, output))
            .map_err(|_| runtime_error())?;
        loop {
            if let Err(err) = budget.check() {
                drop(process);
                return Err(err);
            }
            if io.is_finished() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let received = io.join().map_err(|_| crashed())??;
        loop {
            budget.check()?;
            if let Some(exit) = process.child.try_wait().map_err(|_| crashed())? {
                return if exit.success() {
                    Ok(received)
                } else {
                    Err(crashed())
                };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    })?;
    let mut reply = audio::publish(home, &result.samples, text, &budget)?;
    reply["model"] = identity();
    reply["settings"] = recipe;
    reply["worker"] = result.report;
    reply["released_pid"] = pid.into();
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::sha256_hex;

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
