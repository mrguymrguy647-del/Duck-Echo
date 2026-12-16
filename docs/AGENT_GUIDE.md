# Duck Echo agent guide

How to make sound effects and music with Duck Echo **without hearing
them**. Read this once, top to bottom. It is short on purpose.

You work through the MCP tools (`duck-echo-mcp`) or the `duck-echo`
command line. Both do the same things. Paths are relative to the server
root. `preset:NAME` names a built-in sound and `instrument:NAME` a
built-in instrument, anywhere a file path is accepted.

## The loop

Never write a sound from nothing, and never change many things at once.

1. **Start from something that works.** `list_presets` (sounds) or
   `list_instruments` (music), then `get_preset` or `get_instrument`.
2. **Save a copy.** `create` with a `path` such as `sfx/coin.toml` and
   `from: "preset:coin"` (or `instrument:piano`, an example song such as
   `example:duck_craft_day`, or a file). The copy is
   named after its file, its description says what it was copied from,
   and its comments are kept. Edit its `tags` if they no longer fit.
3. **Change one thing.** `edit` with one op, for example
   `{"path": "layers[0].pitch.start", "value": "C6"}`. Only that value
   changes in the file: a person's comments and layout stay.
   A person may have the same file open in Duck Echo Studio: they see
   your change within a second, with your step's title, and can undo it.
   Save the `revision` returned by your edit. `edit_history` shows a
   person's steps as "You".
4. **Render.** `render` with the file as `path` and an `output` such as
   `sfx/coin.wav` (`recipe` is only for a recipe written inline). The
   result already holds the analysis. Next to the WAV it writes
   `sfx/coin.wav.json` with the facts a game or film engine needs (the
   same object is `asset` in the result): `duration_seconds`,
   `loudness_lufs`, `peak_dbfs`, `leading_silence_seconds`,
   `hit_seconds` (when the main hit lands: start the sound this much
   before its event), `loops` and `recipe_hash` (changes only when the
   sound would). Hand that file to Duck Forge with the WAV. Music for a
   game goes as OGG: `output` such as `music/theme.ogg` (about 14 times
   smaller; `quality` 0 to 10, default 4). The OGG is decoded again and
   checked before it is kept: a loop that would click is an error.
   Sound effects stay WAV.
5. **Read the numbers.** Start with `summary`. Then look at the one field
   your change should have moved.
6. **Compare.** `compare` with `a` (before) and `b` (after) says what
   changed in plain words, such as "b is 3.0 LU louder, 20% brighter".
   Its summary covers loudness, brightness, length, attack, clipping and
   how alike the waveforms are; `delta` has the numbers (peak too). It does not cover notes or pitch: for those,
   `analyze` both and read `onsets` and `pitch_track`. To keep a "before"
   to compare with, `render` it to a second file (`sfx/coin_before.wav`)
   first.
7. Keep the change, or pass its `revision` to `edit_undo` as
   `expected_revision`. On `conflict`, stop and review History.

Every failed call returns `{ok: false, errors: [...]}`. Each error has
a `code`, a `path` (the field at fault, such as `layers[0].volume`, or
the argument, such as `arguments.output`), and often `allowed` and a
`suggestion`. `validate` reports every problem in one call. Fix them all
at once, then call again.

For a shorter reply, use `brief: true` on MCP `render`, `analyze` or
`compare` (CLI `--brief`). Check the render's `analysis`, warnings and
loop seam directly. Skip a second analysis for those same facts.
Omit `brief` for the full series or all note problems. See the analysis
guide for examples and omission counts.

## Sound effects

### Pick the preset by category

Every preset has one category, and each category has a loudness target.
Sounds made to their target sit together in a game.

| Category | Target | Presets |
|---|---|---|
| impact | -16 LUFS | big_explosion, explosion, hit, metal_clang, punch, thud |
| weapon | -17 LUFS | blaster, charge_up, laser, missile, shotgun |
| alert | -18 LUFS | alarm, low_health, warning_beep |
| pickup | -19 LUFS | coin, extra_life, gem, key_pickup, powerup |
| movement | -20 LUFS | footstep, jump, land |
| ui | -22 LUFS | menu_open, ui_cancel, ui_click, ui_confirm, ui_error, ui_hover |
| ambient | -24 LUFS | engine_hum, wind |

### Keep the level while you edit

A preset is levelled by its peak (`master.normalize_peak_db`). Change
its sound and its loudness drifts. So the first edit to a copy should
always be to level it by loudness instead. These are the `ops` of one
`edit` call:

```json
[
  {"path": "master.normalize", "remove": true},
  {"path": "master.normalize_peak_db", "remove": true},
  {"path": "master.normalize_lufs", "value": -19}
]
```

Use the target of the category. This setup is not one of your changes:
it should not change how the sound sounds, only keep it level later.
From then on, every render comes out at that loudness, whatever you
change. So making one layer louder makes the others quieter, and a low
layer counts for less in loudness than a bright one: to bring up a
quiet low layer, also turn the bright one down. If the target cannot be reached
without the peak going over -1 dBFS, the render says so in `warnings`.
Then make the sound less spiky (a longer attack, less resonance) or
accept it quieter. Within 0.5 LU of the target is fine; a game player
cannot hear that.

Loudness alone matters, not peak. Two sounds with the same peak can be
13 dB apart in loudness.

### Read loudness the right way

`loudness_lufs` comes with `loudness_method`:

* `bs1770_gated` for sounds of 0.4 s or longer: the broadcast standard.
* `k_weighted_ungated` for shorter sounds, shown with `~` in the summary
  (`~-19.0 LUFS`).

Compare short sounds with short sounds. When the two methods differ,
`compare` gives no loudness change and reports the RMS change instead.

### Which field to read

| You want to know | Read |
|---|---|
| Is it the right length? | `duration_seconds`, `trailing_silence_seconds` |
| Does it start hard or soft? | `attack_seconds`, summary word ("sharp attack"); see below |
| Is it bright or dark? | `spectral_centroid_hz`, summary word ("bright") |
| Is it a tone or noise? | `tonality` (near 1 is a tone, near 0 is noise) |
| Where does the pitch go? | `pitch_track` (up to 8 points) |
| Where are the notes? | `onsets`: time, `note_hz` and level of each start |
| How does it fade? | `energy_over_time` (20 slices, dBFS) |
| Is it broken? | `clipping.clipped`, `dc_offset`, `is_silent` |
| Does it end with a click? | `ending.clean`, summary words "ends cleanly" or "ENDS WITH A CLICK" |
| Is it rough, piercing, booming, moving? | `feel` (`low`, `medium`, `high` each) and the numbers `roughness`, `sharpness`, `boom`, `movement`; summary words "rough", "piercing", "booming", "moving" |
| Which tones are in it? | `peaks`: the strongest frequencies with their level |

A sound that is still loud when the file ends clicks when it stops. Let
it fade: a longer `release`, or a `duration` long enough for the
envelope to finish. (For a loop, read `loop_seam` instead: a loop never
stops.)

`attack_seconds` is the time from the first sound to the **loudest**
moment. If a sound holds near its peak, or a later layer is a little
louder, it can read "soft attack" although it starts hard, and
shortening an envelope's `attack` may not move it. Then read
`per_layer` (each layer's own attack) and the first `energy_over_time`
slices instead.

### Say what it should measure: `expect`

Write what the sound is for into the recipe, and every `analyze` and
`render` says whether it still is:

```toml
version = 0
name = "growl"
expect = { roughness = "high", loudness_lufs = [-20, -16] }

[master]
normalize_lufs = -18

[[layers]]
source = "saw"
pitch = { start = 90 }
envelope = { attack = 0.02, hold = 0.6, decay = 0.3 }
lfo = { target = "volume", rate = 70, depth = 0.8 }
```

The answer's `expect` lists each line with what was wanted and what was
measured, and the summary ends with "expect: all 2 met" or "EXPECT: 1 of
2 met (roughness is low, wanted high)". Lines: `roughness`, `sharpness`,
`boom`, `movement` (`low`, `medium` or `high`), and `loudness_lufs`,
`peak_dbfs`, `duration_seconds` as `[lowest, highest]`. A song takes the
same table. `sounds_like` (words, such as `"a soft coin pickup"`) is
checked only by the Duck Ear, an optional listening program
(`analyze` with `ear: true`); without it the line says "not checked" and
never fails. The Ear's answers are advice, not truth.

Ask the Ear about the words *you* mean: `listen` with `like` (one or
more texts), or `expect.sounds_like`. Comparing two sounds on one text
(`compare_with`) is what it does best. Do not ask it to name a sound:
its own list of the words that fit best (`closest`) is left out unless
you ask for it with `closest: true`, because for short sounds it is
often wrong. For the coin preset its first three words were "speech",
"footsteps on gravel" and "birds", with "coin pickup" fourth. A sound
of a third of a second gives the model little to go on, and it has
probably heard far more recordings of speech and birds than game sounds. The
measured results are the guide page `ear_check`, and "Listening with
the Ear" below says how to use it.

That growl uses an **audio-rate LFO**: `volume` and `pitch` may move up to
2000 times a second (cutoff and duty up to 50). At 20 to 150 a second a
volume LFO is a growl or a rasp (it reads as `roughness`); faster, it
adds side tones at the note plus and minus the rate (they show in
`peaks`), for metal, bells and radio voices. A layer may last up to the
60 s limit; a longer one is an error that says how long it is.

### When the summary is not enough

* **Several layers.** When the summary ends with "N layers; pass
  per_layer to describe each", the summary describes the mix, which is
  often just its loudest layer. Add `per_layer: true` to get each layer
  alone, at its level in the mix, in `layers` at the top of the result
  (each `{index, analysis}`; a song's are in `tracks`). Use `solo: [1]` or `mute: [0]` to hear only some.
* **Texture.** `picture: true` returns an image: level over time on top,
  a spectrogram below. It shows grit, a noisy tail or a click the
  numbers hide. Check what you see against the numbers.

### Square and saw waves: leave `aliasing` alone

The default `aliasing = "clean"` keeps high notes free of false tones.
Set `aliasing = "retro"` only when you want the raw, gritty sound of an
old sound chip on purpose.

### A sound that plays many times: ranges and variants

A footstep or a hit that plays the same file ten times sounds like a
machine. Write the numbers that should differ as ranges, and each seed
picks its own values:

```toml
version = 0
name = "step"
tags = ["movement"]

[master]
normalize_lufs = -20

[[layers]]
source = "noise"
filter = { kind = "lowpass", cutoff = { min = 900, max = 1400 } }
envelope = { attack = 0.002, decay = { min = 0.06, max = 0.1 } }
```

Then `sound_variants` with `{"file": "sfx/step.toml", "count": 8}` writes
`sfx/step_1.wav` ... `sfx/step_8.wav` (variant N is seed N), a facts file
for each, and `sfx/step.variants.json`, the list a game picks from at
random, with each variant's loudness and `loudness_range_lufs` for all of
them. With `master.normalize_lufs` every variant lands on the target and
the ranges change only the tone and the length; a range on `volume`
without it changes the loudness too, so keep `loudness_range_lufs` within
about 3 LU, or the quiet ones get lost. If
the answer's `seeds_matter` is false, nothing in the recipe changes with
the seed: add a range or a `variation`. Errors in a range name the end at
fault, such as `layers[0].volume.max`.

### Many sounds, and a whole mix

Sounds made one at a time end up at many levels. `set_check` with
`{"set": "sfx"}` (a folder) or `{"set": "film.set.toml"}` (a set file
with a loudness target per tag) renders them all and writes a table, a
contact sheet (read it: every picture with its name, problems in red)
and a loudness report per tag whose `fix` says what to change. Fix the
red ones and run it again.

When the sounds play together (a film, a level), check the mix too:
`mix_check` with `{"cues": "out/duck_craft/log.json"}` reads the log a
Duck Forge headless run wrote (or a list of `{"time", "file", "volume",
"pan"}` in seconds), mixes it as the game does and answers
with every moment over full volume (`overs`, with the volumes that fix
it), the loudness each second and per section, and every cue `buried`
more than 15 dB under what plays with it (`lift_to` is its fix). Change
the volumes in the cue list, or `master.normalize_lufs` in a recipe, and
check again until `overs` is empty and nothing is buried. A sound made
in mono reads about 3 LU louder in the mix than alone, because it plays
in both ears. Duck Forge's
own synthesizer sounds are not in the mix (`not_mixed` names them). A
game's files are read from the Duck Forge folder around the log, or the
server's (see "Send to a game"); `base` names another folder in the
project. Read
`<name>.mix.png` once: it shows where in time the trouble is.

### A small example

A coin, a fourth higher than the preset (it starts on E6, not B5), at
its target:

```toml
version = 0
name = "coin_high"

[master]
normalize_lufs = -19
trim_silence = true

[[layers]]
source = "square"
envelope = { attack = 0.002, hold = 0.06, decay = 0.25 }
pitch = { start = "E6", arpeggio = { steps = [0, 5], step_time = 0.07, repeat = false } }
```

Pitches are note names (`"C5"`, `"F#3"`, `"Bb2"`) or numbers in Hz.
Top-level keys (`seed`, `channels`, `variation`) go above the first
`[table]`: in TOML every key after a table header belongs to that table.

## Music

A **song** is a document with `tempo` and `tracks` instead of `layers`.
Every note plays an **instrument**, and an instrument is a recipe. The
same tools take songs: `validate`, `create`, `edit`, `render`,
`analyze`, `compare`. `get_schema` with `kind: "song"` documents every
field.

### A song in one screen

```toml
version = 0
name = "meadow"
tempo = 96
bars = 4
loop = true

[master]
normalize_lufs = -18

[patterns.beat]          # one bar of drums, used in every bar
notes = [
  { beat = 0, note = "kick" },
  { beat = 1, note = "snare" },
  { beat = 2, note = "kick" },
  { beat = 3, note = "snare" },
  { beat = 0.5, note = "hat", velocity = 0.5 },
  { beat = 2.5, note = "hat", velocity = 0.5 },
]

[patterns.root]          # one bar of bass, written for C
notes = [{ beat = 0, note = "C2", length = 3 }]

[[tracks]]
name = "chords"
instrument = "pad"
notes = [
  { bar = 1, beat = 0, note = ["C4", "E4", "G4"], length = 4 },
  { bar = 2, beat = 0, note = ["A3", "C4", "E4"], length = 4 },
  { bar = 3, beat = 0, note = ["A3", "C4", "F4"], length = 4 },
  { bar = 4, beat = 0, note = ["B3", "D4", "G4"], length = 4 },
]

[[tracks]]
name = "bass"
instrument = "bass"
play = [
  { pattern = "root", bars = [1] },
  { pattern = "root", bars = [2], transpose = -3 },   # A
  { pattern = "root", bars = [3], transpose = 5 },    # F
  { pattern = "root", bars = [4], transpose = 7 },    # G
]

[[tracks]]
name = "tune"
instrument = "piano"
notes = [
  { bar = 1, beat = 0, note = "E5" },
  { bar = 1, beat = 1, note = "G5" },
  { bar = 1, beat = 2, note = "C6", length = 2 },
  { bar = 3, beat = 0, note = "A5", length = 2 },
  { bar = 4, beat = 0, note = "G5", length = 4 },
]

[[tracks]]
name = "drums"
instrument = "drums"
play = [{ pattern = "beat", bars = [1, 2, 3, 4] }]
```

The rules that trip agents up:

* **Bars count from 1, beats from 0.** `{ bar = 2, beat = 0 }` is the
  first beat of the second bar. With no `bar`, `beat` counts from the
  start of the song.
* `length` is in beats (default 1). `velocity` is 0 to 1 and only
  changes loudness.
* A **chord** is a list: `note = ["C4", "E4", "G4"]`.
* A **pattern** is a named group of notes. Place it with `play`, at one
  or more `bars`, and move it with `transpose` (semitones).
* Every track needs a unique `name`. `solo` and `mute` use it.
* `beats_per_bar` is 4 unless you set it. Songs render in stereo at
  44.1 kHz unless you set `channels` or `sample_rate`.

### Choosing instruments

| Instrument | Use it for | Useful range |
|---|---|---|
| `piano` | tunes, soft chords | C2 to C7 |
| `pad` | long chords under everything; give it 2 beats or more | C3 to C6 |
| `bass` | the low line | E1 to C4 |
| `chip_lead` | a bright retro tune | C3 to C7 |
| `drums` | a kit: notes are `kick`, `snare`, `hat`, `clap` | (no pitch) |

Outside its range an instrument still plays, but sounds dull or thin.
`get_instrument` shows each recipe. To change one, copy it into the
song as `[instruments.NAME]` and edit the copy. A track can also play
`preset:NAME` or a recipe file next to the song.

Balance with track `volume` (0 to 2, default 1). The instruments are
already levelled against each other, so start every track at 1, then
check `per_track`: the **melody should be the loudest pitched track**.
A pad playing three-note chords is often louder than a one-note tune;
raise the tune's `volume` (1.3 to 1.5) until it leads. Level the whole
song with `master.normalize_lufs` (music in a game: -18).

### Loops and stems

* `loop = true` makes the file exactly as long as its bars, with
  whatever still rings at the end folded onto the start. It repeats
  forever with no click. `loop_seam.clean` confirms it (at the top level
  of the result, next to `summary` in `analyze` and next to `analysis`
  in `render`), and the summary says "loop joins cleanly".
* `render` with `solo: ["drums"]` writes one track alone, at its level
  in the mix (on the command line: `--solo drums`). These **stems** line up with the full song and add
  up to it, so a game can switch parts on and off.
* **Two themes a game fades between** (day and night, calm and danger)
  need the same `tempo`, `beats_per_bar` and `bars`. Then they are the
  same length to the sample and stay in time. Keys that share notes
  (C major and A minor) blend best. In the Duck Echo repository,
  `examples/songs/duck_craft_day.toml` and `duck_craft_night.toml` are
  such a pair.

### Checking a song without ears

`analyze` on a song listens for every written note on its own track and
reports `note_check`. The summary ends with "N of M notes heard". Each
problem in `note_check.tracks[].problems` has the note's `path`, `bar`,
`beat`, `written` and, when something was heard, `heard` and `cents_off`:

| `status` | Meaning | Usual fix |
|---|---|---|
| `missing` | nothing there | velocity 0? note past the end? instrument out of range? |
| `quiet` | 24 dB under the rest of the track | raise `velocity`, or the instrument is too low there |
| `wrong_pitch` | another pitch is heard | the instrument's loudest part is not the note; or a typo |
| `uncertain` | too short to read | usually fine; make it longer if it matters |

`extra_onsets` lists clear starts of sound where no note was written,
with their bar and beat (to the nearest eighth of a beat). An echo's
repeats appear there, and so does a sound that is in the audio but not
in your notes. Wobbles inside a held note are not listed. Read them as
information: they are not errors in your song. `note_check` sits at the
top level of the result, like `loop_seam`.

A song's summary uses words for a mix, such as `8 bars looping at 140
BPM, 4 tracks; 13.71 s, -18.0 LUFS, no clipping, loop joins cleanly, 155
of 155 notes heard; loudest track lead (-22.1 LUFS), quietest drums
(-27.4 LUFS)`. A track 10 LU or more under the loudest is lost in the
mix: raise its `volume`. `per_track: true` gives every track's analysis.

### Before you call a tune done

* `validate` has no errors and no warnings.
* The summary has "no clipping", "loop joins cleanly" (for a loop) or
  "ends cleanly" (for a song that stops), and "M of M notes heard".
* The quietest track is not far under the loudest.
* `spectral_centroid_hz` fits the mood: lower is darker (night).

Duck Echo cannot tell you whether a tune is *good*. Say so, and ask a
person to listen.

## Send to a game

When the person makes a game with Duck Forge, send your sounds straight
into it. The MCP server needs the Duck Forge folder (started with
`--duck-forge FOLDER`, or set in Duck Echo Studio's Settings); if a tool
says none is set, ask the person for it.

**1. See the games.** `game_list` names each game (the folder
`examples/<game>` of Duck Forge) and the Duck Echo sounds it already has,
with the recipe each came from. To change one of those sounds, send to
its name. For a song it also gives `song`: its `tempo`, `beats_per_bar`
and `bars`. A new theme the game fades to or from that one (day and
night) must use the same three, so the two stay in time.

**2. Send.** `game_send` takes the file and the game:

```json
{"file": "sfx/thud.toml", "game": "mygame"}
{"file": "music/theme.toml", "game": "mygame", "name": "theme_day"}
{"file": "sfx/step.toml", "game": "mygame", "name": "step", "variants": 6}
```

* **A sound goes as WAV**: `assets/thud.wav`, with its facts file
  `assets/thud.wav.json` (length, loudness, `hit_seconds`, `loops`...).
* **A song goes as OGG**: `assets/theme_day.ogg`, about 14 times smaller
  than a WAV (`"quality"` 0 to 10, default 4). It is decoded and checked
  before it is kept: its length is exact and its loop joins cleanly.
* **Variants** go as `assets/step_1.wav` to `step_6.wav`, each with its
  facts, and their list `assets/step.variants.json`. Make sure the recipe
  has something random (a range or `variation`), or every variant is the
  same; the answer says so.
* The recipe is copied to `art/<name>.toml`, so the game keeps where each
  sound came from.
* `game` is a name from `game_list`, never a path. `name` is letters,
  digits, `-` and `_` only (anything else is refused, with a safe name
  suggested).
* **Sending again with no change writes nothing**: `unchanged: true`,
  `written: []`. So send after every change.

**3. What the game does with them.** Duck Forge plays them like this
(Rust, in the game's code; tell the person, or whoever writes the game):

```rust
let thud = Wav::load("examples/mygame/assets/thud.wav")?;
let steps = SoundSet::load("examples/mygame/assets/step.variants.json")?;
let theme = Music::load("examples/mygame/assets/theme_day.ogg")?;
// In update:
ctx.play_with(&steps, 0.8, 0.0); // one footstep, never the same twice running
ctx.play_landing(&thud, 6); // it lands in 6 frames: the hit is on that frame
let music = ctx.play_loop(&theme, 0.6); // once; it loops with no gap
```

* A running game hears a sent sound within about a second (a loop
  switches when it next starts again), and its recordings keep which
  version played when, so replays sound the same.
* `play_landing` uses `hit_seconds` from the facts file. A sound with no
  facts plays at once, and the game warns.
* The game chooses variants from its seed, so a replay plays the same
  ones.

**4. Check the mix in the game.** Ask the person to run the game
headless with one of its playthroughs, writing into your project (from
the Duck Forge folder:
`cargo run --example mygame -- --headless --inputs playthroughs/mygame.json --out <your project>/out/mygame`).
Then `mix_check` with `{"cues": "out/mygame/log.json"}`. The game's sound
files are read from the Duck Forge folder. Fix until `overs` is empty and
nothing is `buried`: change the volume in the game's code, or the sound's
loudness in its recipe and send it again. Duck Forge's own synthesizer
sounds are listed in `not_mixed`.

## Listening with the Ear

The Duck Ear is an optional program on the person's PC that listens to a
sound with a model and says how well words fit it. Use it as a
**compass, not a judge**: it points you towards the words you mean, and
the numbers decide. Its answers are advice and can be wrong.

**Is it there?** `ear_status`. With `available: false` and `reason:
"not_installed"`, you cannot install it, and you never try: only a
person installs the Ear. Tell them it is one button in Duck Echo
Studio (Settings > Duck Ear, about 0.9 GB to download) or `duck-echo ear
install` in a terminal. Everything else in this guide works without it.

**Ask about the words you mean.** `listen` with the sound as `path` and
one to eight texts in `like`:

```json
{"path": "sfx/jump.toml", "like": ["a soft jump", "a harsh jump"]}
{"path": "sfx/jump.toml", "like": ["a soft jump"], "compare_with": "sfx/jump_before.wav"}
```

Each `like` answer has a `match` (0 to 1: how much better the text fits
this sound than it usually fits Duck Echo's sounds), a `verdict` and a
`rank` among the Ear's own words. The verdict is `yes` from a match of
0.66, `no` below 0.34, and `unsure` in between. The `summary` says it in
one line. The first question starts the Ear (a few seconds);
the same question about the same sound is answered at once from the
Ear's kept answers (`cached: true`).

**Compare versions; that is what it is best at.** Render the old one to
a second file first (`sfx/jump_before.wav`), change one thing, and ask
with `compare_with` on the same text. `compared` says which file it is
`more_like` and `by` how much; under 0.05 is "about the same", so do
not chase it. After a change you keep, render the new version to that
file again, so the next change is compared with the last one you kept.
Ask about the opposite too (`"a soft jump"` and `"a harsh jump"`): the
Ear says yes to many texts that only share a word with the sound, so a
change helps when the gap between the two grows, even if your own text
hardly moves. Keep a change only when the Ear and the numbers agree:
the match went up and nothing got worse (no clipping, loudness kept,
the length you wanted). If the Ear likes a version that the numbers say
is broken, the numbers win.

**`analyze` with `ear: true`** adds the same `ear` section to an
analysis, and checks `expect.sounds_like` (see "Say what it should
measure"): the line passes on a yes, fails on a no, and stays "not
checked" when the Ear is missing or unsure. It never changes a number.

**What it is good at** (measured on Duck Echo's test set: `get_guide`
with `topic: "ear_check"` has the whole report):

* Which of two versions fits a text better: right 209 times in 214.
* Soft against harsh: right every time (3 of 3).
* Silence: a silent sound matches "silence" and nothing else.

**What it is weak at:**

* **Naming short, plain sounds.** A footstep, a jump, a warning beep and
  the coin were each beaten by a wrong text at least once. Do not ask
  "what is this?"; ask about two or three texts and compare their
  matches, and do not trust one `match` alone.
* **Music's mood.** It gave a tense loop "calm music" above "fast
  exciting music", and on a whole song it may say yes to every mood at
  once (calm, tense, sad and happy). Only the difference between two
  songs on one text means anything. For a tune's mood, trust what the
  song says and the numbers: its `tempo` and notes (in the song file;
  `analyze` gives them under `song`), the scale its notes use (major or
  minor), how high the melody is, and `spectral_centroid_hz` (darker is
  lower) and `loudness_lufs` from the analysis.
* **Yes and no.** About one answer in ten is wrong in each direction,
  and about one in seven is `unsure`. A single yes is a hint.

**Scores only, for now.** The Ear has a score model only: no describe
model has passed Duck Echo's listening test yet. So `ask` (a free
question) and `description` say they are not available, and every
verdict comes from the score alone (`from: ["score"]`). Ask with texts,
not questions.

## Undo, and working beside a person

Every change to a project file through `create`, `edit` or a command
such as `sound_set` or `song_add_note` enters one shared history.
Keep the `revision` string from the reply to **your own change**.
If the file stayed the same, there is no revision and nothing to undo.
`game_send` writes into the game and has no project Undo step.

To undo your pitch change, call `edit_undo` with
`{"expected_revision":"<revision from your pitch edit>"}`. If someone
changed the volume or saved another file in the meantime, you get
`conflict` and both edits stay. Review `edit_history` with the person.
Never retry with the newest revision or omit the guard. Plain
`edit_undo {}` acts like Ctrl+Z and can undo someone else's work.
Reading History first cannot prevent another save between calls.

Prefer changing individual fields. If you must replace the entire file
with `file_set_text`, pass the exact original text as `expected_text`.
If it changed, re-read the file and reconcile the edits before saving.

## Where to read more

`get_guide` returns this guide, and with `topic` the reference pages:

* `recipe_spec`: every recipe field, default and range.
* `song_spec`: every song field.
* `analysis`: every analysis field and how it is measured.
* `instruments` and `presets`: what each one is.
* `ear_check`: how the Duck Ear was measured, and what it gets right and
  wrong.

Also `get_schema` (every recipe field with its `minimum` and `maximum`;
`kind: "song"` for songs),
`get_preset`, `get_instrument`, and each tool's own description. From the
command line, `duck-echo guide TOPIC` prints the same pages.
