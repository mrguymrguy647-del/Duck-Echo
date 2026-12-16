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
    plan = json.loads(sys.stdin.buffer.readline(2048))
    start = time.monotonic()
    stage = "runtime"
    try:
        import numpy as np
        if np.__version__ != "2.2.6":
            raise RuntimeError()
        units = singer = None
        if plan["mode"] == "vocal":
            units = syllables(plan["lyrics"], assets.pop("dictionary"))
            beat = plan["duration_ms"]/52000
            for i, line in enumerate(units):
                score(i, line, beat)
            singer = Singer(assets)
        load_ms = (time.monotonic()-start)*1000
        report(loaded=len(singer.models) if singer else 0, load_ms=load_ms)
        stage = "inference"
        start = time.monotonic()
        mix = arrange(plan, singer, units, lambda i: report(phrases=i))
        elapsed = (time.monotonic()-start)*1000
        report(frames=len(mix), channels=mix.shape[1], sample_rate=RATE, generation_ms=elapsed,
               syllables=[len(line) for line in units] if units else [])
        sys.stdout.buffer.write(mix.tobytes())
        sys.stdout.buffer.flush()
    except BadLyric as error:
        report(error="lyrics", line=error.args[0])
        sys.exit(2)
    except Exception:
        report(error=stage)
        sys.exit(2)


if __name__ == "__main__":
    run_song()
