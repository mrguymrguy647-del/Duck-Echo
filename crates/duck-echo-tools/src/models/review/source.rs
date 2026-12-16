//! Only read the names issued by the two preview publishers. All subsequent
//! checks (including optional workers) use this one digest-checked snapshot.
use super::{bad, digest, failure, registry, Budget, Request, Result};
use crate::asset::Sha256;
use duck_echo_audio::{decode_wav, AudioBuffer};
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;

pub(super) struct Part {
    pub role: &'static str,
    pub sha: String,
    pub audio: AudioBuffer,
    pub bytes: Vec<u8>,
}

impl Part {
    // Slice the canonical PCM bytes. Re-encoding decoded floats could move a
    // full-scale sample by one LSB and invalidate a genuine segment digest.
    pub fn slice(&self, start: usize, end: usize) -> Vec<u8> {
        let width = 2 * self.audio.channels as usize;
        let mut out = self.bytes[..44].to_vec();
        let size = ((end - start) * width) as u32;
        out[4..8].copy_from_slice(&(size + 36).to_le_bytes());
        out[40..44].copy_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&self.bytes[44 + width * start..44 + width * end]);
        out
    }
}

pub(super) struct Export {
    pub parts: Vec<Part>,
    pub vocal: Option<bool>,
    pub plan: Option<Value>,
    pub origin: &'static str,
}

fn check_file(
    path: &Path,
    field: &str,
    limit: usize,
    expected: &str,
    budget: &Budget,
) -> Result<Vec<u8>> {
    budget.check()?;
    registry::regular(path, field, false)?;
    let io = || {
        failure(
            "preview_io",
            field,
            "Unreadable preview.",
            "Restore the complete local output.",
        )
    };
    let mut file = std::fs::File::open(path).map_err(|_| io())?;
    let length = file.metadata().map_err(|_| io())?.len();
    let large = || {
        failure(
            "too_large",
            field,
            "Preview exceeds its bounded format.",
            "Use the original unmodified export.",
        )
    };
    if length > limit as u64 {
        return Err(large());
    }
    let mut data = Vec::with_capacity(length as usize);
    let mut block = vec![0; 65536];
    let mut hash = Sha256::new();
    loop {
        budget.check()?;
        let n = file.read(&mut block).map_err(|_| io())?;
        if n == 0 {
            break;
        }
        if data.len() + n > limit {
            return Err(large());
        }
        hash.update(&block[..n]);
        data.extend_from_slice(&block[..n]);
    }
    if hash.finish() != expected {
        return Err(failure(
            "integrity",
            field,
            "Preview SHA-256 mismatch.",
            "Restore the original bytes and terminal reference. Do not substitute another take.",
        ));
    }
    Ok(data)
}

fn part(file: &Path, role: &'static str, sha: &str, budget: &Budget) -> Result<Part> {
    let bytes = check_file(file, role, 44 + 44100 * 35 * 4, sha, budget)?;
    let invalid = || {
        failure(
            "invalid_audio",
            role,
            "Malformed or unsupported preview WAV.",
            "Use the exact PCM16 output with its original header and duration.",
        )
    };
    // Check the entire fixed producer header before invoking a general WAV
    // decoder. No user-specified chunk sizes, extra chunks or padded frames.
    if bytes.len() <= 44 {
        return Err(invalid());
    }
    let u32_at = |n: usize| u32::from_le_bytes(bytes[n..n + 4].try_into().unwrap()) as usize;
    let channels = u16::from_le_bytes([bytes[22], bytes[23]]) as usize;
    let rate = u32_at(24);
    let size = bytes.len() - 44;
    if !matches!((rate, channels), (24000, 1) | (44100, 1 | 2))
        || &bytes[..4] != b"RIFF"
        || u32_at(4) != size + 36
        || &bytes[8..22] != b"WAVEfmt \x10\0\0\0\x01\0"
        || u32_at(28) != rate * channels * 2
        || bytes[32..36] != [2 * channels as u8, 0, 16, 0]
        || &bytes[36..40] != b"data"
        || u32_at(40) != size
        || !size.is_multiple_of(channels * 2)
    {
        return Err(invalid());
    }
    let frames = size / (channels * 2);
    let role_ok = match role {
        "lead" => rate == 44100 && channels == 1,
        "mix" | "backing" => rate == 44100 && channels == 2,
        _ => rate == 24000 || channels == 2,
    };
    if !role_ok
        || (rate == 24000 && !(4800..=720000).contains(&frames))
        || (rate == 44100
            && (!(30 * rate..=35 * rate).contains(&frames) || !frames.is_multiple_of(441)))
    {
        return Err(invalid());
    }
    let audio = decode_wav(&bytes).map_err(|_| invalid())?;
    let role = if role == "preview" {
        if rate == 24000 {
            "speech"
        } else {
            "mix"
        }
    } else {
        role
    };
    Ok(Part {
        role,
        sha: sha.into(),
        bytes,
        audio,
    })
}

pub(super) fn open(home: &Path, r: &Request, budget: &Budget) -> Result<Export> {
    if let Some(id) = r
        .file
        .strip_prefix("preview-")
        .and_then(|n| n.strip_suffix(".wav"))
    {
        if !super::hex(id, 32) {
            return Err(bad("file"));
        }
        if r.comparison.is_some() || r.legacy_plan.is_some() {
            return Err(bad("comparison"));
        }
        let audio = part(&home.join(&r.file), "preview", &r.sha256, budget)?;
        if let Some(s) = &r.speech {
            if audio.role != "speech" || s.binding != digest(&json!([r.file, r.sha256, s.lines])) {
                return Err(bad("speech.binding"));
            }
        }
        return Ok(Export {
            parts: vec![audio],
            vocal: None,
            plan: None,
            origin: if r.speech.is_some() {
                "terminal_receipt"
            } else {
                "missing"
            },
        });
    }
    let dir = r
        .file
        .strip_suffix("/complete.json")
        .ok_or_else(|| bad("file"))?;
    if !dir
        .strip_prefix("song-parts-")
        .is_some_and(|s| s.len() == 24 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return Err(bad("file"));
    }
    if r.speech.is_some() {
        return Err(bad("speech"));
    }
    let root = home.join(dir);
    registry::regular(&root, "set", true)?;
    let bytes = check_file(
        &root.join("complete.json"),
        "manifest",
        32768,
        &r.sha256,
        budget,
    )?;
    let marker: Value = serde_json::from_slice(&bytes).map_err(|_| bad("manifest"))?;
    if marker["version"] != 1 {
        return Err(bad("manifest.version"));
    }
    let vocal = match marker["mode"].as_str() {
        Some("vocal") => true,
        Some("instrumental") => false,
        _ => return Err(bad("manifest.mode")),
    };
    let mut parts = Vec::new();
    let mut frames = None;
    for role in ["mix", "lead", "backing"] {
        let facts = &marker[role];
        let file = format!("{role}.wav");
        if facts["directory"] != "DUCK_ECHO_MODEL_HOME"
            || facts["file"] != format!("{dir}/{file}")
            || facts["start_frame"] != 0
            || facts["format"] != "pcm16"
            || facts["sample_rate"] != 44100
        {
            return Err(bad(role));
        }
        let sha = facts["sha256"].as_str().ok_or_else(|| bad(role))?;
        let p = part(&root.join(file), role, sha, budget)?;
        let n = p.audio.frames();
        if frames.is_some_and(|f| f != n)
            || facts["frames"] != n
            || facts["channels"] != p.audio.channels
            || !facts["duration_s"]
                .as_f64()
                .is_some_and(|s| (s - n as f64 / 44100.).abs() < 0.00001)
        {
            return Err(bad(role));
        }
        frames = Some(n);
        parts.push(p);
    }
    let (plan, origin) = match (marker.get("plan"), &r.legacy_plan) {
        (Some(plan), None) => (Some(plan.clone()), "bound_manifest"),
        (Some(_), Some(_)) => return Err(bad("legacy_plan")),
        (None, Some(plan)) => (Some(plan.clone()), "external_legacy"),
        (None, None) => (None, "missing"),
    };
    if plan.is_none() && r.comparison.is_some() {
        return Err(bad("comparison"));
    }
    Ok(Export {
        parts,
        vocal: Some(vocal),
        plan,
        origin,
    })
}
