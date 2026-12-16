"""Embedded, single-use CPU adapter. No model path, imports or code from the caller."""
import ctypes as c
import io
import json
import os
from pathlib import Path
import re
import sys
import time


def available_mib():
    if sys.platform == "win32":
        # MEMORYSTATUSEX starts with two DWORDs and eight-byte counters.
        fields = (c.c_uint64 * 8)()
        fields[0] = c.sizeof(fields)
        if not c.windll.kernel32.GlobalMemoryStatusEx(c.byref(fields)):
            return None
        return min(fields[2], fields[4]) >> 20
    if sys.platform != "linux":
        return None
    info = Path("/proc/meminfo").read_text()
    free = int(re.search(r"MemAvailable:\s+(\d+)", info)[1]) * 1024
    # Honor visible cgroup v2 limits, including parents. Fail closed on v1.
    group = Path("/proc/self/cgroup").read_text().strip()
    if not group.startswith("0::/") or ".." in group or "\n" in group:
        return None
    root = Path("/sys/fs/cgroup")
    current = root / group[4:]
    if not current.is_dir():
        return None
    while current == root or root in current.parents:
        limit = current / "memory.max"
        if limit.exists():
            maximum = limit.read_text().strip()
            if maximum != "max":
                free = min(free, int(maximum) - int((current / "memory.current").read_text()))
        current = current.parent
    return max(0, free >> 20)


def receive(size):
    data = sys.stdin.buffer.read(size)
    if len(data) != size:
        raise EOFError()
    return data


def ready():
    # Rust assigns a kill-on-close job before the first byte on Windows.
    if sys.platform == "linux":
        if c.CDLL(None).prctl(1, 9, 0, 0, 0) or os.getppid() != int(sys.argv[1]):
            return
    if receive(1) != b"?":
        return
    try:
        free = available_mib()
    except Exception:
        free = None
    print(json.dumps(free), flush=True)
    return True
