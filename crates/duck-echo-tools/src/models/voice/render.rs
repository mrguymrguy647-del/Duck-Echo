//! Derive private, level-matched auditions after the supervised job exits.
use super::{
    failure, invalid, library, registry, speech, Design, Library, Result, Scene, Session, LIMITS,
};
use crate::asset::sha256_hex;
use crate::root::Root;
use duck_echo_audio::{decode_wav, encode_wav, AudioBuffer, WavFormat};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn audio_error() -> Value {
    failure(
        "invalid_audio",
        "preview",
        "Invalid speech preview or mismatched digest.",
        "Keep the originals and audition again.",
    )
}
fn decode(wav: &[u8]) -> Result<AudioBuffer> {
    let pcm = decode_wav(wav).map_err(|_| audio_error())?;
    if pcm.sample_rate != 24000
        || pcm.channels != 1
        || !(4800..=720000).contains(&pcm.samples.len())
    {
        return Err(audio_error());
    }
    Ok(pcm)
}
fn master(home: &Path, preview: &Value) -> Result<AudioBuffer> {
    let name = preview["file"].as_str().ok_or_else(audio_error)?;
    let id = name
        .strip_prefix("preview-")
        .and_then(|s| s.strip_suffix(".wav"))
        .ok_or_else(audio_error)?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(audio_error());
    }
    registry::regular(home, registry::HOME, true)?;
    let wav = library::read(&home.join(name), 1440044)?;
    if preview["sha256"] != sha256_hex(&wav) {
        return Err(audio_error());
    }
    decode(&wav)
}

/// Use only a returned local take ID or a generated preview receipt.
/// Call on the storage worker. Playback never needs the neural runtime.
pub fn playback(root: &Root, source: &Value) -> Result<Vec<f32>> {
    if let Some(key) = source["take"].as_str() {
        let lib = Library::open(root)?;
        return Ok(decode(&lib.take(key)?.1)?.samples);
    }
    let home = registry::home(root.dir(), root.duck_forge().map(|f| f.dir()))?;
    Ok(master(&home, &source["preview"])?.samples)
}

fn level(x: &[f32]) -> Result<f32> {
    duck_echo_analyze::loudness(&[x], 24000)
        .map(|v| v.0)
        .filter(|v| v.is_finite())
        .ok_or_else(audio_error)
}
fn auditions(lib: &Library, home: &Path, reply: &Value, designs: &[Design]) -> Result<Vec<Value>> {
    let source = master(home, &reply["preview"])?;
    let mut parts = Vec::new();
    let mut target = -23.0f32;
    for (i, design) in designs.iter().enumerate() {
        let line = &reply["lines"][i];
        if line["settings"]["blend"] != design.blend() {
            return Err(audio_error());
        }
        let start = line["start_frame"].as_u64().ok_or_else(audio_error)? as usize;
        let end = line["end_frame"].as_u64().ok_or_else(audio_error)? as usize;
        let x = source.samples.get(start..end).ok_or_else(audio_error)?;
        let lufs = level(x)?;
        let peak = x.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
        target = target.min(lufs - 20. * peak.log10() - 4.);
        parts.push((x, lufs, design));
    }
    let mut out = Vec::new();
    for (x, lufs, design) in parts {
        let gain = 10f32.powf((target - lufs) / 20.);
        let mut buf = AudioBuffer::mono(24000);
        buf.samples = x.iter().map(|v| v * gain).collect();
        let wav = encode_wav(&buf, WavFormat::Pcm16).map_err(|_| audio_error())?;
        let matched = level(&decode(&wav)?.samples)?;
        if (matched - target).abs() > 0.05 {
            return Err(audio_error());
        }
        let mut row = lib.keep(design, &wav)?;
        row["source_lufs"] = lufs.into();
        row["matched_lufs"] = matched.into();
        row["gain_linear"] = gain.into();
        row["frames"] = x.len().into();
        out.push(row);
    }
    Ok(out)
}

pub(super) fn resources(home: Option<&PathBuf>) -> Value {
    let mut missing = Vec::new();
    for (file, len, _) in speech::FILES {
        if !home.is_some_and(|p| {
            let path = p.join(file);
            registry::regular(&path, file, false).is_ok()
                && path.metadata().is_ok_and(|m| m.len() == len as u64)
        }) {
            missing.push(file);
        }
    }
    if !std::env::var_os("DUCK_ECHO_SPEECH_PYTHON")
        .map(PathBuf::from)
        .is_some_and(|p| p.is_absolute() && p.is_file())
    {
        missing.push("DUCK_ECHO_SPEECH_PYTHON");
    }
    if std::env::var_os("DUCK_ECHO_SPEECH_EXCLUSIVE").as_deref() != Some(std::ffi::OsStr::new("1"))
    {
        missing.push("DUCK_ECHO_SPEECH_EXCLUSIVE=1");
    }
    json!({"required":speech::identity(),"missing":missing,"check":"Presence and size only. Verify both SHA-256 digests before inference. Requires trusted local CPU runtime and 4096 MiB available RAM."})
}

pub(super) fn start(
    session: &mut Session,
    lib: Library,
    mut scene: Scene,
    token: String,
    audition: bool,
) -> Result<Value> {
    if session.active.is_some() || session.pending.is_some() {
        return Err(failure(
            "busy",
            "voice",
            "Another job or model is active.",
            "Finish the job or unload the test provider first.",
        ));
    }
    let home = session.home.clone()?;
    registry::regular(&home, registry::HOME, true)?;
    let mut designs = None;
    let mut meta = json!({"token":token,"limits":LIMITS});
    let plan = if audition {
        let candidates = scene.design.candidates();
        let plan = scene.plan(Some(&candidates))?;
        designs = Some(candidates);
        plan
    } else {
        let pin = scene.pin.as_ref().ok_or_else(|| {
            invalid(
                "scene.pin",
                "Select a library revision and save the scene first.",
            )
        })?;
        let entry = lib.get(pin)?;
        // The editable draft never overrides a selected speaker.
        scene.design = entry.profile().design.clone();
        meta["pin"] = json!(pin);
        meta["weights_bp"] = entry.profile().weights_bp.clone();
        meta["direction"] = json!(scene
            .lines
            .iter()
            .map(super::Line::applied)
            .collect::<Vec<_>>());
        scene.plan(None)?
    };
    let projects = session.project_dirs.clone();
    let deadline = Instant::now() + Duration::from_secs(30);
    let target = json!({"model":speech::identity(),"line_count":plan.scene_len(),"voice":if audition {"audition"}else{"perform"}});
    session.submit(target, move |cancel, progress| {
        let mut result = speech::run(&home, &projects, plan, &progress, cancel, deadline)?;
        if let Some(candidates) = designs {
            meta["takes"] = json!(auditions(&lib, &home, &result, &candidates)?);
        }
        result["voice"] = meta;
        Ok((None, result))
    })
}
