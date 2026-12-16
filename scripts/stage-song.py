"""Offline setup. Copy only pinned data from two local files into a new private home."""
import argparse
import hashlib
import json
from pathlib import Path
from zipfile import ZipFile

PINS = Path(__file__).resolve().parents[1] / "crates/duck-echo-tools/src/models/song/pins.json"
ARCHIVE = "47acc0112c236b51a230de71f0a6cf2c167d346b1eeed2853cd68a7a64958e19"


def copy_checked(source, target, size, digest):
    total = 0
    h = hashlib.sha256()
    while piece := source.read(65536):
        total += len(piece)
        if total > size:
            raise ValueError("Oversize asset")
        h.update(piece)
        if target:
            target.write(piece)
    if total != size or h.hexdigest() != digest:
        raise ValueError("Incorrect asset size or digest")


def stage(archive, dictionary, home):
    with archive.open("rb") as f:
        copy_checked(f, None, 526312536, ARCHIVE)
        home.mkdir(mode=0o700)
        with ZipFile(f) as z:
            for pin in json.loads(PINS.read_bytes()):
                source = (dictionary.open("rb") if pin["key"] == "dictionary"
                          else z.open("Alemon_CN&EN&JP_v3.5/" + pin["member"]))
                with source, (home / pin["file"]).open("xb") as out:
                    copy_checked(source, out, pin["bytes"], pin["sha256"])
                print(pin["file"], pin["bytes"], pin["sha256"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("archive", "dictionary", "home"):
        parser.add_argument(arg, type=Path)
    options = parser.parse_args()
    stage(options.archive, options.dictionary, options.home)
