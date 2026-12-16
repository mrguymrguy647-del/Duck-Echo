"""Genuine CLI/MCP song checks on Linux. Requires already staged, trusted assets."""
import argparse
import array
import importlib.util
import json
import math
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
MODEL = "night-pop-v1"
PINS = HERE.parent / "crates/duck-echo-tools/src/models/song/pins.json"


def example(mode):
    return json.loads((HERE.parent / "examples/song-preview" / (mode+".json")).read_bytes())


def args(song):
    return ["model", "song-preview", MODEL, json.dumps(song, separators=(",", ":"))]


def start_job(host, song):
    ack = host.model("song_preview", MODEL, wait=False, song=song)
    assert ack["target"]["mode"] == song["mode"] and ack["pending"]
    return ack["job"]


def interrupted(host, stage):
    start = demo.CLOCK()
    job = start_job(host, example("vocal"))
    pid = speech.active(host)
    while demo.ms(start) < 180000:
        r = host.model("status", wait=False)
        assert r["pending"] and r["job"] == job
        if r["stage"] == stage and (stage != "generating" or r["completed_phrases"] >= 1):
            demo.log(interrupt=stage, worker=pid, job=job, phrases=r["completed_phrases"])
            return job, pid
        time.sleep(.05)
    raise AssertionError("Stage did not arrive")


def released(pid):
    demo.released(pid)
    demo.check_lease(None)


def faults():
    vocal = example("vocal")
    with demo.Host() as host:
        host.model("song_preview", MODEL, song=vocal, error="missing_file")
        for pin in json.loads(PINS.read_bytes()):
            shutil.copyfile(opts.data / pin["file"], demo.home / pin["file"])
        # Damage only a private disposable copy, preserving the size.
        source = "alemon-acoustic.onnx"
        with (demo.home/source).open("r+b") as f:
            first = f.read(1)
            f.seek(0)
            f.write(bytes([first[0] ^ 1]))
        host.model("song_preview", MODEL, song=vocal, error="integrity")
        shutil.copyfile(opts.data/source, demo.home/source)
        host.model("song_preview", MODEL, song=vocal, timeout_ms=200, error="timeout")
        bad = dict(vocal, lyrics="Qzxtqq\n"*5+"Qzxtqq")
        host.model("song_preview", MODEL, song=bad, error="invalid_lyrics")
        job, pid = interrupted(host, "loading")
        host.model("cancel", job=job, error="cancelled")
        released(pid)
        job, pid = interrupted(host, "generating")
        host.model("cancel", job=job+1, error="stale_job")
        host.model("song_preview", MODEL, song=example("instrumental"), error="busy")
        host.model("speech_preview", "kokoro-v1", text="Hello.", error="busy")
        demo.cli(*args(example("instrumental")), error="busy")
        assert not host.tool("analyze", path="coin.toml", brief=True)["clipping"]["clipped"]
        host.model("cancel", job=job, error="cancelled")
        released(pid)
        _, pid = interrupted(host, "loading")
        os.kill(pid, signal.SIGKILL)
        host.model("status", error="worker_crash")
        released(pid)
        _, pid = interrupted(host, "loading")
    released(pid)  # EOF
    assert not list(demo.home.glob("*.wav")) and not list(demo.home.glob("*.tmp"))
    demo.log(no_partial_output=True)
    print("PASS. Faults, concurrent requests, interruption, exit and unlock.", flush=True)


class Memory:
    def __init__(self, host):
        self.host = host
        self.worker = None
        self.peak = self.host_peak = 0

    def sample(self):
        self.host_peak = max(self.host_peak, speech.memory(self.host).get("VmHWM", 0))
        self.worker = self.worker or speech.child(self.host)
        if self.worker:
            self.peak = max(self.peak, speech.memory(self.worker).get("VmHWM", 0))


def take(mode, host=None):
    song = example(mode)
    before = demo.rss(host.pid) if host else None
    start = demo.CLOCK()
    if host:
        mem = Memory(host.pid)
        job = start_job(host,song)
        count = 0
        while True:
            assert demo.ms(start) < 185000
            mem.sample()
            time.sleep(.025)
            result = host.model("status", wait=False)
            assert result["job"] == job
            if not result["pending"]:
                break
            assert count <= result["completed_phrases"] <= 6
            count = result["completed_phrases"]
    else:
        with tempfile.TemporaryFile() as out, subprocess.Popen(
                [demo.binary("duck-echo"),*args(song)],cwd=demo.project,
                env=demo.env,stdout=out) as cli:
            mem = Memory(cli.pid)
            while cli.poll() is None:
                assert demo.ms(start) < 185000
                mem.sample()
                time.sleep(.025)
            out.seek(0)
            result = json.load(out)
            demo.log(cli=args(song), stdout=json.dumps(result), exit=cli.returncode)
            assert cli.returncode==0, result
    elapsed = demo.ms(start)
    assert result["intent"] == song and result["stage"]=="complete" and result["outcome"]=="success"
    assert result["ok"] and result["state"]=="unloaded" and not result["pending"]
    assert mem.peak and mem.worker == result["released_pid"]
    released(mem.worker)
    vocal = mode == "vocal"
    assert result["worker"]["sessions"] == (4 if vocal else 0)
    assert result["worker"]["verified_files"] == (10 if vocal else 0)
    facts = result["preview"]
    path = demo.home / facts["file"]
    assert path.parent==demo.home and demo.digest(path.read_bytes())==facts["sha256"]
    with wave.open(str(path)) as w:
        assert (w.getnchannels(),w.getsampwidth(),w.getframerate()) == (2,2,44100)
        assert w.getnframes()==facts["frames"]==song["duration_ms"]*441//10
        pcm = array.array("h",w.readframes(w.getnframes()))
    if os.sys.byteorder!="little":
        pcm.byteswap()
    assert len(pcm)==facts["frames"]*2 and not facts["clipped_samples"]
    assert 0 < max(map(abs,pcm)) == facts["peak"]*32768 < 32767
    assert pcm[0::2] != pcm[1::2] and max(map(abs,pcm[:88]+pcm[-88:])) < 1640
    name = mode+("-mcp" if host else "-cli")
    shutil.copyfile(path,opts.out/(name+".wav"))
    row = dict(name=name, reply=result, elapsed_ms=elapsed,
               rtf=elapsed/1000/facts["duration_s"], worker_peak_kib=mem.peak,
               host_peak_kib=mem.host_peak, host_before_kib=before,
               host_after_kib=demo.rss(host.pid) if host else None,
               rms=math.sqrt(sum(x*x for x in pcm)/len(pcm))/32768)
    demo.log(measured=row)
    print(name, elapsed, mem.peak, facts["sha256"], flush=True)
    return row


def run():
    demo.cli("do","file_copy_from",'{"from":"preset:coin","to":"coin.toml"}',"--by","agent")
    original = (demo.project/"coin.toml").read_bytes()
    edit = demo.cli("do","sound_set",
                    '{"file":"coin.toml","path":"layers[0].pitch.start","value":"C6"}',"--by","agent")
    before = demo.snapshot(demo.project)
    demo.log(before=before)
    faults()
    rows = [take("vocal")]
    with demo.Host() as host:
        rows.append(take("instrumental",host))
        rows.append(take("vocal",host))
    rows.append(take("instrumental"))
    assert len(list(demo.home.glob("*.wav")))==4 and not list(demo.home.glob("*.tmp"))
    after = demo.snapshot(demo.project)
    demo.log(after=after)
    assert before==after
    demo.cli("do","edit_undo",json.dumps(dict(expected_revision=edit["revision"])),"--by","agent")
    assert (demo.project/"coin.toml").read_bytes()==original
    (opts.out/"metrics.json").write_text(json.dumps(rows,indent=2)+"\n")
    print("PASS. Both modes, both interfaces, project and History unchanged, guarded Undo.")


if __name__=="__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin",type=Path,default=HERE.parent/"target/release")
    for name in ("python","data","out"):
        parser.add_argument("--"+name,type=Path,required=True)
    parser.add_argument("--exclusive",action="store_true")
    opts = demo.options = parser.parse_args()
    if not __debug__ or not opts.exclusive:
        parser.error("Enable assertions and close Ear and other model workloads before --exclusive")
    opts.out.mkdir(parents=True,exist_ok=False)
    demo.deny_network()
    print("Linux seccomp active. IPv4 and IPv6 socket creation denied with EPERM.",flush=True)
    with tempfile.TemporaryDirectory() as tmp, (opts.out/"calls.jsonl").open("w") as demo.trace:
        demo.home = Path(tmp)/"home"
        demo.project = Path(tmp)/"project"
        demo.home.mkdir()
        demo.project.mkdir()
        demo.env = dict(os.environ,DUCK_ECHO_MODEL_HOME=str(demo.home),
                        DUCK_ECHO_SONG_PYTHON=str(opts.python.absolute()),DUCK_ECHO_SONG_EXCLUSIVE="1",
                        DUCK_ECHO_EAR_HOME=str(Path(tmp)/"unused"))
        run()
