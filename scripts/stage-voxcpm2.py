"""Separate operator tool. Only the explicit fetch operation uses the network."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import runpy
import shutil
import sys
import tempfile
import urllib.request

HERE = Path(__file__).resolve().parent
d = runpy.run_path(str(HERE.parent / "crates/duck-echo-tools/src/models/reference/deployment.py"))
REPO = "openbmb/VoxCPM2"


def fetch(folder, revision):
    if folder.exists() or not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("Use a new folder and a reviewed 40-character commit")
    api = f"https://huggingface.co/api/models/{REPO}/revision/{revision}?blobs=true"
    with urllib.request.urlopen(api, timeout=60) as response:
        meta = json.load(response)
    files = {f["rfilename"]: f for f in meta["siblings"]}
    if meta["sha"] != revision or not d["REQUIRED"] <= files.keys():
        raise ValueError("unexpected snapshot")
    with tempfile.TemporaryDirectory(dir=folder.parent) as tmp:
        stage = Path(tmp) / "assets"
        stage.mkdir()
        for name in sorted((d["REQUIRED"] | d["OPTIONAL"]) & files.keys()):
            item = files[name]
            expected = d["PINS"].get(name, item.get("lfs", {}).get("sha256"))
            if name not in d["PINS"] and item["size"] > 64 << 20:
                raise ValueError("oversize metadata")
            path = stage / name
            with urllib.request.urlopen(f"https://huggingface.co/{REPO}/resolve/{revision}/{name}",
                                        timeout=300) as source, path.open("xb") as target:
                shutil.copyfileobj(source, target, 1 << 20)
            if expected:
                valid = d["digest"](path) == expected
            else:
                blob = b"blob %d\0" % path.stat().st_size + path.read_bytes()
                valid = hashlib.sha1(blob, usedforsecurity=False).hexdigest() == item["blobId"]
            if not valid or path.stat().st_size != item["size"]:
                raise ValueError("snapshot integrity")
            print(name, d["digest"](path))
        (stage / d["REVISION"]).write_text(revision, "ascii")
        d["reviewed_assets"](stage)
        stage.rename(folder)


def seal(folder, output):
    if not sys.flags.no_site or not sys.flags.isolated or not sys.dont_write_bytecode:
        raise ValueError("Use the dedicated Python with -I -B -S")
    if output.resolve().is_relative_to(folder.resolve()):
        raise ValueError("Keep the manifest separate")
    _, data, sha = d["inventory"](folder)
    packages = json.loads(data)["packages"]
    if sys.platform == "win32":
        pins = {}
        for line in (HERE / "voxcpm2-windows.txt").read_text().splitlines():
            if line.startswith("#"):
                continue
            if " @ " in line:
                pins[line.split()[0]] = "2.8.0+cu128"
            else:
                key, value = line.split()[0].split("==")
                pins[key] = value
        if sys.version_info[:2] != (3, 12) or pins != {k:v for k,v in packages.items() if k != "pip"}:
            raise ValueError("Wrong Python or wheel set. Use a fresh pinned environment.")
    with output.open("xb") as f:
        f.write(data)
    print(sha)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["fetch", "seal"])
    parser.add_argument("folder", type=Path)
    parser.add_argument("revision_or_manifest")
    args = parser.parse_args()
    if args.action == "fetch":
        fetch(args.folder, args.revision_or_manifest)
    else:
        seal(args.folder, Path(args.revision_or_manifest))
