"""English syllables to a pitched DiffSinger performance. No speech or audio input."""
import json
import re

RATE = 44100
HOP = 512
# Four bars of call and answer, repeated with a changed cadence, then a lift.
MELODY = [
    (57, 60, 64, 62, 60, 59, 57, 55),
    (55, 60, 62, 64, 62, 60, 59, 57),
    (57, 60, 64, 62, 60, 59, 57, 55),
    (55, 60, 62, 64, 62, 60, 62, 64),
    (69, 67, 64, 65, 64, 62, 64, 67),
    (69, 67, 64, 62, 59, 60),
]
STARTS = [
    (0.65, 1.12, 2, 2.94, 3.66, 4.22, 5.24, 5.92),
    (0.35, 1, 1.68, 2.3, 3.1, 4, 5, 5.8),
    (0.65, 1.12, 2, 2.94, 3.66, 4.22, 5.24, 5.92),
    (0.35, 1, 1.68, 2.3, 3.1, 4, 5, 5.8),
    (0.16, 1.5, 2, 2.55, 3.3, 4, 5, 5.8),
    (0.16, 1.5, 2, 2.65, 4.1, 5.35),
]


def syllables(lyrics, data):
    lines = [re.findall("[a-z]+(?:'[a-z]+)*", s.lower()) for s in lyrics.splitlines()]
    needed = {word for line in lines for word in line}
    lex = {}
    for entry in data.splitlines():
        word, _, phones = entry.partition(b" ")
        word = word.decode("latin1")
        if word in needed:
            lex[word] = phones.split(b"#")[0].decode("ascii").lower().split()
    phrases = []
    for index, line in enumerate(lines):
        units = []
        for word in line:
            if word not in lex:
                raise BadLyric(index)
            phones = lex[word]
            # The bank's English dictionary maps the onset tr_t to ch.
            if phones[:2] == ["t", "r"]:
                phones = ["ch", *phones[1:]]
            nuclei = [i for i, p in enumerate(phones) if p[-1].isdigit()]
            if not nuclei:
                raise BadLyric(index)
            # Keep at most one medial consonant with the following vowel.
            cuts = [0] + [max(a+1, b-1) for a, b in zip(nuclei, nuclei[1:])] + [len(phones)]
            for i, n in enumerate(nuclei):
                vowel = "ax" if phones[n] == "ah0" else phones[n][:-1]
                units.append((phones[cuts[i]:n], vowel, phones[n+1:cuts[i+1]]))
        if not 5 <= len(units) <= 9:
            raise BadLyric(index)
        phrases.append(units)
    return phrases


class BadLyric(ValueError):
    pass


def contour(index, count):
    """Fit the internal motif to the syllable count. Preserve the landing note."""
    notes, starts = MELODY[index], STARTS[index]
    if count != len(notes):
        notes = [notes[round(i*(len(notes)-1)/(count-1))] for i in range(count)]
        starts = [starts[0]+i*(starts[-1]-starts[0])/(count-1) for i in range(count)]
    return notes, starts


def score(index, units, beat):
    notes, starts = contour(index, len(units))
    # A phrase has a small preroll so a leading consonant can anticipate the beat.
    grid = [round((s*beat+.18)*RATE/HOP) for s in (*starts, 7.42)]
    frames = round((8*beat+.24)*RATE/HOP)
    tokens, lengths = ["SP"], [grid[0]]
    pitch = np.full((1, frames), notes[0], np.float32)
    sustain = 0
    for i, (onset, vowel, tail) in enumerate(units):
        left, right = grid[i:i+2]
        # Allocate consonants explicitly and let the vowel sustain for the remainder.
        weights = [9 if p in ("s","sh","z","ch","f","th","t","l","n","r") else 6
                   for p in onset+tail]
        scale = min(1, (right-left)*.65/max(1, sum(weights)))
        consonants = [max(1, round(w*scale)) for w in weights]
        lead = sum(consonants[:len(onset)])
        lengths[sustain] -= lead
        if lengths[sustain] < 2:
            raise BadLyric(index)
        tokens.extend("en/"+p for p in [*onset, vowel, *tail])
        sustain = len(lengths)+len(onset)
        lengths.extend(consonants[:len(onset)] + [right-left-sum(consonants)+lead]
                       + consonants[len(onset):])
        t = np.arange(right-left)*HOP/RATE
        vibrato = .20*np.sin(2*np.pi*(5.2*t+.18*t*t))*np.clip((t-.18)*4, 0, 1)
        pitch[0,left:right] = notes[i]+vibrato-.42*np.exp(-t*23)
        if i:
            ramp = np.linspace(0, 1, 9)
            pitch[0,left-5:left+4] = np.interp(
                ramp*ramp*(3-2*ramp), [0,1], [pitch[0,left-6],pitch[0,left+4]])
    pitch[0,grid[-1]:] = notes[-1]
    lengths.append(frames-grid[-1])
    tokens.append("SP")
    return tokens, np.array([lengths], np.int64), pitch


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

    def render(self, index, units, beat):
        phones, dur, pitch = score(index, units, beat)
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
