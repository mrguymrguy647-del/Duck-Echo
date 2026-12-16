"""Render the resolved host grid. The same note plan drives both leads."""
RATE = 44100
HOP = 512


def score(line):
    notes = line["notes"]
    origin = line["origin_frame"]
    pitch = np.full((1, sum(line["hops"])), notes[0]["midi"], np.float32)
    for i, note in enumerate(notes):
        left = (note["start_frame"]-origin)//HOP
        right = (note["end_frame"]-origin)//HOP
        t = np.arange(right-left)*HOP/RATE
        vibrato = .20*np.sin(2*np.pi*(5.2*t+.18*t*t))*np.clip((t-.18)*4, 0, 1)
        pitch[0,left:right] = note["midi"]+vibrato-.42*np.exp(-t*23)
        if i and notes[i-1]["end_frame"] == note["start_frame"]:
            ramp = np.linspace(0, 1, 9)
            pitch[0,left-5:left+4] = np.interp(
                ramp*ramp*(3-2*ramp), [0,1], [pitch[0,left-6],pitch[0,left+4]])
        pitch[0,right:] = note["midi"]
    return line["phones"], np.array([line["hops"]], np.int64), pitch


class Singer:
    def __init__(self, data):
        import onnxruntime as ort
        ort.disable_telemetry_events()
        if ort.__version__ != "1.23.2":
            raise RuntimeError()
        options = ort.SessionOptions()
        options.intra_op_num_threads = 3
        options.inter_op_num_threads = 1
        self.models = {}
        for key in ("encoder", "variance", "acoustic", "vocoder"):
            session = ort.InferenceSession(data.pop(key), options, providers=["CPUExecutionProvider"])
            session.disable_fallback()
            if session.get_providers() != ["CPUExecutionProvider"]:
                raise RuntimeError()
            self.models[key] = session
        self.phones = json.loads(data["phones"])
        self.colors = {k: np.frombuffer(data[k], dtype="<f4")
                       for k in ("amber", "air", "var_amber", "var_air")}

    def render(self, index, line):
        phones, dur, pitch = score(line)
        frames = pitch.shape[1]
        tokens = np.array([[self.phones[p] for p in phones]], np.int64)
        lang = (tokens != self.phones["SP"]).astype(np.int64)
        zero = np.zeros_like(pitch)
        airy = .18 if index < 4 else .09

        def blend(prefix):
            vector = ((1-airy)*self.colors[prefix+"amber"] + airy*self.colors[prefix+"air"])
            return np.broadcast_to(vector, (1,frames,384)).copy()

        hidden, _ = self.models["encoder"].run(None, dict(tokens=tokens, languages=lang, ph_dur=dur))
        breath, voice, tension = self.models["variance"].run(None, dict(
            encoder_out=hidden, ph_dur=dur, pitch=pitch, breathiness=zero, voicing=zero,
            tension=zero, retake=np.ones((1,frames,3), bool), spk_embed=blend("var_"),
            steps=np.array(10, np.int64)))
        f0 = 440*2**((pitch-69)/12)
        mel, = self.models["acoustic"].run(None, dict(
            tokens=tokens, languages=lang, durations=dur, f0=f0, breathiness=breath,
            voicing=voice, tension=tension, gender=zero, velocity=zero+1, spk_embed=blend(""),
            depth=np.array(.6, np.float32), steps=np.array(16, np.int64)))
        wav, = self.models["vocoder"].run(None, dict(mel=mel, f0=f0))
        if wav.shape != (1,frames*HOP) or not np.isfinite(wav).all() or wav.std() < .001:
            raise ValueError("Invalid singing output")
        return wav[0]
