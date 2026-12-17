//! One scoped audition API. Human authorization never passes through this parser.
use super::*;
use crate::ear_net::Cancel;
use crate::models::Session;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

/// The host must explicitly opt agents into this additional capability.
pub fn configured() -> bool {
    std::env::var_os(HOME).is_some()
        && std::env::var_os("DUCK_ECHO_CLONE_AGENT").as_deref() == Some(std::ffi::OsStr::new("1"))
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Client {
    List {},
    Get {
        pin: Pin,
    },
    Speak {
        pin: Pin,
        purpose: Purpose,
        lines: Vec<Line>,
        #[serde(default)]
        transcript_assisted: bool,
    },
    Status {},
    Cancel {
        job: u64,
    },
}

pub(super) struct Job {
    pub pin: Pin,
    pub purpose: Purpose,
    pub lines: Vec<Line>,
    pub project: String,
    pub local: bool,
    pub transcript_assisted: bool,
}
impl Job {
    pub fn validate(&self) -> Result<()> {
        if self.lines.is_empty()
            || self.lines.len() > 6
            || self.lines.iter().map(|l| l.text.len()).sum::<usize>() > 480
        {
            return Err(err(
                "invalid_line",
                "lines",
                "Use 1 to 6 English lines, 480 characters total.",
            ));
        }
        for (i, line) in self.lines.iter().enumerate() {
            if !words(&line.text, 240) {
                return Err(err("invalid_line",&format!("lines[{i}].text"),"Use up to 240 English characters with simple punctuation. Choose direction separately."));
            }
        }
        Ok(())
    }
}

/// A small readout shared with the Studio storage thread.
#[derive(Default, Clone)]
pub struct Progress {
    phase: Arc<AtomicUsize>,
    cancel: Cancel,
}
impl Progress {
    /// Request cancellation without waiting on file or model work.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
    /// A short phase or a completed-line count.
    pub fn label(&self) -> String {
        stage(self.phase.load(Ordering::Relaxed))
    }
}
pub(crate) fn stage(phase: usize) -> String {
    match phase {
        0 => "Checking access".into(),
        1 => "Verifying deployment".into(),
        2 => "Loading VoxCPM2".into(),
        3 => "Generating speech".into(),
        n => format!("{} lines generated", n - 3),
    }
}
fn encode(args: &Value) -> Result<Vec<u8>> {
    let raw = serde_json::to_vec(args).map_err(|_| invalid())?;
    if raw.len() > 8192 {
        return Err(invalid());
    }
    Ok(raw)
}

/// Operator-only library controls for Studio. Never dispatch this through MCP.
pub fn local(root: &Root, args: &Value) -> Value {
    let run = || admin(root, &home(root)?, parse(&encode(args)?)?);
    run().unwrap_or_else(|e| e)
}

/// Read and decode on the storage thread. Only available to the local operator.
/// The review token binds consent to the exact canonical audio previewed.
pub fn audition(root: &Root, source: &Value) -> Result<(u32, Vec<f32>, Value)> {
    let h = home(root)?;
    let store = Store(&h);
    let (bytes, rate, info) = if let Some(path) = source["wav"].as_str() {
        let path = Path::new(path);
        let orig = read_source(root, &h, path)?;
        let (pcm, rate, frames) = wav::check(&orig, true)?;
        let mut info = wav::describe(&orig, &pcm, rate, frames);
        info["reviewed"] = sha256_hex(&pcm).into();
        (pcm, rate, info)
    } else if let Some(take) = source["take"].as_str() {
        if !take.strip_prefix("synthetic-").is_some_and(id_valid) {
            return Err(invalid());
        }
        let i = source["index"]
            .as_u64()
            .filter(|i| *i < 6)
            .ok_or_else(invalid)?;
        let dir = h.join(take);
        let receipt: Value =
            serde_json::from_slice(&read_limited(&dir.join("receipt.json"), 16384)?)
                .map_err(|_| integrity())?;
        let data = read_limited(&dir.join(format!("line-{i}.wav")), 6 * 1024 * 1024)?;
        if receipt["lines"][i as usize]["sha256"] != sha256_hex(&data) {
            return Err(integrity());
        }
        let (pcm, rate, _) = wav::check(&data, false)?;
        (pcm, rate, Value::Null)
    } else {
        let pin: Pin = serde_json::from_value(source["pin"].clone()).map_err(|_| invalid())?;
        let _guard = store.gate()?;
        let (p, path) = store.verify(&pin)?;
        let data = read_limited(&path, LIMIT)?;
        if sha256_hex(&data) != p.sha256 {
            return Err(integrity());
        }
        (data, p.rate, Value::Null)
    };
    let samples = bytes[44..]
        .chunks_exact(2)
        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.)
        .collect();
    Ok((rate, samples, info))
}

impl Session {
    /// Only this scoped entry point is exposed to the agent transport.
    pub fn reference(&mut self, root: &Root, args: &Value) -> Value {
        self.reference_request(root, args, false)
    }
    fn reference_request(&mut self, root: &Root, args: &Value, local: bool) -> Value {
        let run = |session: &mut Session| -> Result<Value> {
            let cmd: Client = parse(&encode(args)?)?;
            if !local && !configured() {
                return Err(unavailable());
            }
            if let Client::Status {} | Client::Cancel { .. } = cmd {
                let Some(job) = session
                    .pending
                    .as_ref()
                    .filter(|j| j.info["reference"] == true)
                else {
                    return match cmd {
                        Client::Status {} => Ok(json!({})),
                        _ => Err(super::super::stale()),
                    };
                };
                let wait = if let Client::Cancel { job: number } = cmd {
                    if job.number != number {
                        return Err(super::super::stale());
                    }
                    job.cancel.cancel();
                    true
                } else {
                    false
                };
                return session.collect(wait);
            }
            if session.pending.is_some() {
                return Err(err(
                    "busy",
                    "job",
                    "Collect the outstanding model result first.",
                ));
            }
            let h = home(root)?;
            let s = Store(&h);
            let project = key(root.dir())?;
            match cmd {
                Client::List {} => s.list(&project, local),
                Client::Get { pin } => s.get(&pin, &project, local),
                Client::Speak {
                    pin,
                    purpose,
                    lines,
                    transcript_assisted,
                } => {
                    if session.active.is_some() {
                        return Err(err("busy", "job", "Unload the current model first."));
                    }
                    let plan = Job {
                        pin,
                        purpose,
                        lines,
                        project,
                        local,
                        transcript_assisted,
                    };
                    plan.validate()?;
                    s.get(&plan.pin, &plan.project, local)?;
                    let dirs = session.project_dirs.clone();
                    session.submit(json!({"reference":true,"provider":"voxcpm2","line_count":plan.lines.len()}),move |cancel,progress|{
                        let store=Store(&h);
                        let (record,path)=store.authorize(&plan.pin,&plan.project,plan.purpose,plan.local)?;
                        if plan.transcript_assisted&&record.exact_transcript.is_none(){
                            return Err(err("no_transcript","transcript_assisted","Use the reference alone. Only an exact operator-supplied transcript enables this mode."));
                        }
                        let _lease=super::super::worker::lease(store.0)?;
                        let output=worker::generate(&store,&record,&path,&plan,&dirs,&cancel,&progress)?;
                        let result=store.finish(&plan,&record,output,&cancel)?;
                        Ok((None,result))
                    })
                }
                _ => unreachable!(),
            }
        };
        let result = run(self);
        self.response(&Value::Null, result)
    }
}
/// One-shot scoped CLI or Studio request. Pass progress only from the trusted
/// Studio operator. The agent CLI always enforces explicit agent grants.
pub fn execute(root: &Root, input: &[u8], progress: Option<&Progress>) -> Value {
    let Ok(args) = parse::<Value>(input) else {
        return invalid();
    };
    let mut session = Session::new(root.dir(), root.duck_forge().map(|f| f.dir()));
    let mut reply = session.reference_request(root, &args, progress.is_some());
    while reply["pending"] == true && reply["ok"] == true {
        if let Some(job) = session.pending.as_ref() {
            if let Some(p) = progress {
                p.phase
                    .store(job.completed.load(Ordering::Relaxed), Ordering::Relaxed);
                if p.cancel.is_cancelled() {
                    job.cancel.cancel();
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        reply = session.reference_request(root, &json!({"action":"status"}), progress.is_some());
    }
    reply
}
