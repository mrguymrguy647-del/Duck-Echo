//! Design hints are audition starting points. The integer mixture, not the
//! prose or a random seed, is the provider-native speaker specification.
use super::{failure, invalid, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
/// Provider bank group for the four interpolation corners.
pub enum Palette {
    /// Lower-register synthetic styles.
    Low,
    /// Higher-register synthetic styles.
    High,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
/// Local description and exact controls for a new synthetic speaker.
pub struct Design {
    /// English design notes. This text is included in profile exports.
    pub description: String,
    /// Bank group.
    pub palette: Palette,
    /// First blend axis from 0 to 100.
    pub warmth: u8,
    /// Second blend axis from 0 to 100.
    pub texture: u8,
}

pub(super) fn label(text: &str, path: &str, max: usize) -> Result<()> {
    if text.len() > max
        || text.trim() != text
        || !text.bytes().any(|b| b.is_ascii_alphabetic())
        || !text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ,.!?'-".contains(&b))
    {
        return Err(invalid(path,&format!("Use 1 to {max} English characters with simple punctuation, no paths or surrounding spaces.")));
    }
    Ok(())
}

impl Design {
    /// Suggest editable controls using a small English keyword vocabulary.
    pub fn propose(description: String) -> Self {
        let lower = description.to_ascii_lowercase();
        let has = |words: &[&str]| {
            lower
                .split(|c: char| !c.is_ascii_alphabetic())
                .any(|w| words.contains(&w))
        };
        let palette = if has(&["low", "deep", "bass", "baritone", "dark"]) {
            Palette::Low
        } else {
            Palette::High
        };
        let warmth = if has(&["warm", "friendly", "gentle", "rich"]) {
            77
        } else if has(&["bright", "clear", "precise"]) {
            24
        } else {
            48
        };
        let texture = if has(&["rough", "rasp", "raspy", "gritty", "gravelly"]) {
            72
        } else if has(&["smooth", "soft", "clear", "silky"]) {
            18
        } else {
            43
        };
        Self {
            description,
            palette,
            warmth,
            texture,
        }
    }

    pub(super) fn validate(&self) -> Result<()> {
        label(&self.description, "design.description", 240)?;
        for (field, value) in [
            ("design.warmth", self.warmth),
            ("design.texture", self.texture),
        ] {
            if value > 100 {
                return Err(invalid(field, "Choose a whole number from 0 through 100."));
            }
        }
        Ok(())
    }

    /// Bilinear interpolation, kept in basis points to avoid accumulating
    /// rounding error on export/re-import. The host alone chooses tensor keys.
    pub(super) fn weights(&self) -> BTreeMap<&'static str, u16> {
        let keys = match self.palette {
            Palette::Low => ["am_puck", "am_michael", "am_fenrir", "am_onyx"],
            Palette::High => ["af_bella", "af_heart", "af_kore", "af_sarah"],
        };
        let w = u16::from(self.warmth);
        let t = u16::from(self.texture);
        let weights = [(100 - w) * (100 - t), w * (100 - t), (100 - w) * t, w * t];
        keys.into_iter().zip(weights).collect()
    }

    pub(super) fn blend(&self) -> Value {
        json!(self
            .weights()
            .into_iter()
            .map(|(k, v)| (k, f64::from(v) / 10000.))
            .collect::<BTreeMap<_, _>>())
    }

    // A refinement is always candidate one. B and C change one axis each.
    pub(super) fn candidates(&self) -> [Self; 3] {
        let contrast = |x: u8| if x < 50 { x + 50 } else { x - 50 };
        [
            self.clone(),
            Self {
                warmth: contrast(self.warmth),
                ..self.clone()
            },
            Self {
                texture: contrast(self.texture),
                ..self.clone()
            },
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
/// A direction cue translated to pace, without any acting guarantee.
pub enum Delivery {
    #[default]
    /// Reference speed.
    Neutral,
    /// Slower.
    Calm,
    /// Slightly faster.
    Amused,
    /// Faster.
    Urgent,
    /// Slightly slower.
    Restrained,
}

impl Delivery {
    /// All supported pace cues.
    pub const OPTIONS: [Self; 5] = [
        Self::Neutral,
        Self::Calm,
        Self::Amused,
        Self::Urgent,
        Self::Restrained,
    ];
    /// Suggested speed in percent.
    pub fn percent(self) -> u8 {
        match self {
            Self::Neutral => 96,
            Self::Calm => 85,
            Self::Amused => 105,
            Self::Urgent => 118,
            Self::Restrained => 90,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
/// A single directed utterance, independent of the selected speaker.
pub struct Line {
    /// Only these words go to the pronunciation adapter.
    pub text: String,
    #[serde(default)]
    /// Suggested pace, preserved even if overridden.
    pub delivery: Delivery,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Explicit override from 70 to 130 percent.
    pub pace_percent: Option<u8>,
    #[serde(default)]
    /// Extra silence before the next line, up to 2000 ms.
    pub pause_after_ms: u32,
}

impl Line {
    /// The actual rate used for this line, in percent.
    pub fn pace(&self) -> u8 {
        self.pace_percent.unwrap_or(self.delivery.percent())
    }
    pub(super) fn applied(&self) -> Value {
        json!({"delivery":self.delivery,"pace_percent":self.pace(),"pace_override":self.pace_percent.is_some(),
            "pause_after_ms":self.pause_after_ms,"emotion_applied":false,"emphasis_applied":false})
    }
}

/// User guidance shared by Studio and agent responses.
pub const LIMITS: &str = "Description keywords suggest a blend. Warmth and texture are listening hints. Moods set pace only. No trained acting or word emphasis. Try a new pace or split the line and insert a pause.";
pub(super) fn unsupported() -> Value {
    failure(
        "unsupported_control",
        "scene.lines.emphasis",
        "Word emphasis is unavailable for Kokoro.",
        LIMITS,
    )
}
