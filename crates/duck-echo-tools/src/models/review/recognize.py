# Appended to the existing private CPU worker bootstrap. Only verified model
# paths and PCM enter this process. No target words, scene plan or hints.
def recognize():
    if not ready():
        return
    info = json.loads(sys.stdin.buffer.readline(8192))
    import numpy as np
    import sherpa_onnx as so
    if (so.__version__, np.__version__) != ("1.12.40", "2.2.6"):
        print("null", flush=True)
        return
    model = so.OfflineRecognizer.from_transducer(
        **info["files"], num_threads=2, sample_rate=16000, feature_dim=80,
        decoding_method="modified_beam_search", provider="cpu")
    print("true", flush=True)
    samples = np.frombuffer(receive(2 * info["frames"]), dtype="<i2").astype(np.float32) / 32768.
    stream = model.create_stream()
    stream.accept_waveform(24000, samples)
    model.decode_stream(stream)
    result = stream.result
    if len(result.tokens) != len(result.timestamps) or len(result.tokens) > 512:
        raise ValueError()
    print(len(result.tokens))
    for token, seconds in zip(result.tokens, result.timestamps):
        print(json.dumps([token, seconds], allow_nan=False))


recognize()
