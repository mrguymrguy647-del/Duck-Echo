//! Only the atomically installed manifest commits the private three-file set.
//! An unmarked directory is never a preview, even if all three WAVs exist.
use super::{failure, json, sha256_hex, Budget, Path, Result, Value, Write};
use duck_echo_audio::{encode_wav, AudioBuffer, WavFormat};
use std::fs::File;

fn io() -> Value {
    failure(
        "preview_io",
        "audio",
        "Cannot commit the song preview set.",
        "Check free space, file creation and no-replace permissions in the private model home.",
    )
}

fn stem(bytes: &[u8], frames: usize, channels: u16) -> Result<(Vec<u8>, Value)> {
    let invalid = || {
        failure(
            "invalid_audio",
            "audio",
            "Invalid or silent song part.",
            "Check the pinned worker.",
        )
    };
    if bytes.len() != frames * 4 * channels as usize {
        return Err(invalid());
    }
    let mut peak = 0_f32;
    let mut active = [0; 2];
    let mut samples = Vec::with_capacity(bytes.len() / 4);
    for (i, b) in bytes.chunks_exact(4).enumerate() {
        let x = f32::from_le_bytes(b.try_into().unwrap());
        if !x.is_finite() || x.abs() > 16. {
            return Err(invalid());
        }
        peak = peak.max(x.abs());
        active[i % channels as usize] += usize::from(x.abs() > 0.001);
        samples.push(x);
    }
    if peak < 0.01
        || active[..channels as usize]
            .iter()
            .any(|n| *n < frames / 100)
    {
        return Err(invalid());
    }
    // Preserve the dry, aligned mix inputs. Never apply the master or mix delays to a stem.
    let gain = (0.95 / peak).min(1.);
    for x in &mut samples {
        *x *= gain;
    }
    let audio = AudioBuffer {
        samples,
        channels,
        sample_rate: 44100,
    };
    let wav = encode_wav(&audio, WavFormat::Pcm16).map_err(|_| invalid())?;
    let facts = json!({"format":"pcm16","sample_rate":44100,"channels":channels,"frames":frames,
        "duration_s":audio.duration_seconds(),"export_gain":gain,"clipped_samples":0,
        "peak":(peak*gain*32767.).round()/32768.,"sha256":sha256_hex(&wav)});
    Ok((wav, facts))
}

pub(super) fn set(
    home: &Path,
    budget: &Budget,
    mix: (Vec<u8>, Value),
    lead: &[u8],
    backing: &[u8],
    receipt: &Value,
) -> Result<Value> {
    let frames = receipt["grid"]["frames"].as_u64().ok_or_else(io)? as usize;
    let lead = stem(lead, frames, 1)?;
    let backing = stem(backing, frames, 2)?;
    let dir = tempfile::Builder::new()
        .prefix("song-parts-")
        .rand_bytes(24)
        .tempdir_in(home)
        .map_err(|_| io())?;
    let name = dir
        .path()
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(io)?;
    // Bind timing and intended pitch to exactly these three files. Exclude the
    // full text, phoneme instructions and worker diagnostics from the marker.
    let mut manifest = json!({"version":1,"mode":receipt["mode"],
        "plan":crate::models::review::song_plan(receipt)});
    for (role, (wav, mut facts)) in [("mix", mix), ("lead", lead), ("backing", backing)] {
        budget.check()?;
        let file = format!("{role}.wav");
        let mut stream = File::create_new(dir.path().join(&file)).map_err(|_| io())?;
        stream
            .write_all(&wav)
            .and_then(|_| stream.sync_all())
            .map_err(|_| io())?;
        facts["directory"] = "DUCK_ECHO_MODEL_HOME".into();
        facts["file"] = format!("{name}/{file}").into();
        facts["start_frame"] = 0.into();
        manifest[role] = facts;
    }
    let reply = commit(dir.path(), &manifest, budget)?;
    let _ = dir.keep();
    Ok(reply)
}

fn commit(path: &Path, manifest: &Value, budget: &Budget) -> Result<Value> {
    let bytes = serde_json::to_vec(manifest).map_err(|_| io())?;
    let mut marker = tempfile::NamedTempFile::new_in(path).map_err(|_| io())?;
    marker
        .write_all(&bytes)
        .and_then(|_| marker.as_file().sync_all())
        .map_err(|_| io())?;
    let name = path.file_name().and_then(|s| s.to_str()).ok_or_else(io)?;
    let reply = json!({"preview":manifest["mix"],"lead":manifest["lead"],"backing":manifest["backing"],
        "manifest":{"file":format!("{name}/complete.json"),"sha256":sha256_hex(&bytes)}});
    budget.check()?;
    marker
        .into_temp_path()
        .persist_noclobber(path.join("complete.json"))
        .map_err(|_| io())?;
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ear_net::Cancel;
    use std::time::{Duration, Instant};
    #[test]
    fn cancellation_before_marker_and_collision_cannot_commit_or_replace_a_set() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let budget = Budget {
            cancel: Cancel::new(),
            deadline: Instant::now() + Duration::from_secs(2),
        };
        let cancelled = Budget {
            cancel: Cancel::new(),
            deadline: budget.deadline,
        };
        cancelled.cancel.cancel();
        let data = json!({"mix":1,"lead":2,"backing":3});
        assert_eq!(
            commit(path, &data, &cancelled).unwrap_err()["errors"][0]["code"],
            "cancelled"
        );
        assert_eq!(path.read_dir().unwrap().count(), 0);
        let first = commit(path, &data, &budget).unwrap();
        let marker = path.join("complete.json");
        assert!(commit(path, &json!({}), &budget).is_err());
        let bytes = std::fs::read(marker).unwrap();
        assert_eq!(first["manifest"]["sha256"], sha256_hex(&bytes));
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), data);
        assert_eq!(path.read_dir().unwrap().count(), 1);
    }

    #[test]
    fn invalid_stem_never_reaches_publication() {
        let data: Vec<_> = (0..400).flat_map(|_| 0.2f32.to_le_bytes()).collect();
        assert!(stem(&data, 400, 2).is_err());
        assert!(stem(&[0; 1600], 400, 1).is_err());
        let mut bad = data.clone();
        bad[..4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(stem(&bad, 400, 1).is_err());
        let samples: Vec<_> = (0..400).flat_map(|_| 1.2f32.to_le_bytes()).collect();
        assert!(
            stem(&samples, 400, 1).unwrap().1["export_gain"]
                .as_f64()
                .unwrap()
                < 1.
        );
    }
}
