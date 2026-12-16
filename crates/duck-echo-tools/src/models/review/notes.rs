//! Pitch comes from the dry mono samples. The plan selects intervals only.
use super::{bad, digest, interval, signal, song::score::Score, Budget, Guide, Result};
use serde::Deserialize;
use serde_json::{json, Value};

const RATE: usize = 44100;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    score: Value,
    targets: Vec<Target>,
    offset: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    word: Option<String>,
    start_frame: usize,
    end_frame: usize,
    onset_frame: Option<usize>,
    vowel_end_frame: Option<usize>,
}

fn validate(plan: &Plan, frames: usize, vocal: bool, compare: Option<&Value>) -> Result<()> {
    let invalid = || bad("plan");
    Score::parse(&plan.score).map_err(|_| invalid())?;
    let notes = plan.score["notes"].as_array().unwrap();
    let tp = plan.score["ticks_per_beat"].as_u64().unwrap();
    if notes.len() != plan.targets.len() || plan.offset != if vocal { 0 } else { 12 } {
        return Err(invalid());
    }
    if let Some(c) = compare {
        Score::parse(c).map_err(|mut e| {
            if let Some(p) = e["errors"][0]["path"].as_str() {
                e["errors"][0]["path"] = p
                    .replace("arguments.song.score", "arguments.review.comparison")
                    .into();
            }
            e
        })?;
        let replacements = c["notes"].as_array().unwrap();
        if c["ticks_per_beat"] != tp
            || replacements.len() != notes.len()
            || notes.iter().zip(replacements).any(|(a, b)| {
                ["line", "syllable", "start", "length"]
                    .iter()
                    .any(|&k| a[k] != b[k])
            })
        {
            return Err(bad("comparison"));
        }
    }
    let mut held = 0;
    for (n, t) in notes.iter().zip(&plan.targets) {
        let (a, b) = (t.start_frame, t.end_frame);
        let tick = n["start"].as_u64().unwrap();
        let end = tick + n["length"].as_u64().unwrap();
        let near = |x: usize, k: u64| {
            (x as f64 - k as f64 * frames as f64 / (52 * tp) as f64).abs()
                <= if vocal { 257. } else { 1.01 }
        };
        if a >= b || b > frames || !near(a, tick) || !near(b, end) {
            return Err(invalid());
        }
        if vocal {
            let (Some(on), Some(off), Some(word)) = (t.onset_frame, t.vowel_end_frame, &t.word)
            else {
                return Err(invalid());
            };
            if word.is_empty()
                || word.len() > 80
                || !word.bytes().all(|c| c.is_ascii_alphabetic() || c == b'\'')
                || on < held
                || on > a
                || off > b
                || off < a + 1024
                || !(a - on).is_multiple_of(512)
                || !(off - a).is_multiple_of(512)
                || !(b - off).is_multiple_of(512)
            {
                return Err(invalid());
            }
            held = off;
        } else if t.onset_frame.is_some() || t.vowel_end_frame.is_some() || t.word.is_some() {
            return Err(invalid());
        }
    }
    Ok(())
}

// YIN-style cumulative mean normalized difference, fixed span. Low-pass
// with a three-sample box before decimation. No nearest-score fallback.
fn period(x: &[f32]) -> Option<f64> {
    if x.len() < RATE * 40 / 1000 || signal::rms(x) < 0.006 {
        return None;
    }
    const SR: usize = RATE / 3;
    const MAX: usize = SR / 75;
    let samples: Vec<_> = x
        .chunks_exact(3)
        .map(|b| f64::from(b[0] + b[1] + b[2]) / 3.)
        .collect();
    let head = &samples[..samples.len() - MAX];
    let mut cmnd = [1.; MAX + 1];
    let mut acc = 0.;
    for lag in 1..=MAX {
        let diff = head
            .iter()
            .zip(&samples[lag..])
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>();
        acc += diff;
        if acc > 1e-10 {
            cmnd[lag] = diff * lag as f64 / acc;
        }
        if lag <= SR / 1450 {
            continue;
        }
        let (l, m, r) = (cmnd[lag - 2], cmnd[lag - 1], cmnd[lag]);
        if m < 0.20 && l > m && m <= r {
            let tau = (lag - 1) as f64 + 0.5 * (l - r) / (l + r - 2. * m);
            return Some(SR as f64 / tau);
        }
    }
    None
}

fn windows(x: &[f32], start: usize) -> Vec<(usize, Option<f64>)> {
    let width = x.len().min(RATE * 60 / 1000);
    let mut result = vec![];
    for k in [1, 3, 5, 7, 9] {
        let i = ((x.len() - width) * k + 5) / 10;
        if result.last().is_none_or(|&(a, _)| a != i + start) {
            result.push((i + start, period(&x[i..i + width])));
        }
    }
    result
}

pub(super) fn check(
    x: &[f32],
    vocal: bool,
    raw: &Value,
    comparison: Option<&Value>,
    guide: &mut Guide,
    budget: &Budget,
) -> Result<Value> {
    let plan: Plan = serde_json::from_value(raw.clone()).map_err(|_| bad("plan"))?;
    validate(&plan, x.len(), vocal, comparison)?;
    let tp = plan.score["ticks_per_beat"].as_u64().unwrap() as f64;
    let mut rows = vec![];
    let mut gaps = vec![];
    let (mut covered, mut within, mut unstable) = (0, 0, 0);
    let mut strongest = -1f64;
    let mut worst = None;
    for (i, t) in plan.targets.iter().enumerate() {
        budget.check()?;
        let n = &plan.score["notes"][i];
        let a = t.start_frame;
        let b = t.vowel_end_frame.unwrap_or(t.end_frame);
        let w = windows(&x[a..b], a);
        let mut good: Vec<_> = w.iter().filter_map(|p| p.1).collect();
        good.sort_by(f64::total_cmp);
        let count = good.len();
        let hz = (count >= 3).then(|| (good[count / 2] * good[(count - 1) / 2]).sqrt());
        let spread = hz.map(|_| 1200. * (good[count - 1] / good[0]).log2());
        let midi = comparison.unwrap_or(&plan.score)["notes"][i]["midi"]
            .as_u64()
            .unwrap() as usize
            + plan.offset;
        let cents = hz.map(|v| 1200. * (v / 440.).log2() + 100. * (69. - midi as f64));
        let octave = cents.is_some_and(|v| (v.abs() - 1200.).abs() <= 50.);
        let drift = spread.is_some_and(|s| s > 100.);
        let status = if let Some(err) = cents {
            covered += 1;
            unstable += usize::from(drift);
            if err.abs() > strongest {
                strongest = err.abs();
                worst = Some(
                    json!({"index":i,"line":n["line"],"syllable":n["syllable"],"word":t.word,"cents":err,"region":interval(a,b,RATE)}),
                );
            }
            if err.abs() > 50. {
                guide.add(
                    300 + err.abs() as usize,
                    "lead",
                    if octave { "octave" } else { "pitch_mismatch" },
                    a,
                    b,
                    &format!("Solo line {}, syllable {} ({err:+.1} cents). Confirm the selected score and octave.",n["line"],n["syllable"]),
                );
                "suspected"
            } else {
                within += 1;
                if drift {
                    guide.add(
                        112,
                        "lead",
                        "unstable",
                        a,
                        b,
                        "Check the sustain for pitch drift or a harmonic tracking error.",
                    );
                } else {
                    guide.add(
                        5 + err.abs() as usize,
                        "lead",
                        "pitch_sample",
                        a,
                        b,
                        "Check the vowel and the adjacent transition.",
                    );
                }
                "measured"
            }
        } else {
            guide.add(
                145,
                "lead",
                "low_coverage",
                a,
                b,
                "Listen for a short, weak or unvoiced sustain.",
            );
            "inconclusive"
        };
        let tick = n["start"].as_f64().unwrap();
        let length = n["length"].as_f64().unwrap();
        rows.push(json!({"line":n["line"],"syllable":n["syllable"],"word":t.word,"ticks":[tick as u32,(tick+length) as u32],
            "nominal_s":[tick*x.len() as f64/(52.*tp*RATE as f64),(tick+length)*x.len() as f64/(52.*tp*RATE as f64)],
            "onset_frame":t.onset_frame,"end_frame":t.end_frame,
            "onset_s":t.onset_frame.map(|v|v as f64/RATE as f64),"end_s":t.end_frame as f64/RATE as f64,"sustain":interval(a,b,RATE),
            "activity":signal::activity(&x[a..b],RATE),"original_midi":n["midi"],"expected_midi":midi,"windows":w,
            "width_frames":(b-a).min(2646),"voiced":count,"median_hz":hz,"cents":cents,"spread_cents":spread,
            "unstable":hz.map(|_|drift),"octave_error":hz.map(|_|octave),"status":status}));
        if let Some(next) = plan.targets.get(i + 1) {
            let start = t.end_frame;
            let end = next.onset_frame.unwrap_or(next.start_frame);
            if end <= start + 1 {
                continue;
            }
            let evidence = signal::activity(&x[start..end], RATE);
            let complete = evidence["blocks"] != 0;
            // Rests border consonants and reverb tails. Report brief edge
            // energy, but flag only sustained activity or a loud whole gap.
            let active = evidence["longest_active_blocks"].as_u64().unwrap() >= 3
                || !signal::quiet(&x[start..end]);
            let internal = n["line"] == plan.score["notes"][i + 1]["line"];
            if internal || active {
                guide.add(
                    if active { 130 } else { 70 },
                    "lead",
                    if active {
                        "rest_activity"
                    } else {
                        "planned_break"
                    },
                    start,
                    end,
                    "Check the release and following consonant in isolation.",
                );
            }
            gaps.push(json!({"after_index":i,"after_word":t.word,"within_phrase":internal,"region":interval(start,end,RATE),
                "expected":"quiet","observed":evidence,"status":if !complete{"inconclusive"}else if active{"suspected"}else{"measured"}}));
        }
    }
    Ok(
        json!({"role":"lead","status":if covered==0{"inconclusive"}else{"measured"},"method":"YIN-style v1, 14.7 kHz, first CMND minimum <0.20, nominal 75–1450 Hz",
        "criteria":"Up to five distinct overlapping 40–60 ms windows [first frame, Hz or null], RMS >=0.006, median requires 3. Suspect >50 cents, octave within 50 of ±1200, unstable span >100. Quiet < -45 dBFS RMS per complete 10 ms block. Flag 3 adjacent active blocks or whole gap RMS >= -45 dBFS.",
        "limits":"Correlated windows, possible harmonic errors. Plan gives consonant and vowel positions. Energy cannot identify phones or exact attacks.",
        "score_sha256":digest(&plan.score),"comparison_sha256":comparison.map(digest),"evaluated":if comparison.is_some(){"comparison"}else{"source_plan"},
        "ticks_per_beat":tp as usize,"offset_semitones":plan.offset,"count":rows.len(),"covered":covered,"within_50":within,"unstable_count":unstable,
        "largest_deviation":worst,"targets":rows,"rests":gaps}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_alone_supplies_the_pitch_and_silence_never_passes() {
        for hz in [130.81, 293.66, 392., 587.33, 1174.66] {
            let x: Vec<_> = (0..4410)
                .map(|i| (0.4 * (std::f64::consts::TAU * hz * i as f64 / RATE as f64).sin()) as f32)
                .collect();
            let estimates = windows(&x, 120);
            assert_eq!(estimates.len(), 5);
            for (_, f) in estimates {
                assert!((1200. * (f.unwrap() / hz).log2()).abs() < 7.);
            }
        }
        assert_eq!(period(&[0.; 2646]), None);
        assert_eq!(period(&[0.2; 2646]), None);
        assert_eq!(period(&[0.2; 1024]), None);
    }
}
