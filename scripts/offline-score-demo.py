"""Exercise score editing and committed exports with real offline Linux binaries."""
import argparse
import copy
import importlib.util
import json
import os
from pathlib import Path
import resource
import shutil
import signal
import subprocess
import tempfile
import time
import wave

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("songs", HERE / "offline-song-demo.py")
songs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(songs)
demo = songs.demo


def inspect(host, brief):
    plan = demo.cli(*songs.args(brief), "--plan-only")
    via_mcp = host.model("song_preview", songs.MODEL, song=brief, plan_only=True)
    for result in (plan, via_mcp):
        assert result["plan_only"] and result["state"] == "unloaded"
        assert not result["released_pid"] and "worker" not in result and "preview" not in result
        assert result["intent"] == brief
    for key in ("score", "lines", "grid"):
        assert plan[key] == via_mcp[key]
    demo.check_lease(None)
    return plan


def check_plans(host, briefs):
    base = songs.example("last-train")
    implicit = inspect(host, base)
    plans = {k: inspect(host, v) for k, v in briefs.items()}
    for key in ("score", "lines", "grid"):
        assert implicit[key] == plans["original"][key]
    for name, plan in plans.items():
        assert plan["score"] == briefs[name]["score"]
        if name != "synth":
            assert {k: v for k, v in briefs[name].items() if k != "score"} == base
    a = copy.deepcopy(plans["original"]["score"])
    target = a["notes"][37]
    assert target == dict(line=5, syllable=6, midi=62, start=3600, length=100)
    assert plans["original"]["lines"][4]["notes"][5]["word"] == "turns"
    target["midi"] = 67
    assert a == plans["turns"]["score"]
    old = copy.deepcopy(plans["original"]["lines"])
    old[4]["notes"][5]["midi"] = 67
    assert old == plans["turns"]["lines"]
    c = plans["refrain"]["score"]
    assert c == plans["synth"]["score"] and c["notes"][:32] == a["notes"][:32]
    assert c["notes"][36]["start"] + c["notes"][36]["length"] < c["notes"][37]["start"]
    assert plans["refrain"]["lines"][4]["phones"].count("SP") == 3
    assert not list(demo.home.rglob("*.wav"))
    print("PASS. Both interfaces resolved the same 46 targets before synthesis. Only turns changed in B.", flush=True)
    return plans


def faults(host, brief):
    for index, change, field in [(37, {"midi": 99}, "midi"), (37, {"start": 3599}, "start"),
                                 (37, {"sample": "no"}, "sample"), (36, {"length": 69}, "start")]:
        bad = copy.deepcopy(brief)
        bad["score"]["notes"][index].update(change)
        cli = demo.cli(*songs.args(bad), error="invalid_score")
        mcp = host.model("song_preview", songs.MODEL, song=bad, error="invalid_score")
        location = f"arguments.song.score.notes[37].{field}"
        assert cli["errors"][0]["path"] == mcp["errors"][0]["path"] == location
    bad = dict(brief, lyrics=brief["lyrics"].replace("train", "Qzxtqq"))
    unknown = host.model("song_preview", songs.MODEL, song=bad, plan_only=True, error="invalid_lyrics")
    assert (unknown["line_index"], unknown["word_index"]) == (0, 2)
    bad = dict(brief, lyrics=brief["lyrics"].replace("one beat", "beat"))
    host.model("song_preview", songs.MODEL, song=bad, error="invalid_score")
    job = songs.start_job(host, brief)
    worker = songs.speech.active(host)
    start = demo.CLOCK()
    while True:
        assert demo.ms(start) < 180000
        status = host.model("status", wait=False)
        assert status["pending"] and status["job"] == job
        if status["completed_phrases"]:
            break
        time.sleep(.05)
    demo.log(interrupt="singing", worker=worker, phrases=status["completed_phrases"])
    demo.cli(*songs.args(brief), "--plan-only", error="busy")
    host.model("cancel", job=job, error="cancelled")
    songs.released(worker)
    assert not list(demo.home.glob("song-parts-*"))


def export_failure(brief):
    # Limit only this disposable CLI and its worker. The pipe has no file size limit.
    def small_disk():
        signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
        resource.setrlimit(resource.RLIMIT_FSIZE, (1048576, 1048576))
    args = songs.args(brief)
    p = subprocess.run([demo.binary("duck-echo"), *args], capture_output=True, env=demo.env,
                       cwd=demo.project, timeout=185, preexec_fn=small_disk)
    reply = json.loads(p.stdout)
    demo.log(file_limit=1048576, cli=args, stdout=p.stdout.decode(), exit=p.returncode)
    assert p.returncode == 2 and reply["errors"][0]["code"] == "preview_io", reply
    assert reply["stage"] == "publishing" and "manifest" not in reply
    demo.check_lease(None)
    assert not list(demo.home.glob("song-parts-*"))
    demo.log(no_partial_output=True)
    print("PASS. Failed export cleaned up. Retrying on a fresh process.", flush=True)


def take(name, brief, plan, host):
    before = demo.rss(host.pid) if host else None
    start = demo.CLOCK()
    if host:
        mem = songs.Memory(host.pid)
        job = songs.start_job(host, brief)
        while True:
            assert demo.ms(start) < 185000
            mem.sample()
            time.sleep(.025)
            reply = host.model("status", wait=False)
            assert reply["job"] == job
            if not reply["pending"]:
                break
    else:
        args = songs.args(brief)
        with tempfile.TemporaryFile() as out, subprocess.Popen(
                [demo.binary("duck-echo"), *args], cwd=demo.project, env=demo.env, stdout=out) as cli:
            mem = songs.Memory(cli.pid)
            while cli.poll() is None:
                assert demo.ms(start) < 185000
                mem.sample()
                time.sleep(.025)
            out.seek(0)
            reply = json.load(out)
            demo.log(cli=args, stdout=json.dumps(reply), exit=cli.returncode)
            assert cli.returncode == 0, reply
    row = dict(name=name, interface="mcp" if host else "cli", reply=reply, elapsed_ms=demo.ms(start),
               worker_peak_kib=mem.peak, host_peak_kib=mem.host_peak, host_before_kib=before,
               host_after_kib=demo.rss(host.pid) if host else None)
    assert mem.peak and reply["released_pid"] == mem.worker
    songs.released(mem.worker)
    for key in ("intent", "score", "lines", "grid"):
        assert plan[key] == reply[key]
    assert reply["outcome"] == "success" and not reply["plan_only"] and not reply["settings"]["cache_hit"]
    assert reply["worker"]["sessions"] == (0 if name == "synth" else 4)
    assert reply["worker"]["verified_files"] == (0 if name == "synth" else 10)
    marker = demo.home / reply["manifest"]["file"]
    assert marker.name == "complete.json" and marker.parent.parent == demo.home
    assert demo.digest(marker.read_bytes()) == reply["manifest"]["sha256"]
    manifest = json.loads(marker.read_bytes())
    shutil.copyfile(marker, opts.out / (name + "-manifest.json"))
    assert len(list(marker.parent.iterdir())) == 4
    for role, channels in (("mix", 2), ("lead", 1), ("backing", 2)):
        facts = manifest[role]
        assert facts == reply["preview" if role == "mix" else role]
        path = demo.home / facts["file"]
        assert path.parent == marker.parent and demo.digest(path.read_bytes()) == facts["sha256"]
        with wave.open(str(path)) as wav:
            assert (wav.getnchannels(), wav.getframerate(), wav.getsampwidth()) == (channels, 44100, 2)
            assert wav.getnframes() == facts["frames"] == 1433250 and facts["start_frame"] == 0
        copy = opts.out / ("backing.wav" if role == "backing" else name + "-" + role + ".wav")
        if copy.exists():
            assert role == "backing" and copy.read_bytes() == path.read_bytes()
        else:
            shutil.copyfile(path, copy)
    print(name, row["interface"], row["elapsed_ms"], mem.peak, reply["preview"]["sha256"], flush=True)
    demo.log(measured=row)
    return row


def run():
    demo.cli("do", "file_copy_from", '{"from":"preset:coin","to":"coin.toml"}', "--by", "agent")
    original = (demo.project / "coin.toml").read_bytes()
    edit = demo.cli("do", "sound_set",
                    '{"file":"coin.toml","path":"layers[0].pitch.start","value":"C6"}', "--by", "agent")
    before = demo.snapshot(demo.project)
    demo.log(before=before)
    briefs = {k: songs.example(k) for k in ("original", "turns", "refrain")}
    briefs["synth"] = dict(songs.example("instrumental"), score=briefs["refrain"]["score"])
    with demo.Host() as host:
        plans = check_plans(host, briefs)
        faults(host, briefs["turns"])
    export_failure(briefs["synth"])
    with demo.Host() as host:
        results = [take(k, v, plans[k], host if k in ("turns", "synth") else None) for k, v in briefs.items()]
    (opts.out / "metrics.json").write_text(json.dumps(results, indent=2))
    assert len(list(demo.home.glob("song-parts-*/complete.json"))) == 4
    after = demo.snapshot(demo.project)
    demo.log(after=after)
    assert before == after
    demo.cli("do", "edit_undo", json.dumps(dict(expected_revision=edit["revision"])), "--by", "agent")
    assert (demo.project / "coin.toml").read_bytes() == original
    print("PASS. Four committed sets. Same backing, clean exits, project, History and guarded Undo.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=HERE.parent / "target/release")
    for key in ("python", "data", "out"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--exclusive", action="store_true")
    opts = demo.options = parser.parse_args()
    if not __debug__ or not opts.exclusive:
        parser.error("Enable assertions, close other model workloads and supply --exclusive")
    opts.out.mkdir(parents=True, exist_ok=False)
    demo.deny_network()
    print("Linux seccomp. IPv4 and IPv6 socket creation returned EPERM.", flush=True)
    with tempfile.TemporaryDirectory() as tmp, (opts.out / "calls.jsonl").open("w") as demo.trace:
        demo.home = Path(tmp) / "home"
        demo.project = Path(tmp) / "project"
        demo.home.mkdir()
        demo.project.mkdir()
        demo.env = dict(os.environ, DUCK_ECHO_MODEL_HOME=str(demo.home),
                        DUCK_ECHO_SONG_PYTHON=str(opts.python.absolute()), DUCK_ECHO_SONG_EXCLUSIVE="1",
                        DUCK_ECHO_EAR_HOME=str(Path(tmp) / "unused"))
        for asset in json.loads(songs.PINS.read_bytes()):
            shutil.copyfile(opts.data / asset["file"], demo.home / asset["file"])
        run()
