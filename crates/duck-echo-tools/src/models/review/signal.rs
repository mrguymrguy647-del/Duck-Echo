//! Measurements on decoded PCM. All ranges are half-open frames.
use super::{bad, hex, interval, source::Part, speech, Budget, Guide, Line, Result};
use crate::asset::sha256_hex;
use duck_echo_analyze::{ending, CLIP_THRESHOLD, SILENCE_THRESHOLD_LINEAR};
use serde_json::{json, Value};

pub(super) fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len().max(1) as f64).sqrt()
}
fn db(value: f64) -> Option<f64> {
    (value > 0.).then(|| 20. * value.log10())
}
pub(super) fn quiet(x: &[f32]) -> bool {
    rms(x) < 10f64.powf(-45. / 20.)
}
pub(super) fn activity(x: &[f32], rate: usize) -> Value {
    let n = rate / 100;
    let blocks = x.chunks_exact(n);
    let count = blocks.len();
    let (mut active, mut run, mut longest) = (0usize, 0usize, 0usize);
    for b in blocks {
        if quiet(b) {
            run = 0;
        } else {
            run += 1;
            active += 1;
            longest = longest.max(run);
        }
    }
    json!({"rms_dbfs":db(rms(x)),"quiet_blocks":count-active,"blocks":count,
        "active_blocks":active,"longest_active_blocks":longest})
}

pub(super) fn inspect(part: &Part, guide: &mut Guide, budget: &Budget) -> Result<Value> {
    let role = part.role;
    let a = &part.audio;
    let rate = a.sample_rate as usize;
    let n = a.frames();
    let ch = a.channels as usize;
    let mut channels = vec![];
    let mut events = vec![];
    for c in 0..ch {
        budget.check()?;
        let x: Vec<_> = a.samples.iter().skip(c).step_by(ch).copied().collect();
        let mut event = |name: &str,
                         from: usize,
                         to: usize,
                         observed: Value,
                         expected: &str,
                         priority,
                         action: &str| {
            guide.add(priority, role, name, from, to, action);
            events.push(json!({"kind":name,"channel":c+1,"region":interval(from,to,rate),"status":if priority>=200{"measured"}else{"suspected"},
                "expected":expected,"observed":observed,"action":action}));
        };
        let mut peak = 0f32;
        let (mut hits, mut run, mut longest, mut end) = (0, 0, 0, 0);
        let mut near = 0;
        let mut first = None;
        let mut spike = None;
        let mut zero = 0;
        let mut dropout = None;
        let flank = rate / 100;
        for (i, &v) in x.iter().enumerate() {
            if i % 65536 == 0 {
                budget.check()?;
            }
            let abs = v.abs();
            peak = peak.max(abs);
            if abs >= CLIP_THRESHOLD {
                near += 1;
                first.get_or_insert(i);
            }
            if abs >= 32767. / 32768. {
                hits += 1;
                run += 1;
                if run > longest {
                    longest = run;
                    end = i + 1;
                }
            } else {
                run = 0;
            }
            if v == 0. {
                zero += 1;
            } else {
                if zero >= rate / 25
                    && i >= zero + flank
                    && i + flank <= n
                    && rms(&x[i - zero - flank..i - zero]) > 0.03
                    && rms(&x[i..i + flank]) > 0.03
                    && dropout.is_none_or(|(a, b)| b - a < zero)
                {
                    dropout = Some((i - zero, i));
                }
                zero = 0;
            }
            // One-sample impulse with opposite edges. Do not call every
            // sharp attack a click. A valid impulse can still trip this.
            if i > 0
                && i + 1 < n
                && spike.is_none()
                && (x[i - 1] - x[i + 1]).abs() < 0.08
                && (v - x[i - 1]).abs().min((v - x[i + 1]).abs()) > 0.5
            {
                spike = Some(i);
            }
        }
        if let Some(i) = first {
            let region = if hits > 0 {
                (end - longest, end)
            } else {
                (i, i + 1)
            };
            event(
                if hits > 0 { "full_scale" } else { "near_clip" },
                region.0,
                region.1,
                json!({"peak":peak,"longest_full_scale":longest}),
                "peak < 0.99",
                if hits > 0 { 250 } else { 135 },
                "Check the source for saturation at lower playback gain.",
            );
        }
        if peak <= SILENCE_THRESHOLD_LINEAR {
            event(
                if peak == 0. {
                    "dead_channel"
                } else {
                    "near_silence"
                },
                0,
                n,
                json!(peak),
                "peak > 0.001 linear",
                230,
                "Check channel routing and intended silence.",
            );
        }
        if let Some((a, b)) = dropout {
            event(
                "dropout",
                a,
                b,
                json!({"zero_frames":b-a}),
                "no abrupt internal digital gap",
                160,
                "Check the cut against the intended pause or rest.",
            );
        }
        if let Some(i) = spike {
            event(
                "possible_click",
                i,
                i + 1,
                json!(x[i]),
                "no isolated impulse",
                110,
                "Listen for a click or an intentional attack.",
            );
        }
        let tail = ending(&x, a.sample_rate, 1);
        for i in [0, n - 1] {
            if x[i].abs() > 0.03 || (i > 0 && !tail.clean) {
                event(
                    "abrupt_edge",
                    i,
                    i + 1,
                    json!(x[i]),
                    "quiet boundary",
                    120,
                    if role == "backing" {
                        "Audition the raw backing end separately. Check the master fade before treating it as a cut."
                    } else {
                        "Check for a truncated attack or release."
                    },
                );
            }
        }
        let level = rms(&x);
        channels.push(json!({"channel":c+1,"peak_linear":peak,"peak_dbfs":db(peak.into()),"rms_linear":level,
            "rms_dbfs":db(level),"clip_threshold_samples":near,"full_scale_samples":hits,"longest_full_scale_frames":longest}));
    }
    Ok(
        json!({"method":"PCM16 v1 + Duck Echo ending","status":"measured","role":role,"sha256":part.sha,
        "sample_rate_hz":rate,"frame_count":n,"duration_s":n as f64/rate as f64,"channel_count":ch,"channels":channels,
        "criteria":"Absolute peak <=0.001 quiet, >=0.99 clip risk, >=32767/32768 rail. Longest zero run >=40 ms between 10 ms RMS >0.03. First single spike >0.5 both sides with neighbors <0.08 apart. Edge >0.03 or failed ending test. dBFS null at zero.",
        "events":events}),
    )
}

fn margin(x: &[f32], head: bool) -> usize {
    if head {
        x.chunks_exact(240).take_while(|b| quiet(b)).count() * 240
    } else {
        x.rchunks_exact(240).take_while(|b| quiet(b)).count() * 240
    }
}

pub(super) fn timing(part: &Part, lines: &[Line], guide: &mut Guide) -> Result<Value> {
    let x = &part.audio.samples;
    let invalid = || bad("speech.lines");
    if !(1..=6).contains(&lines.len())
        || lines.iter().map(|l| l.text.len()).sum::<usize>() + lines.len() - 1 > 180
    {
        return Err(invalid());
    }
    for (i, l) in lines.iter().enumerate() {
        if speech::validate("kokoro-v1", &l.text).is_err()
            || !hex(&l.wav_sha256, 64)
            || l.pause_after_ms > 2000
            || (i == 0 && l.start_frame != 0)
            || l.end_frame > x.len()
            || l.start_frame >= l.end_frame
            || lines
                .get(i + 1)
                .is_some_and(|next| next.start_frame < l.end_frame)
            || (i + 1 == lines.len() && (l.end_frame != x.len() || l.pause_after_ms != 0))
        {
            return Err(invalid());
        }
    }
    let mut rows = vec![];
    let mut joins = vec![];
    for (i, l) in lines.iter().enumerate() {
        let (a, b) = (l.start_frame, l.end_frame);
        let actual = sha256_hex(&part.slice(a, b));
        let same = actual == l.wav_sha256;
        let cut = x[a].abs().max(x[b - 1].abs()) > 0.03;
        if !same || cut {
            guide.add(
                215,
                "speech",
                if same { "line_cut" } else { "changed_slice" },
                a,
                b,
                "Check the original segment and both join edges.",
            );
        }
        rows.push(json!({"line":i+1,"region":interval(a,b,24000),"frames":b-a,"expected_sha256":l.wav_sha256,
            "slice_sha256":actual,"identical":same,"suspect_cut":cut,"edge_peak":x[a].abs().max(x[b-1].abs())}));
        if let Some(next) = lines.get(i + 1) {
            let c = next.start_frame;
            let expected = l.pause_after_ms as usize * 24;
            let zeros = x[b..c].iter().filter(|&&v| v == 0.).count();
            let mismatch = expected != c - b || zeros != c - b;
            let tail = margin(&x[a..b], false);
            let head = margin(&x[c..next.end_frame], true);
            let quiet_total = (zeros == c - b).then_some(c - b + head + tail);
            guide.add(if mismatch{220}else{20+expected/2400},"speech",if mismatch{"shifted_pause"}else{"line_join"},b,c,
                "Listen across the join. Compare the added pause with the natural quiet on both sides.");
            joins.push(json!({"after_line":i+1,"status":if mismatch{"suspected"}else{"measured"},
                "expected_frames":expected,"inserted_frames":c-b,"inserted_ms":(c-b) as f64/24.,"zero_frames":zeros,
                "region":interval(b,c,24000),"tail_frames":tail,"head_frames":head,"total_quiet_frames":quiet_total,
                "acoustic_quiet":quiet_total.map(|_|interval(b-tail,c+head,24000))}));
        }
    }
    Ok(
        json!({"status":"measured","role":"speech","method":"PCM16 WAV slice SHA-256 + contiguous edge RMS v1",
        "criteria":"Exact slice and inserted zero frames, edge peak >0.03 suspect. Complete adjacent 10 ms blocks below -45 dBFS RMS, less than 20 ms combined quantization. Total unknown for nonzero inserts.",
        "lines":rows,"joins":joins}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_release_energy_is_distinct_from_a_sustained_gap_fault() {
        let mut gap = [0.; 4410];
        gap[..441].fill(0.01);
        gap[3969..].fill(0.01);
        let tails = activity(&gap, 44100);
        assert_eq!(tails["active_blocks"], 2);
        assert_eq!(tails["longest_active_blocks"], 1);
        assert!(quiet(&gap));
        gap[441..1323].fill(0.01);
        assert_eq!(activity(&gap, 44100)["longest_active_blocks"], 3);
        assert!(!quiet(&gap));
    }
}
