//! One score for the CLI, MCP, singer and synth lead. All times are absolute ticks.
use super::{bad_lyrics, crashed, failure, preview, Budget, Path, Pin, Result, Serialize, Value};
mod lyrics;
use lyrics::Unit;

const MIDI: [&[u32]; 6] = [
    &[57, 60, 64, 62, 60, 59, 57, 55],
    &[55, 60, 62, 64, 62, 60, 59, 57],
    &[57, 60, 64, 62, 60, 59, 57, 55],
    &[55, 60, 62, 64, 62, 60, 62, 64],
    &[69, 67, 64, 65, 64, 62, 64, 67],
    &[69, 67, 64, 62, 59, 60],
];
const A: &[u32] = &[65, 112, 200, 294, 366, 422, 524, 592];
const B: &[u32] = &[35, 100, 168, 230, 310, 400, 500, 580];
const STARTS: [&[u32]; 6] = [
    A,
    B,
    A,
    B,
    &[16, 150, 200, 255, 330, 400, 500, 580],
    &[16, 150, 200, 265, 410, 535],
];
const BASE: &str = "arguments.song.score";
const RATE: f64 = 44100.;
const HOP: i32 = 512;

#[derive(Serialize, Clone, Debug)]
pub(in crate::models) struct Score {
    version: u32,
    ticks_per_beat: u32,
    notes: Vec<Note>,
}

#[derive(Serialize, Clone, Debug)]
struct Note {
    line: u32,
    syllable: u32,
    start: u32,
    length: u32,
    midi: u32,
}

fn invalid(path: &str, suggestion: &str) -> Value {
    failure(
        "invalid_score",
        &format!("{BASE}{path}"),
        "Invalid song score.",
        suggestion,
    )
}

fn at(i: usize, field: &str, suggestion: &str) -> Value {
    invalid(&format!(".notes[{i}].{field}"), suggestion)
}

fn fields(v: &Value, path: &str, names: &[&str]) -> Result<()> {
    let obj = v
        .as_object()
        .ok_or_else(|| invalid(path, "Supply a JSON object."))?;
    for key in obj.keys() {
        if !names.contains(&key.as_str()) {
            return Err(invalid(
                &format!("{path}.{key}"),
                "Remove the unsupported field.",
            ));
        }
    }
    Ok(())
}

impl Score {
    // A hundred ticks captures the original motif. The alternate resolution is
    // also divisible by every possible interpolation denominator (4 through 8).
    fn template(counts: [usize; 6]) -> Self {
        let tp = if (0..6).all(|i| counts[i] == MIDI[i].len()) {
            100
        } else {
            84000
        };
        let mut notes = Vec::new();
        for (i, n) in counts.into_iter().enumerate() {
            let s = STARTS[i];
            let start = |j: usize| {
                let scale = tp / 100;
                i as u32 * 8 * tp
                    + if j == n {
                        742 * scale
                    } else if n == s.len() {
                        s[j] * scale
                    } else {
                        s[0] * scale + j as u32 * (s[s.len() - 1] - s[0]) * scale / (n - 1) as u32
                    }
            };
            for j in 0..n {
                let k = ((j * (s.len() - 1)) as f64 / (n - 1) as f64).round_ties_even() as usize;
                notes.push(Note {
                    line: i as u32 + 1,
                    syllable: j as u32 + 1,
                    start: start(j),
                    length: start(j + 1) - start(j),
                    midi: MIDI[i][k],
                });
            }
        }
        Self {
            version: 1,
            ticks_per_beat: tp,
            notes,
        }
    }

    pub(in crate::models) fn parse(v: &Value) -> Result<Self> {
        fields(v, "", &["version", "ticks_per_beat", "notes"])?;
        if v["version"].as_u64() != Some(1) {
            return Err(invalid(".version", "Use integer version 1."));
        }
        let Some(tp @ (100 | 84000)) = v["ticks_per_beat"].as_u64() else {
            return Err(invalid(
                ".ticks_per_beat",
                "Use 100 or 84000 integer ticks per beat.",
            ));
        };
        let tp = tp as u32;
        let raw = v["notes"]
            .as_array()
            .filter(|a| (30..=54).contains(&a.len()))
            .ok_or_else(|| invalid(".notes", "Supply 30 to 54 ordered notes across six lines."))?;
        let mut notes = Vec::with_capacity(raw.len());
        let (mut line, mut count, mut end) = (1, 0, 0);
        for (i, r) in raw.iter().enumerate() {
            fields(
                r,
                &format!(".notes[{i}]"),
                &["line", "syllable", "start", "length", "midi"],
            )?;
            let number = |key: &str, lo: u32, hi: u32| -> Result<u32> {
                r[key]
                    .as_u64()
                    .filter(|n| (lo as u64..=hi as u64).contains(n))
                    .map(|x| x as u32)
                    .ok_or_else(|| at(i, key, &format!("Use an integer from {lo} through {hi}.")))
            };
            let l = number("line", 1, 6)?;
            if l == line + 1 && count >= 5 {
                line = l;
                count = 0;
            }
            if l != line {
                return Err(at(
                    i,
                    "line",
                    "Use lines 1 through 6 in order, with 5 to 9 syllables each.",
                ));
            }
            count += 1;
            let syllable = number("syllable", 1, 9)?;
            if syllable != count {
                return Err(at(
                    i,
                    "syllable",
                    &format!(
                        "Expected syllable {count} of line {line}. Use one note per syllable."
                    ),
                ));
            }
            let origin = (line - 1) * 8 * tp;
            let start = number("start", origin, origin + 74 * tp / 10)?;
            let length = number("length", tp / 5, 4 * tp)?;
            if start < end {
                return Err(at(
                    i,
                    "start",
                    &format!(
                        "Start at tick {end} or later. Notes must be ordered and cannot overlap."
                    ),
                ));
            }
            end = start + length;
            if end > origin + 76 * tp / 10 {
                return Err(at(
                    i,
                    "length",
                    &format!(
                        "End by tick {} to leave the phrase release.",
                        origin + 76 * tp / 10
                    ),
                ));
            }
            notes.push(Note {
                line,
                syllable,
                start,
                length,
                midi: number("midi", 48, 76)?,
            });
        }
        if line != 6 || count < 5 {
            return Err(invalid(
                ".notes",
                "Complete all six lines with at least five notes each.",
            ));
        }
        Ok(Self {
            version: 1,
            ticks_per_beat: tp,
            notes,
        })
    }
}

#[derive(Serialize)]
pub(super) struct Resolution {
    pub score: Score,
    pub lines: Vec<Line>,
}

// All sample positions refer to the complete preview, before any mix delay.
// The provider gets exactly this plan, with no second pass over the lyrics.
#[derive(Serialize)]
pub(super) struct Line {
    pub notes: Vec<Target>,
    origin_frame: i32,
    phones: Vec<String>,
    hops: Vec<i32>,
}

#[derive(Serialize)]
pub(super) struct Target {
    line: u32,
    syllable: u32,
    midi: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    word: Option<String>,
    start_frame: i32,
    end_frame: i32,
    start_error_frames: f64,
    end_error_frames: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    onset_frame: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vowel_end_frame: Option<i32>,
}

fn rounded(n: f64) -> i32 {
    n.round_ties_even() as i32
}

impl Line {
    fn build(
        index: usize,
        offset: usize,
        notes: &[Note],
        units: Option<&[Unit]>,
        tp: u32,
        duration: u64,
    ) -> Result<Self> {
        let beat = duration as f64 / 52000.;
        let preroll = if units.is_some() { 0.18 } else { 0. };
        let origin_frame = rounded((index as f64 * 8. * beat - preroll) * RATE);
        let mut line = Self {
            origin_frame,
            phones: vec![],
            hops: vec![],
            notes: Vec::new(),
        };
        let mut sustain = 0;
        let mut previous = 0;
        for (j, n) in notes.iter().enumerate() {
            let i = offset + j;
            let origin = index as u32 * 8 * tp;
            let a = (n.start - origin) as f64 / tp as f64;
            let b = (n.start + n.length - origin) as f64 / tp as f64;
            let exact = |tick: u32| tick as f64 / tp as f64 * beat * RATE;
            let mut start = rounded((index as f64 * 8. + a) * beat * RATE);
            let mut end = start + rounded((b - a) * beat * RATE);
            let mut onset = None;
            let mut vowel_end = None;
            if let Some(units) = units {
                let unit = &units[j];
                let hop = |s: f64| rounded((s * beat + 0.18) * RATE / HOP as f64);
                let (left, right) = (hop(a), hop(b));
                start = origin_frame + left * HOP;
                end = origin_frame + right * HOP;
                let (lead, tail) = unit.durations(right - left);
                let ahead = lead.iter().sum::<i32>();
                let gap = j == 0 || notes[j - 1].start + notes[j - 1].length < n.start;
                if gap {
                    if start - ahead * HOP < 0 {
                        return Err(at(
                            i,
                            "start",
                            "Move the first vowel later to keep its consonants inside the preview.",
                        ));
                    }
                    if left - previous - ahead < 2 {
                        return Err(at(
                            i, "start",
                            "Leave enough rest for the incoming consonants and two silence hops, or join the notes.",
                        ));
                    }
                    line.phones.push("SP".into());
                    line.hops.push(left - previous - ahead);
                } else {
                    // A legato onset borrows time from the previous vowel, never its coda.
                    line.hops[sustain] -= ahead;
                    if line.hops[sustain] < 2 {
                        return Err(at(
                            i,
                            "start",
                            "Lengthen the previous note or leave a larger gap for this onset.",
                        ));
                    }
                    let last = &mut line.notes[j - 1];
                    last.vowel_end_frame = Some(last.vowel_end_frame.unwrap() - ahead * HOP);
                }
                previous = right;
                onset = Some(start - ahead * HOP);
                let held = right - left - tail.iter().sum::<i32>();
                if held < 2 {
                    return Err(at(
                        i,
                        "length",
                        "Lengthen this note to fit its vowel and final consonants.",
                    ));
                }
                vowel_end = Some(start + held * HOP);
                sustain = line.hops.len() + lead.len();
                line.phones
                    .extend(unit.phones.iter().map(|p| format!("en/{p}")));
                line.hops.extend(lead);
                line.hops.push(held);
                line.hops.extend(tail);
            }
            line.notes.push(Target {
                line: n.line,
                syllable: n.syllable,
                midi: n.midi,
                word: units.map(|u| u[j].word.clone()),
                start_frame: start,
                end_frame: end,
                start_error_frames: start as f64 - exact(n.start),
                end_error_frames: end as f64 - exact(n.start + n.length),
                onset_frame: onset,
                vowel_end_frame: vowel_end,
            });
        }
        if units.is_some() {
            line.phones.push("SP".into());
            line.hops
                .push(rounded((8. * beat + 0.24) * RATE / HOP as f64) - previous);
        }
        Ok(line)
    }
}

pub(super) fn resolve(
    home: &Path,
    plan: &super::Plan,
    pins: &[Pin],
    budget: &Budget,
) -> Result<Resolution> {
    let units = if let Some(text) = plan.settings["lyrics"].as_str() {
        let pin = pins
            .iter()
            .find(|p| p.key == "dictionary")
            .ok_or_else(crashed)?;
        // Only this small lexicon is processed here. The model graphs stream straight to the child.
        let mut dict = Vec::with_capacity(pin.bytes);
        preview::send_asset(home, &mut dict, (pin.file, pin.bytes, pin.sha256), budget)?;
        Some(lyrics::resolve(text, &dict, budget)?)
    } else {
        None
    };
    let score = plan.score.clone().unwrap_or_else(|| {
        Score::template(std::array::from_fn(|i| {
            units.as_ref().map_or(MIDI[i].len(), |lines| lines[i].len())
        }))
    });
    let mut lines = Vec::new();
    let mut pos = 0;
    for i in 0..6 {
        let count = score.notes[pos..]
            .iter()
            .take_while(|n| n.line == i as u32 + 1)
            .count();
        let mapping = units.as_ref().map(|u| u[i].as_slice());
        if let Some(words) = mapping {
            if count != words.len() {
                let help = format!("Line {} resolves to {} syllables but has {count} notes. Supply exactly one per syllable.",i+1,words.len());
                return Err(at(pos + count.min(words.len()), "syllable", &help));
            }
        }
        lines.push(Line::build(
            i,
            pos,
            &score.notes[pos..pos + count],
            mapping,
            score.ticks_per_beat,
            plan.settings["duration_ms"].as_u64().unwrap(),
        )?);
        pos += count;
    }
    Ok(Resolution { score, lines })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ear_net::Cancel;
    use serde_json::json;
    use std::time::{Duration, Instant};

    fn original() -> Value {
        let v: Value = serde_json::from_str(include_str!(
            "../../../../../examples/song-preview/original.json"
        ))
        .unwrap();
        v["score"].clone()
    }

    #[test]
    fn original_and_alternate_grids_round_trip_without_reordering() {
        assert_eq!(json!(Score::template([8, 8, 8, 8, 8, 6])), original());
        for n in 5..=9 {
            let t = Score::template([n; 6]);
            assert_eq!(t.notes.len(), 6 * n);
            let parsed = Score::parse(&json!(t)).unwrap();
            assert_eq!(json!(t), json!(parsed));
            for (i, notes) in t.notes.chunks_exact(n).enumerate() {
                assert_eq!(notes.last().unwrap().midi, *MIDI[i].last().unwrap());
                for duration in [30000, 32500, 35000] {
                    let l = Line::build(i, i * n, notes, None, t.ticks_per_beat, duration).unwrap();
                    for note in l.notes {
                        assert!(
                            note.start_error_frames.abs() <= 0.50001
                                && note.end_error_frames.abs() <= 1.00001
                        );
                        assert!(note.onset_frame.is_none());
                    }
                }
            }
        }
    }

    #[test]
    fn reject_unknown_fractional_overlapping_missing_and_misordered_targets_at_their_fields() {
        for (field, x) in [
            ("midi", json!(77)),
            ("midi", json!(47)),
            ("midi", json!(60.5)),
            ("start", json!(3599)),
            ("start", json!(4000)),
            ("length", json!(19)),
            ("length", json!(401)),
            ("length", Value::Null),
            ("syllable", json!(7)),
            ("line", json!(3)),
            ("tie", json!(true)),
            ("path", json!("x")),
        ] {
            let mut bad = original();
            bad["notes"][37][field] = x;
            let err = Score::parse(&bad).unwrap_err();
            assert_eq!(
                err["errors"][0]["path"],
                format!("{BASE}.notes[37].{field}")
            );
        }
        for (field, x) in [
            ("version", json!(2)),
            ("ticks_per_beat", json!(0)),
            ("unknown", json!(1)),
            ("notes", json!([])),
        ] {
            let mut bad = original();
            bad[field] = x;
            assert_eq!(
                Score::parse(&bad).unwrap_err()["errors"][0]["path"],
                format!("{BASE}.{field}")
            );
        }
        let mut bad = original();
        bad["notes"][45]["length"] = json!(250);
        assert!(Score::parse(&bad).is_err());
        bad = original();
        bad["notes"].as_array_mut().unwrap().remove(37);
        assert!(Score::parse(&bad).is_err());
        bad = original();
        bad["notes"][0].as_object_mut().unwrap().remove("start");
        assert_eq!(
            Score::parse(&bad).unwrap_err()["errors"][0]["path"],
            format!("{BASE}.notes[0].start")
        );
    }

    #[test]
    fn consonants_use_real_syllables_and_gaps_must_fit_on_the_grid() {
        let budget = Budget {
            deadline: Instant::now() + Duration::from_secs(2),
            cancel: Cancel::new(),
        };
        let lex=b"stay S T EY1\ntill T IH1 L\nthe DH AH0\nsignal S IH1 G N AH0 L\nturns T ER1 N Z\nto T UW1\ngold G OW1 L D\n";
        let units = lyrics::resolve("Stay till the signal turns to gold", lex, &budget).unwrap();
        let mut score = Score::parse(&original()).unwrap();
        let line = |notes: &[Note]| Line::build(4, 32, notes, Some(&units[0]), 100, 32500);
        let notes = &mut score.notes[32..40];
        let grid = line(notes).unwrap();
        let t = &grid.notes[5];
        assert_eq!(t.word.as_deref(), Some("turns"));
        assert_eq!(t.start_frame, 992334);
        assert_eq!(t.onset_frame, Some(t.start_frame - 9 * 512));
        // The n and z coda and the incoming t each take nine provider hops.
        assert_eq!(t.vowel_end_frame, Some(t.end_frame - (9 + 9 + 9) * 512));
        assert_eq!(grid.phones.len(), grid.hops.len());
        let mut frame = grid.origin_frame;
        let mut vowel = false;
        for (p, n) in grid.phones.iter().zip(&grid.hops) {
            if p == "en/er" {
                assert_eq!(t.start_frame, frame);
                assert_eq!(t.vowel_end_frame, Some(frame + n * 512));
                vowel = true;
            }
            frame += n * 512;
        }
        assert!(vowel);
        notes[4].length -= 1;
        assert_eq!(
            line(notes).err().unwrap()["errors"][0]["path"],
            format!("{BASE}.notes[37].start")
        );
        notes[4].length -= 40;
        let gap = line(notes).unwrap();
        assert_eq!(gap.phones.iter().filter(|p| *p == "SP").count(), 3);
        assert!(gap.notes[4].end_frame < gap.notes[5].onset_frame.unwrap());
        assert_eq!(grid.hops.iter().sum::<i32>(), gap.hops.iter().sum::<i32>());
        let failure = lyrics::resolve("Stay now", lex, &budget).err().unwrap();
        assert_eq!(failure["word_index"], 1);
    }
}
