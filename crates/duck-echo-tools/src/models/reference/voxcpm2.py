"""Appended to bootstrap.py and deployment.py in the one-shot isolated worker."""
import tempfile
import wave


def offline(event, args):
    if event in ("socket.connect", "socket.getaddrinfo", "socket.sendto", "socket.sendmsg"):
        raise PermissionError("offline worker")


def peak_ram():
    if os.name == "nt":
        counters = (c.c_size_t * 12)()
        counters[0] = c.sizeof(counters)
        if not c.windll.psapi.GetProcessMemoryInfo(c.c_void_p(-1), c.byref(counters), c.sizeof(counters)):
            raise OSError()
        return counters[1] >> 20
    import resource
    return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss >> 10


def send(obj):
    pipe.write(json.dumps(obj).encode() + b"\n")
    pipe.flush()


def fail(reason):
    send({"error": reason})
    raise SystemExit(1)


def audio(np, samples, rate):
    mono = np.asarray(samples, dtype=np.float32).squeeze()
    if (rate < 16000 or rate > 48000 or mono.ndim != 1
            or not rate // 5 <= mono.size <= rate * 60
            or not np.isfinite(mono).all()):
        fail("output")
    peak = float(np.max(np.abs(mono)))
    pcm = np.rint(mono * (32767.0 / max(1.0, peak / 0.98))).astype("<i2")
    raw = io.BytesIO()
    with wave.open(raw, "wb") as wav:
        wav.setparams((1, 2, rate, 0, "NONE", "not compressed"))
        wav.writeframes(pcm.tobytes())
    return raw.getvalue()


def infer(req, folder, cache):
    os.environ.update(HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1", HF_HUB_DISABLE_TELEMETRY="1",
                      HF_HOME=cache, NUMBA_CACHE_DIR=cache, TORCH_HOME=cache,
                      TMPDIR=cache, TEMP=cache, TMP=cache, TOKENIZERS_PARALLELISM="false")
    # No inherited account caches or user search path. Torch on Windows
    # expects PATH to exist even for its fallback DLL loader.
    os.environ.update(HOME=cache, USERPROFILE=cache, APPDATA=cache, LOCALAPPDATA=cache,
                      XDG_CACHE_HOME=cache, CUDA_CACHE_PATH=cache)
    if os.name == "nt":
        os.environ["PATH"] = str(Path(os.environ["SystemRoot"]) / "System32")
    tempfile.tempdir = cache
    import numpy as np
    import torch
    from voxcpm import VoxCPM
    device = req["device"]
    gpu = device == "cuda"
    if gpu:
        if not torch.cuda.is_available():
            fail("gpu")
        if torch.cuda.mem_get_info()[0] < 7168 << 20:
            fail("capacity")
        torch.cuda.reset_peak_memory_stats()
    torch.manual_seed(56)
    model = VoxCPM.from_pretrained(str(folder), local_files_only=True, load_denoiser=False,
                                   optimize=False, device=device)
    if str(model.tts_model.device).split(":")[0] != device:
        fail("gpu")
    send({"dtype": model.tts_model.config.dtype})
    ref = req["reference"]
    if digest(Path(ref)) != req["reference_digest"]:
        fail("reference")
    prompt = {}
    if req["transcript"] is not None:
        prompt.update(prompt_wav_path=ref, prompt_text=req["transcript"])
    for text in req["lines"]:
        start = time.perf_counter()
        samples = model.generate(text=text, reference_wav_path=ref, cfg_value=2.0,
                                 inference_timesteps=10, normalize=False, denoise=False,
                                 retry_badcase=False, max_len=1024, **prompt)
        if gpu:
            torch.cuda.synchronize()
        elapsed = round((time.perf_counter() - start) * 1000)
        data = audio(np, samples, int(model.tts_model.sample_rate))
        send({"bytes": len(data), "ms": elapsed})
        pipe.write(data)
        pipe.flush()
    send({"peak_mib": peak_ram(),
          "cuda_peak_allocated_mib": torch.cuda.max_memory_allocated() >> 20 if gpu else None,
          "cuda_peak_reserved_mib": torch.cuda.max_memory_reserved() >> 20 if gpu else None})


def run():
    sys.addaudithook(offline)
    req = json.loads(sys.stdin.buffer.read(32768))
    folder = Path(req["model"])
    try:
        site, data, sha = inventory(folder)
        if sha != req["seal"]:
            fail("manifest")
    except Exception:
        fail("manifest")
    send({"revision": json.loads(data)["revision"]})
    sys.path.append(str(site))
    try:
        infer(req, folder, req["cache"])
    except ImportError:
        fail("runtime")
    except Exception:
        fail("generation")


if __name__ == "__main__" and ready():
    # Only the framed protocol may reach the host. Suppress native stdout too.
    pipe = os.fdopen(os.dup(1), "wb")
    os.dup2(2, 1)
    run()
