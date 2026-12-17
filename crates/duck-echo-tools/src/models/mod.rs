//! Offline model management for host processes, never the audio thread.
//! See docs/phase5-design.md for the trust boundary and session lifetime.
mod preview;
pub mod reference;
mod registry;
mod review;
mod song;
mod speech;
pub mod voice;
mod worker;
pub use worker::worker_entry;

use crate::ear_net::Cancel;
use registry::Manifest;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use worker::Worker;

type Result<T> = std::result::Result<T, Value>;

fn failure(code: &str, path: &str, message: &str, suggestion: &str) -> Value {
    json!({"ok":false,"errors":[{"code":code,"path":path,"message":message,"suggestion":suggestion}],"warnings":[]})
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    List {},
    Register {
        id: String,
    },
    Inspect {
        id: String,
    },
    Verify {
        id: String,
    },
    Load {
        id: String,
        timeout_ms: Option<u64>,
    },
    Switch {
        id: String,
        timeout_ms: Option<u64>,
    },
    Probe {
        id: String,
        fault: Option<Fault>,
        timeout_ms: Option<u64>,
    },
    SpeechPreview {
        id: String,
        text: String,
        timeout_ms: Option<u64>,
    },
    SpeechScene {
        id: String,
        scene: speech::Scene,
        timeout_ms: Option<u64>,
    },
    SongPreview {
        id: String,
        song: song::Request,
        #[serde(default)]
        plan_only: bool,
        timeout_ms: Option<u64>,
    },
    Review {
        review: Value,
        timeout_ms: Option<u64>,
    },
    Status {},
    Cancel {
        job: u64,
    },
    Unload {},
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Fault {
    Stall,
    Crash,
}

struct Job {
    number: u64,
    info: Value,
    cancel: Cancel,
    completed: Arc<AtomicUsize>,
    handle: JoinHandle<Result<(Option<Worker>, Value)>>,
}

/// One host owns its worker. The registry alone is shared between hosts.
pub struct Session {
    home: Result<PathBuf>,
    project_dirs: Vec<PathBuf>,
    active: Option<Worker>,
    pending: Option<Job>,
    sequence: u64,
}

impl Session {
    /// A model home is an explicit capability supplied at host launch.
    pub fn configured() -> bool {
        std::env::var_os(registry::HOME).is_some()
    }

    /// Pass the canonical project directory. Do not call on the frame thread.
    pub fn new(project: &Path, forge: Option<&Path>) -> Self {
        Self {
            home: registry::home(project, forge),
            project_dirs: std::iter::once(project)
                .chain(forge)
                .map(Path::to_owned)
                .collect(),
            active: None,
            pending: None,
            sequence: 0,
        }
    }

    /// Submit one model tool call. Check status until pending is false.
    pub fn call(&mut self, args: &Value) -> Value {
        let result = self.dispatch(args);
        self.response(args, result)
    }

    fn response(&self, args: &Value, result: Result<Value>) -> Value {
        let mut out = match result {
            Ok(mut v) => {
                v["ok"] = true.into();
                v
            }
            Err(v) => v,
        };
        if let Some(id) = args["id"]
            .as_str()
            .filter(|s| registry::check_id(s).is_ok())
        {
            out["id"] = id.into();
        }
        out["test_budget_mib"] = registry::budget();
        out["pending"] = self.pending.is_some().into();
        if let Some(job) = &self.pending {
            out["state"] = "pending".into();
            out["job"] = job.number.into();
            out["target"] = job.info.clone();
            if job.info.get("review").is_some() {
                out["stage"] = review::stage(job.completed.load(Ordering::Relaxed)).into();
            }
            if job.info.get("mode").is_some() {
                let n = job.completed.load(Ordering::Relaxed);
                out["stage"] = song::stage(n).into();
                out["completed_phrases"] = n.saturating_sub(3).min(6).into();
            }
            if job.info["reference"] == true {
                let phase = job.completed.load(Ordering::Relaxed);
                out["stage"] = reference::client::stage(phase).into();
                out["completed_lines"] = phase.saturating_sub(3).into();
            } else if job.info.get("line_count").is_some() {
                out["completed_lines"] = job.completed.load(Ordering::Relaxed).into();
            }
        } else if let Some(w) = &self.active {
            out["state"] = "loaded".into();
            out["worker_pid"] = w.pid().into();
            out["active"] = w.model.clone();
        } else {
            out["state"] = "unloaded".into();
        }
        out
    }

    fn dispatch(&mut self, args: &Value) -> Result<Value> {
        if let Some(field) = ["timeout_ms", "fault"]
            .iter()
            .find(|key| args.get(**key).is_some_and(Value::is_null))
        {
            return Err(failure(
                "invalid_argument",
                &format!("arguments.{field}"),
                "Null is not an option.",
                "Omit unused fields.",
            ));
        }
        if args.pointer("/song/score").is_some_and(Value::is_null) {
            return Err(failure(
                "invalid_score",
                "arguments.song.score",
                "Null is not a score.",
                "Omit the score or supply version 1.",
            ));
        }
        let request: Request = serde_json::from_value(args.clone()).map_err(|e| {
            failure(
                "invalid_argument",
                "arguments",
                &e.to_string(),
                "Use the fields for one model action only.",
            )
        })?;
        if let Some(job) = &self.pending {
            match request {
                Request::Status {} => return self.collect(false),
                Request::Cancel { job: number } if number == job.number => {
                    job.cancel.cancel();
                    return self.collect(true);
                }
                Request::Cancel { .. } => return Err(stale()),
                _ => {
                    return Err(failure(
                        "busy",
                        "job",
                        "A model job is pending or its result is unread.",
                        "Call status or cancel the pending job by number.",
                    ))
                }
            }
        }
        if self.active.as_mut().is_some_and(|w| !w.alive()) {
            let pid = self.active.take().unwrap().pid();
            let mut err = failure(
                "worker_crash",
                "worker",
                "Loaded worker stopped unexpectedly.",
                "Load the requested model again.",
            );
            err["exited_pid"] = pid.into();
            return Err(err);
        }
        let home = self.home.as_ref().map_err(Clone::clone)?;
        // In-memory controls must still work if the drive disappears.
        if !matches!(
            request,
            Request::Status {}
                | Request::Cancel { .. }
                | Request::Unload {}
                | Request::Probe { .. }
        ) {
            registry::regular(home, registry::HOME, true)?;
        }
        match request {
            Request::List {} => registry::list(home),
            Request::Register { id } => {
                let m = Manifest::open(home, &id, true)?;
                m.data(home)?;
                m.register(home)?;
                Ok(json!({"registered":true,"verified":true,"model":m.summary()}))
            }
            Request::Inspect { id } => {
                let m = Manifest::open(home, &id, false)?;
                Ok(json!({"manifest":m,"admissible":m.admit().is_ok()}))
            }
            Request::Verify { id } => {
                let m = Manifest::open(home, &id, false)?;
                m.data(home)?;
                Ok(json!({"verified":true,"model":m.summary(),"admissible":m.admit().is_ok()}))
            }
            Request::Status {} => Ok(json!({})),
            Request::Cancel { .. } => Err(stale()),
            Request::Unload {} => Ok(json!({"released_pid":self.release()?})),
            Request::SpeechPreview {
                id,
                text,
                timeout_ms,
            } => {
                let duration = timeout(timeout_ms.or(Some(30000)))?;
                self.speak(speech::Plan::single(&id, text)?, duration)
            }
            Request::SpeechScene {
                id,
                scene,
                timeout_ms,
            } => {
                let duration = timeout(timeout_ms.or(Some(30000)))?;
                self.speak(speech::Plan::scene(&id, scene)?, duration)
            }
            Request::Review { review, timeout_ms } => {
                if self.active.is_some() {
                    return Err(failure(
                        "busy",
                        "action",
                        "A model is still loaded.",
                        "Unload before reviewing.",
                    ));
                }
                let deadline = Instant::now() + timeout(timeout_ms.or(Some(30000)))?;
                let request = review::Request::parse(review)?;
                let home = home.clone();
                let projects = self.project_dirs.clone();
                self.submit(json!({"review":true}), move |cancel, progress| {
                    let budget = preview::Budget { cancel, deadline };
                    let report = review::run(&home, &projects, request, &progress, &budget)?;
                    Ok((None, json!({"report":report,"stage":"complete"})))
                })
            }
            Request::SongPreview {
                id,
                song,
                plan_only,
                timeout_ms,
            } => {
                let mut plan = song::Plan::new(&id, song, timeout_ms)?;
                plan.inspect = plan_only;
                if self.active.is_some() {
                    return Err(failure(
                        "busy",
                        "action",
                        "A test model is still loaded.",
                        "Unload it explicitly before a song preview.",
                    ));
                }
                let home = home.clone();
                let projects = self.project_dirs.clone();
                self.submit(plan.target(), move |cancel, progress| {
                    let reply = song::run(&home, &projects, plan, &progress, cancel)?;
                    Ok((None, reply))
                })
            }
            Request::Probe {
                id,
                fault,
                timeout_ms,
            } => {
                registry::check_id(&id)?;
                let deadline = Instant::now() + timeout(timeout_ms)?;
                if !self.active.as_ref().is_some_and(|w| w.model["id"] == id) {
                    return Err(failure(
                        "not_loaded",
                        "arguments.id",
                        "That model is not loaded in this session.",
                        "Load it first or switch explicitly.",
                    ));
                }
                let command = match fault {
                    None => b'p',
                    Some(Fault::Stall) => b's',
                    Some(Fault::Crash) => b'c',
                };
                let worker = self.active.take().unwrap();
                self.begin(worker, Some(command), deadline, None)
            }
            Request::Load { ref id, timeout_ms } | Request::Switch { ref id, timeout_ms } => {
                let duration = timeout(timeout_ms)?;
                if let Some(w) = &self.active {
                    if w.model["id"] == *id {
                        return Err(failure(
                            "already_loaded",
                            "arguments.id",
                            "Already loaded in this session.",
                            "Use probe or unload first to reload.",
                        ));
                    }
                    if matches!(request, Request::Load { .. }) {
                        return Err(failure(
                            "busy",
                            "arguments.id",
                            "Another model is loaded.",
                            "Use switch to explicitly replace it.",
                        ));
                    }
                } else if matches!(request, Request::Switch { .. }) {
                    return Err(failure(
                        "not_loaded",
                        "action",
                        "Nothing to switch from.",
                        "Use load first.",
                    ));
                }
                let home = home.clone();
                let model = Manifest::open(&home, id, false)?;
                model.admit()?;
                model.data(&home)?;
                let released = self.release()?;
                let end = Instant::now() + duration;
                let worker = Worker::start(&home, id, &model)?;
                self.begin(worker, None, end, released)
            }
        }
    }

    fn speak(&mut self, plan: speech::Plan, duration: Duration) -> Result<Value> {
        if self.active.is_some() {
            return Err(failure(
                "busy",
                "action",
                "A test model is still loaded.",
                "Unload it explicitly before a speech preview.",
            ));
        }
        let home = self.home.as_ref().map_err(Clone::clone)?.clone();
        let deadline = Instant::now() + duration;
        let projects = self.project_dirs.clone();
        let mut info = json!({"model":speech::identity()});
        if let Some(n) = plan.scene_len() {
            info["line_count"] = n.into();
        }
        self.submit(info, move |flag, progress| {
            let preview = speech::run(&home, &projects, plan, &progress, flag, deadline)?;
            Ok((None, preview))
        })
    }

    fn release(&mut self) -> Result<Option<u32>> {
        let Some(mut worker) = self.active.take() else {
            return Ok(None);
        };
        worker.stop()?;
        Ok(Some(worker.pid()))
    }

    fn begin(
        &mut self,
        worker: Worker,
        probe: Option<u8>,
        deadline: Instant,
        released: Option<u32>,
    ) -> Result<Value> {
        let info = json!({"model":worker.model,"worker_pid":worker.pid(),"released_pid":released});
        self.submit(info, move |flag, _| {
            let (worker, reply) = worker.wait(probe, flag, deadline)?;
            Ok((Some(worker), reply))
        })
    }

    fn submit(
        &mut self,
        info: Value,
        task: impl FnOnce(Cancel, Arc<AtomicUsize>) -> Result<(Option<Worker>, Value)> + Send + 'static,
    ) -> Result<Value> {
        let cancel = Cancel::new();
        let flag = cancel.clone();
        let completed = Arc::new(AtomicUsize::new(0));
        let progress = completed.clone();
        let handle = std::thread::Builder::new()
            .spawn(move || task(flag, progress))
            .map_err(|_| {
                failure(
                    "worker_unavailable",
                    "worker",
                    "Cannot start model supervisor.",
                    "Check thread and memory limits.",
                )
            })?;
        self.sequence += 1;
        self.pending = Some(Job {
            number: self.sequence,
            info,
            cancel,
            completed,
            handle,
        });
        Ok(json!({}))
    }

    fn collect(&mut self, wait: bool) -> Result<Value> {
        if !wait && !self.pending.as_ref().unwrap().handle.is_finished() {
            return Ok(json!({}));
        }
        let job = self.pending.take().unwrap();
        let result = job.handle.join().unwrap_or_else(|_| {
            Err(failure(
                "worker_crash",
                "worker",
                "Model supervisor stopped.",
                "Reload the model.",
            ))
        });
        let mut reply = match result {
            Ok((None, value)) => value,
            Ok((Some(mut worker), value)) => {
                if worker.alive() {
                    self.active = Some(worker);
                    value
                } else {
                    failure(
                        "worker_crash",
                        "worker",
                        "Worker exited before collection.",
                        "Reload the model.",
                    )
                }
            }
            Err(mut err) => {
                err["target"] = job.info.clone();
                err
            }
        };
        if job.info.get("mode").is_some() {
            let failed = reply["ok"] == false;
            reply["stage"] = if failed {
                song::stage(job.completed.load(Ordering::Relaxed))
            } else {
                "complete"
            }
            .into();
            reply["outcome"] = if !failed {
                "success"
            } else if reply["errors"][0]["code"] == "cancelled" {
                "cancelled"
            } else {
                "failed"
            }
            .into();
        }
        reply["job"] = job.number.into();
        if reply.get("released_pid").is_none() {
            reply["released_pid"] = job.info["released_pid"].clone();
        }
        if reply["ok"] == false {
            Err(reply)
        } else {
            Ok(reply)
        }
    }

    fn blocking(&mut self, args: &Value) -> Value {
        let mut reply = self.call(args);
        while reply["pending"] == true && reply["ok"] == true {
            std::thread::sleep(Duration::from_millis(1));
            reply = self.call(&json!({"action":"status"}));
        }
        reply
    }

    /// A CLI invocation can demonstrate a switch or probe with a fresh
    /// worker. No loaded state or authority over another host survives.
    pub fn one_shot(mut self, args: &Value, from: Option<&str>) -> Value {
        let mut first = None;
        let mut reply = if let Some(id) = from {
            let load = self.blocking(&json!({"action":"load","id":id}));
            if load["ok"] == true {
                first = Some(load);
                self.blocking(args)
            } else {
                load
            }
        } else {
            self.blocking(args)
        };
        if let Some(load) = first {
            reply["initial_load"] = load;
        }
        match self.release() {
            Ok(Some(pid)) => {
                reply["released_on_exit"] = pid.into();
                reply["state"] = "unloaded".into();
                let map = reply.as_object_mut().unwrap();
                if let Some(model) = map.remove("active") {
                    map.insert("model".into(), model);
                }
            }
            Err(error) => return error,
            Ok(None) => {}
        }
        reply["scope"] = "one_shot".into();
        reply
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(job) = self.pending.take() {
            job.cancel.cancel();
            let _ = job.handle.join();
        }
    }
}

fn stale() -> Value {
    failure(
        "stale_job",
        "arguments.job",
        "No matching job in this session.",
        "Check status for the current job number.",
    )
}

fn timeout(ms: Option<u64>) -> Result<Duration> {
    let ms = ms.unwrap_or(5000);
    if !(1..=30000).contains(&ms) {
        return Err(failure(
            "invalid_argument",
            "arguments.timeout_ms",
            "Deadline out of range.",
            "Use 1 to 30000 milliseconds.",
        ));
    }
    Ok(Duration::from_millis(ms))
}
