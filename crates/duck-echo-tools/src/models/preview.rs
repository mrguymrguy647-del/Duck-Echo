//! Bounded, one-shot CPU workers for private previews. No project or callback access.
use super::{failure, registry, Result};
use crate::asset::Sha256;
use crate::ear_net::Cancel;
use serde_json::{json, Value};
use std::fs::File;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

const MIN_MIB: u64 = 4096;
pub(super) struct Runtime {
    pub python: &'static str,
    pub adapter: &'static str,
    pub unavailable: fn() -> Value,
}

pub(super) struct Budget {
    pub(super) cancel: Cancel,
    pub(super) deadline: Instant,
}

impl Budget {
    pub(super) fn check(&self) -> Result<()> {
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
                "Retry with a longer deadline within the operation limit.",
            ))
        } else {
            Ok(())
        }
    }
}

pub(super) fn capacity(mib: Option<u64>) -> Result<u64> {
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

pub(super) fn crashed() -> Value {
    failure(
        "worker_crash",
        "worker",
        "Preview worker exited early or returned invalid data.",
        "Check the isolated runtime, memory and installed versions.",
    )
}

// Child is held until exit even on deadline, pipe failure or thread setup error.
struct Process {
    child: Child,
    group: bool,
    #[cfg(windows)]
    _job: duck_echo_ear::WindowsJob,
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.group {
            #[cfg(unix)]
            let _ = Command::new("/bin/kill")
                .args(["-KILL", "--", &format!("-{}", self.child.id())])
                .env_clear()
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            #[cfg(windows)]
            self._job.stop_all();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Process {
    fn start(home: &Path, projects: &[PathBuf], runtime: &Runtime) -> Result<Self> {
        let runtime_error = runtime.unavailable;
        let python = std::env::var_os(runtime.python)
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
        let group = runtime.python == "DUCK_ECHO_CLONE_PYTHON";
        if group {
            // Verify the deployment before enabling any site packages or .pth hooks.
            command.arg("-S");
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                command.process_group(0);
            }
        }
        command
            .current_dir(dir)
            .env_clear()
            .env("OPENBLAS_NUM_THREADS", "1")
            .env("OMP_NUM_THREADS", "1")
            .args(["-I", "-B", "-c", runtime.adapter])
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
            group,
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

pub(super) fn line<T: serde::de::DeserializeOwned>(out: &mut impl BufRead) -> Result<T> {
    let mut buf = Vec::new();
    out.take(1024)
        .read_until(b'\n', &mut buf)
        .map_err(|_| crashed())?;
    if !buf.ends_with(b"\n") {
        return Err(crashed());
    }
    serde_json::from_slice(&buf).map_err(|_| crashed())
}

pub(super) fn damaged(name: &str) -> Value {
    failure(
        "integrity",
        name,
        "Model file does not match the pinned size or SHA-256.",
        "Restore the exact pinned file from a trusted source.",
    )
}

// Hash the very chunks sent down the pipe. Never reopen by name after checking.
pub(super) fn transfer(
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

pub(super) fn send_asset(
    home: &Path,
    input: &mut impl Write,
    asset: (&str, usize, &str),
    budget: &Budget,
) -> Result<()> {
    budget.check()?;
    let path = home.join(asset.0);
    registry::regular(&path, asset.0, false)?;
    let file = File::open(path).map_err(|_| damaged(asset.0))?;
    if file.metadata().map_err(|_| damaged(asset.0))?.len() != asset.1 as u64 {
        return Err(damaged(asset.0));
    }
    transfer(file, input, asset, budget)
}

/// Caller holds the model-home lease until the validated file has been published.
pub(super) fn supervise<T: Send>(
    home: &Path,
    projects: &[PathBuf],
    runtime: &Runtime,
    budget: &Budget,
    exchange: impl FnOnce(ChildStdin, ChildStdout) -> Result<T> + Send,
) -> Result<(u32, T)> {
    supervise_while(home, projects, runtime, budget, || Ok(()), exchange)
}

pub(super) fn supervise_while<T: Send>(
    home: &Path,
    projects: &[PathBuf],
    runtime: &Runtime,
    budget: &Budget,
    mut active: impl FnMut() -> Result<()>,
    exchange: impl FnOnce(ChildStdin, ChildStdout) -> Result<T> + Send,
) -> Result<(u32, T)> {
    let mut process = Process::start(home, projects, runtime)?;
    let pid = process.child.id();
    let input = process.child.stdin.take().expect("piped");
    let output = process.child.stdout.take().expect("piped");
    // Never supervise deadlines on the thread doing blocking pipe I/O.
    let result = std::thread::scope(|scope| {
        let io = std::thread::Builder::new()
            .spawn_scoped(scope, || exchange(input, output))
            .map_err(|_| (runtime.unavailable)())?;
        loop {
            if let Err(err) = budget.check().and_then(|_| active()) {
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
            active()?;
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
    Ok((pid, result))
}

pub(super) fn publish(
    home: &Path,
    wav: &[u8],
    mut facts: Value,
    budget: &Budget,
    prefix: &str,
) -> Result<Value> {
    let io = || {
        failure(
            "preview_io",
            "audio",
            "Cannot publish the complete preview.",
            "Check space, permissions and same-directory no-replace support in the model home.",
        )
    };
    budget.check()?;
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| io())?;
    let name = format!("preview-{:032x}.wav", u128::from_ne_bytes(random));
    let mut stage = tempfile::Builder::new()
        .prefix(prefix)
        .suffix(".tmp")
        .tempfile_in(home)
        .map_err(|_| io())?;
    stage
        .write_all(wav)
        .and_then(|_| stage.as_file().sync_all())
        .map_err(|_| io())?;
    budget.check()?;
    stage
        .persist_noclobber(home.join(&name))
        .map_err(|_| io())?;
    facts["file"] = name.into();
    facts["directory"] = "DUCK_ECHO_MODEL_HOME".into();
    Ok(json!({"preview":facts}))
}
