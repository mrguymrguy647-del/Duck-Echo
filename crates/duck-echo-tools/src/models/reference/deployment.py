"""Embedded verification, shared with the explicit, offline operator seal step."""
import hashlib
import importlib.metadata
import json
import os
import re
import sys
from pathlib import Path

PINS = {
    "model.safetensors": "f7f964cfa9da23653baec6e6f7750719977ad944ed9f95fe52fe3a620506891d",
    "audiovae.pth": "94b5d51e107e0507d4acc976cfdadb64edd6fd06d1f751dadbf2fd1594274bf1",
}
REQUIRED = set(PINS) | {"config.json", "tokenizer.json", "tokenizer_config.json"}
OPTIONAL = {"special_tokens_map.json", "tokenizer.model", "added_tokens.json"}
REVISION = "revision.txt"


def regular(path, directory=False):
    attr = path.lstat()
    if (path.is_symlink() or getattr(attr, "st_file_attributes", 0) & 0x400
            or not (path.is_dir() if directory else path.is_file() and attr.st_nlink == 1)):
        raise ValueError("unsafe file")


def digest(path):
    regular(path)
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def reviewed_assets(folder):
    regular(folder, True)
    names = {p.name for p in folder.iterdir()}
    if not REQUIRED <= names or names - REQUIRED - OPTIONAL - {REVISION}:
        raise ValueError("unexpected model contents")
    assets = {name: digest(folder / name) for name in sorted(names)}
    if not PINS.items() <= assets.items():
        raise ValueError("weights")
    revision = (folder / REVISION).read_text("ascii").strip()
    if not re.fullmatch("[a-f0-9]{40}", revision):
        raise ValueError("revision")
    for name in names:
        if name.endswith(".json"):
            meta = json.loads((folder / name).read_bytes())
            if (not isinstance(meta, dict) or "auto_map" in meta or
                    name == "config.json" and meta.get("architecture") != "voxcpm2"):
                raise ValueError("metadata")
    return assets, revision


def site_tree(folder, prefix=""):
    # scandir via iterdir propagates traversal errors. Never follow a junction.
    regular(folder, True)
    for path in sorted(folder.iterdir(), key=lambda item: item.name):
        relative = prefix + path.name
        if path.is_dir():
            yield from site_tree(path, relative + "/")
        else:
            yield relative, digest(path)


def inventory(folder):
    exe = Path(sys.executable)
    root = exe.parent.parent
    site = root / ("Lib" if os.name == "nt" else "lib/python%d.%d" % sys.version_info[:2]) / "site-packages"
    for path in (folder, exe, site):
        if not path.is_absolute():
            raise ValueError("relative")
        for parent in path.parents:
            regular(parent, True)
    assets, revision = reviewed_assets(folder)
    files = dict(site_tree(site))
    packages = {}
    for dist in importlib.metadata.distributions(path=[str(site)]):
        name = re.sub("[-_.]+", "-", dist.metadata["Name"]).lower()
        if name in packages:
            raise ValueError("duplicate distribution")
        packages[name] = dist.version
    if packages.get("voxcpm") != "2.0.3":
        raise ValueError("provider version")
    manifest = dict(version=1, revision=revision, assets=assets, python=sys.version,
                    executable=digest(exe), venv=digest(root / "pyvenv.cfg"),
                    packages=packages, site=files)
    data = json.dumps(manifest, sort_keys=True, separators=(",", ":")).encode()
    return site, data, hashlib.sha256(data).hexdigest()
