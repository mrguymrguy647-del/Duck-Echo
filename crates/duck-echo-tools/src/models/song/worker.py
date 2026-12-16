"""Fixed worker protocol. All inputs are in memory. No downloads or subprocesses."""


def report(**values):
    print(json.dumps(values, allow_nan=False), flush=True)


def run_song():
    global np
    if not ready():
        return
    sizes = json.loads(sys.stdin.buffer.readline(1024))
    assets = {k: receive(n) for k, n in sizes.items()}
    # Only sent after the last digest matches.
    plan = json.loads(sys.stdin.buffer.readline(65536))
    start = time.monotonic()
    stage = "runtime"
    try:
        import numpy as np
        if np.__version__ != "2.2.6":
            raise RuntimeError()
        singer = Singer(assets) if plan["vocal"] else None
        units = [len(line["notes"]) for line in plan["lines"]] if singer else []
        load_ms = (time.monotonic()-start)*1000
        report(loaded=len(singer.models) if singer else 0, load_ms=load_ms)
        stage = "inference"
        start = time.monotonic()
        tracks = arrange(plan, singer, lambda i: report(phrases=i))
        mix = tracks[0]
        elapsed = (time.monotonic()-start)*1000
        report(frames=len(mix), channels=mix.shape[1], sample_rate=RATE, generation_ms=elapsed,
               syllables=units)
        for track in tracks:
            sys.stdout.buffer.write(track.astype("<f4",copy=False).tobytes())
        sys.stdout.buffer.flush()
    except Exception:
        report(error=stage)
        sys.exit(2)


if __name__ == "__main__":
    run_song()
