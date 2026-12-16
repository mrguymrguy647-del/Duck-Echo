#!/usr/bin/env python3
"""Exercise the real Duck Echo CLI and stdio server in disposable directories.

Python 3.10+ is only a test driver. No packages or downloads required.
On Linux --deny-network uses system libseccomp to limit this process and
its children. On Windows run disconnected for the offline check.
"""
import argparse
import ctypes as c
import errno
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "examples" / "models"
CLOCK = time.perf_counter_ns


def deny_network():
    if not sys.platform.startswith("linux"):
        raise RuntimeError("--deny-network requires Linux and libseccomp")
    lib = c.CDLL("libseccomp.so.2")
    lib.seccomp_init.restype = c.c_void_p
    ctx = c.c_void_p(lib.seccomp_init(c.c_uint(0x7fff0000)))  # default allow
    if not ctx:
        raise RuntimeError("cannot allocate local network filter")
    for name in (b"socket", b"connect", b"sendto", b"sendmsg"):
        nr = lib.seccomp_syscall_resolve_name(name)
        if nr < 0 or lib.seccomp_rule_add(ctx, 0x50000 | errno.EPERM, nr, 0):
            raise RuntimeError("cannot set local network filter")
    if lib.seccomp_load(ctx):
        raise RuntimeError("cannot activate local network filter")
    lib.seccomp_release(ctx)
    for family in (socket.AF_INET, socket.AF_INET6):
        try:
            socket.socket(family).close()
        except PermissionError as error:
            assert error.errno == errno.EPERM
        else:
            raise AssertionError("socket creation was allowed")


def rss(pid):
    """Resident KiB or None for a process that has exited."""
    if os.name == "nt":
        k = c.WinDLL("kernel32", use_last_error=True)
        k.OpenProcess.restype = c.c_void_p
        handle = c.c_void_p(k.OpenProcess(0x0410, False, pid))
        if not handle:
            if c.get_last_error() == 87:
                return None
            raise c.WinError(c.get_last_error())
        try:
            code = c.c_ulong()
            if not k.GetExitCodeProcess(handle, c.byref(code)):
                raise c.WinError(c.get_last_error())
            if code.value != 259:
                return None
            # PROCESS_MEMORY_COUNTERS starts with two DWORDs then eight SIZE_Ts.
            counters = (c.c_size_t * (8 + 8 // c.sizeof(c.c_size_t)))()
            if not c.WinDLL("psapi").GetProcessMemoryInfo(handle, counters, c.sizeof(counters)):
                raise RuntimeError("GetProcessMemoryInfo failed")
            return counters[8 // c.sizeof(c.c_size_t) + 1] // 1024
        finally:
            k.CloseHandle(handle)
    folder = Path("/proc") / str(pid)
    try:
        if (folder / "stat").read_text().rsplit(")", 1)[1].split()[0] == "Z":
            return None
        return int((folder / "smaps_rollup").read_text().split("Rss:")[1].split()[0])
    except (FileNotFoundError, ProcessLookupError):
        return None


def digest(data):
    return hashlib.sha256(data).hexdigest()


def snapshot(folder):
    return {p.relative_to(folder).as_posix(): digest(p.read_bytes())
            for p in sorted(folder.rglob("*")) if p.is_file()}


def ms(start):
    return (CLOCK() - start) / 1e6


def log(**row):
    print(json.dumps(row, separators=(",", ":")), file=trace, flush=True)


def cli(*args, error=None):
    start = CLOCK()
    p = subprocess.run([binary("duck-echo"), *args], cwd=project, env=env,
                       capture_output=True, timeout=30)
    log(cli=args, stdout=p.stdout.decode(), stderr=p.stderr.decode(),
        exit=p.returncode, elapsed_ms=ms(start))
    reply = json.loads(p.stdout)
    if error:
        assert p.returncode == 2 and reply["errors"][0]["code"] == error, reply
    else:
        assert p.returncode == 0, reply
    return reply


def binary(name):
    return options.bin.resolve() / (name + (".exe" if os.name == "nt" else ""))


class Host:
    def __enter__(self):
        start = CLOCK()
        self.process = subprocess.Popen([binary("duck-echo-mcp"), "--root", "."],
                                        cwd=project, env=env, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.number = 0
        self.pid = self.process.pid
        self.request("initialize", dict(protocolVersion="2025-06-18", capabilities={},
                                        clientInfo=dict(name="offline-demo", version="1")))
        self.start_ms = ms(start)
        self.request("notifications/initialized", {}, notify=True)
        log(startup_ms=self.start_ms, pid=self.pid, rss_kib=rss(self.pid))
        return self

    def __exit__(self, *exc):
        self.process.stdin.close()
        try:
            assert self.process.wait(timeout=10) == 0
        finally:
            if self.process.poll() is None:
                self.process.kill()
                self.process.wait()
            self.process.stdout.close()

    def request(self, method, params, notify=False):
        msg = dict(jsonrpc="2.0", method=method, params=params)
        if not notify:
            self.number += 1
            msg["id"] = self.number
        line = json.dumps(msg, separators=(",", ":")) + "\n"
        start = CLOCK()
        self.process.stdin.write(line.encode())
        self.process.stdin.flush()
        raw = "" if notify else self.process.stdout.readline().decode()
        log(pid=self.pid, request=line, response=raw, elapsed_ms=ms(start))
        if not notify:
            answer = json.loads(raw)
            assert answer["id"] == self.number
            return answer["result"]

    def tool(self, name, /, **args):
        result = self.request("tools/call", dict(name=name, arguments=args))
        value = result["structuredContent"]
        assert json.loads(result["content"][0]["text"]) == value
        assert result["isError"] == (value.get("ok") is False)
        return value

    def model(self, action, name=None, *, wait=True, error=None, **kwargs):
        if name:
            kwargs["id"] = name
        start = CLOCK()
        value = self.tool("model", action=action, **kwargs)
        job = value.get("job")
        while wait and value["pending"] and value["ok"]:
            assert ms(start) < 35000
            time.sleep(.001)
            value = self.tool("model", action="status")
            assert value["job"] == job
        self.elapsed = ms(start)
        assert value["ok"] == (error is None), value
        if error:
            assert value["errors"][0]["code"] == error, value
        return value


def released(pid):
    assert rss(pid) is None, pid
    if sys.platform.startswith("linux"):
        assert not (Path("/proc") / str(pid)).exists(), pid
    log(confirmed_exited=pid)


def kill_host():
    """Run the forced-death check under a Linux test subreaper.

    In containers without a reaping init process, collect the orphan and
    record its actual exit status. This setting affects only this driver.
    """
    if c.CDLL(None).prctl(36, 1, 0, 0, 0):  # PR_SET_CHILD_SUBREAPER
        raise RuntimeError("cannot collect orphan exit status")
    host = Host().__enter__()
    try:
        worker = host.model("load", "b")["worker_pid"]
        host.model("probe", "b", fault="stall", wait=False)
        check_lease(worker)
    finally:
        host.process.kill()
        host.process.wait(timeout=5)
        host.process.stdin.close()
        host.process.stdout.close()
    start = CLOCK()
    while True:
        pid, status = os.waitpid(worker, os.WNOHANG)
        if pid:
            assert pid == worker and os.waitstatus_to_exitcode(status) == 0
            log(host_killed=host.pid, worker_reaped=pid, exit_code=0)
            break
        assert ms(start) < 5000, worker
        time.sleep(.002)
    released(worker)
    check_lease(None)


def check_lease(owner):
    """Independently check the OS lock, outside the two Duck Echo processes."""
    if sys.platform.startswith("linux"):
        import fcntl

        with (home / "worker.lock").open("r+b") as handle:
            try:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
                held = False
            except BlockingIOError:
                held = True
            assert held == (owner is not None)
            log(lease_held=held, expected_owner=owner)


def cycle(host, number):
    row = dict(cycle=number, before_kib=rss(host.pid))
    a = host.model("load", "a")
    apid = a["worker_pid"]
    row.update(load_ms=host.elapsed, a_pid=apid, a_kib=rss(apid), host_a_kib=rss(host.pid))
    assert a["active"]["id"] == "a" and row["a_kib"]
    check_lease(apid)
    probe = host.model("probe", "a")
    assert probe["worker_pid"] == apid and probe["probe_sha256"] == hashes["a"]
    b = host.model("switch", "b")
    bpid = b["worker_pid"]
    row.update(switch_ms=host.elapsed, b_pid=bpid, b_kib=rss(bpid), host_b_kib=rss(host.pid))
    assert b["released_pid"] == apid and b["active"]["id"] == "b" and row["b_kib"]
    released(apid)
    check_lease(bpid)
    probe = host.model("probe", "b")
    assert probe["worker_pid"] == bpid and probe["probe_sha256"] == hashes["b"]
    unloaded = host.model("unload")
    row.update(unload_ms=host.elapsed, after_kib=rss(host.pid))
    assert unloaded["released_pid"] == bpid and unloaded["state"] == "unloaded"
    released(bpid)
    check_lease(None)
    return row


def stage():
    for name in ("a", "b", "bad", "huge", "gpu", "unknown", "absent"):
        source = FIXTURES / ("model-b" if name == "b" else "model-a")
        folder = home / ("model-" + name)
        shutil.copytree(source, folder)
        path = folder / "manifest.json"
        spec = json.loads(path.read_text())
        spec["id"] = name
        if name == "bad":
            spec["files"][0]["sha256"] = "0" * 64
        elif name == "huge":
            spec["ram_mib"] = 99999
        elif name == "gpu":
            spec["vram_mib"] = 1
        elif name == "unknown":
            del spec["ram_mib"]
        elif name == "absent":
            spec["provider"] = "not-installed"
        if name in ("a", "b"):
            hashes[name] = digest(b"".join((folder / f["name"]).read_bytes() for f in spec["files"]))
        else:
            path.write_text(json.dumps(spec), encoding="utf8")


def failures(h):
    a = h.model("load", "a")["worker_pid"]
    h.model("load", "a", error="already_loaded")
    h.model("load", "b", error="busy")
    h.model("probe", "b", error="not_loaded")
    for name in ("huge", "gpu", "unknown"):
        h.model("register", name)
        reason = "unknown_resources" if name == "unknown" else "insufficient_resources"
        assert h.model("switch", name, error=reason)["worker_pid"] == a
    with Host() as second:
        assert second.model("load", "b", error="busy")["state"] == "unloaded"
        assert second.model("unload")["released_pid"] is None
        assert h.model("status")["worker_pid"] == a
    cli("model", "load", "a", error="busy")
    job = h.model("probe", "a", fault="stall", wait=False, timeout_ms=15000)["job"]
    h.model("load", "b", error="busy")
    h.model("cancel", job=job + 1, error="stale_job")
    assert not h.tool("analyze", path="coin.toml", brief=True)["clipping"]["clipped"]
    h.model("cancel", job=job, error="cancelled")
    released(a)
    for fault, code, timeout in (("stall", "timeout", 50), ("crash", "worker_crash", 5000)):
        pid = h.model("load", "a")["worker_pid"]
        assert h.model("probe", "a", fault=fault, timeout_ms=timeout, error=code)["state"] == "unloaded"
        released(pid)
    pid = h.model("load", "b")["worker_pid"]
    h.model("unload")
    released(pid)


def demo():
    assert cli("model", "list")["models"] == []
    cli("do", "file_copy_from", '{"from":"preset:coin","to":"coin.toml"}', "--by", "agent")
    unedited = (project / "coin.toml").read_bytes()
    edit = cli("do", "sound_set",
               '{"file":"coin.toml","path":"layers[0].pitch.start","value":"C6"}',
               "--by", "agent")
    render = ["render", "coin.toml", "-o", "coin.wav", "--brief"]
    assert not cli(*render)["analysis"]["is_silent"]
    history = cli("do", "edit_history", "{}", "--by", "agent")
    before = snapshot(project)
    log(before=before)
    stage()
    cli("model", "register", "a")
    cli("model", "register", "bad", error="checksum_mismatch")
    cli("model", "register", "absent", error="provider_unavailable")
    starts = []
    cycles = []
    with Host() as h:
        starts.append(h.start_ms)
        assert "model" in [t["name"] for t in h.request("tools/list", {})["tools"]]
        h.model("register", "b")
        h.model("register", "bad", error="checksum_mismatch")
        assert [m["id"] for m in h.model("list")["models"]] == ["a", "b"]
        for name in ("a", "b"):
            assert cli("model", "verify", name)["verified"]
            assert h.model("verify", name)["verified"]
            assert cli("model", "inspect", name)["manifest"] == h.model("inspect", name)["manifest"]
        log(first_cycle=cycle(h, 0))
        failures(h)
        for i in range(1, options.cycles + 1):
            cycles.append(cycle(h, i))
        pid = h.model("load", "a")["worker_pid"]
        h.model("probe", "a", fault="stall", wait=False)
    released(pid)  # close stdin while the host has pending work
    if sys.platform.startswith("linux"):
        kill_host()
    for _ in range(4):
        with Host() as restarted:
            starts.append(restarted.start_ms)
            assert restarted.model("status")["state"] == "unloaded"
            assert len(restarted.model("list")["models"]) == 5
            assert restarted.model("verify", "b")["verified"]
    assert cli("model", "probe", "b")["probe_sha256"] == hashes["b"]
    switch = cli("model", "switch", "a", "b")
    released(switch["released_pid"])
    released(switch["released_on_exit"])
    assert snapshot(project) == before
    assert cli("do", "edit_history", "{}", "--by", "agent") == history
    cli(*render)
    after = snapshot(project)
    log(after=after)
    assert before == after
    undo = cli("do", "edit_undo", json.dumps(dict(expected_revision=edit["revision"])),
               "--by", "agent")
    assert undo["ok"] and (project / "coin.toml").read_bytes() == unedited
    summary = dict(system=sys.platform, network_denied=options.deny_network, startup_ms=starts,
                   cycles=cycles, matched_files=before, guarded_undo=True, probe_digests=hashes)
    (options.out / "measurements.json").write_text(json.dumps(summary, indent=2) + "\n")
    print("PASS. Registry persisted, no worker retained, project and history matched, guarded Undo succeeded.")
    print("Median startup ms", statistics.median(starts))
    for key in ("load_ms", "switch_ms", "unload_ms", "a_kib", "b_kib"):
        print("Median", key, statistics.median(row[key] for row in cycles))
    print("Host resident KiB before and after", cycles[0]["before_kib"], cycles[-1]["after_kib"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, default=ROOT / "target" / "release",
                        help="Directory containing both Duck Echo binaries")
    parser.add_argument("--cycles", type=int, default=30)
    parser.add_argument("--out", type=Path, required=True, help="New results directory")
    parser.add_argument("--deny-network", action="store_true", help="Linux process-only socket filter")
    options = parser.parse_args()
    if not __debug__ or options.cycles < 1:
        parser.error("Enable Python assertions and use at least one cycle")
    if options.deny_network:
        deny_network()
        print("Linux seccomp active. IPv4 and IPv6 socket creation denied with EPERM.")
    options.out.mkdir(parents=True, exist_ok=False)
    hashes = {}
    with tempfile.TemporaryDirectory() as temp, (options.out / "calls.jsonl").open("w", encoding="utf8") as trace:
        home = Path(temp).resolve() / "models"
        project = home.parent / "project"
        home.mkdir()
        project.mkdir()
        env = dict(os.environ, DUCK_ECHO_MODEL_HOME=str(home),
                   DUCK_ECHO_EAR_HOME=str(home.parent / "unused-ear"))
        demo()
