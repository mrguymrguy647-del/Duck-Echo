"""End-to-end scope, worker and privacy checks. Uses temporary tones only."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import venv
import wave

spec = importlib.util.spec_from_file_location("demo", Path(__file__).with_name("offline-model-demo.py"))
demo = importlib.util.module_from_spec(spec)
spec.loader.exec_module(demo)
demo.log = lambda **kwargs: None  # never log raw requests
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--bin", type=Path, default=Path("target/debug"))
parser.add_argument("--deny-network", action="store_true")
parser.add_argument("--studio", action="store_true", help="also run the isolated Studio lifecycle")
opt = demo.options = parser.parse_args()
if opt.deny_network:
    demo.deny_network()

# Replace the executable in this disposable host's environment, never the
# embedded adapter, package or project. Exercise full pipe semantics on Unix.
DOUBLE = r'''
import io, json, os, subprocess, sys, time, wave
from pathlib import Path
assert sys.stdin.buffer.read(1) == b'?'
print(20000, flush=True)
request=json.load(sys.stdin)
assert request['lines'][0]=='Hello there.'
assert request['transcript'] in (None,'Exact private words.')
assert len(request['reference_digest'])==64
print(json.dumps(dict(revision='a'*40)),flush=True)
print(json.dumps(dict(dtype='float32')),flush=True)
if Path('delay').exists():
    sub=subprocess.Popen([sys.executable, '-I', '-c','import time;time.sleep(8);open("escaped","w").close()'])
    Path('active').write_text(str(sub.pid))
    time.sleep(8)
for line in request['lines']:
    raw=io.BytesIO()
    with wave.open(raw,'wb') as w:
        w.setparams((1,2,24000,0,'NONE',''))
        w.writeframes(b'\xff\x05\x01\xfa'*12000)
    data=raw.getvalue()
    print(json.dumps(dict(bytes=len(data),ms=125)),flush=True)
    sys.stdout.buffer.write(data)
    sys.stdout.buffer.flush()
print(json.dumps(dict(peak_mib=200)),flush=True)
'''


def check(value, error=None):
    assert (value.get("ok") is True) == (error is None), value
    if error:
        assert value["errors"][0]["code"] == error, value
    raw = json.dumps(value)
    for private in [str(wav), str(store), wav.name, "Exact private words.", "reference.wav",
                    hashlib.sha256(wav.read_bytes()).hexdigest(), "Hello there."]:
        assert private not in raw
    return value


def run(req, error=None, local=False, cwd=None, environment=None):
    env = (environment or demo.env).copy()
    command = [demo.binary("duck-echo"), "reference"]
    if local:
        executable = "duck-voice.exe" if os.name == "nt" else "duck-voice"
        command = [opt.bin.resolve() / "examples" / executable]
        env.pop("DUCK_ECHO_CLONE_AGENT", None)
        env["DUCK_ECHO_CLONE_OPERATOR"] = "1"
    result = subprocess.run(command, input=json.dumps(req).encode(), cwd=cwd or demo.project,
                            env=env, capture_output=True, timeout=30)
    assert not result.stderr, "diagnostics leaked"
    assert (result.returncode == 0) == (error is None), result.stdout
    return check(json.loads(result.stdout), error)


def poll(host, item, error=None):
    start = time.monotonic()
    while item.get("pending") and item["ok"]:
        assert time.monotonic() - start < 10
        time.sleep(.02)
        item = host.tool("reference", action="status")
    return check(item, error)


with tempfile.TemporaryDirectory() as tmp:
    lab = Path(tmp).resolve()
    a, b, store, model = [lab / n for n in ("one", "two", "private", "model")]
    for path in (a, b, store, model):
        path.mkdir(mode=0o700)
    wav = lab / "secret-test-tone.wav"
    with wave.open(str(wav), "wb") as w:
        w.setparams((1, 2, 16000, 0, "NONE", ""))
        w.writeframes(b'\x00\x05\x00\xfb' * 48000)
    demo.project = a
    clean = {k: v for k, v in os.environ.items() if not k.startswith("DUCK_ECHO_")}
    demo.env = env = dict(clean, DUCK_ECHO_CLONE_HOME=str(store))
    if opt.studio:
        (a / "test-only").touch()
        subprocess.run(["cargo","test","--offline","--locked","-p","studio_app","--lib",
                         "reference::tests::local_consent_lifecycle","--","--ignored","--exact"],
                       cwd=demo.ROOT / "studio", env=dict(demo.env, ECHO_TEST_PROJECT=str(a)), check=True)
    with demo.Host() as server:
        assert not any(t["name"] == "reference" for t in server.request("tools/list", {})["tools"])
    run(dict(action="list"), "unavailable")
    env["DUCK_ECHO_CLONE_AGENT"] = "1"
    enroll = dict(action="enroll", name="Offline fixture", permission="self_voice",
                  wav=str(wav), purpose="audition", allow_agent=True, confirm_private_local_use=True)
    run(enroll, "invalid_request")
    run(dict(enroll, confirm_private_local_use=False), "permission_required", local=True)
    run(dict(enroll, reviewed="0"*64), "changed", local=True)
    run(dict(action="list"), "project_unavailable", cwd=lab)
    run(dict(action="list"), "unsafe_home", environment=dict(env, DUCK_ECHO_MODEL_HOME=str(store)))
    run(dict(action="list"), "unsafe_home", environment=dict(env, DUCK_ECHO_CLONE_HOME=str(store.relative_to(lab))))
    checkout = lab / "checkout"
    checkout.mkdir()
    (checkout / ".git").touch()
    inside = checkout / "private"
    inside.mkdir(mode=0o700)
    run(dict(action="list"), "unsafe_home", environment=dict(env, DUCK_ECHO_CLONE_HOME=str(inside)))
    (checkout / "tone.wav").write_bytes(wav.read_bytes())
    run(dict(enroll, wav=str(checkout / "tone.wav")), "invalid_input", local=True)
    old = run(enroll, local=True)["pin"]
    lines = [dict(text="Hello there.", direction="neutral")]
    speak = dict(action="speak", pin=old, purpose="audition", lines=lines)
    run(dict(speak, transcript_assisted=True), "no_transcript")
    run(speak, "provider_missing")
    run(dict(speak, purpose="game_preview"), "unavailable")
    assert not run(dict(action="list"), cwd=b)["voices"]
    print("PASS hidden by default, path separation, explicit consent, changed audio, grants and missing provider")
    with demo.Host() as server:
        tool = next(t for t in server.request("tools/list", {})["tools"] if t["name"] == "reference")
        for k in ("approve", "enroll", "revoke", "wav", "python", "exact_transcript"):
            assert k not in tool["inputSchema"]["properties"]
        for req in (enroll, dict(action="revoke", id=old["id"]), dict(action="approve", pin=old),
                    dict(speak, python="remote"), dict(speak, wav="secret"), dict(speak, exact_transcript="x"),
                    dict(speak, allow_agent=True), dict(action="list", root=str(b))):
            check(server.tool("reference", **req), "invalid_request")
        for req in (dict(action="list"), dict(action="get", pin=old)):
            assert check(server.tool("reference", **req)) == run(req)
        poll(server, server.tool("reference", **speak), "provider_missing")
        approve = dict(action="approve", pin=old, purpose="audition", allow_agent=True, confirm_private_local_use=True)
        new = run(approve, local=True, cwd=b)["pin"]
        assert new == dict(old, revision=2)
        check(server.tool("reference", action="get", pin=old), "conflict")
        check(server.tool("reference", **speak), "conflict")
        run(approve, "conflict", local=True)
    for project in (a, b):
        demo.project = project
        with demo.Host() as server:
            v = check(server.tool("reference", action="get", pin=new))
            assert v == run(dict(action="get", pin=new))
            assert v["uses"] == ["audition"]
    run(dict(action="revoke", id=old["id"]), local=True)
    run(dict(speak, pin=new), "unavailable")
    print("PASS CLI and MCP parity, restart, two projects, stale approvals, agent self-authorization refused")
    pin = run(dict(enroll, exact_transcript="Exact private words."), local=True)["pin"]
    speak = dict(speak, pin=pin, transcript_assisted=True)
    runtime = lab / "isolated"
    venv.EnvBuilder(with_pip=False, symlinks=False).create(runtime)
    exe = runtime / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
    env.update(DUCK_ECHO_VOXCPM2_DIR=str(model), DUCK_ECHO_CLONE_PYTHON=str(exe),
               DUCK_ECHO_CLONE_DEVICE="cpu", DUCK_ECHO_CLONE_EXCLUSIVE="1", DUCK_ECHO_CLONE_SHA256="0"*64)
    run(speak, "manifest_mismatch")
    executable = a / exe.name
    executable.write_bytes(exe.read_bytes())
    run(speak, "provider_missing", environment=dict(env, DUCK_ECHO_CLONE_PYTHON=str(executable)))
    print("PASS real isolated bootstrap rejects missing assets and in-project runtime")
    if sys.platform == "linux":
        runner = exe.with_name("double")
        runner.write_text("#!" + str(Path(sys.executable).resolve()) + " -I\n" + DOUBLE)
        runner.chmod(0o700)
        env["DUCK_ECHO_CLONE_PYTHON"] = str(runner)
        out = run(speak)
        take = store / out["take"]
        assert (take / "line-0.wav").is_file()
        assert check(json.loads((take / "receipt.json").read_bytes()) | {"ok": True})
        (runner.parent / "delay").touch()
        for revoke in (False, True):
            with demo.Host() as server:
                initial = check(server.tool("reference", **speak))
                flag = runner.parent / "active"
                start = time.monotonic()
                while not flag.exists() or not flag.stat().st_size:
                    assert time.monotonic() - start < 4
                    time.sleep(.02)
                child = int(flag.read_text())
                flag.unlink()
                check(server.tool("reference", **speak), "busy")
                check(server.tool("reference", action="cancel", job=initial["job"]+1), "stale_job")
                if revoke:
                    run(dict(action="revoke", id=pin["id"]), local=True)
                    poll(server, initial, "unavailable")
                else:
                    check(server.tool("reference", action="cancel", job=initial["job"]), "cancelled")
                assert time.monotonic() - start < 4
                time.sleep(.1)
                stat = Path(f"/proc/{child}/stat")
                assert not stat.exists() or stat.read_text().split()[2] == "Z"
                assert list(store.glob("synthetic-*")) == [take]
                assert not list(store.glob(".rendering-*"))
        assert (take / "line-0.wav").is_file()
        print("PASS Linux transport double, private receipt, job guard, cancellation, revoke race, descendant termination, prior take retained")
    else:
        run(dict(action="revoke", id=pin["id"]), local=True)
        print("SKIP Linux executable double and /proc descendant check")
    run(speak, "unavailable")
    assert not list(store.rglob("reference.wav"))
    assert wav.is_file()
    for project in (a, b):
        assert not list(project.rglob("*.wav"))
        for path in project.rglob("*.json"):
            assert b"private words" not in path.read_bytes() and pin["id"].encode() not in path.read_bytes()
    print("PASS no reference, id or transcript in project history, operator source retained")
