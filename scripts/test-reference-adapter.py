"""Offline adapter contract tests. Requires NumPy. No model or recording needed."""
import io
import json
from pathlib import Path
import runpy
import sys
import tempfile
from types import SimpleNamespace
from unittest import mock
import wave

import numpy as np

root = Path(__file__).resolve().parents[1]
src = root / "crates/duck-echo-tools/src/models/reference"
scope = {"__name__": "test_only"}
for p in [src.parent / "bootstrap.py", src / "deployment.py", src / "voxcpm2.py"]:
    exec(compile(p.read_text(encoding="utf-8"), p.name, "exec"), scope)
deploy = runpy.run_path(str(root / "scripts/stage-voxcpm2.py"))
pins = scope["PINS"]


def refuses(test):
    try:
        test()
    except (ValueError, PermissionError, OSError):
        return
    raise AssertionError("accepted invalid input")


for event in ["socket.connect", "socket.getaddrinfo", "socket.sendto", "socket.sendmsg"]:
    refuses(lambda: scope["offline"](event, ()))
print("PASS network audit hook")
with tempfile.TemporaryDirectory() as t:
    base = Path(t).resolve()
    folder = base / "weights"
    folder.mkdir()
    for name in scope["REQUIRED"]:
        data = {"architecture": "voxcpm2"} if name == "config.json" else {}
        (folder / name).write_text(json.dumps(data))
    (folder / "revision.txt").write_text("b"*40)
    refuses(lambda: scope["reviewed_assets"](folder))
    refuses(lambda: deploy["fetch"](folder, "main"))
    # A test-only miniature deployment exercises hashing without substituting
    # any pinned assets in Duck Echo. Production pins must reject these bytes.
    with mock.patch.dict(pins, {k: scope["digest"](folder/k) for k in pins}):
        runtime = base / "runtime"
        exe = runtime / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
        site = runtime / ("Lib" if sys.platform == "win32" else "lib/python%d.%d" % sys.version_info[:2]) / "site-packages"
        meta = site / "voxcpm-2.0.3.dist-info"
        exe.parent.mkdir(parents=True)
        meta.mkdir(parents=True)
        exe.write_bytes(b"interpreter")
        (runtime / "pyvenv.cfg").write_bytes(b"test")
        (meta / "METADATA").write_bytes(b"Name: voxcpm\nVersion: 2.0.3\n")
        module = site / "code.py"
        module.write_bytes(b"pass")
        with mock.patch.object(sys, "executable", str(exe)):
            inventory = lambda: scope["inventory"](folder)[2]
            original = inventory()
            for p in [exe, module, runtime / "pyvenv.cfg", folder / "tokenizer_config.json",
                      folder / "config.json", folder / "tokenizer.json"]:
                before = p.read_bytes()
                p.write_bytes(before + b" ")
                assert original != inventory()
                p.write_bytes(before)
                assert original == inventory()
            for name in ["audiovae.safetensors", "model.py", "pytorch_model.bin"]:
                extra = folder / name
                extra.touch()
                refuses(inventory)
                extra.unlink()
            if sys.platform != "win32":
                (site / "linked").symlink_to(module)
                refuses(inventory)
    refuses(lambda: scope["reviewed_assets"](folder))
    print("PASS fixed weights reject fixture, complete inventory detects drift, alternate loaders refused")

    calls = []

    class Double:
        tts_model = SimpleNamespace(sample_rate=48000, device="cpu", config=SimpleNamespace(dtype="float32"))

        @classmethod
        def from_pretrained(cls, path, **attrs):
            assert attrs == dict(local_files_only=True, load_denoiser=False, optimize=False, device="cpu")
            return cls()

        def generate(self, **kw):
            calls.append(kw)
            return np.sin(np.arange(48000) * .28) * .25

    ref = base / "fixture"
    ref.write_bytes(b"synthetic test bytes")
    line = "This is my perfect plan, L!"
    req = dict(device="cpu", reference=str(ref), reference_digest=scope["digest"](ref),
               lines=[line, "(quiet confidence)" + line, "(barely contained triumph)" + line])
    torch = SimpleNamespace(manual_seed=lambda seed: None, cuda=SimpleNamespace(is_available=lambda: False))
    voxcpm = SimpleNamespace(VoxCPM=Double)
    cache = base / "cache"
    cache.mkdir()
    with mock.patch.dict(sys.modules, torch=torch, voxcpm=voxcpm):
        for transcript in [None, "An exact private line."]:
            scope["pipe"] = out = io.BytesIO()
            scope["infer"](dict(req, transcript=transcript), folder, str(cache))
            out.seek(0)
            assert json.loads(out.readline()) == dict(dtype="float32")
            for prompt, call in zip(req["lines"], calls[-3:], strict=True):
                assert call["text"] == prompt and call["reference_wav_path"] == str(ref)
                assert call.get("prompt_text") == transcript
                assert call.get("prompt_wav_path") == (str(ref) if transcript else None)
                assert not call["denoise"] and not call["normalize"] and not call["retry_badcase"]
                assert call["inference_timesteps"] == 10 and call["cfg_value"] == 2.
                data = out.read(json.loads(out.readline())["bytes"])
                with wave.open(io.BytesIO(data)) as f:
                    assert f.getparams()[:4] == (1, 2, 48000, 48000)
            assert json.loads(out.readline())["peak_mib"] > 0 and not out.read()
        for reason, request in [("gpu", dict(req, device="cuda")), ("capacity", dict(req, device="cuda")),
                                ("reference", dict(req, reference_digest="0"*64)), ("output", req)]:
            scope["pipe"] = io.BytesIO()
            if reason == "capacity":
                torch.cuda = SimpleNamespace(is_available=lambda: True, mem_get_info=lambda: (10, 10))
            if reason == "output":
                Double.generate = lambda self, **kw: np.full(12000, np.nan)
            try:
                scope["infer"](dict(request, transcript=None), folder, str(cache))
            except SystemExit:
                assert json.loads(scope["pipe"].getvalue().splitlines()[-1]) == {"error": reason}
            else:
                raise AssertionError(reason)
    print("PASS double checks prompt separation, assistance off/on, local flags, 48 kHz PCM, GPU and memory errors, reference mismatch and NaN")
