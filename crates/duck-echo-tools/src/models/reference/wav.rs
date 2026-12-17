//! Read one bounded PCM stream. Drop WAV tags, unused channels and other chunks.
use super::{err, Result};

fn bad() -> serde_json::Value {
    err(
        "bad_wav",
        "audio",
        "Choose an uncompressed 16-bit PCM WAV, mono or stereo, at 16 to 48 kHz.",
    )
}

pub(super) fn check(b: &[u8], reference: bool) -> Result<(Vec<u8>, u32, u32)> {
    if b.len() < 44
        || &b[..4] != b"RIFF"
        || &b[8..12] != b"WAVE"
        || u32_at(b, 4) as usize != b.len() - 8
    {
        return Err(bad());
    }
    let mut pos = 12;
    let mut fmt = None;
    let mut data = None;
    while pos < b.len() {
        let head = b.get(pos..pos + 8).ok_or_else(bad)?;
        let len = u32_at(head, 4) as usize;
        pos += 8;
        if len > b.len() - pos {
            return Err(bad());
        }
        let part = &b[pos..pos + len];
        match &head[..4] {
            b"fmt " if fmt.is_none() && len >= 16 => fmt = Some(part),
            b"data" if data.is_none() => data = Some(part),
            b"fmt " | b"data" => return Err(bad()),
            _ => {}
        }
        pos += len + len % 2;
    }
    let f = fmt.ok_or_else(bad)?;
    let data = data.ok_or_else(bad)?;
    let rate = u32_at(f, 4);
    let channels = u16_at(f, 2);
    let stride = channels as usize * 2;
    if pos != b.len()
        || u16_at(f, 0) != 1
        || !(1..=2).contains(&channels)
        || u16_at(f, 14) != 16
        || !(16000..=48000).contains(&rate)
        || u16_at(f, 12) as usize != stride
        || u32_at(f, 8) != rate * stride as u32
        || data.len() % stride != 0
    {
        return Err(bad());
    }
    let frames = (data.len() / stride) as u32;
    if reference && !(5 * rate..=15 * rate).contains(&frames) {
        return Err(err(
            "duration",
            "audio",
            "Select 5 to 15 seconds of one person speaking clearly.",
        ));
    }
    if !reference && !(rate / 5..=60 * rate).contains(&frames) {
        return Err(err(
            "duration",
            "output",
            "The take must be 0.2 to 60 seconds long. Try a shorter line.",
        ));
    }
    let mut mono = Vec::with_capacity(44 + frames as usize * 2);
    mono.extend_from_slice(b"RIFF");
    mono.extend_from_slice(&(36 + frames * 2).to_le_bytes());
    mono.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    mono.extend_from_slice(&rate.to_le_bytes());
    mono.extend_from_slice(&(rate * 2).to_le_bytes());
    mono.extend_from_slice(b"\x02\0\x10\0data");
    mono.extend_from_slice(&(frames * 2).to_le_bytes());
    let (mut sum, mut power, mut hot) = (0i64, 0i64, 0u32);
    for frame in data.chunks_exact(stride) {
        let l = u16_at(frame, 0) as i16 as i32;
        let r = if channels == 2 {
            u16_at(frame, 2) as i16 as i32
        } else {
            l
        };
        let x = (l + r) / 2;
        hot += u32::from(l.abs().max(r.abs()) >= 32760);
        sum += x as i64;
        power += i64::from(x) * i64::from(x);
        mono.extend_from_slice(&(x as i16).to_le_bytes());
    }
    let mean = sum / i64::from(frames);
    if power / i64::from(frames) - mean * mean < 64 * 64 {
        return Err(err(
            "quiet",
            "audio",
            "No usable signal. Check input volume and stereo cancellation.",
        ));
    }
    if hot > frames / 500 {
        return Err(err(
            "clipping",
            "audio",
            "Too many samples at full scale. Lower recording gain and try again.",
        ));
    }
    Ok((mono, rate, frames))
}
fn u16_at(b: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(b[offset..offset + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(b[offset..offset + 4].try_into().unwrap())
}

/// Report a conservative quiet-window estimate, never speaker identity.
pub(super) fn describe(original: &[u8], mono: &[u8], rate: u32, frames: u32) -> serde_json::Value {
    let mut pos = 12;
    let mut channels = 1;
    let mut hot = 0;
    while pos + 8 <= original.len() {
        let len = u32_at(original, pos + 4) as usize;
        let chunk = &original[pos + 8..pos + 8 + len];
        match &original[pos..pos + 4] {
            b"fmt " => channels = u16_at(chunk, 2),
            b"data" => {
                hot = chunk
                    .chunks_exact(2)
                    .filter(|v| (u16_at(v, 0) as i16).unsigned_abs() >= 32760)
                    .count()
            }
            _ => {}
        }
        pos += 8 + len + len % 2;
    }
    let mut blocks: Vec<f64> = mono[44..]
        .chunks_exact((rate / 50) as usize * 2)
        .map(|b| {
            let sum = b
                .chunks_exact(2)
                .map(|x| (f64::from(u16_at(x, 0) as i16) / 32768.).powi(2))
                .sum::<f64>();
            (10. * (sum / (b.len() / 2) as f64).max(1e-10).log10()).round()
        })
        .collect();
    blocks.sort_by(f64::total_cmp);
    let quiet = blocks[blocks.len() / 10];
    serde_json::json!({"channels":channels,"sample_rate":rate,"duration_ms":u64::from(frames)*1000/u64::from(rate),
    "near_clip_samples":hot,"quiet_dbfs":quiet,"noise_warning":quiet > -40.0})
}
