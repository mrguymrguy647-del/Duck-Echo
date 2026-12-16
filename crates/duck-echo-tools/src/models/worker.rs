//! The built-in test provider. The host never interprets a model as code.
use super::registry::{self, Manifest};
use super::{failure, Result};
use crate::asset::sha256_hex;
use crate::ear_net::Cancel;
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const FLAG: &str = "--duck-test-worker-v1";

pub(super) fn lease(home: &Path) -> Result<File> {
    let path = home.join("worker.lock");
    let fail = || {
        failure(
            "lock_error",
            "worker.lock",
            "Model lease unavailable.",
            "Check local permissions and lock support. Do not remove live locks.",
        )
    };
    let file = match File::create_new(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            registry::regular(&path, "worker.lock", false)?;
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .map_err(|_| fail())?
        }
        Err(_) => return Err(fail()),
    };
    match fs4::FileExt::try_lock(&file) {
        Ok(()) => Ok(file),
        Err(fs4::TryLockError::WouldBlock) => Err(failure(
            "busy",
            "worker.lock",
            "Another worker holds this model home.",
            "Wait for its owner to unload.",
        )),
        Err(_) => Err(fail()),
    }
}

fn serve(id: &str, expected: &str) -> Result<()> {
    let home = Path::new(".");
    let _lease = lease(home)?;
    let model = Manifest::open(home, id, false)?;
    if model.fingerprint() != expected {
        return Err(failure(
            "record_changed",
            "manifest",
            "Registry changed during load.",
            "Inspect and verify the registration.",
        ));
    }
    model.admit()?;
    let bytes = model.data(home)?;
    // Never wait on anything other than the pipe after loading. Even a
    // simulated lost reply must still honor EOF when the owner disappears.
    println!("{}", json!({"ready":true,"bytes":bytes.len()}));
    let mut input = std::io::stdin().lock();
    let mut command = [0];
    while input.read_exact(&mut command).is_ok() {
        match command[0] {
            b'p' => println!("{}", json!({"probe_sha256":sha256_hex(&bytes)})),
            b'c' => std::process::exit(31),
            b's' => continue,
            _ => break,
        }
    }
    Ok(())
}

/// Both trusted binaries recognize this private entry point before parsing
/// normal options. No path or command is taken from the request.
pub fn worker_entry() -> Option<ExitCode> {
    if std::env::args_os().nth(1)?.to_str()? != FLAG {
        return None;
    }
    let mut args = std::env::args().skip(2);
    let (Some(id), Some(expected)) = (args.next(), args.next()) else {
        return Some(ExitCode::FAILURE);
    };
    Some(match serve(&id, &expected) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("{error}");
            ExitCode::FAILURE
        }
    })
}

pub(super) struct Worker {
    child: Child,
    replies: Receiver<Value>,
    pub model: Value,
}

fn crashed() -> Value {
    failure(
        "worker_crash",
        "worker",
        "Test worker exited or sent a broken reply.",
        "Check status and reload the verified model.",
    )
}

impl Worker {
    pub fn start(home: &Path, id: &str, model: &Manifest) -> Result<Self> {
        let missing = || {
            failure(
                "worker_unavailable",
                "worker",
                "Cannot start the built-in worker.",
                "Check the Duck Echo installation, permissions and process limits.",
            )
        };
        let mut cmd = Command::new(std::env::current_exe().map_err(|_| missing())?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd
            .arg(FLAG)
            .arg(id)
            .arg(model.fingerprint())
            .current_dir(home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| missing())?;
        let mut output = BufReader::new(child.stdout.take().expect("piped"));
        let (tx, replies) = mpsc::sync_channel(1);
        let worker = Self {
            child,
            replies,
            model: model.summary(),
        };
        std::thread::Builder::new()
            .spawn(move || {
                use std::io::BufRead;
                loop {
                    let mut line = Vec::new();
                    if output
                        .by_ref()
                        .take(4096)
                        .read_until(b'\n', &mut line)
                        .is_err()
                        || !line.ends_with(b"\n")
                    {
                        break;
                    }
                    let Ok(reply) = serde_json::from_slice(&line) else {
                        break;
                    };
                    if tx.send(reply).is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| missing())?;
        Ok(worker)
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn wait(
        self,
        probe: Option<u8>,
        cancel: Cancel,
        deadline: Instant,
    ) -> Result<(Self, Value)> {
        let mut worker = self;
        if let Some(command) = probe {
            // One byte, sent only when ready with no other request pending.
            worker
                .child
                .stdin
                .as_mut()
                .expect("piped")
                .write_all(&[command])
                .map_err(|_| crashed())?;
        }
        loop {
            if cancel.is_cancelled() {
                return Err(failure(
                    "cancelled",
                    "job",
                    "Model job cancelled. Worker released.",
                    "Load again when needed.",
                ));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(failure(
                    "timeout",
                    "timeout_ms",
                    "Worker deadline expired. Worker released.",
                    "Reload and check the deadline.",
                ));
            }
            match worker
                .replies
                .recv_timeout(remaining.min(Duration::from_millis(10)))
            {
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err(crashed()),
                Ok(reply) if reply["ok"] == false => return Err(reply),
                Ok(reply) => {
                    let valid = if probe.is_some() {
                        reply["probe_sha256"]
                            .as_str()
                            .is_some_and(|s| s.len() == 64)
                    } else {
                        reply["ready"] == true
                    };
                    if !valid || !worker.alive() {
                        return Err(crashed());
                    }
                    return Ok((worker, reply));
                }
            }
        }
    }

    pub fn stop(&mut self) -> Result<()> {
        self.child.stdin.take();
        let _ = self.child.kill();
        self.child.wait().map_err(|_| {
            failure(
                "shutdown_failed",
                "worker",
                "Worker exit could not be confirmed.",
                "Check the worker before loading another model.",
            )
        })?;
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
