//! Opt-in short views of successful measurements. Only the reply
//! changes. Render, validation, asset writing and diagnostics run normally.

use crate::{notecheck::NoteCheck, Analysis, Comparison, Measured, Rendered};
use serde_json::{json, Value};

// Match the MCP and CLI spelling of f32 measurements. Converting directly
// to Value widens f32 to f64 before formatting the numbers.
fn value(report: &impl serde::Serialize) -> Value {
    serde_json::from_str(&serde_json::to_string(report).expect("serializable report"))
        .expect("valid JSON")
}

// Drop the samples before building JSON. Do not return empty arrays that
// a client could mistake for "no onsets" or "no pitch detected".
fn take_series(a: &mut Analysis) -> Value {
    let counts = json!({
        "pitch_track": a.pitch_track.len(),
        "onsets": a.onsets.len(),
        "energy_over_time": a.energy_over_time.rms_dbfs.len(),
        "peaks": a.peaks.len(),
    });
    a.pitch_track.clear();
    a.onsets.clear();
    a.energy_over_time.rms_dbfs.clear();
    a.peaks.clear();
    counts
}

fn mark_series(analysis: &mut Value, counts: Value) {
    let fields = analysis.as_object_mut().expect("analysis object");
    for key in counts.as_object().expect("series counts").keys() {
        fields.remove(key);
    }
    fields.insert("omitted".into(), counts);
}

// Keep the first five problems across the entire arrangement, in the same
// order as full output. Explicit --notes always gets the complete check.
fn limit_check(check: &mut NoteCheck) -> Option<Value> {
    if check.tracks.iter().any(|t| t.notes.is_some()) {
        return None;
    }
    const LIMIT: usize = 5;
    let tracks = check.tracks.len();
    let mut problems = 0;
    let mut by_status = std::collections::BTreeMap::new();
    let mut extra_onsets = 0;
    check.tracks.retain_mut(|track| {
        let remaining = LIMIT.saturating_sub(problems);
        problems += track.problems.len();
        for problem in &track.problems {
            *by_status.entry(problem.status.clone()).or_insert(0usize) += 1;
        }
        track.problems.truncate(remaining);
        extra_onsets += track.extra_onsets.len();
        track.extra_onsets.clear();
        !track.problems.is_empty()
    });
    Some(json!({
        "tracks_total": tracks,
        "tracks_omitted": tracks - check.tracks.len(),
        "problems_total": problems,
        "problems_by_status": by_status,
        "problems_omitted": problems.saturating_sub(LIMIT),
        "extra_onsets_omitted": extra_onsets,
    }))
}

fn measurement(
    report: &impl serde::Serialize,
    series: Value,
    counts: Option<Value>,
    render: bool,
) -> Value {
    let mut result = value(report);
    if let Some(counts) = counts {
        result["note_check"]["detail"] = counts;
    }
    let analysis = if render {
        &mut result["analysis"]
    } else {
        &mut result
    };
    mark_series(analysis, series);
    result
}

/// Analysis with bounded note diagnostics and no mix sample arrays.
pub fn analyze(mut report: Measured) -> Value {
    let series = take_series(&mut report.analysis);
    let counts = report.note_check.as_mut().and_then(limit_check);
    measurement(&report, series, counts, false)
}

/// Keep all render metadata, including warnings, assets and loop checks.
/// No note check is added if the caller did not measure notes.
pub fn render(mut report: Rendered) -> Value {
    let series = take_series(&mut report.analysis);
    let counts = report.note_check.as_mut().and_then(limit_check);
    measurement(&report, series, counts, true)
}

/// Keep the comparison, deltas and both sets of scalar measurements.
pub fn compare(mut report: Comparison) -> Value {
    let a = take_series(&mut report.a);
    let b = take_series(&mut report.b);
    let mut result = value(&report);
    mark_series(&mut result["a"], a);
    mark_series(&mut result["b"], b);
    result
}
