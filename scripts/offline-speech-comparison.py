"""Private Phase 5.6 listening study. Run with existing, trusted local assets.
Generate all fixed cells before decoding or unblinding. See docs/speech-comparison.md.
"""
import argparse
import array
import hashlib
import importlib.util
import itertools
import json
import math
import os
from pathlib import Path
import secrets
import shutil
import sys
import tempfile
import time
import wave

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("demo", HERE / "offline-model-demo.py")
demo = importlib.util.module_from_spec(spec)
spec.loader.exec_module(demo)
# Keep protocol bodies out of normal logs. Save only the explicit study evidence.
demo.log = lambda **_: None
RATE = 24000
SPEED = 0.96
BLENDS = {"original": (.52, .31, .17), "alternate": (.20, .20, .60)}
SPEECH = ("kokoro-v1.0.onnx", "voices-v1.0.bin")
ASR = ("tokens.txt", "encoder-epoch-99-avg-1.onnx", "decoder-epoch-99-avg-1.onnx",
       "joiner-epoch-99-avg-1.onnx")


def save(path, value):
    with path.open("x", encoding="utf-8") as f:
        json.dump(value, f, indent=2)
        f.write("\n")


def permutations(seed, group, names):
    def key(name):
        return hashlib.sha256(f"{seed}/{group}/{name}".encode("ascii")).digest()
    return sorted(names, key=key)


def design(seed):
    trials = {}
    labels = {}
    for index, passage in enumerate(("neutral", "horror"), 1):
        base = json.loads((HERE.parent / "examples/speech" / (passage + ".json")).read_bytes())
        sentences = [line["text"] for line in base["lines"]]
        ordered = []
        for style, context in itertools.product(BLENDS, ("paragraph", "lines")):
            name = "-".join([passage, style, context])
            ordered.append(name)
            texts = [" ".join(sentences)] if context == "paragraph" else sentences
            scene = dict(style=style, lines=[dict(text=t, speed=SPEED, pause_after_ms=0) for t in texts])
            for take in (1, 2):
                trials[f"{name}-{take}"] = dict(passage=passage, context=context, take=take, scene=scene)
        for letter, name in zip("ABCD", permutations(seed, passage, ordered)):
            labels[f"Set-{index}-{letter}.wav"] = name + "-1"
    return dict(seed=seed, rate=RATE, trials=trials, labels=labels,
                order=permutations(seed, "generation", trials))


def meter(path):
    raw = demo.cli("analyze", "--brief", "--compact", str(path.resolve()))
    assert raw["loudness_method"] == "bs1770_gated"
    assert raw["channels"] == 1 and raw["sample_rate"] == RATE
    assert not raw["clipping"]["clipped"]
    return {k: raw[k] for k in ("frames", "loudness_lufs", "peak_dbfs", "rms_dbfs")}


def samples(path):
    with wave.open(str(path), "rb") as wav:
        assert wav.getparams()[:3] == (1, 2, RATE)
        pcm = array.array("h", wav.readframes(wav.getnframes()))
        if sys.byteorder != "little":
            pcm.byteswap()
        assert len(pcm) == wav.getnframes()
        return pcm


def match_gain(pcm, gain):
    scaled = array.array("h", (round(v * gain) for v in pcm))
    if sys.byteorder != "little":
        scaled.byteswap()
    return scaled.tobytes()


def blind_copies(folder, labels):
    native = folder / "native"
    levels = {name: meter(native / (name + ".wav")) for name in sorted(labels.values())}
    # One common target, with at least 4 dB sample headroom on the loudest crest.
    target = min(-23., *(m["loudness_lufs"] - m["peak_dbfs"] - 4. for m in levels.values()))
    destination = folder / "blind"
    destination.mkdir()
    key = {}
    for label, name in labels.items():
        before = levels[name]
        pcm = samples(native / (name + ".wav"))
        gain = 10 ** ((target - before["loudness_lufs"]) / 20.)
        path = destination / label
        with wave.open(str(path), "wb") as wav:
            wav.setparams((1, 2, RATE, 0, "NONE", ""))
            wav.writeframes(match_gain(pcm, gain))
        after = meter(path)
        assert before["frames"] == after["frames"] and after["peak_dbfs"] <= -3.99
        assert abs(after["loudness_lufs"] - target) < .05
        key[label] = dict(trial=name, gain_linear=gain, target_lufs=target, before=before,
                          after=after, sha256=demo.digest(path.read_bytes()))
    save(folder / "levels.json", key)


def checked_take(host, name, scene, take, folder):
    start = time.perf_counter()
    if take == 1:
        reply = host.model("speech_scene", "kokoro-v1", scene=scene)
    else:
        reply = demo.cli("model", "speech-scene", "kokoro-v1", json.dumps(scene))
    elapsed = time.perf_counter() - start
    demo.released(reply["released_pid"])
    demo.check_lease(None)
    assert reply["state"] == "unloaded" and not reply["pending"]
    assert reply["worker"]["load_count"] == 1 and reply["worker"]["verified_files"] == 2
    assert len(reply["lines"]) == len(scene["lines"]) == reply["worker"]["inference_count"]
    for line, expected in zip(reply["lines"], scene["lines"]):
        actual = line["settings"]
        assert all(actual[k] == v for k, v in expected.items()) and line["inserted_frames"] == 0
        assert actual["style"] == scene["style"]
        assert tuple(actual["blend"][n] for n in ("af_heart", "af_bella", "af_sarah")) == BLENDS[scene["style"]]
    ref = reply["review"]
    assert ref["file"] == reply["preview"]["file"] and Path(ref["file"]).name == ref["file"]
    wav = demo.home / ref["file"]
    assert demo.digest(wav.read_bytes()) == ref["sha256"] == reply["preview"]["sha256"]
    shutil.copyfile(wav, folder / "native" / (name + ".wav"))
    save(folder / "receipts" / (name + ".json"), reply)
    return dict(generation_s=elapsed, source_sha256=ref["sha256"], interface="mcp" if take == 1 else "cli")


def review(host, name, take, folder):
    reply = json.loads((folder / "receipts" / (name + ".json")).read_bytes())
    request = dict(reply["review"], asr=True)
    start = time.perf_counter()
    if take == 1:
        result = demo.cli("model", "review", json.dumps(request))
    else:
        result = host.model("review", review=request)
    elapsed = time.perf_counter() - start
    demo.check_lease(None)
    report = result["report"]
    assert report["version"] == 1 and report["source"]["sha256"] == request["sha256"]
    assert report["words"]["status"] == "measured"
    assert not report["integrity"][0]["channels"][0]["clip_threshold_samples"]
    timing = report["speech_timing"]
    assert len(timing["lines"]) == len(reply["lines"])
    assert all(row["identical"] for row in timing["lines"])
    assert all(j["inserted_frames"] == j["expected_frames"] == 0 for j in timing["joins"])
    assert demo.digest((demo.home / request["file"]).read_bytes()) == request["sha256"]
    assert not list(demo.home.glob("asr-*"))
    save(folder / "reports" / (name + ".json"), report)
    return elapsed


def run(options):
    if sys.platform.startswith("linux"):
        demo.deny_network()
        print("Linux seccomp active, socket creation denied.")
    folder = options.out.resolve()
    folder.mkdir(mode=0o700, parents=True, exist_ok=False)
    for sub in ("native", "receipts", "reports"):
        (folder / sub).mkdir()
    plan = design(secrets.token_hex(32))
    save(folder / "design.json", plan)
    measurements = {}
    with tempfile.TemporaryDirectory() as work:
        demo.home, demo.project = Path(work) / "home", Path(work) / "project"
        demo.home.mkdir()
        demo.project.mkdir()
        demo.env = {k: v for k, v in os.environ.items() if not k.startswith(("DUCK_ECHO_", "DUCK_EAR_"))}
        demo.env.update(DUCK_ECHO_MODEL_HOME=str(demo.home), DUCK_ECHO_EAR_HOME=str(Path(work) / "empty"),
                        DUCK_ECHO_SPEECH_PYTHON=str(options.python.absolute()), DUCK_ECHO_SPEECH_EXCLUSIVE="1",
                        DUCK_ECHO_REVIEW_PYTHON=str(options.asr_python.absolute()), DUCK_ECHO_REVIEW_EXCLUSIVE="1")
        demo.cli("do", "file_copy_from", '{"from":"preset:coin","to":"coin.toml"}', "--by", "agent")
        original = (demo.project / "coin.toml").read_bytes()
        edit = demo.cli("do", "sound_set", '{"file":"coin.toml","path":"layers[0].pitch.start","value":"C6"}',
                        "--by", "agent")
        before = demo.snapshot(demo.project)
        for asset in SPEECH:
            shutil.copyfile(options.data / asset, demo.home / asset)
        with demo.Host() as host:
            for i, name in enumerate(plan["order"], 1):
                trial = plan["trials"][name]
                measurements[name] = checked_take(host, name, trial["scene"], trial["take"], folder)
                print("Generated", i, "of", len(plan["order"]), flush=True)
            assert host.model("status")["state"] == "unloaded"
            # Retire only the temporary copies, never touch operator data.
            for asset in SPEECH:
                (demo.home / asset).unlink()
            for asset in ASR:
                shutil.copyfile(options.asr / asset, demo.home / asset)
            for i, name in enumerate(plan["order"], 1):
                trial = plan["trials"][name]
                measurements[name]["review_s"] = review(host, name, trial["take"], folder)
                print("Reviewed", i, "of", len(plan["order"]), flush=True)
            assert host.model("status")["state"] == "unloaded"
        save(folder / "timings.json", measurements)
        blind_copies(folder, plan["labels"])
        assert demo.snapshot(demo.project) == before
        demo.cli("do", "edit_undo", json.dumps(dict(expected_revision=edit["revision"])), "--by", "agent")
        assert (demo.project / "coin.toml").read_bytes() == original
    print("PASS full matrix, independent ASR, exact segments, leases, level matching, History and guarded Undo")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=HERE.parent / "target/release")
    for key in ("data", "python", "asr", "asr-python", "out"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--exclusive", action="store_true")
    args = demo.options = parser.parse_args()
    if not __debug__ or not args.exclusive:
        parser.error("Use assertions and --exclusive after stopping Ear and other heavy workloads.")
    run(args)
