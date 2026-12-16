//! Blind recognition is a one-use supervised worker. Only the host aligns
//! token times with a normalized copy of the source after worker exit.
use super::{
    failure, interval, optional, preview, source::Part, Budget, Guide, Line, Path, PathBuf, Result,
};
use preview::crashed;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};

const FILES: [(&str, usize, &str); 4] = [
    (
        "encoder-epoch-99-avg-1.onnx",
        91175339,
        "6d9e1e0907a950567705304e1c3f9d8e8fb8a16ff6017e4a7ba53493eaddd4aa",
    ),
    (
        "decoder-epoch-99-avg-1.onnx",
        2092621,
        "1621a13eaa7f6fc52380f025ee2a6a05b56a87754ab5a0f4f580a3928f3467a2",
    ),
    (
        "joiner-epoch-99-avg-1.onnx",
        1026405,
        "8d77c92e2ca649e0a5d2b7d27276c65421b90c523d9318b73523276e7f6b3e0f",
    ),
    (
        "tokens.txt",
        5048,
        "49e3c2646595fd907228b3c6787069658f67b17377c60aeb8619c4551b2316fb",
    ),
];
const PYTHON: &str = "DUCK_ECHO_REVIEW_PYTHON";

fn unavailable() -> Value {
    failure(
        "asr_runtime",
        PYTHON,
        "Cannot run offline recognition.",
        "Select an isolated, trusted Python with sherpa-onnx 1.12.40 and NumPy 2.2.6.",
    )
}

pub(super) fn check(
    home: &Path,
    projects: &[PathBuf],
    part: &Part,
    lines: &[Line],
    guide: &mut Guide,
    budget: &Budget,
) -> Result<Value> {
    if !optional::exclusive() || std::env::var_os(PYTHON).is_none() {
        return Ok(optional::absent(
            "Requires DUCK_ECHO_REVIEW_EXCLUSIVE=1 and DUCK_ECHO_REVIEW_PYTHON.",
        ));
    }
    if FILES.iter().all(|f| !home.join(f.0).exists()) {
        return Ok(optional::absent("Zipformer assets absent."));
    }
    let runtime = preview::Runtime {
        python: PYTHON,
        adapter: concat!(
            include_str!("../bootstrap.py"),
            "\n",
            include_str!("recognize.py")
        ),
        unavailable,
    };
    // Sherpa requires filenames. Never reopen the source by path after
    // hashing. Retain the private verified copies until the worker is reaped.
    let io = || {
        failure(
            "preview_io",
            "asr",
            "Cannot stage verified ASR files.",
            "Allow 95 MB free in the private home.",
        )
    };
    let dir = tempfile::Builder::new()
        .prefix("asr-")
        .tempdir_in(home)
        .map_err(|_| io())?;
    let (_, tokens) = preview::supervise(home, projects, &runtime, budget, |mut input, output| {
        let mut out = BufReader::new(output);
        input.write_all(b"?").map_err(|_| crashed())?;
        preview::capacity(preview::line(&mut out)?)?;
        let mut files = json!({});
        for (key, asset) in ["encoder", "decoder", "joiner", "tokens"]
            .into_iter()
            .zip(FILES)
        {
            let path = dir.path().join(asset.0);
            preview::send_asset(
                home,
                &mut std::fs::File::create_new(&path).map_err(|_| io())?,
                asset,
                budget,
            )?;
            files[key] = path.to_str().ok_or_else(io)?.into();
        }
        budget.check()?;
        writeln!(
            input,
            "{}",
            json!({"files":files,"frames":part.audio.frames()})
        )
        .map_err(|_| crashed())?;
        if preview::line::<Option<bool>>(&mut out)? != Some(true) {
            return Err(unavailable());
        }
        input.write_all(&part.bytes[44..]).map_err(|_| crashed())?;
        drop(input);
        let count: usize = preview::line(&mut out)?;
        if count > 512 {
            return Err(crashed());
        }
        let mut tokens = Vec::new();
        let mut last = 0;
        for _ in 0..count {
            let (t, s): (String, f64) = preview::line(&mut out)?;
            let at = (s * 24000.).round() as usize;
            if s < 0. || at < last || at > part.audio.frames() || t.len() > 64 || !t.is_ascii() {
                return Err(crashed());
            }
            last = at;
            tokens.push((t, at));
        }
        if !out.fill_buf().map_err(|_| crashed())?.is_empty() {
            return Err(crashed());
        }
        Ok(tokens)
    })?;
    budget.check()?;
    let mut words: Vec<(String, usize)> = Vec::new();
    for (token, frame) in tokens {
        if token.starts_with(' ') || words.is_empty() {
            words.push((String::new(), frame));
        }
        let w = &mut words.last_mut().unwrap().0;
        w.push_str(&normalized(&token));
        if w.len() > 80 || words.len() > 180 {
            return Err(crashed());
        }
    }
    words.retain(|w| !w.0.is_empty());
    Ok(align(lines, &words, guide))
}

fn normalized(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn align(lines: &[Line], words: &[(String, usize)], guide: &mut Guide) -> Value {
    let mut source = vec![];
    for (i, l) in lines.iter().enumerate() {
        for (j, word) in l.text.split_whitespace().enumerate() {
            for piece in word.split('-') {
                let key = normalized(piece);
                if !key.is_empty() {
                    source.push((key, i + 1, j));
                }
            }
        }
    }
    // Unit edit distance. Preserve a zero-cost boundary ambiguity when two
    // adjacent recognition tokens concatenate to one original word.
    let (n, m) = (source.len(), words.len());
    if m == 0 {
        return json!({"status":"inconclusive","role":"speech","method":"sherpa-onnx 1.12.40 Zipformer CPU",
            "reason":"No words recognized. Listen before inferring any omissions."});
    }
    let mut cost = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in cost.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, v) in cost[0].iter_mut().enumerate() {
        *v = j;
    }
    let split = |i: usize, j: usize| {
        i >= 1
            && j >= 2
            && source[i - 1].0.strip_prefix(&words[j - 2].0) == Some(words[j - 1].0.as_str())
    };
    for i in 1..=n {
        for j in 1..=m {
            let sub = usize::from(source[i - 1].0 != words[j - 1].0);
            let mut best = (cost[i - 1][j - 1] + sub).min(1 + cost[i - 1][j].min(cost[i][j - 1]));
            if split(i, j) {
                best = best.min(cost[i - 1][j - 2]);
            }
            cost[i][j] = best;
        }
    }
    let (mut i, mut j) = (n, m);
    let mut rows = vec![];
    let mut warnings = 0;
    while i + j > 0 {
        let (kind, take, heard) = if i > 0
            && j > 0
            && source[i - 1].0 == words[j - 1].0
            && cost[i][j] == cost[i - 1][j - 1]
        {
            ("aligned", 1, 1)
        } else if split(i, j) && cost[i][j] == cost[i - 1][j - 2] {
            ("word_boundary", 1, 2)
        } else if i > 0 && cost[i][j] == cost[i - 1][j] + 1 {
            ("omission", 1, 0)
        } else if j > 0 && cost[i][j] == cost[i][j - 1] + 1 {
            let repeated = (j > 1 && words[j - 2].0 == words[j - 1].0)
                || (j < m && words[j].0 == words[j - 1].0);
            (if repeated { "repetition" } else { "insertion" }, 0, 1)
        } else {
            ("substitution", 1, 1)
        };
        i -= take;
        j -= heard;
        let expected = source.get(i).filter(|_| take == 1);
        let from = if heard == 0 {
            j.checked_sub(1).map_or(0, |k| words[k].1)
        } else {
            words[j].1
        };
        let to = words.get(j + heard).map_or(guide.frames, |w| w.1);
        let suspect = !matches!(kind, "aligned" | "word_boundary");
        if suspect {
            warnings += 1;
            guide.add(
                190,
                "speech",
                kind,
                from,
                to,
                "Replay with the text hidden. Confirm the neighboring words before editing.",
            );
        }
        rows.push(json!({"kind":kind,"status":if suspect{"suspected"}else if heard==2{"inconclusive"}else{"measured"},
            "line":expected.map(|e|e.1),"word_index":expected.map(|e|e.2),"expected":expected.map(|e|&e.0),
            "observed":words[j..j+heard].iter().map(|w|w.0.as_str()).collect::<Vec<_>>().join(" "),
            "region":interval(from,to,24000)}));
    }
    rows.reverse();
    json!({"status":"measured","role":"speech","method":"sherpa-onnx 1.12.40 / LibriSpeech Zipformer small 2023-05-16, CPU modified beam search, blind, then edit distance v1",
        "asset_sha256":FILES.map(|f|f.2),"limits":"Token start to next word, approximate. Missing words bracketed by neighbors. Short words, contractions, punctuation and word boundaries can mislead. One-based line, original zero-based whitespace index. ASCII letters, lowercase, split hyphens.",
        "suspected":warnings,"alignment":rows})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn kinds(text: &str, observed: &str) -> Value {
        let mut guide = Guide {
            frames: 48000,
            rate: 24000,
            regions: vec![],
        };
        let line = Line {
            text: text.into(),
            start_frame: 0,
            end_frame: 48000,
            wav_sha256: String::new(),
            pause_after_ms: 0,
        };
        let words: Vec<_> = observed
            .split_whitespace()
            .enumerate()
            .map(|(i, s)| (s.into(), i * 7200))
            .collect();
        align(&[line], &words, &mut guide)
    }

    #[test]
    fn labeled_tokens_keep_original_indices_and_uncertainty() {
        let a = kinds("We can't go home.", "we cant home");
        assert_eq!(a["alignment"][2]["word_index"], 2);
        assert_eq!(a["alignment"][2]["kind"], "omission");
        assert_eq!(a["alignment"][2]["region"]["frames"], json!([7200, 14400]));
        assert_eq!(
            kinds("day one", "day two")["alignment"][1]["kind"],
            "substitution"
        );
        let r = kinds("Stop here.", "stop stop here");
        assert!(r["alignment"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["kind"] == "repetition"));
        assert_eq!(
            kinds("Outside", "out side")["alignment"][0]["kind"],
            "word_boundary"
        );
        assert_eq!(
            kinds("Four-year plan.", "four year plan")["alignment"][2]["word_index"],
            1
        );
        assert_eq!(kinds("Hello", "")["status"], "inconclusive");
    }
}
