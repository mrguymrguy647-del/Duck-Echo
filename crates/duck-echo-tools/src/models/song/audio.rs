use super::{failure, sha256_hex, Result};
use duck_echo_audio::{encode_wav, AudioBuffer, WavFormat};
use serde_json::{json, Value};

fn invalid() -> Value {
    failure(
        "invalid_audio",
        "audio",
        "Incomplete, quiet, clipped or invalid stereo song.",
        "Keep the diagnostic and check the pinned provider and runtime.",
    )
}

pub(super) fn validate(bytes: &[u8], frames: usize) -> Result<(Vec<u8>, Value)> {
    if !(44100 * 30..=44100 * 35).contains(&frames) || bytes.len() != frames * 8 {
        return Err(invalid());
    }
    let mut samples = Vec::with_capacity(frames * 2);
    let mut peak = 0.0_f32;
    let mut active = [0, 0];
    let mut energy = 0.0;
    for (i, chunk) in bytes.chunks_exact(4).enumerate() {
        let x = f32::from_le_bytes(chunk.try_into().unwrap());
        if !x.is_finite()
            || x.abs() >= 0.99998
            || ((i < 88 || i >= frames * 2 - 88) && x.abs() > 0.05)
        {
            return Err(invalid());
        }
        peak = peak.max(x.abs());
        active[i % 2] += usize::from(x.abs() > 0.005);
        energy += f64::from(x).powi(2);
        samples.push(x);
    }
    if active.iter().any(|&n| n < frames / 10)
        || peak < 0.03
        || samples
            .chunks_exact(2 * 44100)
            .any(|block| block.iter().all(|x| x.abs() < 0.001))
    {
        return Err(invalid());
    }
    let audio = AudioBuffer {
        sample_rate: 44100,
        channels: 2,
        samples,
    };
    let wav = encode_wav(&audio, WavFormat::Pcm16).map_err(|_| invalid())?;
    let facts = json!({"sample_rate":44100,"channels":2,"format":"pcm16","frames":frames,
        "duration_s":audio.duration_seconds(),"peak":(peak*32767.).round()/32768.,"clipped_samples":0,
        "float_rms":(energy/(2*frames) as f64).sqrt(),"sha256":sha256_hex(&wav)});
    Ok((wav, facts))
}
