//! Read-only, bounded checks of completed private previews. See docs/preview-review.md.
mod notes;
mod optional;
mod signal;
mod source;
mod words;

use super::{
    failure,
    preview::{self, Budget},
    registry, song, speech, worker, Result,
};
use crate::asset::sha256_hex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

fn digest(value: &Value) -> String {
    sha256_hex(value.to_string().as_bytes())
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn bad(path: &str) -> Value {
    failure(
        "invalid_reference",
        &format!("arguments.review.{path}"),
        "Invalid or inconsistent preview reference.",
        "Copy the unmodified terminal review object. Compare pitches only on the same score grid.",
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    file: String,
    sha256: String,
    speech: Option<Receipt>,
    legacy_plan: Option<Value>,
    comparison: Option<Value>,
    #[serde(default)]
    asr: bool,
    #[serde(default)]
    ear: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    binding: String,
    lines: Vec<Line>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Line {
    text: String,
    start_frame: usize,
    end_frame: usize,
    pause_after_ms: u32,
    wav_sha256: String,
}

impl Request {
    pub fn parse(value: Value) -> Result<Self> {
        if value.to_string().len() > 32768
            || value
                .as_object()
                .is_none_or(|o| o.values().any(Value::is_null))
        {
            return Err(bad("request"));
        }
        let r: Self = serde_json::from_value(value).map_err(|_| bad("request"))?;
        if !hex(&r.sha256, 64) {
            return Err(bad("sha256"));
        }
        Ok(r)
    }
}

// Include integer frames only. Floating point serialization of timing errors
// or timings copied through a JSON client must never change the binding.
pub(super) fn song_plan(reply: &Value) -> Value {
    let mut targets = Vec::new();
    for line in reply["lines"].as_array().unwrap() {
        for n in line["notes"].as_array().unwrap() {
            targets.push(json!({"start_frame":n["start_frame"],"end_frame":n["end_frame"],
                "onset_frame":n["onset_frame"],"vowel_end_frame":n["vowel_end_frame"],"word":n["word"]}));
        }
    }
    json!({"score":reply["score"],"targets":targets,"offset":reply["grid"]["octave_offset_semitones"]})
}

pub(super) fn reference(reply: &Value) -> Value {
    if let Some(marker) = reply.get("manifest") {
        return marker.clone();
    }
    let p = &reply["preview"];
    let mut r = json!({"file":p["file"],"sha256":p["sha256"]});
    if p["sample_rate"] == 24000 {
        let lines = if let Some(lines) = reply["lines"].as_array() {
            lines.iter().map(|line|json!({"text":line["settings"]["text"],"start_frame":line["start_frame"],
                "end_frame":line["end_frame"],"pause_after_ms":line["settings"]["pause_after_ms"],"wav_sha256":line["wav_sha256"]})).collect::<Vec<_>>()
        } else {
            vec![
                json!({"text":reply["settings"]["text"],"start_frame":0,"end_frame":p["frames"],"pause_after_ms":0,"wav_sha256":p["sha256"]}),
            ]
        };
        r["speech"] =
            json!({"lines":lines,"binding":digest(&json!([r["file"],r["sha256"],lines]))});
    }
    r
}

pub(super) fn stage(n: usize) -> &'static str {
    [
        "opening",
        "integrity",
        "timing",
        "asr",
        "ear",
        "summarizing",
    ][n.min(5)]
}

fn interval(a: usize, b: usize, rate: usize) -> Value {
    json!({"frames":[a,b],"seconds":[a as f64/rate as f64,b as f64/rate as f64]})
}

// Keep a bounded, ranked index into the detailed evidence. Long runs get
// a short audition around the first offending sample.
struct Guide {
    rate: usize,
    frames: usize,
    regions: Vec<(usize, Value)>,
}
impl Guide {
    const WARNING: usize = 100;

    fn add(&mut self, priority: usize, role: &str, reason: &str, a: usize, b: usize, action: &str) {
        let start = a.saturating_sub(self.rate / 2);
        let end = (b + self.rate / 2)
            .min(self.frames)
            .min(start + 4 * self.rate);
        // A stereo edge can occur on both channels at the same instant.
        // Keep both channel measurements but only one listening prompt.
        if self.regions.iter().any(|(_, v)| {
            v["role"] == role
                && v["reason"] == reason
                && v["evidence"]["frames"][0] == a
                && v["evidence"]["frames"][1] == b
        }) {
            return;
        }
        self.regions.push((
            priority,
            json!({"role":role,"reason":reason,"listen":interval(start,end,self.rate),
            "evidence":interval(a,b,self.rate),"action":action}),
        ));
        // Protect master warnings from being crowded out by louder raw
        // stems or several missed notes. Preserve severity within each tier.
        self.regions.sort_by_key(|(priority, region)| {
            let mix_warning = region["role"] == "mix" && *priority >= Self::WARNING;
            std::cmp::Reverse((mix_warning, *priority))
        });
        self.regions.truncate(4);
    }
}

pub(super) fn run(
    home: &Path,
    projects: &[PathBuf],
    r: Request,
    progress: &AtomicUsize,
    budget: &Budget,
) -> Result<Value> {
    budget.check()?;
    let _lease = worker::lease(home)?;
    let export = source::open(home, &r, budget)?;
    let primary = &export.parts[0];
    let speech = primary.role == "speech";
    let mut guide = Guide {
        rate: primary.audio.sample_rate as usize,
        frames: primary.audio.frames(),
        regions: vec![],
    };
    progress.store(1, Ordering::Relaxed);
    let mut parts = vec![];
    for part in &export.parts {
        parts.push(signal::inspect(part, &mut guide, budget)?);
    }
    progress.store(2, Ordering::Relaxed);
    let mut pitch = json!({"status":if speech{"inapplicable"}else{"unavailable"},"reason":if speech{"speech"}else{"No isolated lead with verified timing. Do not infer notes from the master."}});
    if let (Some(plan), Some(vocal)) = (&export.plan, export.vocal) {
        pitch = notes::check(
            &export.parts[1].audio.samples,
            vocal,
            plan,
            r.comparison.as_ref(),
            &mut guide,
            budget,
        )?;
    }
    let timing = if let Some(receipt) = &r.speech {
        signal::timing(primary, &receipt.lines, &mut guide)?
    } else {
        json!({"status":if speech{"unavailable"}else{"inapplicable"},"reason":"No speech line receipt."})
    };
    budget.check()?;
    progress.store(3, Ordering::Relaxed);
    let words = if !speech {
        json!({"status":if export.vocal==Some(false){"inapplicable"}else{"unavailable"},"reason":"No singing transcription. Listen to consonants with lyrics hidden."})
    } else if let Some(s) = &r.speech {
        if r.asr {
            words::check(home, projects, primary, &s.lines, &mut guide, budget)?
        } else {
            optional::absent("ASR not requested")
        }
    } else {
        optional::absent("Missing original words")
    };
    budget.check()?;
    progress.store(4, Ordering::Relaxed);
    let ear = if r.ear {
        optional::ear(home, projects, primary, export.vocal, budget)?
    } else {
        optional::absent("Ear not requested")
    };
    progress.store(5, Ordering::Relaxed);
    let warning = guide.regions.iter().any(|r| r.0 >= Guide::WARNING);
    if guide.regions.is_empty() {
        guide.add(
            0,
            primary.role,
            "audition",
            0,
            guide.frames,
            "Check the start at a comfortable level.",
        );
    }
    let listen: Vec<_> = guide.regions.into_iter().map(|r| r.1).collect();
    let first = &listen[0];
    let seconds = &first["listen"]["seconds"];
    let summary=format!("{} Listen to {} at {:.2}–{:.2} s ({}). Pitch {}, words {}, Ear {}. Artistic quality needs listening.",
        if warning{"Possible problem."}else{"No warning from the checks performed."},
        first["role"].as_str().unwrap(),seconds[0].as_f64().unwrap(),seconds[1].as_f64().unwrap(),first["reason"].as_str().unwrap().replace('_', " "),
        pitch["status"].as_str().unwrap(),words["status"].as_str().unwrap(),ear["status"].as_str().unwrap());
    budget.check()?;
    let report = json!({"version":1,"source":{"file":r.file,"sha256":r.sha256,"intent":export.origin,"plan_sha256":export.plan.as_ref().map(digest),"speech_binding":r.speech.map(|s|s.binding)},
        "summary":summary,"listen":listen,"intervals":"zero-based [start,end), relative to the export",
        "integrity":parts,"speech_timing":timing,"notes":pitch,"words":words,"ear":ear,
        "describe":{"status":"unavailable","reason":"Generative descriptions are outside this score-only check."},
        "limits":"Sample peaks only. Heuristics can miss edits and flag valid transients. Stems do not sum to the nonlinear master."});
    if report.to_string().len() > 131072 {
        return Err(bad("report"));
    }
    budget.check()?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guide() -> Guide {
        Guide {
            rate: 44100,
            frames: 441000,
            regions: Vec::new(),
        }
    }

    #[test]
    fn mix_warnings_survive_a_full_list_of_stem_findings() {
        let mut g = guide();
        g.add(110, "mix", "possible_click", 100, 101, "");
        g.add(120, "backing", "abrupt_edge", 440999, 441000, "");
        for i in 1..=4 {
            g.add(
                300 + i,
                "lead",
                "pitch_mismatch",
                1000 * i,
                1000 * i + 500,
                "",
            );
        }
        g.add(160, "mix", "dropout", 12000, 15000, "");
        let reasons: Vec<_> = g
            .regions
            .iter()
            .map(|(_, v)| v["reason"].as_str().unwrap())
            .collect();
        assert_eq!(
            reasons,
            [
                "dropout",
                "possible_click",
                "pitch_mismatch",
                "pitch_mismatch"
            ]
        );
        assert_eq!(g.regions[2].1["evidence"]["frames"][0], 4000);
    }

    #[test]
    fn clean_mix_keeps_the_missed_note_ahead_of_the_raw_edge() {
        let mut g = guide();
        g.add(120, "backing", "abrupt_edge", 440999, 441000, "");
        g.add(800, "lead", "pitch_mismatch", 200, 4200, "");
        g.add(0, "mix", "audition", 0, 441000, "");
        assert_eq!(g.regions[0].1["reason"], "pitch_mismatch");
        assert_eq!(g.regions[1].1["role"], "backing");
    }
}
