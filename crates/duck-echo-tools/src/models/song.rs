//! Optional private song preview. This operation never reads a recipe or writes a project.
use super::{failure, preview, worker, Result};
use crate::asset::sha256_hex;
use crate::ear_net::Cancel;
use preview::{crashed, Budget};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
mod audio;
mod publish;
mod score;

const ID: &str = "night-pop-v1";
const PYTHON: &str = "DUCK_ECHO_SONG_PYTHON";
const EXCLUSIVE: &str = "DUCK_ECHO_SONG_EXCLUSIVE";
const MAX_MS: u64 = 180000;
const BANK: &str = "36c6534e4e4ce15a110d35f0e47993dda58364e0";
const PINS: &str = include_str!("song/pins.json");
const ADAPTER: &str = concat!(
    include_str!("bootstrap.py"),
    "\n",
    include_str!("song/singer.py"),
    "\n",
    include_str!("song/band.py"),
    "\n",
    include_str!("song/worker.py")
);

#[derive(Deserialize, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Request {
    Vocal {
        description: String,
        duration_ms: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        score: Option<Value>,
        lyrics: String,
    },
    Instrumental {
        description: String,
        duration_ms: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        score: Option<Value>,
    },
}

pub(super) struct Plan {
    settings: Value,
    vocal: bool,
    frames: usize,
    pub deadline: Instant,
    score: Option<score::Score>,
    pub inspect: bool,
}

impl Plan {
    pub fn new(id: &str, song: Request, timeout: Option<u64>) -> Result<Self> {
        if id != ID {
            return Err(failure(
                "unsupported_model",
                "arguments.id",
                "Unknown song model.",
                "Use night-pop-v1.",
            ));
        }
        let ms = timeout.unwrap_or(MAX_MS);
        if !(1..=MAX_MS).contains(&ms) {
            return Err(failure(
                "invalid_argument",
                "arguments.timeout_ms",
                "Song deadline out of range.",
                "Use 1 to 180000 milliseconds.",
            ));
        }
        let (description, duration, lyrics, score) = match &song {
            Request::Vocal {
                description,
                duration_ms,
                lyrics,
                score,
            } => (description, *duration_ms, Some(lyrics), score),
            Request::Instrumental {
                description,
                duration_ms,
                score,
            } => (description, *duration_ms, None, score),
        };
        if !matches!(
            description.as_str(),
            "nocturnal synth pop with glass keys" | "nocturnal synth pop with soft keys"
        ) {
            return Err(failure(
                "invalid_argument",
                "arguments.song.description",
                "Unsupported arrangement.",
                "Use nocturnal synth pop with glass keys or nocturnal synth pop with soft keys.",
            ));
        }
        if !(30000..=35000).contains(&duration) || !duration.is_multiple_of(10) {
            return Err(failure(
                "invalid_argument",
                "arguments.song.duration_ms",
                "Invalid song length.",
                "Use 30000 to 35000 ms in 10 ms increments.",
            ));
        }
        if let Some(text) = lyrics {
            if text.len() > 360 || text.split('\n').count() != 6 {
                return Err(bad_lyrics(None));
            }
            for (i, line) in text.split('\n').enumerate() {
                if line.len() > 80
                    || !line.bytes().any(|b| b.is_ascii_alphabetic())
                    || !line
                        .bytes()
                        .all(|b| b.is_ascii_alphabetic() || b" ,!?'".contains(&b))
                    || line
                        .split(|c: char| !c.is_ascii_alphabetic() && c != '\'')
                        .filter(|s| !s.is_empty())
                        .count()
                        > 9
                    || line
                        .split(|c: char| c != '\'' && !c.is_ascii_alphabetic())
                        .any(|s| s.starts_with('\'') || s.ends_with('\'') || s.contains("''"))
                {
                    return Err(bad_lyrics(Some(i)));
                }
            }
        }
        Ok(Self {
            score: score.as_ref().map(score::Score::parse).transpose()?,
            inspect: false,
            settings: json!(song),
            vocal: lyrics.is_some(),
            frames: duration as usize * 441 / 10,
            deadline: Instant::now() + Duration::from_millis(ms),
        })
    }

    pub fn target(&self) -> Value {
        let mut model = json!({"id":ID,"provider":"Duck Echo Night Pop","revision":"1","runtime":"NumPy 2.2.6 CPU"});
        if self.vocal {
            model["singer"] = json!({"engine":"DiffSinger","bank":"Alemon","revision":"3.5",
                "commit":BANK,"vocoder":"PC-NSF-HiFiGAN","runtime":"ONNX Runtime 1.23.2 CPU",
                "pins_sha256":sha256_hex(PINS.as_bytes()),"license":"CC BY-NC-SA 4.0"});
        }
        json!({"model":model,"mode":self.settings["mode"]})
    }
}

fn bad_lyrics(line: Option<usize>) -> Value {
    let mut err=failure("invalid_lyrics","arguments.song.lyrics","Unsupported lyrics or meter.",
        "Use six English lines with 5 to 9 singable dictionary syllables each, up to 80 characters per line and 360 total. Use letters, spaces, internal apostrophes, commas, ! and ?.");
    if let Some(i) = line {
        err["line_index"] = i.into();
        err["errors"][0]["path"] = format!("arguments.song.lyrics.lines[{i}]").into();
    }
    err
}
fn unavailable() -> Value {
    failure(
        "song_runtime",
        PYTHON,
        "Local CPU song runtime unavailable.",
        "Check the absolute trusted Python path, pinned packages and available memory.",
    )
}

pub(super) fn stage(n: usize) -> &'static str {
    match n {
        0 => "preflight",
        1 => "verifying",
        2 => "loading",
        3..=9 => "generating",
        10 => "validating",
        _ => "publishing",
    }
}

#[derive(Deserialize)]
struct Pin<'a> {
    key: &'a str,
    file: &'a str,
    bytes: usize,
    sha256: &'a str,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Event {
    Load {
        loaded: usize,
        load_ms: f64,
    },
    Phrase {
        phrases: usize,
    },
    Audio {
        frames: usize,
        channels: u16,
        sample_rate: u32,
        generation_ms: f64,
        syllables: Vec<usize>,
    },
    Error {
        error: String,
    },
}

fn event(out: &mut impl BufRead) -> Result<Event> {
    match preview::line(out)? {
        Event::Error { error } => Err(match error.as_str() {
            "runtime" => unavailable(),
            "inference" => failure(
                "inference",
                "song",
                "The engine could not finish the song.",
                "Check available memory and the pinned runtime.",
            ),
            _ => crashed(),
        }),
        e => Ok(e),
    }
}

struct Output {
    samples: Vec<u8>,
    stems: Option<(Vec<u8>, Vec<u8>)>,
    report: Value,
}

fn receive(
    out: &mut impl BufRead,
    plan: &Plan,
    progress: &AtomicUsize,
    budget: &Budget,
) -> Result<Output> {
    let Event::Load { loaded, load_ms } = event(out)? else {
        return Err(crashed());
    };
    if loaded != if plan.vocal { 4 } else { 0 } || !(0.0..=MAX_MS as f64).contains(&load_ms) {
        return Err(crashed());
    }
    progress.store(3, Ordering::Relaxed);
    for index in 1..=6 {
        budget.check()?;
        if !matches!(event(out)?,Event::Phrase{phrases} if phrases==index) {
            return Err(crashed());
        }
        progress.store(3 + index, Ordering::Relaxed);
    }
    let Event::Audio {
        frames,
        channels,
        sample_rate,
        generation_ms,
        syllables,
    } = event(out)?
    else {
        return Err(crashed());
    };
    if frames != plan.frames
        || channels != 2
        || sample_rate != 44100
        || !(0.0..=MAX_MS as f64).contains(&generation_ms)
        || syllables.len() != if plan.vocal { 6 } else { 0 }
        || syllables.iter().any(|n| !(5..=9).contains(n))
    {
        return Err(crashed());
    }
    progress.store(10, Ordering::Relaxed);
    let mut samples = vec![0; frames * 8];
    out.read_exact(&mut samples).map_err(|_| crashed())?;
    let stems = if plan.score.is_some() {
        budget.check()?;
        let mut lead = vec![0; frames * 4];
        let mut backing = vec![0; frames * 8];
        out.read_exact(&mut lead)
            .and_then(|_| out.read_exact(&mut backing))
            .map_err(|_| crashed())?;
        Some((lead, backing))
    } else {
        None
    };
    if !out.fill_buf().map_err(|_| crashed())?.is_empty() {
        return Err(crashed());
    }
    Ok(Output {
        samples,
        stems,
        report: json!({"sessions":loaded,"load_ms":load_ms,"generation_ms":generation_ms,
        "syllables":syllables,"phrases":6}),
    })
}

struct Render<'a> {
    home: &'a Path,
    plan: &'a Plan,
    pins: &'a [Pin<'a>],
    resolution: &'a score::Resolution,
}

fn exchange(
    render: Render,
    progress: &AtomicUsize,
    budget: &Budget,
    mut input: ChildStdin,
    output: ChildStdout,
) -> Result<Output> {
    let Render {
        home,
        plan,
        pins,
        resolution,
    } = render;
    let mut out = BufReader::new(output);
    input.write_all(b"?").map_err(|_| crashed())?;
    let free = preview::capacity(preview::line(&mut out)?)?;
    let mut sizes = json!({});
    for p in pins.iter().filter(|p| p.key != "dictionary") {
        sizes[p.key] = p.bytes.into();
    }
    writeln!(input, "{sizes}").map_err(|_| crashed())?;
    let start = Instant::now();
    let bytes: usize = pins.iter().map(|p| p.bytes).sum();
    // JSON key order is also the wire order. The child gets no paths or package code.
    for key in sizes.as_object().unwrap().keys() {
        let pin = pins.iter().find(|p| p.key == key).ok_or_else(crashed)?;
        preview::send_asset(home, &mut input, (pin.file, pin.bytes, pin.sha256), budget)?;
    }
    budget.check()?;
    let ms = start.elapsed().as_secs_f64() * 1000.;
    progress.store(2, Ordering::Relaxed);
    let wire = json!({"duration_ms":plan.settings["duration_ms"],"description":plan.settings["description"],
        "vocal":plan.vocal,"stems":plan.score.is_some(),"lines":resolution.lines});
    writeln!(input, "{wire}").map_err(|_| crashed())?;
    drop(input);
    let mut result = receive(&mut out, plan, progress, budget)?;
    if plan.vocal
        && result.report["syllables"]
            != json!(resolution
                .lines
                .iter()
                .map(|l| l.notes.len())
                .collect::<Vec<_>>())
    {
        return Err(crashed());
    }
    result.report["available_mib"] = free.into();
    result.report["verified_files"] = pins.len().into();
    result.report["verified_bytes"] = bytes.into();
    result.report["verify_transfer_ms"] = ms.into();
    Ok(result)
}

pub(super) fn run(
    home: &Path,
    projects: &[PathBuf],
    plan: Plan,
    progress: &AtomicUsize,
    cancel: Cancel,
) -> Result<Value> {
    let start = Instant::now();
    let budget = Budget {
        cancel,
        deadline: plan.deadline,
    };
    budget.check()?;
    if std::env::var_os(EXCLUSIVE).as_deref() != Some(std::ffi::OsStr::new("1")) {
        return Err(failure("exclusive_required",EXCLUSIVE,"Song previews require exclusive local use.",
            "Stop Duck Ear and other model workloads, use one private home and set DUCK_ECHO_SONG_EXCLUSIVE=1."));
    }
    let _lease = worker::lease(home)?;
    progress.store(1, Ordering::Relaxed);
    let pins: Vec<Pin> = if plan.vocal {
        serde_json::from_str(PINS).map_err(|_| crashed())?
    } else {
        Vec::new()
    };
    let resolve_start = Instant::now();
    let resolution = score::resolve(home, &plan, &pins, &budget)?;
    let resolve_ms = resolve_start.elapsed().as_secs_f64() * 1000.;
    budget.check()?;
    let mut reply = json!({"model":plan.target()["model"],"mode":plan.settings["mode"],
        "intent":plan.settings,"score":resolution.score,"lines":resolution.lines,
        "grid":{"sample_rate":44100,"frames":plan.frames,"beats":52,"hop_frames":if plan.vocal{512}else{1},
        "octave_offset_semitones":if plan.vocal{0}else{12}},"plan_only":plan.inspect,"resolution_ms":resolve_ms});
    if plan.inspect {
        reply["completion_ms"] = (start.elapsed().as_secs_f64() * 1000.).into();
        return Ok(reply);
    }
    let runtime = preview::Runtime {
        python: PYTHON,
        adapter: ADAPTER,
        unavailable,
    };
    let (pid, mut result) =
        preview::supervise(home, projects, &runtime, &budget, |input, output| {
            exchange(
                Render {
                    home,
                    plan: &plan,
                    pins: &pins,
                    resolution: &resolution,
                },
                progress,
                &budget,
                input,
                output,
            )
        })?;
    budget.check()?;
    let (wav, facts) = audio::validate(&result.samples, plan.frames)?;
    progress.store(11, Ordering::Relaxed);
    let publish = Instant::now();
    let published = if let Some((lead, backing)) = result.stems {
        publish::set(
            home,
            &budget,
            (wav, facts),
            &lead,
            &backing,
            plan.frames,
            plan.vocal,
        )?
    } else {
        preview::publish(home, &wav, facts, &budget, "song-")?
    };
    reply
        .as_object_mut()
        .unwrap()
        .extend(published.as_object().unwrap().clone());
    result.report["publication_ms"] = (publish.elapsed().as_secs_f64() * 1000.).into();
    reply["completion_ms"] = (start.elapsed().as_secs_f64() * 1000.).into();
    reply["settings"] = json!({"bars":13,"beats_per_bar":4,"bpm":3120000./plan.settings["duration_ms"].as_f64().unwrap(),
        "lead":if plan.vocal{"singing"}else{"synth"},"keys":if plan.settings["description"].as_str().unwrap().contains("glass"){"glass"}else{"soft"},
        "cache_hit":false});
    reply["worker"] = result.report;
    reply["released_pid"] = pid.into();
    Ok(reply)
}

#[cfg(test)]
mod tests;
