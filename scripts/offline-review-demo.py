"""Drive release CLI and MCP in private disposable folders. Controls require no models.
For the full Linux check point --fresh at this run's offline demo outputs. Never
point the ASR at a listening reference. No transcripts go to the recognizer.
"""
import argparse
import array
import copy
import importlib.util
import io
import json
import math
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import wave

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("songs", HERE / "offline-song-demo.py")
songs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(songs)
demo = songs.demo
# Keep transcripts and transport bodies out of progress logs.
demo.log = lambda **_: None


def save(name, data):
    (args.out / (name + ".json")).write_text(json.dumps(data, indent=2) + "\n")


def serialized(value):
    return json.dumps(value, separators=(",", ":"), sort_keys=True)


def call(name, request, error=None, timeout=30000):
    start = demo.CLOCK()
    with tempfile.TemporaryFile() as out, subprocess.Popen(
        [demo.binary("duck-echo"), "model", "review", "-", "--timeout-ms", str(timeout)],
        env=demo.env, cwd=demo.project, stdin=subprocess.PIPE, stdout=out,
    ) as p:
        p.stdin.write(serialized(request).encode())
        p.stdin.close()
        mem = songs.Memory(p.pid)
        while p.poll() is None:
            if demo.ms(start) > 35000:
                p.kill()
                raise TimeoutError(name)
            mem.sample()
            time.sleep(.005)
        out.seek(0)
        result = json.load(out)
    row = dict(case=name, wall_ms=demo.ms(start), sampled_host_peak_kib=mem.host_peak,
               sampled_worker_peak_kib=mem.peak, exit=p.returncode)
    if mem.worker:
        demo.released(mem.worker)
    if error:
        row["error"] = result["errors"][0]["code"]
        assert p.returncode == 2 and row["error"] == error, (name, result)
    else:
        assert p.returncode == 0 and result["ok"], (name, result)
        result = result["report"]
        assert result["version"] == 1 and result["source"]["sha256"] == request["sha256"]
    save(name, result)
    metrics.append(row)
    print("PASS", name, error or result["summary"], flush=True)
    return result


def wav(data, rate=24000, channels=1):
    samples = array.array("h", data)
    if sys.byteorder != "little":
        samples.byteswap()
    buf = io.BytesIO()
    with wave.open(buf, "wb") as stream:
        stream.setparams((channels, 2, rate, 0, "NONE", ""))
        stream.writeframes(samples.tobytes())
    return buf.getvalue()


def stage(data):
    file = "preview-" + demo.digest(data)[:32] + ".wav"
    (demo.home / file).write_bytes(data)
    return dict(file=file, sha256=demo.digest(data))


def events(report):
    return [event for role in report["integrity"] for event in role["events"]]


def controls():
    clean = [round(9000 * math.sin(math.tau*220*i/24000) * min(1, i/1200, (71999-i)/1200))
             for i in range(72000)]
    req = stage(wav(clean))
    baseline = call("clean", req)
    assert not events(baseline)
    for name, start, values, kind in [
        ("dropout", 24120, [0]*2400, "dropout"),
        ("clipped", 36000, [32767]*900, "full_scale"),
        ("impulse", 12000, [27000], "possible_click"),
        ("quiet", 45000, [int(x*.001) for x in clean[45000:57000]], None),
        ("drum", 24000, [int(24000*math.sin(.045*i)*math.exp(-i/800)) for i in range(6000)], None),
    ]:
        data = clean[:]
        data[start:start+len(values)] = values
        found = events(call(name, stage(wav(data))))
        if kind:
            assert any(e["kind"] == kind and abs(e["region"]["frames"][0]-start) <= 1 for e in found)
        else:
            assert not found, found
    # Shift the second segment by +80 ms, preserving both segment hashes.
    a = clean[:24000]
    a[-240:] = [0]*240
    r = stage(wav(a + [0]*6720 + a))
    lines = [dict(text="Control.", start_frame=start, end_frame=start+len(a),
                  pause_after_ms=200 if start == 0 else 0, wav_sha256=demo.digest(wav(a)))
             for start in (0, 30720)]
    binding = demo.digest(serialized([r["file"], r["sha256"], lines]).encode())
    r["speech"] = dict(lines=lines, binding=binding)
    shifted = call("shifted", r)
    join = shifted["speech_timing"]["joins"][0]
    assert join["status"] == "suspected" and join["inserted_frames"]-join["expected_frames"] == 1920
    changed = bytearray((demo.home / r["file"]).read_bytes())
    changed[44+2*32000] ^= 1
    edited = stage(changed)
    edited["speech"] = dict(lines=lines, binding=demo.digest(serialized([edited["file"], edited["sha256"], lines]).encode()))
    assert not call("edited-slice", edited)["speech_timing"]["lines"][1]["identical"]
    lines[0]["text"] = "Replaced."
    call("different-text", r, "invalid_reference")
    # Stereo legacy export. Only the left channel contains signal.
    left = array.array("h", [int(9000*math.sin(math.tau*200*i/44100)) for i in range(44100)])
    pcm = array.array("h", [0]) * (44100*60)
    pcm[::2] = left*30
    stereo = stage(wav(pcm, 44100, 2))
    dead = call("legacy-dead-right", stereo)
    assert dead["notes"]["status"] == "unavailable"
    assert any(e["kind"] == "dead_channel" and e["channel"] == 2 for e in events(dead))
    call("short-header", stage(b"RIFF"), "invalid_audio")
    call("corrupt", dict(req, sha256="0"*64), "integrity")
    call("too-large", stage(bytes(6174045)), "too_large")
    call("traversal", dict(req, file="../"+req["file"]), "invalid_reference")
    call("foreign-option", dict(req, command="ignored"), "invalid_reference")
    if os.name != "nt":
        name = "preview-"+"f"*32+".wav"
        (demo.home / name).symlink_to(demo.home / req["file"])
        call("symlink", dict(req, file=name), "path_refused")
    (demo.home / "ignored-unrelated").write_bytes(b"never accessed")
    return req, baseline, stereo


def lifecycle(req, baseline, large):
    with demo.Host() as h:
        assert h.model("review", review=req)["report"] == baseline
        absent = h.model("review", review=dict(req, ear=True, asr=True))["report"]
        assert absent["ear"]["status"] == absent["words"]["status"] == "unavailable"
        first = h.model("review", review=large, wait=False)
        job = first["job"]
        h.model("review", review=req, error="busy", wait=False)
        h.model("cancel", job=job+1, error="stale_job")
        h.model("cancel", job=job, error="cancelled")
        h.model("cancel", job=job, error="stale_job")
        demo.check_lease(None)
        assert h.model("review", review=req)["report"] == baseline
    call("deadline", large, "timeout", 1)
    demo.check_lease(None)
    with demo.Host() as h:
        assert h.model("review", review=req)["report"] == baseline
    print("PASS equivalent CLI/MCP, optional absent, busy, stale, cancel, deadline, lease, retry, restart")


def ear_controls(root, req):
    demo.env.update(DUCK_ECHO_EAR_PYTHON=sys.executable, DUCK_ECHO_REVIEW_EXCLUSIVE="1",
                    DUCK_ECHO_EAR=str(HERE.parent / "ear/stub/duck_ear_stub.py"))
    stub = call("ear-stub", dict(req, ear=True))
    assert stub["ear"]["stub"] and stub["ear"]["status"] == "unavailable"
    demo.env.pop("DUCK_ECHO_EAR")
    result = call("ear-absent", dict(req, ear=True))
    assert result["ear"]["status"] == "unavailable"
    # A silent protocol fixture tests cancellation in the greeting, with
    # no claims about model accuracy or availability.
    hang = root / "hang.py"
    hang.write_text("import time\ntime.sleep(60)\n")
    demo.env["DUCK_ECHO_EAR"] = str(hang)
    with demo.Host() as h:
        job = h.model("review", review=dict(req, ear=True), wait=False)["job"]
        start = time.monotonic()
        while not (pid := songs.speech.child(h.pid)):
            assert time.monotonic()-start < 5
            time.sleep(.005)
        demo.check_lease(h.pid)
        call("lease-busy", req, "busy")
        h.model("cancel", job=job, error="cancelled")
        demo.released(pid)
        demo.check_lease(None)
        h.model("review", review=req)
    with demo.Host() as h:
        h.model("review", review=dict(req, ear=True), wait=False)
        start = time.monotonic()
        while not (pid := songs.speech.child(h.pid)):
            assert time.monotonic()-start < 5
            time.sleep(.005)
    demo.released(pid)
    demo.check_lease(None)
    demo.env.pop("DUCK_ECHO_EAR")
    assert not list(demo.home.glob("ear-review-*"))
    print("PASS silent Ear cancelled mid-greeting, cross-host lease contention, reaped, retry")


def songs_review(folder):
    replies = {r["name"]: r["reply"] for r in json.loads((folder / "metrics.json").read_bytes())}
    reports = {}
    for name in ("original", "turns", "refrain", "synth"):
        reply = replies[name]
        ref = reply["review"]
        assert ref == reply["manifest"] and re.fullmatch("song-parts-[a-zA-Z0-9]{24}/complete.json", ref["file"])
        marker = demo.home / ref["file"]
        marker.parent.mkdir()
        shutil.copyfile(folder / (name + "-manifest.json"), marker)
        for role in ("backing", "mix", "lead"):
            src = ("backing" if role == "backing" else name+"-"+role) + ".wav"
            shutil.copyfile(folder / src, marker.parent / (role+".wav"))
        reports[name] = call(name, ref)
        assert reports[name]["source"]["intent"] == "bound_manifest"
        assert replies[name]["score"] == json.loads(marker.read_bytes())["plan"]["score"]
    assert len({r["integrity"][2]["sha256"] for r in reports.values()}) == 1
    b = replies["turns"]["review"]
    wrong = dict(b, comparison=replies["original"]["score"])
    against = call("B-vs-A", wrong)
    worst = against["notes"]["largest_deviation"]
    assert (worst["line"], worst["syllable"]) == (5, 6) and abs(worst["cents"]-500) < 30
    assert against["integrity"] == reports["turns"]["integrity"]
    with demo.Host() as h:
        assert h.model("review", review=wrong)["report"] == against
        assert h.model("review", review=b)["report"] == reports["turns"]
    assert reports["turns"]["notes"]["targets"][37]["status"] == "measured"
    call("changed-marker", dict(b, sha256="1"*64), "integrity")
    call("different-grid", dict(b, comparison=replies["refrain"]["score"]), "invalid_reference")
    # Private disposable copies only. The first set is never used as a model input.
    ref = replies["synth"]["review"]
    marker = demo.home / ref["file"]
    original = marker.read_bytes()
    manifest = json.loads(original)
    lead = marker.parent / "lead.wav"
    data = lead.read_bytes()
    marker.unlink()
    call("uncommitted", ref, "missing_file")
    marker.write_bytes(original)
    lead.unlink()
    call("missing-stem", ref, "missing_file")
    shutil.copyfile(marker.parent / "mix.wav", lead)
    call("swapped", ref, "integrity")
    lead.write_bytes(data)
    def changed(name, m, error=None, **extra):
        marker.write_text(serialized(m))
        return call(name, dict(ref, sha256=demo.digest(marker.read_bytes()), **extra), error)
    bad = copy.deepcopy(manifest)
    bad["plan"]["targets"][2]["start_frame"] += 2000
    changed("bad-plan", bad, "invalid_reference")
    bad = copy.deepcopy(manifest)
    bad["lead"]["start_frame"] = 1
    changed("misaligned", bad, "invalid_reference")
    bad = copy.deepcopy(manifest)
    bad["lead"]["file"] = bad["mix"]["file"]
    changed("role-swap", bad, "invalid_reference")
    legacy = dict(manifest)
    plan = legacy.pop("plan")
    assert changed("legacy-set", legacy)["notes"]["status"] == "unavailable"
    external = changed("legacy-external", legacy, legacy_plan=plan)
    assert external["source"]["intent"] == "external_legacy"
    assert external["notes"] == reports["synth"]["notes"]
    # Replace actual PCM at an unrelated note, leaving the plan unchanged.
    # Author a new digest for this labeled control, never for the source.
    k = 11
    t = plan["targets"][k]
    hz = 440 * 2**((plan["score"]["notes"][k]["midi"]-69)/12)
    altered = bytearray(data)
    for i in range(t["start_frame"], t["end_frame"]):
        value = round(9500*math.sin(math.tau*hz*i/44100))
        altered[44+2*i:46+2*i] = value.to_bytes(2, "little", signed=True)
    lead.write_bytes(altered)
    fault = copy.deepcopy(manifest)
    fault["lead"]["sha256"] = demo.digest(altered)
    octave = changed("octave", fault)
    target = octave["notes"]["targets"][k]
    assert target["octave_error"] and abs(target["cents"]+1200)<10
    assert octave["notes"]["largest_deviation"]["index"] == k
    # A suspected click on the finished mix must survive louder part
    # warnings. Keep the octave error and the backing edge in the report.
    mix = marker.parent / "mix.wav"
    clean_mix = mix.read_bytes()
    impulse = bytearray(clean_mix)
    assert manifest["mix"]["channels"] == 2 and impulse[36:40] == b"data"
    for i, value in enumerate((0, 24576, 0), start=1023):
        impulse[44+4*i:46+4*i] = value.to_bytes(2, "little", signed=True)
    mix.write_bytes(impulse)
    fault["mix"]["sha256"] = demo.digest(impulse)
    ranked = changed("mix-first", fault)
    assert [(r["role"], r["reason"]) for r in ranked["listen"][:3]] == [
        ("mix", "possible_click"), ("lead", "octave"), ("backing", "abrupt_edge")]
    assert ranked["listen"][0]["evidence"]["frames"] == [1024, 1025]
    assert ranked["integrity"][1:] == octave["integrity"][1:]
    assert ranked["notes"] == octave["notes"]
    with demo.Host() as h:
        request = dict(ref, sha256=demo.digest(marker.read_bytes()))
        assert h.model("review", review=request)["report"] == ranked
    mix.write_bytes(clean_mix)
    lead.write_bytes(data)
    marker.write_bytes(original)
    assert call("clean-retry", ref) == reports["synth"]
    print("PASS score comparison, independent octave fault, legacy, marker, alignment, integrity, exact retry")


def speech_review(folder):
    for part, names in [("single", ["station-cli", "station-mcp"]),
                        ("scenes", ["neutral-cli", "neutral-mcp", "directed-cli", "directed-mcp"])]:
        rows = {r["name"]: r["reply"] for r in json.loads((folder / part / "metrics.json").read_bytes())}
        for name in names:
            r = rows[name]["review"]
            assert re.fullmatch("preview-[a-f0-9]{32}.wav", r["file"])
            path = folder / part / (name+".wav")
            shutil.copyfile(path, demo.home / r["file"])
            before = demo.digest(path.read_bytes())
            report = call(name, dict(r, asr=True))
            assert demo.digest((demo.home / r["file"]).read_bytes()) == before == r["sha256"]
            assert report["words"]["status"] == "measured"
            if part == "scenes":
                timing = report["speech_timing"]
                assert all(row["identical"] for row in timing["lines"])
                assert timing["joins"][1]["inserted_frames"] == (15600 if name.startswith("directed") else 0)
            if name == "directed-cli":
                via = dict(r, asr=True)
                with demo.Host() as h:
                    assert h.model("review", review=via)["report"] == report
                exercise_worker(via, report)
            save(name+"-receipt", r)
            assert not list(demo.home.glob("asr-*"))


def exercise_worker(req, expected):
    with demo.Host() as h:
        for fault in ("cancel", "crash"):
            job = h.model("review", review=req, wait=False)["job"]
            start = time.monotonic()
            while True:
                worker = songs.speech.child(h.pid)
                reply = h.model("status", wait=False)
                assert reply["pending"] and time.monotonic()-start < 10
                if worker and reply["stage"] == "asr" and (demo.rss(worker) or 0) > 20000:
                    break
                time.sleep(.01)
            demo.check_lease(h.pid)
            if fault == "cancel":
                h.model("cancel", job=job, error="cancelled")
            else:
                os.kill(worker, signal.SIGKILL)
                h.model("status", error="worker_crash")
            demo.released(worker)
            demo.check_lease(None)
            assert not list(demo.home.glob("asr-*"))
        assert h.model("review", review=req)["report"] == expected
    print("PASS ASR mid-worker cancel, SIGKILL, lease free, private staging removed, identical retry")


def run(root):
    demo.cli("do", "file_copy_from", '{"from":"preset:coin","to":"coin.toml"}', "--by", "agent")
    original = (demo.project / "coin.toml").read_bytes()
    edit = demo.cli("do", "sound_set", '{"file":"coin.toml","path":"layers[0].pitch.start","value":"C6"}',
                    "--by", "agent")
    before = demo.snapshot(demo.project)
    req, baseline, large = controls()
    lifecycle(req, baseline, large)
    if sys.platform.startswith("linux"):
        ear_controls(root, req)
    if args.fresh:
        songs_review(args.fresh / "score")
        if args.asr:
            demo.env.update(DUCK_ECHO_REVIEW_PYTHON=str(args.python.absolute()), DUCK_ECHO_REVIEW_EXCLUSIVE="1")
            first = json.loads((args.fresh / "single/metrics.json").read_bytes())[0]
            reference = dict(first["reply"]["review"], asr=True)
            assert re.fullmatch("preview-[a-f0-9]{32}.wav", reference["file"])
            assert first["name"] == "station-cli"
            shutil.copyfile(args.fresh / "single/station-cli.wav", demo.home / reference["file"])
            assert call("asr-not-installed", reference)["words"]["status"] == "unavailable"
            for key in ("encoder", "decoder", "joiner", "tokens"):
                name = "tokens.txt" if key == "tokens" else key+"-epoch-99-avg-1.onnx"
                shutil.copyfile(args.asr / name, demo.home / name)
            tokens = demo.home / "tokens.txt"
            raw = tokens.read_bytes()
            tokens.write_bytes(bytes(len(raw)))
            call("asr-wrong-digest", reference, "integrity")
            tokens.write_bytes(raw)
            demo.check_lease(None)
            speech_review(args.fresh)
    assert (demo.home / "ignored-unrelated").read_bytes() == b"never accessed"
    assert demo.snapshot(demo.project) == before
    demo.cli("do", "edit_undo", serialized(dict(expected_revision=edit["revision"])), "--by", "agent")
    assert (demo.project / "coin.toml").read_bytes() == original
    save("measurements", metrics)
    print("PASS project and History digests identical, guarded Undo restored the original")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=HERE.parent / "target/release")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--fresh", type=Path, help="Parent of score, single and scenes demo outputs")
    parser.add_argument("--asr", type=Path, help="Trusted Zipformer files")
    parser.add_argument("--python", type=Path, help="Trusted Sherpa Python")
    parser.add_argument("--exclusive", action="store_true")
    args = demo.options = parser.parse_args()
    if not __debug__ or (args.asr and not (args.exclusive and args.python and args.fresh and sys.platform.startswith("linux"))):
        parser.error("Use assertions. ASR failure tests require Linux, --fresh, --python and --exclusive.")
    if sys.platform.startswith("linux"):
        demo.deny_network()
        print("Linux seccomp. Socket creation denied with EPERM.")
    args.out.mkdir(parents=True, exist_ok=False)
    metrics = []
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        demo.home, demo.project = root / "home", root / "project"
        demo.home.mkdir()
        demo.project.mkdir()
        demo.env = {k: v for k, v in os.environ.items() if not k.startswith(("DUCK_ECHO_", "DUCK_EAR_"))}
        demo.env.update(DUCK_ECHO_MODEL_HOME=str(demo.home), DUCK_ECHO_EAR_HOME=str(root / "absent"))
        run(root)
