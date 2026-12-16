//! Never adopt a cached answer or write the normal Ear log for private data.
use super::{failure, interval, source::Part, Budget, Path, PathBuf, Result};
use crate::ear::{EarConfig, LONGEST_HEARD};
use duck_echo_ear::{Ear, Settings};
use serde_json::{json, Value};
use std::io::Write;

pub(super) fn absent(reason: &str) -> Value {
    json!({"status":"unavailable","reason":reason})
}
pub(super) fn exclusive() -> bool {
    std::env::var_os("DUCK_ECHO_REVIEW_EXCLUSIVE").as_deref() == Some(std::ffi::OsStr::new("1"))
}

pub(super) fn ear(
    home: &Path,
    projects: &[PathBuf],
    part: &Part,
    vocal: Option<bool>,
    budget: &Budget,
) -> Result<Value> {
    if !exclusive() {
        return Ok(absent(
            "Set DUCK_ECHO_REVIEW_EXCLUSIVE=1 only after stopping other model workloads.",
        ));
    }
    let Ok(config) = EarConfig::from_environment(None) else {
        return Ok(absent("Invalid Ear configuration."));
    };
    let (file, _) = config.locate();
    if !file.is_absolute() || !file.is_file() {
        return Ok(absent("No trusted local Duck Ear program."));
    }
    let program = config.program_for(&file);
    for p in [&file, &program.command] {
        if !p.is_absolute()
            || !p.is_file()
            || !p.canonicalize().is_ok_and(|p| {
                !p.starts_with(home)
                    && projects
                        .iter()
                        .all(|d| d.canonicalize().is_ok_and(|d| !p.starts_with(d)))
            })
        {
            return Ok(absent(
                "Use an absolute Ear launcher and interpreter outside the project and model home.",
            ));
        }
    }
    let mut settings = Settings::new(program);
    settings.times = config.times;
    let interrupted = || budget.check().is_err();
    let mut ear = match Ear::start_until(&settings, &interrupted) {
        Ok(ear) => ear,
        Err(_) => {
            budget.check()?;
            return Ok(absent("Ear failed to start or greet."));
        }
    };
    budget.check()?;
    if !ear.hello().can("score") {
        return Ok(absent("This Ear has no score capability."));
    }
    let text = match (part.role, vocal) {
        ("speech", _) => "spoken English",
        (_, Some(true)) => "music with singing",
        _ => "music",
    };
    let frames = part
        .audio
        .frames()
        .min((LONGEST_HEARD * part.audio.sample_rate as f64) as usize);
    let io = || {
        failure(
            "preview_io",
            "ear",
            "Cannot stage the bounded Ear excerpt.",
            "Check model home free space and permissions.",
        )
    };
    let mut wav = tempfile::Builder::new()
        .prefix("ear-review-")
        .suffix(".wav")
        .tempfile_in(home)
        .map_err(|_| io())?;
    wav.write_all(&part.slice(0, frames)).map_err(|_| io())?;
    let mut params = json!({"texts":[text]});
    params["wav"] = wav.path().to_str().ok_or_else(io)?.into();
    let response = ear.call_until(
        "score",
        params,
        settings.times.load_score,
        &mut |_| {},
        &interrupted,
    );
    budget.check()?;
    let Ok(value) = response else {
        return Ok(absent("Duck Ear score failed."));
    };
    if ear.hello().stub || value["stub"] == true {
        return Ok(
            json!({"status":"unavailable","stub":true,"reason":"Protocol stub answered. No model listened."}),
        );
    }
    let Some(model) = ear
        .hello()
        .models
        .iter()
        .find(|m| m.role == "score" && m.name.len() <= 128 && m.revision.len() <= 128)
    else {
        return Ok(absent("Missing Ear model identity."));
    };
    let score = &value["scores"][0];
    if score["text"] != text
        || !score["match"]
            .as_f64()
            .is_some_and(|x| (0.0..=1.).contains(&x))
    {
        return Ok(absent("Invalid Ear score."));
    }
    Ok(
        json!({"status":"measured","role":part.role,"region":interval(0,frames,part.audio.sample_rate as usize),
        "method":"Duck Ear protocol 1 score","model":model.name,"revision":model.revision,"query":text,"semantic_match":score["match"],
        "limits":"0–1 preset-relative semantic match. Model may crop input. No probability, word, pitch or naturalness verdict."}),
    )
}
