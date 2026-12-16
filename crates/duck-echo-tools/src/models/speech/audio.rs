//! Validate the complete single-channel float stream before quantizing or publishing.
use super::{failure, Budget, Result};
use crate::asset::sha256_hex;
use duck_echo_audio::{encode_wav, AudioBuffer, WavFormat};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;

const RATE: usize = 24000;
fn invalid() -> Value {
    failure(
        "invalid_audio",
        "audio",
        "Malformed, silent, clipped or possibly truncated speech.",
        "Try a shorter sentence and check the CPU runtime.",
    )
}

pub(super) fn validate(bytes: &[u8], text: &str) -> Result<(Vec<u8>, Value)> {
    let frames = bytes.len() / 4;
    let min_ms = 200.max(text.split_whitespace().count() * 90);
    if !bytes.len().is_multiple_of(4) || !(min_ms * 24..=RATE * 30).contains(&frames) {
        return Err(invalid());
    }
    let mut audio = AudioBuffer::mono(RATE as u32);
    let mut peak = 0.0f32;
    let mut active = 0;
    for block in bytes.chunks_exact(4) {
        let x = f32::from_le_bytes(block.try_into().unwrap());
        if !x.is_finite() || x.abs() >= 0.99998 {
            return Err(invalid());
        }
        peak = peak.max(x.abs());
        active += usize::from(x.abs() > 0.005);
        audio.samples.push(x);
    }
    if active < frames / 100
        || peak < 0.02
        || audio.samples[..240].iter().any(|s| s.abs() > 0.03)
        || audio.samples[frames - 240..].iter().any(|s| s.abs() > 0.03)
    {
        return Err(invalid());
    }
    let wav = encode_wav(&audio, WavFormat::Pcm16).map_err(|_| invalid())?;
    let facts = json!({"sample_rate":RATE,"channels":1,"format":"pcm16","frames":frames,
        "duration_s":audio.duration_seconds(),"peak":(peak*32767.).round()/32768.,"clipped_samples":0,
        "sha256":sha256_hex(&wav)});
    Ok((wav, facts))
}

pub(super) fn publish(home: &Path, bytes: &[u8], text: &str, budget: &Budget) -> Result<Value> {
    let (wav, mut facts) = validate(bytes, text)?;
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
        .prefix("speech-")
        .suffix(".tmp")
        .tempfile_in(home)
        .map_err(|_| io())?;
    stage
        .write_all(&wav)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ear_net::Cancel;
    use std::time::{Duration, Instant};

    fn bytes(samples: &[f32]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn reject_bad_streams_before_the_wav_encoder_can_clip_or_pad() {
        let mut samples = vec![0.25; 12000];
        assert!(validate(&bytes(&samples), "Hi.").is_err()); // loud cut
        samples[..500].fill(0.);
        samples[11500..].fill(0.);
        assert!(validate(&bytes(&samples), "Hi.").is_ok());
        for value in [f32::NAN, f32::INFINITY, -1., 1.3] {
            samples[1000] = value;
            assert!(validate(&bytes(&samples), "Hi.").is_err());
        }
        for input in [
            vec![0; 48000],
            vec![0; 200],
            vec![0; 48001],
            vec![0; 720001 * 4],
        ] {
            assert!(validate(&input, "Hi.").is_err());
        }
    }

    #[test]
    fn preview_is_complete_and_unique_and_cancel_creates_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut samples = vec![0.25; 12000];
        samples[..500].fill(0.);
        samples[11500..].fill(0.);
        let budget = Budget {
            cancel: Cancel::new(),
            deadline: Instant::now() + Duration::from_secs(5),
        };
        for _ in 0..2 {
            let result = publish(dir.path(), &bytes(&samples), "Hi.", &budget).unwrap();
            let info = &result["preview"];
            let wav = std::fs::read(dir.path().join(info["file"].as_str().unwrap())).unwrap();
            assert_eq!(info["sha256"], sha256_hex(&wav));
            let audio = duck_echo_audio::decode_wav(&wav).unwrap();
            assert_eq!(
                (audio.sample_rate, audio.channels, audio.frames()),
                (24000, 1, 12000)
            );
        }
        budget.cancel.cancel();
        assert!(publish(dir.path(), &bytes(&samples), "Hi.", &budget).is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
    }
}
