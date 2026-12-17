"""Private operator audition. Requires an already approved agent pin and FFmpeg."""
import argparse
import array
import csv
import hashlib
import io
import json
import math
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import wave

LINES = ["This is my perfect plan, L!", "I knew you would come back.",
         "The last train leaves in five minutes."]
DIRECTIONS = ["restrained", "triumphant"]


def digest(data):
    return hashlib.sha256(data).hexdigest()


def levels(data):
    process = subprocess.run(["ffmpeg", "-hide_banner", "-nostats", "-threads", "1",
                              "-i", "pipe:0", "-af", "loudnorm=I=-23:TP=-3:LRA=7:print_format=json",
                              "-f", "null", "-"], input=data, capture_output=True, check=True)
    log = process.stderr.decode()
    measure = json.loads(log[log.rindex("{"):log.rindex("}")+1])
    values = dict(lufs=float(measure["input_i"]), true_peak_db=float(measure["input_tp"]))
    if not all(math.isfinite(v) for v in values.values()):
        raise ValueError("Unmeasurable audio")
    return values


def normalize(data, gain, rate):
    # Only convert rate when required to prevent the file format revealing the voice.
    data = subprocess.run(["ffmpeg", "-v", "error", "-i", "pipe:0", "-ac", "1",
                           "-ar", str(rate), "-f", "f32le", "pipe:1"],
                          input=data, capture_output=True, check=True).stdout
    converted = array.array("f", data)
    if sys.byteorder != "little":
        converted.byteswap()
    samples = array.array("h", (round(s*32768*10**(gain/20)) for s in converted))
    if sys.byteorder != "little":
        samples.byteswap()
    raw = io.BytesIO()
    with wave.open(raw, "wb") as target:
        target.setparams((1, 2, rate, 0, "NONE", ""))
        target.writeframes(samples.tobytes())
    return raw.getvalue()


def blind_test(raw, output, assisted=False):
    groups = [[f"baseline-{i}", f"clone-{i}"] for i in range(1, 4)]
    groups.append(["clone-1", *DIRECTIONS])
    if assisted:
        groups += [[f"clone-{i}", f"assisted-{i}"] for i in range(1, 4)]
    clips = {name: (raw / (name + ".wav")).read_bytes() for g in groups for name in g}
    before = {k: levels(v) for k, v in clips.items()}
    target = min(-23., *(m["lufs"] - m["true_peak_db"] - 4 for m in before.values()))
    rate = max(wave.open(io.BytesIO(v)).getframerate() for v in clips.values())
    blind = output / "blind"
    key = output / "answer-key"
    blind.mkdir()
    key.mkdir()
    measurements = {}
    with (output / "ratings.csv").open("x", newline="", encoding="utf-8") as f:
        sheet = csv.writer(f)
        sheet.writerow(["clip", "identity_1_5_or_NA", "naturalness_1_5", "emotion_1_5",
                        "intelligibility_1_5", "heard_words", "perceived_direction",
                        "cue_leak", "reference_leak", "missing_or_invented", "preference", "notes"])
        for i, group in enumerate(groups, 1):
            secrets.SystemRandom().shuffle(group)
            for letter, name in zip("ABC", group):
                label = f"{i:02d}-{letter}"
                gain = target - before[name]["lufs"]
                matched = normalize(clips[name], gain, rate)
                after = levels(matched)
                if abs(after["lufs"]-target) > .15 or after["true_peak_db"] > -3:
                    raise ValueError("Loudness verification failed")
                (blind / (label + ".wav")).write_bytes(matched)
                measurements[label] = dict(source=name, before=before[name], after=after, gain_db=gain,
                                           sha256=digest(matched), original_sha256=digest(clips[name]))
                sheet.writerow([label] + [""] * 11)
    (key / "assignment.json").write_text(json.dumps(measurements, indent=2))
    return len(measurements)


def study(args):
    if not shutil.which("ffmpeg"):
        raise SystemExit("Install FFmpeg first.")
    cli = args.cli.resolve()
    home = Path(os.environ["DUCK_ECHO_CLONE_HOME"]).resolve(strict=True)
    models = Path(os.environ["DUCK_ECHO_MODEL_HOME"]).resolve(strict=True)
    project = args.root.resolve(strict=True)
    if (not re.fullmatch("[0-9a-f]{32}", args.id) or args.revision <= 0 or
            any(project.is_relative_to(p) or p.is_relative_to(project) for p in [home, models])):
        raise SystemExit("Check pin and directory separation.")

    def call(*command, payload=None):
        proc = subprocess.run([cli, *command], cwd=project, capture_output=True, timeout=325,
                              input=json.dumps(payload).encode() if payload else None)
        reply = json.loads(proc.stdout)
        if proc.returncode or not reply["ok"]:
            raise SystemExit("Stopped at " + command[0] + " (" + reply["errors"][0]["code"] + ")")
        return reply

    pin = dict(id=args.id, revision=args.revision)
    approved = call("reference", payload=dict(action="get", pin=pin))
    if "audition" not in approved["uses"] or args.assisted and not approved["transcript_available"]:
        raise SystemExit("Check audition grant or exact transcript availability.")
    job = dict(action="speak", purpose="audition", pin=pin)
    lines = [dict(text=t, direction="neutral") for t in LINES]
    directions = [dict(text=LINES[0], direction=d) for d in DIRECTIONS]
    output = home / ("study-" + secrets.token_hex(12))
    raw = output / "dry"
    raw.mkdir(mode=0o700, parents=True)
    stats = []

    def batch(texts, names, assisted=False):
        reply = call("reference", payload=dict(job, lines=texts, transcript_assisted=assisted))
        stats.append(reply["receipt"]["measurements"])
        for i, name in enumerate(names):
            data = (home / reply["take"] / f"line-{i}.wav").read_bytes()
            if digest(data) != reply["receipt"]["lines"][i]["sha256"]:
                raise ValueError("Take integrity")
            (raw / (name + ".wav")).write_bytes(data)
        (output / "measurements.json").write_text(json.dumps(stats, indent=2))

    batch(lines + directions, ["clone-1", "clone-2", "clone-3", *DIRECTIONS])
    batch(lines[:1], ["cold-restart"])
    if args.assisted:
        batch(lines, ["assisted-1", "assisted-2", "assisted-3"], True)
    for i, text in enumerate(LINES, 1):
        reply = call("model", "speech-preview", "kokoro-v1", text)
        data = (models / reply["preview"]["file"]).read_bytes()
        if digest(data) != reply["preview"]["sha256"]:
            raise ValueError("Control integrity")
        (raw / f"baseline-{i}.wav").write_bytes(data)
    total = blind_test(raw, output, args.assisted)
    print(f"Verified {total} blind clips in {output.name} under the private home.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--id", required=True)
    parser.add_argument("--revision", type=int, required=True)
    parser.add_argument("--assisted", action="store_true")
    study(parser.parse_args())
