//! CMUdict first pronunciations, with the bank's English phone mapping.
use super::{bad_lyrics, Budget, Result};
use std::collections::BTreeMap;

pub(super) struct Unit {
    pub word: String,
    pub phones: Vec<String>,
    vowel: usize,
}

impl Unit {
    pub fn durations(&self, hops: i32) -> (Vec<i32>, Vec<i32>) {
        let weight = |p: &String| match p.as_str() {
            "s" | "sh" | "z" | "ch" | "f" | "th" | "t" | "l" | "n" | "r" => 9,
            _ => 6,
        };
        let total: i32 = self
            .phones
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.vowel)
            .map(|(_, p)| weight(p))
            .sum();
        let scale = (hops as f64 * 0.65 / total.max(1) as f64).min(1.);
        let lengths = |slice: &[String]| {
            slice
                .iter()
                .map(|p| super::rounded(weight(p) as f64 * scale).max(1))
                .collect()
        };
        (
            lengths(&self.phones[..self.vowel]),
            lengths(&self.phones[self.vowel + 1..]),
        )
    }
}

fn split(word: &str, entry: &str) -> Vec<Unit> {
    let mut phones: Vec<_> = entry
        .split('#')
        .next()
        .unwrap()
        .split_ascii_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    if matches!(phones.as_slice(),[t,r,..] if t=="t" && r=="r") {
        phones[0] = "ch".into();
    }
    let vowels: Vec<_> = phones
        .iter()
        .enumerate()
        .filter(|(_, p)| p.ends_with(|c: char| c.is_ascii_digit()))
        .map(|(i, _)| i)
        .collect();
    let mut start = 0;
    let mut out = Vec::new();
    for (n, &i) in vowels.iter().enumerate() {
        let end = vowels
            .get(n + 1)
            .map_or(phones.len(), |next| (i + 1).max(next - 1));
        if phones[i] == "ah0" {
            phones[i] = "ax".into()
        } else {
            phones[i].pop();
        }
        out.push(Unit {
            word: word.to_owned(),
            phones: phones[start..end].to_vec(),
            vowel: i - start,
        });
        start = end;
    }
    out
}

pub(super) fn resolve(text: &str, dict: &[u8], budget: &Budget) -> Result<Vec<Vec<Unit>>> {
    let words: Vec<Vec<_>> = text
        .split('\n')
        .map(|s| {
            s.split(|c: char| !c.is_ascii_alphabetic() && c != '\'')
                .filter(|s| !s.is_empty())
                .collect()
        })
        .collect();
    let mut lex: BTreeMap<_, _> = words
        .iter()
        .flatten()
        .map(|word| (word.to_ascii_lowercase(), None))
        .collect();
    for (i, row) in dict.split(|&b| b == b'\n').enumerate() {
        if i % 4096 == 0 {
            budget.check()?;
        }
        let Ok(row) = std::str::from_utf8(row) else {
            continue;
        };
        if let Some((word, entry)) = row.split_once(' ') {
            if let Some(value) = lex.get_mut(word) {
                *value = Some(entry);
            }
        }
    }
    let mut result = Vec::new();
    for (i, line) in words.iter().enumerate() {
        let mut units = Vec::new();
        for (j, word) in line.iter().enumerate() {
            let syllables = lex[&word.to_ascii_lowercase()]
                .map(|entry| split(word, entry))
                .unwrap_or_default();
            if syllables.is_empty() {
                let mut err = bad_lyrics(Some(i));
                err["errors"][0]["message"] = format!(
                    "No supported pronunciation for '{word}' at line {}, word {}.",
                    i + 1,
                    j + 1
                )
                .into();
                err["word_index"] = j.into();
                return Err(err);
            }
            units.extend(syllables);
        }
        if !(5..=9).contains(&units.len()) {
            return Err(bad_lyrics(Some(i)));
        }
        result.push(units);
    }
    Ok(result)
}
