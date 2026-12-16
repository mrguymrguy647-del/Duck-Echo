"""Linux only. Release CLI and MCP replay with sockets denied, using disposable copies."""
import argparse
import array
import ctypes
import importlib.util
import json
import math
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import wave

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("demo", HERE / "offline-model-demo.py")
demo = importlib.util.module_from_spec(spec)
spec.loader.exec_module(demo)
MODEL = "kokoro-v1"
TRAIN = ("At seven forty-five, the last train left the station. I thought we were alone. "
         "Then I heard someone laughing on the empty platform.")
CUP = "Could you put the blue cup on the kitchen table?"
GRAPH = "kokoro-v1.0.onnx"
STYLES = "voices-v1.0.bin"


def child(host_pid):
    # Some kernels omit /proc/PID/task/TID/children. Read PPid instead.
    for task in Path("/proc").glob("[0-9]*/stat"):
        try:
            fields = task.read_text().rsplit(")", 1)[1].split()
            if int(fields[1]) == host_pid:
                return int(task.parent.name)
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            pass


def memory(pid):
    try:
        lines = Path(f"/proc/{pid}/status").read_text().splitlines()
        return {line.split(":")[0]: int(line.split()[1]) for line in lines
                if line.startswith(("VmHWM:", "VmRSS:"))}
    except (FileNotFoundError, ProcessLookupError):
        return {}


def inspect(result, name, start, peak, before, after):
    elapsed = demo.ms(start)
    assert result["ok"] and result["state"] == "unloaded" and not result["pending"], result
    demo.released(result["released_pid"])
    demo.check_lease(None)
    facts = result["preview"]
    file = demo.home / facts["file"]
    assert file.parent == demo.home and demo.digest(file.read_bytes()) == facts["sha256"]
    with wave.open(str(file)) as wav:
        assert (wav.getsampwidth(), wav.getnchannels(), wav.getframerate()) == (2, 1, 24000)
        pcm = array.array("h", wav.readframes(wav.getnframes()))
    if sys.byteorder != "little":
        pcm.byteswap()
    assert len(pcm) == facts["frames"] == result["worker"]["duration_ticks"] * 600
    assert 0 < max(map(abs, pcm)) == facts["peak"] * 32768 < 32767
    assert not facts["clipped_samples"]
    assert max(map(abs, pcm[:240] + pcm[-240:])) < 984
    active = [i for i, v in enumerate(pcm) if abs(v) > 128]
    assert len(active) > len(pcm) // 100 and peak > 0
    row = dict(name=name, reply=result, elapsed_ms=elapsed,
               rtf=elapsed / 1000 / facts["duration_s"], worker_peak_kib=peak,
               host_before_kib=before, host_after_kib=after,
               rms=math.sqrt(sum(x*x for x in pcm) / len(pcm)) / 32768,
               leading_ms=active[0]/24, trailing_ms=(len(pcm)-1-active[-1])/24)
    shutil.copyfile(file, options.out / (name + ".wav"))
    demo.log(measured=row)
    print(name, json.dumps(row), flush=True)
    return row


def cli_take():
    start = demo.CLOCK()
    with subprocess.Popen([demo.binary("duck-echo"), "model", "speech-preview", MODEL, TRAIN],
                          cwd=demo.project, env=demo.env, stdout=subprocess.PIPE) as process:
        peak = 0
        pid = None
        while process.poll() is None:
            assert demo.ms(start) < 35000
            pid = pid or child(process.pid)
            if pid:
                peak = max(peak, memory(pid).get("VmHWM", 0))
            time.sleep(.01)
        result = json.loads(process.stdout.read())
        assert process.returncode == 0, result
    return inspect(result, "station-cli", start, peak, None, None)


def begin(host, text=TRAIN):
    pending = host.model("speech_preview", MODEL, text=text, wait=False)
    assert pending["state"] == "pending" and pending["target"]["model"]["id"] == MODEL
    return pending["job"]


def take(host, name, text):
    before = demo.rss(host.pid)
    start = demo.CLOCK()
    job = begin(host, text)
    peak = 0
    pid = None
    while True:
        assert demo.ms(start) < 35000
        pid = pid or child(host.pid)
        if pid:
            peak = max(peak, memory(pid).get("VmHWM", 0))
        time.sleep(.025)
        reply = host.model("status", wait=False)
        assert reply["job"] == job
        if not reply["pending"]:
            break
    assert reply["settings"]["text"] == text
    return inspect(reply, name, start, peak, before, demo.rss(host.pid))


def active(host, kib=16000):
    start = demo.CLOCK()
    pid = None
    while demo.ms(start) < 25000:
        pid = pid or child(host.pid)
        if pid and memory(pid).get("VmRSS", 0) > kib:
            demo.log(active_pid=pid, **memory(pid))
            demo.check_lease(host.pid)
            return pid
        time.sleep(.01)
    raise AssertionError("No active speech process")


def failures():
    home = demo.home
    with demo.Host() as h:
        h.model("speech_preview", "missing", text=CUP, error="unsupported_model")
        h.model("speech_preview", MODEL, text=CUP, error="missing_file")
        graph = home / GRAPH
        graph.symlink_to(options.data / GRAPH)
        h.model("speech_preview", MODEL, text=CUP, error="path_refused")
        graph.unlink()
        for name in (GRAPH, STYLES):
            shutil.copyfile(options.data / name, home / name)
        with graph.open("r+b") as f:
            first = f.read(1)
            f.seek(0)
            f.write(bytes([first[0] ^ 1]))
        h.model("speech_preview", MODEL, text=CUP, error="integrity")
        with graph.open("r+b") as f:
            f.write(first)
        h.model("speech_preview", MODEL, text=CUP, timeout_ms=200, error="timeout")
        job = begin(h)
        pid = active(h)
        demo.cli("model", "speech-preview", MODEL, CUP, error="busy")
        h.model("unload", error="busy")
        h.model("cancel", job=job+1, error="stale_job")
        assert not h.tool("analyze", path="coin.toml", brief=True)["clipping"]["clipped"]
        h.model("cancel", job=job, error="cancelled")
        demo.released(pid)
        demo.check_lease(None)
        # Cancel again after the graph has reached the runtime.
        job = begin(h)
        pid = active(h, 600000)
        h.model("cancel", job=job, error="cancelled")
        demo.released(pid)
        begin(h)
        pid = active(h)
        os.kill(pid, signal.SIGKILL)
        h.model("status", error="worker_crash")
        demo.released(pid)
        begin(h)
        pid = active(h)
    demo.released(pid)  # EOF
    demo.check_lease(None)

    # Collect an orphan even in a container without a reaping init.
    if ctypes.CDLL(None).prctl(36, 1, 0, 0, 0):
        raise RuntimeError("Cannot supervise forced host exit")
    host = demo.Host().__enter__()
    try:
        begin(host)
        pid = active(host, 600000)
    finally:
        host.process.kill()
        host.process.wait(timeout=5)
        host.process.stdin.close()
        host.process.stdout.close()
    start = demo.CLOCK()
    while True:
        got, status = os.waitpid(pid, os.WNOHANG)
        if got:
            assert got == pid and os.waitstatus_to_exitcode(status) == -signal.SIGKILL
            demo.log(killed_host=host.pid, worker_reaped=got, signal="SIGKILL")
            break
        assert demo.ms(start) < 5000
        time.sleep(.005)
    demo.released(pid)
    demo.check_lease(None)
    assert sorted(p.name for p in home.iterdir()) == sorted([GRAPH, STYLES, "worker.lock"])
    demo.log(no_partial_output=True)


def run():
    demo.cli("do", "file_copy_from", '{"from":"preset:coin","to":"coin.toml"}', "--by", "agent")
    original = (demo.project / "coin.toml").read_bytes()
    edit = demo.cli("do", "sound_set",
                    '{"file":"coin.toml","path":"layers[0].pitch.start","value":"C6"}',
                    "--by", "agent")
    before = demo.snapshot(demo.project)
    demo.log(before=before)
    failures()
    rows = [cli_take()]
    with demo.Host() as host:
        assert host.model("status")["state"] == "unloaded"
        for name, text in [("everyday", CUP), ("station-mcp", TRAIN), ("everyday-repeat", CUP)]:
            rows.append(take(host, name, text))
            assert host.model("unload")["released_pid"] is None
    assert len(list(demo.home.glob("*.wav"))) == len(rows)
    assert not list(demo.home.glob("*.tmp"))
    after = demo.snapshot(demo.project)
    demo.log(after=after)
    assert before == after
    demo.cli("do", "edit_undo", json.dumps(dict(expected_revision=edit["revision"])), "--by", "agent")
    assert (demo.project / "coin.toml").read_bytes() == original
    (options.out / "metrics.json").write_text(json.dumps(rows, indent=2) + "\n")
    print("PASS. Failures, restart, worker exit, lock release, WAVs, project, History and Undo.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=HERE.parent / "target/release")
    parser.add_argument("--python", type=Path, required=True)
    parser.add_argument("--data", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--exclusive", action="store_true", help="Confirm other heavy workloads and Ear are stopped")
    options = demo.options = parser.parse_args()
    if not __debug__ or not options.exclusive or sys.platform != "linux":
        parser.error("Requires Linux, assertions and --exclusive")
    options.data = options.data.resolve()
    options.out.mkdir(parents=True, exist_ok=False)
    demo.deny_network()
    print("Linux seccomp active. IPv4 and IPv6 socket creation denied with EPERM.", flush=True)
    with tempfile.TemporaryDirectory() as lab, (options.out / "calls.jsonl").open("w") as demo.trace:
        demo.home = Path(lab) / "models"
        demo.project = Path(lab) / "project"
        demo.home.mkdir()
        demo.project.mkdir()
        demo.env = dict(os.environ, DUCK_ECHO_MODEL_HOME=str(demo.home),
                        DUCK_ECHO_SPEECH_PYTHON=str(options.python.absolute()),
                        DUCK_ECHO_SPEECH_EXCLUSIVE="1", DUCK_ECHO_EAR_HOME=str(Path(lab) / "unused"))
        run()
