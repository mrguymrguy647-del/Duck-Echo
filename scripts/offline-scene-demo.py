"""Exercise both scene interfaces on Linux with networking denied. No downloads."""
import argparse
from contextlib import nullcontext
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time
import wave

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("speech", HERE / "offline-speech-demo.py")
speech = importlib.util.module_from_spec(spec)
spec.loader.exec_module(speech)
demo = speech.demo
MODEL = speech.MODEL


def example(name):
    return json.loads((HERE.parent / "examples/speech" / (name + ".json")).read_bytes())


def arguments(scene):
    return ["model", "speech-scene", MODEL, json.dumps(scene, separators=(",", ":"))]


def begin(host, scene):
    ack = host.model("speech_scene", MODEL, scene=scene, wait=False)
    assert ack["pending"] and ack["target"]["line_count"] == len(scene["lines"])
    return ack["job"]


def partial(host):
    """Wait for actual validated audio rather than guessing a delay."""
    start = demo.CLOCK()
    job = begin(host, example("directed"))
    pid = speech.active(host)
    while demo.ms(start) < 31000:
        status = host.model("status", wait=False)
        assert status["pending"] and status["job"] == job
        if status["completed_lines"] == 1:
            demo.log(partial_job=job, worker=pid, completed_lines=1)
            return job, pid
        time.sleep(.025)
    raise AssertionError("No line progress")


def failures():
    with demo.Host() as host:
        host.model("speech_scene", MODEL, scene=example("neutral"), timeout_ms=200, error="timeout")
        job, pid = partial(host)
        host.model("cancel", job=job+1, error="stale_job")
        host.model("speech_scene", MODEL, scene=example("neutral"), error="busy")
        demo.cli(*arguments(example("neutral")), error="busy")
        assert not host.tool("analyze", path="coin.toml", brief=True)["clipping"]["clipped"]
        host.model("cancel", job=job, error="cancelled")
        demo.released(pid)
        demo.check_lease(None)
        _, pid = partial(host)
        os.kill(pid, signal.SIGKILL)
        host.model("status", error="worker_crash")
        demo.released(pid)
        demo.check_lease(None)
        _, pid = partial(host)
    demo.released(pid)  # EOF after line one
    demo.check_lease(None)
    assert {p.name for p in demo.home.iterdir()} == {speech.GRAPH, speech.STYLES, "worker.lock"}
    demo.log(no_partial_output=True)


def render(scene, host):
    peak = 0
    pid = None
    start = demo.CLOCK()
    if host is None:
        args = arguments(scene)
        with tempfile.TemporaryFile() as out, subprocess.Popen(
            [demo.binary("duck-echo"), *args], cwd=demo.project, env=demo.env, stdout=out
        ) as cli:
            while cli.poll() is None:
                assert demo.ms(start) < 35000
                pid = pid or speech.child(cli.pid)
                if pid:
                    peak = max(peak, speech.memory(pid).get("VmHWM", 0))
                time.sleep(.01)
            out.seek(0)
            result = json.load(out)
            demo.log(cli=args, stdout=json.dumps(result), exit=cli.returncode)
            assert cli.returncode == 0, result
    else:
        job = begin(host, scene)
        done = 0
        while True:
            assert demo.ms(start) < 35000
            pid = pid or speech.child(host.pid)
            if pid:
                peak = max(peak, speech.memory(pid).get("VmHWM", 0))
            time.sleep(.025)
            result = host.model("status", wait=False)
            assert result["job"] == job
            if not result["pending"]:
                break
            assert done <= result["completed_lines"] <= len(scene["lines"])
            done = result["completed_lines"]
    elapsed = demo.ms(start)
    assert result["ok"] and result["state"] == "unloaded" and not result["pending"]
    assert peak and pid == result["released_pid"]
    demo.released(pid)
    demo.check_lease(None)
    return result, elapsed, peak


def check_audio(data, result, scene):
    facts = result["preview"]
    assert demo.digest(data) == facts["sha256"]
    with wave.open(io.BytesIO(data)) as wav:
        assert (wav.getnchannels(), wav.getframerate(), wav.getsampwidth()) == (1, 24000, 2)
        pcm = wav.readframes(wav.getnframes())
    assert len(pcm) == 2 * facts["frames"] <= 1440000 and not facts["clipped_samples"]
    cursor = 0
    assert len(result["lines"]) == len(scene["lines"]) == result["worker"]["inference_count"]
    for i, (line, direction) in enumerate(zip(result["lines"], scene["lines"])):
        assert line["index"] == i and line["start_frame"] == cursor
        settings = line["settings"]
        assert settings["text"] == direction["text"]
        assert settings["style"] == direction.get("style", scene.get("style", "original"))
        assert settings["speed"] == direction.get("speed", .96)
        assert settings["pause_after_ms"] == direction.get("pause_after_ms", 0)
        end = cursor + line["frames"]
        assert line["end_frame"] == end
        # Rebuild each complete segment WAV from the final PCM slice.
        buf = io.BytesIO()
        with wave.open(buf, "wb") as segment:
            segment.setparams((1, 2, 24000, 0, "NONE", ""))
            segment.writeframes(pcm[2*cursor:2*end])
        assert demo.digest(buf.getvalue()) == line["wav_sha256"]
        pause = settings["pause_after_ms"] * 24
        assert line["inserted_frames"] == pause
        cursor = end + pause
        assert pcm[2*end:2*cursor] == bytes(pause*2)
    assert cursor == facts["frames"] == result["worker"]["frames"]
    assert result["worker"]["verified_files"] == 2 and result["worker"]["load_count"] == 1


def take(name, scene, host=None):
    before = demo.rss(host.pid) if host else None
    result, elapsed, peak = render(scene, host)
    after = demo.rss(host.pid) if host else None
    facts = result["preview"]
    path = demo.home / facts["file"]
    assert path.parent == demo.home
    data = path.read_bytes()
    check_audio(data, result, scene)
    (options.out / (name + ".wav")).write_bytes(data)
    row = dict(name=name, request=scene, reply=result, elapsed_ms=elapsed, worker_peak_kib=peak,
               host_before_kib=before, host_after_kib=after, rtf=elapsed/1000/facts["duration_s"])
    demo.log(measured=row)
    print(name, [line["frames"] for line in result["lines"]], elapsed, peak, flush=True)
    return row


def run():
    demo.cli("do", "file_copy_from", '{"from":"preset:coin","to":"coin.toml"}', "--by", "agent")
    original = (demo.project / "coin.toml").read_bytes()
    edit = demo.cli("do", "sound_set",
                    '{"file":"coin.toml","path":"layers[0].pitch.start","value":"C6"}',
                    "--by", "agent")
    before = demo.snapshot(demo.project)
    demo.log(before=before)
    failures()
    rows = []
    for interface in ("cli", "mcp"):
        with demo.Host() if interface == "mcp" else nullcontext() as host:
            for name in ("neutral", "directed"):
                rows.append(take(name + "-" + interface, example(name), host))
            neutral, directed = [row["reply"]["lines"] for row in rows[-2:]]
            for i in (0, 2):
                assert neutral[i]["settings"] == directed[i]["settings"]
            assert neutral[1]["settings"]["blend"] == directed[1]["settings"]["blend"]
            assert neutral[1]["frames"] < directed[1]["frames"]
            assert directed[1]["inserted_frames"] == 15600
            if host:
                mixed = {"style":"alternate", "lines":[{"text":"Hello there."},
                         {"text":"Hello there.", "style":"original"}]}
                row = take("style-check", mixed, host)
                lines = row["reply"]["lines"]
                assert lines[0]["settings"]["blend"] != lines[1]["settings"]["blend"]
                rows.append(row)
                assert host.model("unload")["released_pid"] is None
    assert len(list(demo.home.glob("*.wav"))) == len(rows)
    assert not list(demo.home.glob("*.tmp"))
    after = demo.snapshot(demo.project)
    demo.log(after=after)
    assert before == after
    demo.cli("do", "edit_undo", json.dumps(dict(expected_revision=edit["revision"])), "--by", "agent")
    assert (demo.project / "coin.toml").read_bytes() == original
    (options.out / "metrics.json").write_text(json.dumps(rows, indent=2) + "\n")
    print("PASS. Line boundaries, pauses, rate, styles, shutdown, recovery, History and Undo.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=HERE.parent / "target/release")
    parser.add_argument("--python", type=Path, required=True)
    parser.add_argument("--data", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--exclusive", action="store_true")
    options = demo.options = parser.parse_args()
    if not __debug__ or not options.exclusive:
        parser.error("Use assertions and --exclusive after closing Ear and other heavy workloads")
    options.out.mkdir(parents=True, exist_ok=False)
    demo.deny_network()
    print("Linux seccomp active. IPv4 and IPv6 socket creation denied with EPERM.", flush=True)
    with tempfile.TemporaryDirectory() as lab, (options.out / "calls.jsonl").open("w") as demo.trace:
        demo.home = Path(lab) / "models"
        demo.project = Path(lab) / "project"
        demo.home.mkdir()
        demo.project.mkdir()
        for filename in (speech.GRAPH, speech.STYLES):
            shutil.copyfile(options.data / filename, demo.home / filename)
        demo.env = dict(os.environ, DUCK_ECHO_MODEL_HOME=str(demo.home),
                        DUCK_ECHO_SPEECH_PYTHON=str(options.python.absolute()),
                        DUCK_ECHO_SPEECH_EXCLUSIVE="1", DUCK_ECHO_EAR_HOME=str(Path(lab) / "unused"))
        run()
