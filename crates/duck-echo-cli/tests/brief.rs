//! Public CLI contract for the opt-in short reply.
use serde_json::Value;
use std::process::Command;

fn run(args: &[&str], ok: bool) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_duck-echo"))
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn check_series(full: &Value, brief: &Value) {
    for key in ["pitch_track", "energy_over_time", "onsets", "peaks"] {
        let series = if key == "energy_over_time" {
            &full[key]["rms_dbfs"]
        } else {
            &full[key]
        };
        assert_eq!(brief["omitted"][key], series.as_array().unwrap().len());
        assert!(brief.get(key).is_none());
    }
    for key in [
        "summary",
        "loudness_method",
        "loudness_lufs",
        "clipping",
        "peak_dbfs",
        "ending",
        "frames",
    ] {
        assert_eq!(brief[key], full[key], "{key}");
    }
}

#[test]
fn whitespace_is_independent_of_brief_and_comparison_keeps_deltas() {
    let full = run(&["analyze", "preset:coin"], true);
    assert_eq!(full, run(&["analyze", "preset:coin", "--compact"], true));
    let brief = run(&["analyze", "preset:coin", "--brief"], true);
    check_series(&full, &brief);
    assert_eq!(
        brief,
        run(&["analyze", "preset:coin", "--brief", "--compact"], true)
    );
    let diff = run(&["compare", "preset:coin", "preset:explosion"], true);
    let short = run(
        &["compare", "preset:coin", "preset:explosion", "--brief"],
        true,
    );
    for key in ["a", "b"] {
        check_series(&diff[key], &short[key]);
    }
    for key in ["delta", "summary", "identical", "correlation"] {
        assert_eq!(diff[key], short[key]);
    }
}

#[test]
fn brief_render_implies_json_and_keeps_files_and_errors() {
    let args = [
        "render",
        "preset:coin",
        "-o",
        "brief.wav",
        "--seed",
        "42",
        "--json",
    ];
    let full = run(&args, true);
    let read = |path: &str| {
        std::fs::read(std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(path)).unwrap()
    };
    let before = [read("brief.wav"), read("brief.wav.json")];
    let mut brief_args = args;
    brief_args[6] = "--brief";
    let brief = run(&brief_args, true);
    check_series(&full["analysis"], &brief["analysis"]);
    assert_eq!([read("brief.wav"), read("brief.wav.json")], before);
    for key in ["asset", "asset_file", "output", "seed", "ok", "warnings"] {
        assert_eq!(full[key], brief[key]);
    }
    let invalid = [
        "render",
        "preset:coin",
        "--per-track",
        "--brief",
        "-o",
        "invalid.wav",
    ];
    let error = run(&invalid, false);
    assert_eq!(error["ok"], false);
    assert_eq!(error["errors"][0]["path"], "--per_track");
}
