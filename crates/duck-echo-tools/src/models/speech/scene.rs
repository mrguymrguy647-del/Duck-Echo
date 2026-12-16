//! Bounded directions. The worker only sees effective settings from this catalog.
use super::{audio, crashed, failure, line, runtime_error, validate, Budget, Output, Result};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use std::io::BufRead;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Style {
    #[default]
    Original,
    Alternate,
}

impl Style {
    fn blend(self) -> Value {
        match self {
            Self::Original => json!({"af_heart":0.52,"af_bella":0.31,"af_sarah":0.17}),
            Self::Alternate => json!({"af_heart":0.20,"af_bella":0.20,"af_sarah":0.60}),
        }
    }
}

// Omission inherits. Explicit null is an error, like null speed or pause.
fn override_style<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<Style>, D::Error> {
    Style::deserialize(d).map(Some)
}

fn default_speed() -> f64 {
    0.96
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::models) struct Scene {
    #[serde(default)]
    style: Style,
    lines: Vec<Line>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    text: String,
    #[serde(default = "default_speed")]
    speed: f64,
    #[serde(default)]
    pause_after_ms: u32,
    #[serde(default, deserialize_with = "override_style")]
    style: Option<Style>,
}

pub(in crate::models) struct Plan {
    pub(super) scene: bool,
    pub(super) text: String,
    pub(super) settings: Value,
    lines: Vec<Line>,
}

impl Plan {
    pub(in crate::models) fn single(id: &str, text: String) -> Result<Self> {
        validate(id, &text)?;
        let settings = json!({"text":text,"speed":default_speed(),"blend":Style::Original.blend(),"seed":null});
        let line = Line {
            text: text.clone(),
            speed: default_speed(),
            pause_after_ms: 0,
            style: None,
        };
        Ok(Self {
            scene: false,
            text,
            settings,
            lines: vec![line],
        })
    }

    pub(in crate::models) fn scene(id: &str, scene: Scene) -> Result<Self> {
        if !(1..=6).contains(&scene.lines.len()) {
            return Err(failure(
                "invalid_argument",
                "arguments.scene.lines",
                "Scene size out of range.",
                "Use one to six lines.",
            ));
        }
        let mut text = String::new();
        let mut directions = Vec::new();
        for (i, line) in scene.lines.iter().enumerate() {
            let path = format!("arguments.scene.lines[{i}]");
            validate(id, &line.text).map_err(|mut err| {
                if err["errors"][0]["code"] == "invalid_text" {
                    err["errors"][0]["path"] = format!("{path}.text").into();
                }
                err
            })?;
            if !(0.70..=1.30).contains(&line.speed) {
                return Err(failure(
                    "invalid_argument",
                    &format!("{path}.speed"),
                    "Line speed out of range.",
                    "Use a finite rate from 0.70 to 1.30.",
                ));
            }
            if line.pause_after_ms > 2000
                || (i + 1 == scene.lines.len() && line.pause_after_ms != 0)
            {
                return Err(failure(
                    "invalid_argument",
                    &format!("{path}.pause_after_ms"),
                    "Invalid pause.",
                    "Use 0 to 2000 whole milliseconds between lines and zero after the last line.",
                ));
            }
            if i > 0 {
                text.push(' ');
            }
            text.push_str(&line.text);
            if text.len() > 180 {
                return Err(failure(
                    "invalid_text",
                    "arguments.scene.lines",
                    "Scene exceeds the text limit.",
                    "Use 180 characters total, including one space per line break.",
                ));
            }
            let style = line.style.unwrap_or(scene.style);
            directions.push(json!({"text":line.text,"speed":line.speed,"style":style,
                "blend":style.blend(),"pause_after_ms":line.pause_after_ms}));
        }
        let settings = json!({"style":scene.style,"lines":directions,"seed":null});
        Ok(Self {
            scene: true,
            text,
            settings,
            lines: scene.lines,
        })
    }

    // Only the trusted designer resolves speaker blends. The public scene
    // schema still accepts exactly the two historical presets.
    pub(in crate::models) fn designed(scene: Scene, blends: Vec<Value>) -> Result<Self> {
        let mut plan = Self::scene("kokoro-v1", scene)?;
        assert_eq!(plan.lines.len(), blends.len());
        plan.settings["style"] = "designed".into();
        for (i, blend) in blends.into_iter().enumerate() {
            let line = &mut plan.settings["lines"][i];
            line["style"] = "designed".into();
            line["blend"] = blend;
        }
        Ok(plan)
    }

    pub(in crate::models) fn scene_len(&self) -> Option<usize> {
        self.scene.then_some(self.lines.len())
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Reply {
    Segment(Segment),
    Failure { error: String, index: usize },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Segment {
    index: usize,
    frames: usize,
    tokens: usize,
    duration_ticks: usize,
    load_count: u32,
    load_ms: f64,
    inference_ms: f64,
}

fn provider_error(stage: &str) -> Value {
    match stage {
        "runtime" => runtime_error(),
        "pronunciation" => failure(
            "pronunciation",
            "arguments.text",
            "Unsupported pronunciation or more than 240 tokens.",
            "Try shorter, plain English words.",
        ),
        "load" | "inference" | "style" => failure(
            "inference",
            stage,
            "Kokoro could not complete the preview.",
            "Check CPU runtime and memory or shorten the text.",
        ),
        _ => crashed(),
    }
}

impl Plan {
    fn at_line(&self, mut err: Value, i: usize) -> Value {
        if self.scene {
            err["line_index"] = i.into();
            if err["errors"][0]["path"] == "arguments.text" {
                err["errors"][0]["path"] = format!("arguments.scene.lines[{i}].text").into();
            }
        }
        err
    }

    // One strict header followed by exactly frames * 4 little-endian bytes.
    // Only Rust inserts zeros. No trimming or crossfade at line boundaries.
    pub(super) fn receive(
        &self,
        out: &mut impl BufRead,
        budget: &Budget,
        completed: &AtomicUsize,
    ) -> Result<Output> {
        let mut samples = Vec::new();
        let mut segments = Vec::new();
        let mut total_tokens = 0;
        let mut inference = 0.;
        let mut load = 0.;
        let mut loads = 0;
        let mut inferences = 0;
        for (i, direction) in self.lines.iter().enumerate() {
            budget.check()?;
            let reply: Reply = line(out).map_err(|e| self.at_line(e, i))?;
            let Segment {
                index,
                frames,
                tokens,
                duration_ticks,
                load_count,
                load_ms,
                inference_ms,
            } = match reply {
                Reply::Segment(segment) => segment,
                Reply::Failure { error, index } if index < self.lines.len() => {
                    return Err(self.at_line(provider_error(&error), index))
                }
                _ => return Err(crashed()),
            };
            if index != i
                || !(1..=240 - total_tokens).contains(&tokens)
                || frames == 0
                || duration_ticks.checked_mul(600) != Some(frames)
                || load_count != 1
                || !(0.0..=30000.).contains(&load_ms)
                || !(0.0..=30000.).contains(&inference_ms)
                || (i > 0 && load_ms != load)
            {
                return Err(self.at_line(crashed(), i));
            }
            inferences += 1;
            total_tokens += tokens;
            load = load_ms;
            loads = load_count;
            inference += inference_ms;
            let start = samples.len() / 4;
            let pause = direction.pause_after_ms as usize * 24;
            if frames > 720000 - start || pause > 720000 - start - frames {
                return Err(self.at_line(
                    failure(
                        "duration_limit",
                        "audio",
                        "Preview exceeds 30 seconds including pauses.",
                        "Shorten the text or pauses.",
                    ),
                    i,
                ));
            }
            let end = start + frames;
            samples.resize(end * 4, 0);
            out.read_exact(&mut samples[start * 4..])
                .map_err(|_| self.at_line(crashed(), i))?;
            if self.scene {
                let (_, facts) = audio::validate(&samples[start * 4..], &direction.text)
                    .map_err(|e| self.at_line(e, i))?;
                segments.push(json!({"index":i,"settings":self.settings["lines"][i],
                    "start_frame":start,"end_frame":end,"frames":frames,
                    "inserted_frames":pause,"inference_ms":inference_ms,"tokens":tokens,
                    "peak":facts["peak"],"wav_sha256":facts["sha256"]}));
                samples.resize((end + pause) * 4, 0);
                completed.store(i + 1, Ordering::Relaxed);
            }
        }
        if !out.fill_buf().map_err(|_| crashed())?.is_empty() {
            return Err(crashed());
        }
        let frames = samples.len() / 4;
        let mut report = json!({"frames":frames,"tokens":total_tokens,"load_ms":load,
            "load_count":loads,"inference_ms":inference,"inference_count":inferences});
        if !self.scene {
            report["duration_ticks"] = (frames / 600).into();
        }
        Ok(Output {
            samples,
            report,
            segments,
        })
    }
}

#[cfg(test)]
mod tests;
