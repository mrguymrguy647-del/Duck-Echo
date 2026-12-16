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


def pronunciation_engine():
    # eSpeak NG supplies pronunciation only. Preserve the punctuation for Kokoro.
    import espeakng_loader as loader
    lib = c.CDLL(loader.get_library_path())
    if lib.espeak_Initialize(2, 0, os.fsencode(loader.get_data_path()), 0x8000) <= 0:
        raise RuntimeError()
    if lib.espeak_SetVoiceByName(b"en-us"):
        raise RuntimeError()
    ipa = lib.espeak_TextToPhonemes
    ipa.restype = c.c_char_p
    return ipa


def phonemes(ipa, text):
    parts = []
    for clause in re.split(r"([.,!?])", text):
        if not clause.strip():
            continue
        if clause in ".,!?":
            parts.append(clause + " ")
            continue
        cursor = c.c_char_p(clause.strip().encode("ascii"))
        while cursor.value:
            before = cursor.value
            part = ipa(c.byref(cursor), 1, 2).decode()
            if cursor.value == before or not part.strip():
                raise ValueError()
            parts.append(part)
    phones = "".join(parts).strip()
    # US diphthongs, affricates and rhotics in the graph's compact vocabulary.
    for pair, symbol in [("eɪ", "A"), ("aɪ", "I"), ("oʊ", "O"), ("aʊ", "W"),
                         ("ɔɪ", "Y"), ("tʃ", "ʧ"), ("dʒ", "ʤ"), ("ɜːɹ", "ɜɹ"),
                         ("ɜː", "ɜɹ"), ("ɚ", "əɹ"), ("ɐ", "ə"), ("ː", ""),
                         ("ɾ", "T"), ("ʔ", "t")]:
        phones = phones.replace(pair, symbol)
    return phones


def receive(size):
    data = sys.stdin.buffer.read(size)
    if len(data) != size:
        raise EOFError()
    return data


def run():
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
    # Treat everything as opaque bytes until Rust authorizes the exact stream.
    sizes = json.loads(sys.stdin.buffer.readline(128))
    graph, styles = map(receive, sizes)
    lines = json.loads(sys.stdin.buffer.readline(4096))["lines"]
    index = 0
    loads = 0
    stage = "runtime"
    try:
        from importlib.metadata import version
        import numpy as np
        import onnxruntime as ort
        ort.disable_telemetry_events()
        if ort.__version__ != "1.23.2" or np.__version__ != "2.2.6" or version("espeakng-loader") != "0.2.4":
            raise RuntimeError()
        stage = "pronunciation"
        ipa = pronunciation_engine()
        phones = []
        for index, direction in enumerate(lines):
            phones.append(phonemes(ipa, direction["text"]))
            if not phones[-1] or sum(map(len, phones)) > 240:
                raise ValueError()
        index = 0
        stage = "load"
        start = time.monotonic()
        options = ort.SessionOptions()
        options.intra_op_num_threads = 2
        options.inter_op_num_threads = 1
        model = ort.InferenceSession(graph, options, providers=["CPUExecutionProvider"])
        loads += 1
        model.disable_fallback()
        del graph
        if model.get_providers() != ["CPUExecutionProvider"]:
            raise RuntimeError()
        vocab = json.loads(model.get_modelmeta().custom_metadata_map["kokoro_config"])["vocab"]
        stage = "style"
        with np.load(io.BytesIO(styles), allow_pickle=False) as table:
            # Read only the pinned presets' arrays, once per worker.
            vectors = {key: table[key] for key in sorted({k for d in lines for k in d["blend"]})}
        del styles
        load_ms = (time.monotonic() - start) * 1000
        for index, direction in enumerate(lines):
            stage = "pronunciation"
            ids = [vocab[p] for p in phones[index]]
            stage = "style"
            style = sum(vectors[key][len(ids) - 1] * weight
                        for key, weight in direction["blend"].items())
            stage = "inference"
            start = time.monotonic()
            audio, durations = model.run(None, {
                "input_ids": np.array([[0, *ids, 0]], dtype=np.int64),
                "style": style.astype(np.float32),
                "speed": np.array([direction["speed"]], dtype=np.float32),
            })
            infer_ms = (time.monotonic() - start) * 1000
            if (audio.ndim != 1 or len(audio) > 720000 or len(durations) != len(ids) + 2
                    or np.any(durations < 1)):
                raise ValueError()
            print(json.dumps(dict(index=index, frames=len(audio), tokens=len(ids),
                                  load_count=loads, load_ms=load_ms, inference_ms=infer_ms,
                                  duration_ticks=int(durations.sum()))), flush=True)
            sys.stdout.buffer.write(audio.astype("<f4", copy=False).tobytes())
            sys.stdout.buffer.flush()
    except Exception:
        print(json.dumps({"error": stage, "index": index}), flush=True)
        sys.exit(2)


if __name__ == "__main__":
    run()
