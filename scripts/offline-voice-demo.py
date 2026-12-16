"""Phase 5.6C offline integration check. See docs/voice-designer.md for setup.
Only a disposable project and fresh private library are used. No downloads.
"""
import argparse
import copy
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("demo", HERE / "offline-model-demo.py")
demo = importlib.util.module_from_spec(spec)
spec.loader.exec_module(demo)
demo.log = lambda **_: None


def save(name, value):
    with (out / (name + ".json")).open("x", encoding="utf-8") as f:
        json.dump(value, f, indent=2)
        f.write("\n")


def call(label, host=None, error=None, **args):
    start = time.monotonic()
    if host:
        result = host.tool("voice", **args)
        number = result.get("job")
        while result["pending"] and result["ok"]:
            assert time.monotonic()-start < 45
            time.sleep(.025)
            result = host.tool("voice", action="status")
            assert result["job"] == number
    else:
        proc = subprocess.run([demo.binary("duck-echo"), "voice", "-", "--by", "agent"],
                              input=json.dumps(args).encode(), env=demo.env, cwd=demo.project,
                              capture_output=True, timeout=50)
        result = json.loads(proc.stdout)
        assert proc.returncode == (0 if result["ok"] else 2)
    route = "mcp" if host else "cli"
    save(label, dict(route=route, request=args, reply=result))
    assert result["ok"] == (error is None), (label, str(result)[:600])
    if error:
        assert result["errors"][0]["code"] == error, (label, result)
    if result.get("released_pid"):
        demo.released(result["released_pid"])
        demo.check_lease(None)
    print("PASS", route, label, error or args["action"], flush=True)
    return result


def studio(case):
    proc = subprocess.run([args.studio_test.resolve(), "--ignored", "--exact",
                           "designer::tests::real_handoff", "--nocapture"],
                          cwd=demo.project, env=dict(demo.env, ECHO_TEST_CASE=case,
                          ECHO_TEST_PROJECT=str(demo.project)), capture_output=True, timeout=75)
    assert proc.returncode == 0, (proc.stdout[:600], proc.stderr[:900])
    reply = json.loads(next(r[7:] for r in proc.stdout.splitlines() if r.startswith(b"STUDIO ")))
    save("studio-" + case, reply)
    demo.check_lease(None)
    print("PASS Studio", case, flush=True)
    return reply


def keep(ref, folder, name):
    data = (folder / ref["file"]).read_bytes()
    assert demo.digest(data) == ref["sha256"]
    (out / "audio" / (name + ".wav")).write_bytes(data)


def check_takes(name, takes):
    assert len(takes) == 3 and len({t["take"] for t in takes}) == 3
    assert len({str(t["weights_bp"]) for t in takes}) == 3
    assert all(sum(t["weights_bp"].values()) == 10000 for t in takes)
    assert max(t["matched_lufs"] for t in takes) - min(t["matched_lufs"] for t in takes) < .1
    for i, take in enumerate(takes):
        keep(take, library, f"{name}-take-{i+1}")


def perform(name, host, pin, lines, pace, based_on=None):
    read = call(name + "-read", host, action="read")
    scene = based_on or read["scene"]
    scene["pin"], scene["lines"] = pin, lines
    edit = call(name + "-pin", host, action="write", expected=read["token"], scene=scene)
    digest = demo.snapshot(demo.project)
    reply = call(name, host, action="perform", expected=edit["token"])
    assert digest == demo.snapshot(demo.project)
    meta = reply["voice"]
    assert meta["pin"] == pin and [d["pace_percent"] for d in meta["direction"]] == pace
    assert not any(d["emotion_applied"] or d["emphasis_applied"] for d in meta["direction"])
    assert [line["settings"]["text"] for line in reply["lines"]] == [r["text"] for r in lines]
    assert all(line["settings"]["blend"] == {k: v / 10000 for k, v in meta["weights_bp"].items()}
               for line in reply["lines"])
    keep(reply["preview"], demo.home, name)
    return edit, reply


def run(work):
    global library
    a, b = work / "project-a", work / "project-b"
    library, demo.home = work / "voices", work / "models"
    for p in (a, b, library, demo.home):
        p.mkdir()
    for p in (a, b):
        (p / "test-only").touch()
    for f in ("kokoro-v1.0.onnx", "voices-v1.0.bin"):
        shutil.copyfile(args.data / f, demo.home / f)
    demo.env = {k: v for k, v in os.environ.items() if not k.startswith(("DUCK_ECHO_", "DUCK_EAR_"))}
    demo.env.update(DUCK_ECHO_VOICE_HOME=str(library), DUCK_ECHO_MODEL_HOME=str(demo.home),
                    DUCK_ECHO_SPEECH_PYTHON=str(args.python.absolute()), DUCK_ECHO_SPEECH_EXCLUSIVE="1")
    # No selection based on speech quality. The first and second design are
    # assigned to the target and foil, respectively, before generating audio.
    save("assignment", dict(reference=1, decoy=2, smoother=3, seed=secrets.token_hex(32)))
    demo.project = a
    rowan = studio("create")
    check_takes("rowan", rowan["takes"])
    first = rowan["pin"]
    assert first["revision"] == 1 and rowan["scene"]["pin"] == first
    a_bytes = demo.snapshot(a)
    archived = work / "offline-a"
    a.rename(archived)
    assert not a.exists()
    demo.project = b
    with demo.Host() as host:
        listings = call("lookup", host, action="list", query="rowan pike")
        assert listings["total"] == 1 and listings["profiles"][0]["pin"] == first
        ref = call("rowan-resolved", host, action="get", pin=first)
        assert ref["take"] == rowan["takes"][0]["take"]
        lines = [dict(text="You brought an umbrella into a cave?", delivery="amused", pause_after_ms=150),
                 dict(text="Wait. The water's moving the wrong way.", delivery="urgent")]
        pinned, actual = perform("rowan-target", host, first, lines, [105, 118])
        assert actual["voice"]["weights_bp"] == rowan["takes"][0]["weights_bp"]
        assert actual["lines"][0]["inserted_frames"] == 3600
        call("stale", host, "conflict", action="write", expected="new", scene=pinned["scene"])
        alt = call("rowan-foil-profile", host, action="save", take=rowan["takes"][1]["take"], name="Trial guide")
        _, foil = perform("rowan-foil", host, alt["pin"], lines, [105, 118])
        assert foil["voice"]["weights_bp"] != actual["voice"]["weights_bp"]
    revised = call("rowan-revised", action="save", name="Rowan Pike", parent=first, take=rowan["takes"][2]["take"])
    assert revised["pin"]["revision"] == 2 and revised["pin"]["id"] == first["id"]
    assert revised["profile"]["design"]["texture"] == 22
    call("older-parent", error="conflict", action="rename", pin=first, name="Collision")
    upgraded, newer = perform("upgrade", None, revised["pin"], lines, [105, 118])
    assert newer["voice"]["weights_bp"] == rowan["takes"][2]["weights_bp"]
    call("expired-perform", error="conflict", action="perform", expected=pinned["token"])
    rollback = call("rollback", action="write", expected=upgraded["token"], scene=pinned["scene"])
    assert rollback["scene"]["pin"] == first
    args_undo = json.dumps(dict(expected_revision=rollback["revision"]))
    save("guarded-undo", demo.cli("do", "edit_undo", args_undo, "--by", "agent"))
    assert call("after-undo", action="read")["scene"]["pin"] == revised["pin"]
    demo.cli("do", "edit_undo", args_undo, "--by", "agent", error="conflict")
    demo.cli("do", "edit_redo", "{}", "--by", "agent")
    assert call("after-redo", action="read")["scene"]["pin"] == first
    dup = call("duplicate", action="duplicate", pin=first, name="Rowan Pike")
    assert dup["pin"]["id"] != first["id"]
    assert call("compare", action="compare", pin=first, other=dup["pin"])["same_speaker_settings"]
    assert not call("compare-revised", action="compare", pin=first, other=revised["pin"])["same_speaker_settings"]
    assert call("same-names", action="list", query="Rowan Pike")["total"] == 3
    renamed = call("rename", action="rename", pin=dup["pin"], name="Second guide")
    assert renamed["pin"]["id"] == dup["pin"]["id"]
    assert call("old-name", action="get", pin=dup["pin"])["profile"]["name"] == "Rowan Pike"
    assert not a.exists()
    one = call("export-one", action="export", pin=first)["package"]
    two = call("export-two", action="export", pin=revised["pin"])["package"]
    save("Rowan-Pike", one)
    assert all(s not in json.dumps(one) for s in ("umbrella", "shortcut", "take-", str(work), ".wav"))
    moved = work / "imported"
    moved.mkdir()
    demo.env["DUCK_ECHO_VOICE_HOME"] = str(moved)
    call("missing-profile", error="missing_voice", action="perform", expected=rollback["token"])
    call("inspect", action="inspect", package=one)
    other = copy.deepcopy(one)
    other["profile"]["name"] = "Changed"
    call("damaged", error="integrity", action="import", package=other)
    assert not call("import", action="import", package=one)["reused"]
    assert call("identical", action="import", package=one)["reused"]
    call("fork", action="rename", pin=first, name="Separate branch")
    call("conflict", error="conflict", action="import", package=two)
    fork = call("new-id", action="import", package=two, as_new=True)
    assert fork["pin"]["id"] != first["id"]
    _, restored = perform("imported-replay", None, first, lines, [105, 118])
    assert restored["voice"]["weights_bp"] == actual["voice"]["weights_bp"]
    demo.env["DUCK_ECHO_VOICE_HOME"] = str(library)
    del demo.env["DUCK_ECHO_MODEL_HOME"]
    assert call("model-missing", action="get", pin=first)["speaker_state"] == "preview_only"
    call("no-fallback", error="not_configured", action="perform", expected=rollback["token"])
    demo.env["DUCK_ECHO_MODEL_HOME"] = str(demo.home)
    archived.rename(a)
    demo.project = a
    assert demo.snapshot(a) == a_bytes and call("original-unchanged", action="read")["scene"]["pin"] == first
    print("PASS original project, pinned revision, upgrade, rollback, import, unavailable model", flush=True)

    # Reverse the handoff. Each Studio call launches a new process.
    demo.project = b
    with demo.Host() as host:
        iris = call("iris-proposal", host, action="propose", description=(
            "An adult observatory keeper with a low clear voice, a measured rhythm and dry humor. "
            "Use precise consonants and an easy, conversational tone."))
        start = call("iris-read", host, action="read")
        scene = start["scene"]
        scene.update(design=iris["design"], audition="The telescope has a better view than my apartment.")
        edit = call("iris-draft", host, action="write", expected=start["token"], scene=scene)
        preview = call("iris-audition", host, action="audition", expected=edit["token"])
        takes = preview["voice"]["takes"]
        check_takes("iris", takes)
        for i, name in enumerate(("Iris Bell", "Trial keeper")):
            call(f"iris-publish-{i}", host, action="save", take=takes[i]["take"], name=name)
    b.rename(work / "offline-b")
    demo.project = a
    with demo.Host() as host:
        iris_pin = call("iris-lookup", host, action="list", query="Iris Bell")["profiles"][0]["pin"]
        iris_lines = [dict(text="There it is. I knew we'd see it tonight.", delivery="calm"),
                      dict(text="That light just blinked back at us.", delivery="neutral")]
        before, _ = perform("iris-before", host, iris_pin, iris_lines, [85, 96])
    saved = call("iris-export", action="export", pin=iris_pin)["package"]
    save("Iris-Bell", saved)
    after = studio("recall")
    keep(after["preview"], demo.home, "iris-studio")
    iris_lines[1]["delivery"] = "urgent"
    check = call("iris-reopened", action="read")
    expected = before["scene"]
    expected["lines"][1]["delivery"] = "urgent"
    assert expected == after["scene"] == check["scene"]
    assert saved == call("iris-still-pinned", action="export", pin=iris_pin)["package"]
    # CLI repeats this exact direction, then renders the same text with the foil.
    _, again = perform("iris-target", None, iris_pin, iris_lines, [85, 118])
    assert again["voice"]["weights_bp"] == takes[0]["weights_bp"]
    foil = call("iris-find-foil", action="list", query="Trial keeper")["profiles"][0]["pin"]
    perform("iris-foil", None, foil, iris_lines, [85, 118])
    assert not b.exists()
    print("PASS reverse handoff, only the second direction changed, profile unchanged", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=HERE.parent/"target/release")
    for option in ("studio-test", "python", "data", "out"):
        parser.add_argument("--"+option, type=Path, required=True)
    parser.add_argument("--exclusive", action="store_true")
    args = demo.options = parser.parse_args()
    if not __debug__ or not args.exclusive:
        parser.error("Use assertions and --exclusive after closing all other heavy workers.")
    if sys.platform.startswith("linux"):
        demo.deny_network()
        print("Linux seccomp active. Sockets denied.")
    out = args.out.resolve()
    out.mkdir(mode=0o700, parents=True, exist_ok=False)
    (out/"audio").mkdir()
    with tempfile.TemporaryDirectory() as tmp:
        run(Path(tmp))
