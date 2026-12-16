"""Thirteen bars in four. The instrumental carries the tune on a synth lead."""
import math

# Root and right-hand voicing. Repeat the four-bar figure with a turnaround.
CHORDS = [
    (41, 57, 60, 64, 67), (43, 55, 59, 62, 64),
    (36, 55, 59, 60, 64), (33, 55, 57, 60, 64),
    (41, 57, 60, 64, 67), (43, 55, 59, 62, 64),
    (40, 55, 60, 62, 64), (33, 55, 57, 60, 64),
    (41, 57, 60, 65, 67), (43, 55, 59, 62, 67),
    (33, 57, 60, 64, 67), (43, 55, 60, 62, 67),
    (36, 55, 60, 64, 74),
]
TAU = 2*math.pi


def seconds(n):
    return np.arange(round(n*RATE))/RATE


def gate(t, attack, release):
    return np.minimum(1, t/attack)*np.minimum(1, (t[-1]-t)/release)


def key(note, duration, kind):
    t = seconds(duration)
    x = TAU*440*2**((note-69)/12)*t
    if kind == "bass":
        # A closing low-pass effect from successively shorter partials.
        sound = np.sin(x)+.37*np.sin(2*x)*np.exp(-3*t)+.20*np.sin(3*x)*np.exp(-10*t)
        return sound*gate(t, .007, .067)
    if kind == "pad":
        sound = sum(np.sin(x*f) for f in (.996, 1, 1.004))*.34+.19*np.sin(2*x)
        return sound*gate(t, .18, .38)
    if kind == "lead":
        vibrato = .12*np.sin(TAU*5*t)*np.minimum(t*4,1)
        wave = np.sin(x+vibrato+.4*np.sin(2*x)*np.exp(-4*t))+.34*np.sin(x*1.005)
        return (wave+.15*np.sin(2*x))*gate(t,.023,.11)*np.exp(-.75*t)
    fm = 1.1 if kind == "glass" else .38
    chime = np.sin(x+fm*np.exp(-7*t)*np.sin(x*3.003))+.22*np.sin(2.004*x)
    return chime*gate(t, .005, .12)*np.exp(-3.4*t)


def accompaniment(frames, beat, glass):
    rng = np.random.default_rng(53)
    mix = np.zeros((frames,2), np.float32)

    def add(at, sound, level, pan=0):
        first = round(at*beat*RATE)
        length = min(len(sound), frames-first)
        mix[first:first+length] += (sound[:length]*level)[:,None]*[1-pan, 1+pan]

    t = seconds(.46)
    kick = np.sin(TAU*(48*t+2.6*(1-np.exp(-58*t))))*np.exp(-10*t)*gate(t,.001,.05)
    snare = (np.sin(TAU*187*t)*np.exp(-25*t) +
             rng.normal(0,.63,len(t))*np.exp(-16*t))*gate(t,.002,.05)
    color = "glass" if glass else "felt"
    for bar, (root,*chord) in enumerate(CHORDS):
        start = 4*bar
        lift = bar >= 8
        for j,note in enumerate(chord):
            pan = (-.52,.39,-.24,.62)[j]
            add(start, key(note,4.55*beat,"pad"), .083 if lift else .064,pan)
            add(start+.023*j,key(note,1.5*beat,color), .088,pan)
        if bar==12:
            add(start,key(root,3.8*beat,"bass"), .21)
            add(start,key(72,3*beat,color),.19)
            break
        # Bell answers leave room for consonants. The refrain doubles the pulse.
        for j,n in enumerate((1,3,2,0,1,2,3,1)):
            if j%2 or lift:
                add(start+.5*j,key(chord[n]+12,.95*beat,color),
                    .083 if j%2 else .044, .46 if j%4<2 else -.46)
        if bar:
            for pulse,interval,length in [(0,0,1.35),(1.5,12,.42),(2,0,.88),(3.25,7,.65)]:
                add(start+pulse,key(root+interval,length*beat,"bass"),.22 if not interval else .13)
            for pulse in ((0,1,2,3) if lift else (0,1.75,2.5)):
                add(start+pulse,kick,.41)
            for pulse in (1,3):
                add(start+pulse,snare,.14)
                add(start+pulse+.044,snare,.046,.37)
            for pulse in range(8):
                t = seconds(.16 if lift and pulse%2 else .085)
                hat = np.diff(rng.normal(size=len(t)+1))*np.exp(-5*t/t[-1])*gate(t,.001,.01)
                add(start+pulse/2,hat,.039 if pulse%2 else .015,(-1)**pulse*.32)
        if bar in (3,7,11):
            t = seconds(beat)
            add(start+3,rng.normal(0,.025,len(t))*(t/beat)**2*gate(t,.1,.035),.8)
    return mix


def arrange(plan, singer, progress):
    frames = plan["duration_ms"]*RATE//1000
    beat = frames/(52*RATE)
    band = accompaniment(frames, beat, "glass" in plan["description"])
    lead = np.zeros(frames, np.float32)
    for i,line in enumerate(plan["lines"]):
        if singer:
            voice = singer.render(i,line)
            start = line["origin_frame"]
            # Taper only the silence pads. Lock the line's active level to the band.
            voice = voice*gate(np.arange(len(voice))/RATE,.02,.04)
            voice = np.tanh(voice*(.26/voice.std()))
            skip = max(0,-start)
            lead[start+skip:start+len(voice)] += voice[skip:]
        else:
            for note in line["notes"]:
                t = note["start_frame"]
                bell = key(note["midi"]+12,(note["end_frame"]-t)/RATE,"lead")
                lead[t:t+len(bell)] += bell
        progress(i+1)
    # The arrangement is generated in stereo, with a short alternating delay.
    lead *= (.174 if singer else .145)/lead.std()
    mix = band+lead[:,None]
    for delay, level, side in [(.063,.08,0),(.091,.07,1),(.75*beat,.13,1),(1.5*beat,.085,0)]:
        offset = round(delay*RATE)
        mix[offset:,side] += level*lead[:-offset]
    mix = np.tanh(mix)
    mix *= .87/np.max(np.abs(mix))
    mix *= gate(np.arange(frames)/RATE,.024,1.04)[:,None]
    return (mix, lead, band) if plan["stems"] else (mix,)
