# Duck Echo architecture

Duck Echo is an audio studio for AI agents and humans: sound effects first,
then music, then synthetic voices, for games and videos. It is the sibling of
the Duck Forge game engine and the art app. Agents are first-class users, so
everything is designed to be written, read, verified and fixed from text,
without hearing the result.

## Principles

1. **The recipe is the source of truth.** Audio is an output. Any sound can
   be reproduced, diffed, versioned and edited as text.
2. **One schema, two syntaxes.** TOML on disk, JSON in tool calls. Both
   deserialize into the same Rust types through serde, so there is exactly
   one set of fields, defaults and ranges.
3. **Deterministic renders.** Same recipe plus same seed gives byte-identical
   audio. No wall clock, no global state, no platform math on the audio path.
4. **Errors are data.** Every problem has a field path, a stable code, the
   allowed range or options, and a suggestion when one is obvious.
5. **Numbers instead of ears.** Analysis turns audio into measurements an
   agent can assert on. Later, the Duck Ear adds learned listening.
6. **Small core.** Few dependencies, no DSP frameworks, plain Rust.

## Workspace layout

```
Cargo.toml                 workspace: shared versions, lints, profiles
crates/
  duck-echo-core/          recipe and song types, defaults, TOML/JSON loading,
                           validation, diagnostics, JSON Schemas. No audio code.
  duck-echo-audio/         AudioBuffer type, WAV read/write (hound behind a
                           `wav` feature so synth can depend on just the type)
                           and OGG Vorbis (vorbis_rs and lewton behind `ogg`).
  duck-echo-synth/         deterministic renderer: Recipe -> Voice -> samples,
                           and the song player (one Voice per note).
  duck-echo-analyze/       measurements over f32 samples -> JSON report, plus
                           compare (deltas and cross-correlation), onsets and
                           energy over time, how a sound feels (character),
                           a picture (spectrogram and level) as PNG, a board
                           with a small font for labelled pictures (board),
                           and its own small FFT and PNG encoder.
  duck-echo-tools/         operations shared by the CLI and the MCP server:
                           load a WAV or render a recipe, compare, presets,
                           variations, edits, analysis extras (per layer,
                           solo, mute, picture) and file listings; the path
                           rules (`root`), the named commands (`commands`),
                           shared Undo and recovery (`project`, `history`, `transaction`)
                           and writing files in one step (`save`); a
                           rendered WAV's facts file (`asset`), writing and
                           checking OGG music (`ogg`), `expect`
                           lines, the variant export (`variants`), the
                           sound-set check (`sets`), the mix check from
                           a cue list (`mix`), sending sounds into a
                           Duck Forge game (`forge`) and asking the Duck
                           Ear (`ear`: one kept Ear, the answer cache,
                           `listen`, `ear_status`, `analyze` with
                           `ear: true`).
  duck-echo-live/          the realtime mixer for playing through speakers:
                           a pool of 32 voice slots, two lock-free queues,
                           fades and clipping, and the background song
                           player. No window and no sound card: the Studio
                           connects it to both. See "Realtime playback".
  duck-echo-cli/           the `duck-echo` binary and the end-to-end tests.
  duck-echo-mcp/           the `duck-echo-mcp` binary: the agent tools as an MCP
                           server over stdio.
  duck-echo-ear/           the bridge to the Duck Ear (Phase 4): starts it,
                           speaks its JSON Lines protocol, keeps time,
                           stops it with everything it started. Knows
                           nothing about recipes. `fake-ear`, a test
                           program that breaks the protocol on purpose.
studio/                    Duck Echo Studio, a workspace of its own (Rust
                           1.95 for egui; the libraries above need 1.87):
  crates/app/              DuckEchoStudio: the window, Home (home.rs, with
                           library.rs for the files, thumbnails and
                           gallery without a window), the sound editor
                           (editor.rs for its state, saves and renders,
                           controls.rs for the sliders made from the
                           schema, sound_screen.rs to draw it), the
                           a person and an AI assistant together
                           (together.rs: notes about others' changes,
                           the History panel; connect.rs: Settings >
                           Connect an AI assistant), the
                           song timeline (song_view.rs for its lanes,
                           mute, solo and note check, song_edit.rs for
                           the commands its edits run, song_screen.rs to
                           draw it), Send to game and the Duck Forge
                           folder (send.rs), `--open FILE` (opening.rs), the
                           speakers (tinyaudio + duck-echo-live),
                           settings, the update check, the Linux app-menu
                           entry.
  brand/                   the Duck Echo icon (SVG sources, PNGs, .ico).
  release/                 DuckEchoStudio.iss (the Windows installer),
                           READ ME FIRST.txt, linux/ (AppRun, the menu entry,
                           make-appimage.sh).
docs/                      this file, RECIPE_SPEC.md, ANALYSIS.md, ROADMAP.md
ear/stub/                  the stub Duck Ear (Python, standard library only):
                           the protocol with no models, for tests
ear/duck_ear/              the real Duck Ear (Python: numpy, ONNX Runtime,
                           tokenizers), with its tests in ear/tests/
ear/tools/                 get_describe_model.py: a person downloads a
                           describe model with it, checked by SHA-256;
                           measure_describe_model.py: downloads and
                           measures one, in one command
ear/convert/               converts the score models to ONNX and checks
                           them (PyTorch; run once, by builders)
ear/testset/               sounds with known answers, for `ear check`
examples/recipes/          the example recipes (TOML, plus coin.json)
examples/songs/            the example songs
examples/film/             a sound set and a cue list to check (set-check, mix)
presets/                   tagged starting-point recipes, compiled into the
                           tools crate with include_str!
instruments/               the starter instruments for songs, compiled in the
                           same way (see instruments/README.md)
schema/recipe.schema.json  generated from the Rust types; a test fails when stale
schema/song.schema.json    the same, for songs
schema/set.schema.json     the same, for sound set files
```

Dependency direction (arrows point at what is depended on):

```
cli ──> tools ──> synth ──> core
 │        │        └────> audio (buffer type only)
 │        ├────> analyze
 │        ├────> audio (with wav feature)
 │        └────> core
 └────> core, synth, analyze, audio (directly, for render and validate)
mcp ──> tools (and core, audio)
live ──> synth, core, audio (and rtrb; tools only in its tests)
ear ──> nothing of Duck Echo's (serde_json; windows-sys on Windows)
```

`core` never depends on anything audio-related; `synth` and `analyze` never
touch files. That keeps every piece testable in isolation and lets the MCP
server and a future UI reuse the libraries rather than shelling out.

## Data flow

```
 recipe.toml / JSON tool call
        │
        ▼
 core::tree      syntax: TOML or JSON -> positioned tree (stops on a syntax error)
        │
        ▼
 core::structure walk the tree against the generated JSON Schema: every
        │        unknown field, bad enum value, missing field and type
        │        mismatch at once; prune them. A `{ min, max }` table where
        │        a number goes is a random range: recorded on
        │        `Recipe::ranges`, decoded as its `min`
        ▼
 typed decode    clean documents straight from the source with serde;
        │        documents with structural errors from the pruned tree
        ▼
 core::validate  range and rule checks, all collected, warnings separate
        │        (a recipe with random ranges twice: all at min, all at max);
        │        issues under an already-reported path are dropped
        │        -> Issue { code, path, message, got, allowed, suggestion, line }
        ▼
 synth::prepare  random ranges picked from the seed (core::random), then
        │        variation jitter from seed, lengths, allocations -> Voice
        │
        ▼
 Voice::process  block by block, allocation-free, f32 (interleaved if stereo)
        │
        ▼
 synth::render   offline wrapper: normalize by peak or loudness (optional),
        │        clip, trim -> AudioBuffer (render_mastered also returns the
        │        gain and length, so render_layers can finish one layer
        │        exactly like the mix)
        │
        ├──> audio::write_wav  (16/24-bit PCM or 32-bit float)
        │
        ▼
 analyze::analyze  summary line, duration, peak, RMS, loudness (gated
        │          BS.1770 from 400 ms, ungated K-weighted below, method
        │          named), clipping, silence, DC, crest factor, attack,
        │          decay, spectral centroid, tonality, pitch track,
        │          energy over time, onsets (all defined in ANALYSIS.md);
        │          picture::draw for a PNG of level and spectrogram
        │
 analyze::compare  two sounds -> both analyses, b-minus-a deltas, waveform
        │          cross-correlation, summary line
        │
        ▼
 JSON report for the agent (or text for a human)
```

Per layer, the signal path inside `Voice::process` is:

```
oscillator (pitch curve: sweep + arpeggio + vibrato;
            square and saw add a BLEP correction at each jump unless
            the layer says aliasing = "retro")
  × envelope × volume
  → filter (biquad, cutoff sweep updated every 16 samples)
  → layer effects (in order), still mono
  → [stereo: equal-power pan] summed into the mix at `offset`
master: effects (in order, one state per channel) → gain
        → [offline: normalize or normalize_lufs → clip → trim_silence]
```

`normalize_lufs` measures loudness on the audio path, so the meter there
(`synth::loudness`) is written for determinism: `f64` with `+ - * /` and
`sqrt` only, the K-filter's `tan` as a Taylor series, the constants that
need `pow` written out, and gates compared as mean squares instead of LUFS.
It measures the finished render (scaled, clipped and trimmed, as written),
correcting the gain over up to four passes, because trimming and the
short-clip active span depend on the gain. The analyzer's `f64`/libm meter
is the reference; a test checks the two agree within 0.001 LU on every
preset and example.

Solo, mute and per-layer analysis render the recipe with the other layers
removed from the `Voice` after it is prepared (`Voice::keep_layers`), so
every layer keeps its seed stream, `variation` jitter and timing, and the
length stays the mix's. `render_layers` then applies the full mix's
normalization gain and cuts or pads to the mix's trimmed length, so a layer
reads at the level and times it has in the mix.

Lengths are computed, never guessed: each layer lasts `offset + envelope
length + layer effect tails`, the recipe lasts the longest layer plus the
master effect tails, unless `duration` overrides it. Effect tails are derived
with multiplication only so every platform agrees on the frame count.

## Determinism

* All randomness comes from the recipe `seed` through SplitMix64. Each layer
  gets its own forked stream, so adding a layer does not change the noise of
  the others. `variation` draws its jitter from a separate stream. A random
  range's pick (`core::random`) is SplitMix64 seeded with the render's (or
  the note's) seed mixed with an FNV-1a hash of the field's path, so every
  field has a stream of its own; a recipe without ranges skips this step
  entirely, so its bytes are as before.
* The audio path never calls platform libm. `synth::math` provides
  polynomial `sin`, `exp2`, `log2` and `pow` built from `+ - * /`, `floor`,
  `sqrt` and bit casts, all of which are IEEE-754 exact. Rust does not
  contract `a * b + c` into a fused multiply-add without explicit opt-in, so
  results match across x86 and ARM.
* No threads in the renderer, no iteration over hash maps, no time.
* The golden tests pin a fingerprint of every example's and preset's WAV,
  made by a release build; the tests run unoptimized, so they also check
  that the optimization level does not change a single byte.

The analysis crate uses `f64` and platform libm freely: it measures, it does
not produce audio, and differences at the fifth decimal do not matter there.

### What is guaranteed to match

CI (`.github/workflows/ci.yml`) runs every test on Linux and on Windows,
then renders every example and every preset on both with
`scripts/render-fingerprints.sh` and checks that the SHA-256 of every WAV
is the same on both. In plain words:

* **Same recipe, same file.** With the same Duck Echo version, a recipe
  (with its seed) renders to the same WAV bytes on Linux and Windows
  (x86-64), in a release or a debug build. This is checked for every
  example and preset on each push, and it holds for any recipe by design:
  the render path uses only operations that IEEE-754 defines exactly.
* **A sound only changes on purpose.** Every example and preset is pinned;
  a commit that changes one says so.
* **OGG music is compared, not promised.** An `.ogg` render comes from
  Xiph's libvorbis, C code with floating point, so its bytes may differ
  between systems. CI renders the two Duck Craft themes as OGG on both
  and says whether they match (`OGGSUMS`), without failing. What is
  promised: the WAV of the same recipe is exact, and the OGG decodes to
  the same number of frames and passes the same loop check everywhere;
  `recipe_hash` (not the bytes) says whether a sound changed.
* **Not promised to match:** analysis numbers (`analyze`, `compare`) may
  differ in the last decimals between platforms, because they use the
  platform's math library; pictures are drawn from those numbers. macOS
  and ARM machines are not in CI yet; nothing in the design should differ
  there, but it is not checked. A different Duck Echo version may change a
  sound, and its commit will say which.

## Realtime playback

The renderer was shaped for a realtime audio thread from the start:

* `prepare(recipe) -> Voice` does all validation, planning and allocation.
* `Voice::process(&mut [f32])` allocates nothing, takes no locks, does no I/O
  and never reads the recipe again. Effects own fixed-size delay lines made
  in `prepare`. The only per-block state is a few counters and the filter
  coefficients.
* The offline `render` is just `process` in a loop plus the offline-only
  `normalize` step, which needs the whole signal.

Phase 2 step 3 built the playback on top of it, in two places.

**Live changes, in `duck-echo-synth/src/live.rs`.** A `ParamUpdate` is a
change a slider can make without a new voice: a layer's volume, a filter's
cutoff (and `cutoff_end`), or the master gain. A change does not jump,
which would click: the value slides to its target over 10 ms, a little
each sample. `Voice::process` and everything under it were not edited for
this. `Voice::process_live` is a wrapper: while nothing slides it calls
`process`; while something slides it moves each sliding value one step
and calls `process` for one frame, again and again. That is the same
sound, because `process` gives the same samples however its blocks are
cut (tested). So a render, which never sends a `ParamUpdate`, runs the
same code on the same numbers as before. `Voice::rewind` plays a voice
again from its first frame without building a new one (delay lines are
cleared in place); a rewound voice makes exactly a new voice's samples.

**The mixer, in `duck-echo-live`.**

```
 control thread (the window)                audio thread (the sound card)
 ---------------------------                -----------------------------
 Player                                      Mixer
   play / replace / update / stop  ------>     process(block), every ~23 ms:
   (sounds are made here, where                  take messages (never waits)
    allocating is fine)                          mix the sounds in 32 slots
                                                 slide changes, fade, clip
   collect()  <-------------------------       send finished sounds back
   (finished sounds are dropped here)
```

* **Two one-way queues**, both `rtrb` ring buffers (one writer, one
  reader, lock-free). The mixer's state for the window (play heads,
  clipped samples) is a few atomics.
* **Nothing is allocated or freed on the audio thread.** Every buffer is
  made in `live()`. A finished or replaced sound is sent back to the
  control thread and dropped there. If the ring back is full, sounds wait
  in a parking area made in advance; if that is nearly full, the mixer
  stops taking messages (the player is told `Busy`) until the control
  thread has collected. It never blocks and never drops a sound.
* **What you hear is the file.** `Sound::from_recipe` plays the voice at
  the gain and length the offline master steps give the rendered file
  (`master.normalize`, `normalize_lufs`, `trim_silence`), and the mixer
  clips its output to -1..=1 as a render does. A test plays every preset
  and example through the mixer and compares it with `render`, sample for
  sample, once and repeated.
* **No clicks.** `Player::update` slides (above). `Player::replace` (an
  edit that needs a new voice) puts the new voice at the old one's place
  and cross-fades over 10 ms; `stop`, and `play` over a playing sound,
  fade the old one out. A request that arrives during a fade waits for it
  (at most 10 ms and one block), so a fade is never cut short.
* **Songs** play from a render made on a worker thread
  (`SongPlayback`): the same `render_song` that writes the file. After an
  edit the song is rendered again and the new render takes over at the
  play head with the same cross-fade. (`SongPlayer` makes a voice per
  note, which allocates; live song voices from a pool are a Phase 3 job.)
* **The mixer does not resample.** A sound must have the sound card's
  sample rate; otherwise `Player` refuses it with a message. The Studio
  opens the sound card at the sound's rate.

How the rules are proven (`crates/duck-echo-live/tests`):

* `realtime.rs` replaces the test program's allocator with
  `assert_no_alloc` (always on, in debug and release). Every block is
  mixed inside `assert_no_alloc`, which counts each allocation or free on
  that thread; each test ends with the count at zero. One test runs 60
  seconds of busy playback, one stalls the control thread until every
  queue is full, one uses two real threads, and one first shows the
  detector catching an allocation and the freeing of a voice.
* `clicks.rs` measures the biggest step between two neighbouring samples
  of the output and compares it with the sound's own. Each scene runs
  twice: smoothed (no step bigger than the sound's own) and with the
  smoothing turned off (the same scene clicks).
* `audio_path.rs` is a tripwire for locks: it reads the source of every
  file the audio thread runs and fails if one names a lock, a channel, a
  sleep, a file or a print. Nothing can count locks at run time the way
  allocations are counted, so the lock rule rests on this, on the stall
  test, and on review.
* `matches_render.rs` and `song.rs` compare what plays with what renders.

## How music and voice will extend the recipe model

The schema is versioned and every optional field has a default, so new
features are added as new optional fields or new enum variants. Existing
recipes keep rendering identically. The `version` number only increments when
the meaning of an existing field changes.

### Music (roadmap Phase 1, songs are built)

A song is a second document type that plays sound recipes as instruments.
The recipe itself did not change. `docs/RECIPE_SPEC.md` ("Songs") is the
reference; `docs/phase1-design.md` explains the choices. In short:

* **Types** (`core::song`): `Song`, `Track`, `Note`, `Pattern`,
  `Placement`. `core::arrange` checks a song and flattens it into plain
  `Event`s per track (patterns placed, chords split, bars turned into
  beats). The renderer and the analyzer both read that list, so they agree
  on what was written. Instruments the song does not define itself come
  through the `InstrumentSource` trait, which the front ends supply,
  because only they know where files may be read.
* **One document loader.** `core::load` is generic over the two document
  types; `document_kind` tells them apart by their top-level fields
  (`tracks` means song). `tools::load_document` is the one entry point the
  CLI and the MCP server use, so every command works on both kinds.
* **A note is a `Voice`.** `synth::prepare_note` builds the same `Voice`
  as a sound effect, with three differences: every layer's pitch is
  multiplied by `note / home`, the envelope is told when the note is let
  go (`EnvShape::gated`), and the recipe's master effects are left out.
  `Voice::process` is unchanged and still allocation-free.
* **The song player** (`synth::song::SongPlayer`) works block by block. Per
  track it sums the note voices, runs the instrument's effects once, and
  applies the instrument's level, then the track's volume and pan. It
  makes a new `Voice` when a note starts, so the player itself is not
  allocation-free yet; live playback (Phase 2) needs a pool of voices made
  ahead of time. The shape (a sorted note list worked through in blocks)
  stays.
* **Seeds.** Track stream = song seed forked by a fixed hash (FNV-1a) of
  the track **name**; note stream = track stream forked by the note's
  **start sample**, then by its place among notes starting together, then
  by the instrument's own seed. Nothing depends on position in the file.
* **Built-in instruments** (`tools::instruments`) are recipes in
  `instruments/`, compiled in like the presets. `tools::song::Library` is
  the `InstrumentSource` both front ends use: it finds built-in
  instruments and kits by name, `preset:NAME`, and recipe files (through
  the front end's file resolver). `instrument:NAME` names one wherever a
  recipe path is accepted; in the MCP server `Root::read` checks it like
  `preset:NAME` (a known name, read-only, never a path).
* **Loops.** For `loop = true`, `synth::song` runs the player to the end
  and folds everything after the song's last bar back onto the start
  (`wrap_loop`), then masters. This is an offline step; the player itself
  does not loop.
* **Note check.** `tools::notecheck` listens for every written note on
  its track's stem, using `analyze::notes` (a spectrum peak search that
  reads a steady tone to a fraction of a cent). `analyze` always runs it
  for a song; `render` does with `per_track` or `notes`, because it costs
  one more render per track.
* **Stems.** `synth::song::render_song_tracks` renders some tracks with
  the full mix's master gain and length (the `render_layers` rule), so
  stems add up to the mix.

### Voice (roadmap Phase 5)

[Phase 5.0](phase5-design.md) adds an opt-in local model session in
`duck-echo-tools/src/models`. The trusted CLI or MCP binary runs its
own test worker with a separate registry. The test provider never
calls a project writer, renderer, Studio or Ear. Future provider audio
must first become an explicit, hash-pinned asset.

[Phase 5.1](speech-preview.md) adds a one-shot speech job to that same
session. The built-in adapter is embedded in Rust. Only a locally
configured, trusted Python environment can run it. Data goes over a
bounded pipe to an isolated CPU process. The host hashes each chunk,
authorizes inference only after matching both pins, waits for exit,
checks float samples and publishes a new PCM WAV under the model home.
See [ownership and limits](phase5-design.md#51-preview-boundary).
No extra Rust dependencies. Pinned optional Python packages provide
array operations (NumPy), local model execution (ONNX Runtime CPU)
and English phonemes (eSpeak NG via espeakng-loader). A separate virtual
environment keeps these dependencies out of the normal application.

[Phase 5.2](phase5-design.md#52-scene-protocol) shares that supervisor
between single text and ordered scenes. Rust owns style presets, range
checks, progress, per-line validation, explicit silence and final assembly.
One verification pass and one CPU session serve the entire scene. The
[examples](speech-preview.md#direct-a-scene) cover CLI and MCP.

[Phase 5.3](song-preview.md) adds private stereo song previews. The
speech and song adapters share the process, verification, supervision
and publication code in `models/preview.rs`. Rust embeds both adapters.
The optional song path reuses NumPy for the arrangement and ONNX
Runtime CPU for a data-only DiffSinger instrument. No new Rust
dependencies. See [song ownership](phase5-design.md#53-song-preview).

[Phase 5.4](song-preview.md#edit-the-melody--version-1) moves the
template, lyric mapping and note grid into Rust. Inspection and audio
jobs use the same resolution. Explicit scores enable aligned mix, lead
and backing export with a commit marker. This is a private preview
contract. The project song schema, renderer, audio callback and locked
dependencies are unchanged. See [the wire and publication rules](phase5-design.md#54-score-and-export).

[Phase 5.5](preview-review.md) reads a completed private snapshot on a
separate `model review` job. The shared Rust supervisor holds the home
lease and checks digests before any optional evidence. Single-file
speech uses a retained terminal receipt. New scored markers carry the
score and resolved intervals. The decoder, clipping constants and
ending analysis are shared. A local periodicity estimator measures the
dry lead because the general spectral track can follow a harmonic.
An optional pinned Sherpa CPU child recognizes speech without text.
A short-lived Duck Ear score bridge avoids the normal cache and log.
Cancellable greeting and call waits also stop a silent process tree.
The optional describe server stays off. The ordinary Ear keeper and
model home do not share a global lease. See the
[trust and replay boundaries](preview-review.md#optional-local-evidence).

[Phase 5.6](speech-comparison.md) uses the existing scene and review
jobs from a separate test driver. It assigns anonymous labels before
generation and applies gain only to listening copies. The bounded
listening guide ranks finished mix warnings before part warnings.
Detailed per-role evidence stays available. No extra worker or project
state is needed.

[Phase 5.6C](voice-designer.md) adds a separate opt-in private voice
library and a shared project scene. All three clients use
`duck-echo-tools/src/models/voice`. Only the explicit scene write enters
project history. Library publication is append-only. Immutable pins
resolve synthetic speaker mixtures against the pinned offline speech
worker. Studio sends generation and file reads through the storage
queue. Its playback callback copies preloaded samples. No new dependency,
schema change to recipes or songs, or change to normal rendering.
See the [storage and identity contract](phase5-design.md#56c-voice-designer).

The earlier synthetic voice proposal below remains deferred.

Formant synthesis would add a `formant` source and an optional
`[layers.formant]` table:

```toml
[[layers]]
source = "formant"
[layers.formant]
glottal = "pulse"                 # excitation: pulse, noise, mixed
vowels = ["a", "i", "u"]           # or explicit f1/f2/f3 targets in Hz
vowel_time = 0.12
bandwidths = [80, 90, 120]
```

Internally this is the existing pitch curve driving a glottal pulse train
through three or four sweeping bandpass filters, so it reuses `Sweep`,
`Biquad` and the envelope. Gibberish and robot voices are sequences of vowel
targets with pitch curves; invented natural voices later add consonant
bursts (short noise layers, which already exist). This synthesis path uses no recordings.

### Private reference voices (5.6D)

The [operator guide and API](reference-voice.md) describe a separate
capability inside `duck-echo-tools::models::reference`. Synthetic v1
profiles and project schemas are unchanged. No recipe, scene, library
package, project journal or Undo record contains a recording, embedding,
transcript or reference link. Private WAVs and receipts never enter the
agent's project. The host must separately deny filesystem and shell access.
This separation assumes trusted local administration and local storage.

* `mod.rs` validates bounded operator commands and private paths. Studio
  reviews PCM before saving and binds consent to its canonical digest.
  The optional operator example uses a dedicated host flag. Project
  identity hashes the canonical directory and filesystem identity
  (device and inode on Unix, creation timestamp on Windows). Moving or
  replacing a project may break a grant. Preserve separate project
  directories and revoke before reusing a path. Filesystem identity is
  not an authentication credential.
* `store.rs` supports up to 256 voice entries, 32 project and use grants
  per voice and a bounded directory scan. The profile digest covers the
  transcript and recording digest. It detects accidental damage. A local
  attacker with write access could forge it. A grant change advances the
  revision for all clients. The fixed ID is random and never reassigned.
* An OS file lock serializes permission changes and final publication.
  The recording is written before atomic activation. Only a complete
  active record without a revocation marker is usable. A synced tombstone
  precedes cleanup and survives retry. The renderer holds a separate model
  lease. It periodically checks authorization, stages a complete batch in
  private storage, verifies the exact record, source and grant again under
  the publication lock, checks cancellation, then renames once. If revoke
  wins the lock, publication fails. A take published first survives.
  File data is flushed and Unix directory operations are synced. Windows
  power-loss behavior still requires target testing. A failed final sync
  can leave a complete published directory. Check privately before retrying.
* `client.rs` parses scoped requests only. CLI waits for the shared session
  job. MCP polls it, with no enrollment, grant, path, transcript text or
  device inputs. Studio submits work to the bounded storage queue, observes
  progress and can cancel without waiting on I/O. The raw recording is
  accessible only to the local operator and trusted inference process.
  Playback receives decoded samples and a sample rate before opening the
  device. The callback only copies existing samples and advances a cursor.
* `worker.rs` uses the existing isolated model supervisor, a 300 second
  deadline, a private pipe and strictly bounded headers, PCM and receipts.
  The Linux worker has parent-death protection and a separate process group.
  Windows assigns a kill-on-close job before the input handshake. Only
  numeric metrics and allowlisted metadata leave the adapter. Native stdout
  and stderr are suppressed. There are no new Cargo dependencies.
* The optional Python inference environment exists because VoxCPM2 ships
  a Python/Torch implementation. The operator separately fetches a reviewed
  commit and seals all loader inputs. The adapter starts with `-I -B -S`,
  checks available memory, model and environment inventory, then enables
  the sealed site-packages without processing startup hooks. It loads
  locally, refuses device substitution and uses one model for up to six
  lines and 60 seconds combined. Python socket auditing and offline flags
  supplement OS network restrictions. A batch's seed aids comparison
  without promising neural bit identity across devices. Deterministic
  sound and song rendering never use this path.

### Sample layers (later)

A `sample` source with `[layers.sample] path = "..."` plays a short
recording through the same envelope, pitch (as playback rate), filter and
effects. The hash of the file goes into the recipe so determinism holds.

## Agent tools: the MCP server

`duck-echo-mcp` serves these tools over stdio. All take and return JSON
objects; the work is done by `duck-echo-tools`, the same code the CLI uses.
It is started as `duck-echo-mcp --root DIR [--duck-forge DIR]`. Every path
a tool takes stays inside the root; with `--duck-forge` (a folder whose
`Cargo.toml` names `duckforge`), `game_send` may also write into that
folder's games, by name only and only into each game's `assets` and `art`
folders (`tools::forge`). The command line takes the same folder from
`DUCK_ECHO_DUCK_FORGE` (or `duck-echo send --duck-forge`), and the Studio
from its settings (`Documents/Duck Forge` when that is one).

A project's Undo history and recycle bin are kept in `.duck-echo` inside
it, unless its `Root` is given another folder (`Root::with_own_folder`):
the Studio does this for a Duck Forge game opened with `--open`, keeping
it in its own settings folder (`projects/<game>-<8 hex digits of the
game folder's path's SHA-256>`), so nothing of Duck Echo's lands in the
game. An agent working on that game through the MCP server (root = the
game) would keep its own `.duck-echo` there instead: the two do not share
one history in that case.
A recipe argument is either `recipe` (an inline JSON object) or `path` (a
`.toml`/`.json` file, or `preset:NAME`). Wherever the table says "recipe",
a song works too: the tools tell the two apart by looking inside.

| Tool | Input | Output |
|---|---|---|
| `get_guide` | optional `topic` (`guide`, `recipe_spec`, `song_spec`, `analysis`, `instruments`, `presets`) | `{topic, text}`: the page as Markdown, compiled in from the repository's own files (`duck-echo-tools/src/guide.rs`), so an agent without the repository can read the guide. `recipe_spec` and `song_spec` are the two parts of `RECIPE_SPEC.md`. Same as `duck-echo guide TOPIC`. |
| `get_schema` | optional `kind` (`recipe` or `song`) | The recipe JSON Schema, same as `duck-echo schema`, or the song schema (`duck-echo schema song`). |
| `list_presets` | optional `tag` | `{presets: [{name, category, target_lufs, description, tags}]}`. Presets are levelled to per-category loudness targets (see `presets/README.md`). A tag no preset has is a `not_found` error at `arguments.tag` with the closest real tag as `suggestion` and every tag in `allowed`, so a typo is never an empty list. |
| `get_preset` | `name` | `{name, category, description, tags, recipe, toml}`: the recipe as a JSON object and its TOML source with comments. |
| `list_instruments` | none | `{instruments: [{name, kind, description, tags, home, range, target_lufs, pieces}]}`: the built-in instruments and the kit `drums`. |
| `get_instrument` | `name` | The listing entry plus `recipe` (a JSON object) and `toml` (its source with comments). A kit is an error that names its pieces. |
| `list_files` | optional `path` (a folder), `recursive` (default true) | `{folder, entries: [{path, kind, bytes, seconds}], truncated}`. Kinds: `folder`, `recipe`, `audio`, `image`, `link`, `other`; `seconds` for WAV files. Hidden files are skipped, links are not followed, at most 500 entries. |
| `validate` | recipe | The `Report`. An invalid recipe is a normal answer here, not a tool error. |
| `create` | `path`, and `recipe` or `from`, optional `overwrite` | `{ok, path, kind, warnings}` (`kind` is `recipe` or `song`; with `from`, also `from`). Validates first; writes TOML or JSON by extension; refuses to replace a file unless `overwrite` is true. `from` (`preset:NAME`, `instrument:NAME` or a file) runs the `file_copy_from` command: the copy is named after its file, its description says what it was copied from, and a TOML copy keeps its comments. Returns a `revision` when the file changes. |
| `edit` | recipe, `ops`, optional `write` | `{ok, recipe, warnings, written, path}`. Each op is `{path, value}` or `{path, remove: true}`, with paths as in error messages; an index equal to the length appends. Edits apply to the document as written (defaults stay implicit), and a file is rewritten only when the result is valid. TOML comments are preserved when possible. A changed file returns a `revision`. |
| `render` | recipe, `output`, optional `seed`, `format`, extras | Same as `duck-echo render --json`: `{ok, output, seed, warnings, analysis, asset, asset_file}`, plus `heard_layers`, `layers` and `picture` when asked. `warnings` adds a render warning when `normalize_lufs` hit the peak ceiling. A song adds `song` (`tempo`, `beats_per_bar`, `bars`, `loop`, `song_frames`, `seconds_per_bar`, `tracks`, `notes`), `heard_tracks` and `tracks` when asked, for a loop `loop_seam` (`seam_step`, `largest_step`, `clean`), and with `per_track` or `notes` the `note_check`. Every render also writes `<output>.json` (`asset::AssetInfo`: length, loudness, peak, leading silence, `hit_seconds`, `loops`, `recipe_hash` as the SHA-256 of the document's JSON data), and the Studio's Export does the same. |
| `analyze` | `path` (WAV, recipe or preset) or `recipe`, extras, `ear` | The `Analysis` (see `ANALYSIS.md`), plus `warnings` (recipes only, when there are any), `heard_layers`, `layers` and `picture` when asked. For a song also `song`, `loop_seam` and always `note_check` (the notes written next to the notes heard; `notes: true` lists every note). With `expect`, its lines checked. With `ear: true`, the Duck Ear's `ear` section (see "Duck Ear bridge"). |
| `compare` | `a`, `b`: each a path or a recipe object | The `Comparison`. |
| `variations` | recipe (not a song), optional `count`, `variation`, `output_dir` | `{variation, seeds_matter, note, renders: [{seed, output, summary, analysis}]}`. |
| the commands | see below | One tool per command (`sound_set`, `song_add_note`, `edit_undo`...), with the command's name and arguments. |
| `export` | (task 13) | Not built: the Duck Forge format is still to be agreed. |

Extras on `render` and `analyze`, shared with the CLI's `--per-layer`,
`--solo`, `--mute` and `--picture`: `picture: true` adds a PNG as an MCP
image block (`{"type": "image", "mimeType": "image/png", "data": base64}`)
after the text, and a `picture` object in the result describing its axes;
`per_layer: true` adds `layers: [{index, name, analysis}]`, each heard layer
alone as heard in the mix; `solo` and `mute` (layer indices) choose the
heard layers, reported as `heard_layers`. For a song, `per_track: true`
adds `tracks: [{index, name, instrument, notes, analysis}]`, and `solo` and
`mute` take track names, reported as `heard_tracks`; a track heard alone is
a stem, finished with the full song's master gain. Layer extras need a
recipe and track extras a song; the wrong kind, or a WAV file, is an
`invalid_argument` error. The tool descriptions name the two
loudness methods.

Rules the server keeps:

* **One error shape.** A failed call sets `isError` and returns the
  validation `Report` shape, whether the recipe was invalid, an argument was
  misspelled (with a suggestion, at path `arguments.<name>`), or a file was
  missing. Line numbers are dropped for inline recipes, since they would
  refer to text the agent never wrote. `validate` is the one tool whose
  answer is a report, so an invalid recipe there is `isError: false` with
  `ok: false`; it is `isError: true` only when the call itself fails.
* **Every error has a code and a path.** Codes are specific (see
  Diagnostics); there is no catch-all. The path is a recipe field
  (`layers[0].volume`) or the argument at fault (`arguments.output`,
  `arguments.solo[1]`); a whole-document problem in a file, such as a
  syntax error, is at `arguments.path` with its line. `duck-echo-tools`
  returns file and argument failures with an empty path and each front end
  names its argument (`ToolError::at`); the server fills any path still
  empty with `arguments`, and a test calls every tool wrongly to check.
* **Messages fit the front end.** Shared errors name no CLI command (a
  missing preset lists every name in `allowed` instead), a missing file
  suggests the closest name in its folder and points at `list_files`, and
  every message has the root's absolute location replaced by paths
  relative to it.
* **Results as data.** Every result is a JSON object, sent both as
  `structuredContent` and as text.
* **Paths stay inside the root.** File paths are relative to `--root`
  (default: the working directory). Absolute paths and `..` are refused;
  so is any `:` in a path, on every platform, because on Windows a drive
  letter in the middle of a path (`sub/C:\x`) turns the rest into an
  absolute path when paths are joined. The resolved path is built one
  plain name at a time, never by joining a multi-part tail, and is
  checked once more to lie inside the root. Symbolic links are resolved
  and refused if they lead out of the root or are broken. `preset:NAME`
  and `instrument:NAME` are accepted only where a recipe is read, and
  only for a known name; they can never be a write target. A song's
  instrument files go through the same checks. `render`
  writes only `.wav` files, so it cannot overwrite other files; recipe
  names are made file-safe before they become file names. Results show
  paths relative to the root. All of this lives in
  `crates/duck-echo-tools/src/root.rs` (shared by the server and the
  CLI's `do` and `run`), and stdio tests try each escape. The project's own
  `.duck-echo` folder (the Undo history) is refused as a path, so a tool
  can never write into the history behind its back.
* **Never silently.** Edits that cannot apply say which op and why; an
  invalid result changes no file.

**Short measurement replies.** `duck-echo-tools/src/brief.rs` consumes
a completed analysis, render or comparison only on explicit request.
It clears the mix series before serialization, then replaces their
fields with counts. Song checks keep five problems in document order
across all tracks, with counts computed before truncation. Explicit
note lists keep the full check. Requested images and stem analyses are
independent of this limit. See [Analysis](ANALYSIS.md) for the contract.

Both front ends leave full output on its original path. The CLI flag
`--brief` implies JSON, while `--compact` still controls whitespace.
MCP accepts `brief` on these three tools and returns the same value
as text and structured content. Clients choose what to expose to a
model. The transport length alone cannot measure model input.
Errors bypass the short view, as do edits, revision guards, History,
and the renderer's output files and sidecars.

**Protocol.** MCP over stdio is newline-delimited JSON-RPC 2.0, and Duck
Echo needs only `initialize`, `ping`, `tools/list` and `tools/call`. The
server implements these directly on `serde_json`
(`crates/duck-echo-mcp/src/protocol.rs`, about 150 lines) instead of using
the official Rust SDK, which is async and would bring tokio and a large
dependency tree into a synchronous program. It negotiates protocol versions
2024-11-05 through 2025-11-25. If Duck Echo later needs resources, prompts,
progress notifications or HTTP transport, replacing that one file with the
SDK is the way; the tools module does not depend on it.

## Commands and the shared Undo history

Phase 2 (Duck Echo Studio) needs a person and an agent to work on one
project at the same moment, and to undo each other's changes. So every
action that changes a project is a named **command**
(`crates/duck-echo-tools/src/commands.rs`): a `Command` enum, tagged by
`"do"`, whose arguments deserialize with `deny_unknown_fields` and whose
JSON Schemas come from `schemars`. One table (`commands::TABLE`) lists
each command's name, description and argument schema. Every front end
uses it:

* the MCP server makes one tool per entry, same name, same arguments;
* the CLI has `duck-echo commands`, `duck-echo do NAME '{json}'` and
  `duck-echo run script.json` (a JSON list of commands);
* the Studio's buttons build the same `Command` values.

Names use `_`, not `.`, because Claude's tool names must match
`^[a-zA-Z0-9_-]{1,128}$`. File commands (`file_new_sound`,
`file_copy_from`, `file_rename`, `file_delete`, `file_restore`,
`file_set_text`...), sound commands (`sound_set`, `sound_add_layer`...),
song commands (`song_add_note`, `song_place_pattern`, `song_set_loop`...)
and `edit_undo`, `edit_redo`, `edit_history`. `sound_variants` writes
audio and lists, not recipes or songs, and `game_send` writes into a
Duck Forge game, not the project, so neither is an Undo step
(`changes_files: false`). A command checks its result
(a recipe, or a song with its instruments) before it writes; an invalid
result changes nothing and returns the usual report. Commands that change
data (and the MCP `edit` tool) change only the values that changed,
inside the file's text (`edit::document_text_from`, with `toml_edit`), so
`#` comments, blank lines and inline tables stay as written. The new text
is read back and must hold exactly the new data; if it does not (or the
old text does not parse), the file is written whole from its data, as
before. JSON files are always written whole. `file_set_text` and
`file_copy_from` keep the text as written.

**History on disk** (`history.rs`). Undo cannot live in one program's
memory when two programs share it, so each change is one JSON file,
`<project>/.duck-echo/history/NNNNNN.json`, holding each changed file's
whole text before and after, a title, who made it (`person`, `agent` or
`outside`) and when. Undone steps move to `history/undone/` until Redo or
the next change. Edits with the same `stroke` number from the same maker
join one step (a slider drag). Returning every file in the drag to its
original bytes removes that step and returns no step or revision. The
previous edit keeps its identity. The newest 500 steps are kept. A deleted
file is also copied to `.duck-echo/recycle/`. The step's time is only
metadata: nothing rendered reads it.

**Guarded Undo.** A successful edit returns its own opaque `revision`,
including the MCP `create` and `edit` tools when they write a change.
A no-op or a preview has no revision. The reply comes from the write,
since reading the newest step afterwards could identify someone else's
edit. Both lists in `edit_history` include revisions. Undo and Redo
return the revision of the step they moved.

Each new step stores a fresh 128-bit ID. Merging a slider save into the
same step replaces its revision. A step number can be reused, even for
an identical edit by the same author in the same second. Undo and Redo
move the original step bytes, preserving the revision across restarts. For
older files without a revision, use the step number and SHA-256 of the
original step bytes. Reading them requires no migration. The history
list only loads the requested steps. No ID enters a recipe or render.

`edit_undo` accepts an optional string `expected_revision`. Under the
project lock, `Project::undo_if` compares it with the newest step before
checking files or moving history. A mismatch or empty stack returns
`conflict` without touching either stack or any project file. A match
still goes through the outside-edit checks below. The command never
walks back through other changes. An explicit null is a type error.
Omitting the argument keeps global Undo, as used by Ctrl+Z.

**Project lock** (`project.rs`). Every writer takes an exclusive OS
lock on `.duck-echo/writer`. The file stays in place so that all writers
lock the same file. Closing the handle or exiting releases the lock.
While holding it, the writer also creates the original `.duck-echo/lock`
marker exclusively for compatibility. After a crash, the next OS lock
holder can reclaim a marker tagged by this protocol immediately. An
untagged marker still needs to be over ten seconds old. A live writer
keeps its turn even when suspended. Waiters give up after 20 seconds.
Use matching builds for all writers. An older binary cannot recover or
honour a pending journal.

**Crash recovery** (`transaction.rs`). The unit of work is one shared
edit, Undo or Redo. A command script still commits each edit separately.
An outside edit observed before a command is its own history operation.
The journal lives beside `history` in the project's storage folder,
including the alternative folder used for Duck Forge.

1. With the writer lock held, recover any previous operation. Plan the
   documents, recycle entry, affected history records, invalidated Redos
   and history trimming in memory. Check the old bytes, including absent
   destinations. Refuse an Undo or Redo across mismatched stack numbers.
2. Flush and atomically publish `pending.json` before changing any
   target. Both versions store typed targets and exact `before` and
   `after` UTF-8 contents. Only explicit JSON null means absence. Version
   2 uses a fresh 16-byte OS nonce per transaction. SHA-256 covers the
   compact JSON pair `[nonce, changes]`. Version 1 remains readable with
   its original checksum of `changes` alone. Checksums detect damage but
   do not authenticate the writer. Committed history files are unchanged.
3. Recheck each old value immediately before replacing or removing it.
   After all updates, verify every new value and the journal itself.
   **Unlinking the journal commits the edit.** Each staged file is
   still synced before installation. On Unix the journal publication and
   newly created directories retain their own barriers. Between publication
   and commit, sync each modified parent directory once after its last
   update. One directory sync covers all the preceding Redo removals in
   that directory. Repair includes parents of already restored files in
   case an earlier attempt stopped before its sync. Windows keeps the
   file flushes and rename protocol. There is no portable directory sync
   there. An error syncing the final unlink reports that the edit
   committed with uncertain durability. Check History before retrying.
4. On a pre-commit failure, or when opening with a pending journal,
   validate the entire record and every target before undoing any work.
   Each target must match one of its two recorded states. Restore in
   reverse order, skipping files already restored. Verify the old state
   and remove the journal last. The same procedure can run again after
   any interruption, including halfway through the repair.

**Interrupted temporary writes** (`transaction/stage.rs`). Only when
reopening a validated pending version 2 record with exclusive ownership
of the project does recovery look for stranded stages. Each replacement
uses an exclusive-create filename bound to the journal digest, process
ID, change index and direction (write or restore). For a candidate in a
target directory, reconstruct the full name including the 128-bit digest
prefix, exclude the journal's target paths and check a regular file,
an available exclusive file lock, exact length and every byte. Unix
also checks the single link and device/inode identity. Unknown, partial,
unreadable or altered stages stay put. This best-effort cleanup never
sweeps old projects or guesses ownership of version 1 files, unpublished
journals or exports. Like the commit protocol it assumes cooperating
processes. Someone deliberately replacing a file between its last check
and unlink can race portable path operations.

A single writer needs at most one pending record. This avoids a database,
a migration, a separate progress file and copying untouched history.
The temporary cost scales with the files changed and the branch being
discarded. Recovery checks paths through `Root` and rejects duplicate or
redirected targets. Unexpected bytes, an unsupported or corrupt journal,
or an unresolved I/O error stop editing. Keep the evidence and see
[Recovering a project](HISTORY_RECOVERY.md).

`Project::read_lock` holds a shared lock while reading History, project
snapshots for edits, and Studio scans and document loads. It checks for
recovery again after acquiring the lock and releases it before any
writer lock. A fresh folder with no writer file can be opened without
creating metadata. CLI project commands and MCP startup and requests
check for pending work. Studio can pause and retry with drafts in memory.
These operations run outside audio processing. Standalone render/export
paths and programs that ignore the lock have no multi-file snapshot
guarantee. A third-party write racing the final check and rename cannot
be excluded with portable filesystem operations.

**Concurrent saves.** A change works out its new text without holding
anything, then takes the project lock, reads the files again and writes
only if each still holds exactly the text it read. If another
program saved first, the change is worked out again on the new text, this
time holding the lock, so no Duck Echo program can save in between. If
the file changed even then (only a program that is not Duck Echo can do
that), the change is refused, "kept changing ... Nothing was changed; try
again", and the other change is kept. A file whose text is not what the
history last wrote was changed outside Duck Echo; that change becomes its
own step ("Changed outside Duck Echo") before anything else, and an Undo
that would overwrite it refuses instead and leaves that step on top.

**One-step writes** (`save.rs`). Every file Duck Echo writes (recipes,
songs, history steps, WAVs, PNGs) goes to a hidden temporary file in the
same folder, is flushed to disk and renamed onto its name, so no program
ever reads half a file. On Windows a rename onto a file another program
holds open can fail with "access denied" for a moment; it is tried again
for about a second.

`file_copy_from` copies from `preset:NAME`, `instrument:NAME`, an example
song (`example:NAME`, the files of `examples/songs` compiled into the tools
crate by `examples.rs`), or a file in the project, so the Studio's **Make a
copy** is one command and one Undo step for every kind of starting point,
and agents can copy an example song the same way.

**Interactive storage** (`studio/crates/app/src/storage.rs`). Each Studio
window has one ordered worker. It accepts at most four jobs including
completed but uncollected replies. The GUI owns the editors and audio
player. It submits immutable inputs and a project binding, polls replies
without waiting, and requests another frame while busy. Replies check
both the project directory and its history location. A full queue
rejects work visibly. Periodic scans wait until idle. An unchanged
document poll skips History. For a changed document, the worker re-reads
its text and History together under `Project::document_history` after
checking for outside edits. Consequently a delayed writer can still
delay the read without blocking a Studio frame.

Home scans, project commands, document opens, interactive saves, History,
song loading, exports and game sends run on that worker. Programmatic
synchronous helpers remain available outside the frame loop. The status
bar shows queued work and unsaved drafts separately from committed History.
There is one deferred navigation or history request per window. Home,
normal close and Undo wait for the final valid draft. A failed save
cancels the deferred action. A Ctrl+Z requested during a save takes that
save's returned revision, including the last slider flush. Missing
revisions cancel it. Idle Ctrl+Z remains global and notification Undo
always retains its original revision. A direct host exit drains already
submitted jobs. A process kill can lose anything still in memory.

Structural edits use `commands::run_document_edit` to check the exact
source on both the initial plan and any retry. A slider uses
`commands::run_slider` to merge independent fields but reject a changed
target, changed array length or ambiguous index movement. Array elements
have no permanent identities. Review a conflicting document before
overriding it. The editor holds one active stroke, replaces its desired
value in memory during a save, and submits the last value on release.
An intervening history step separates strokes so a person's Undo never
jumps over an agent's edit. A drag back to the original value can remove
its own step. The preview renderer and song checker each retain only
one running request and the newest waiting input. Home allows up to
eight outstanding thumbnail requests.

**Rapid timeline edits** (`song_queue.rs`). The song view holds at
most four accepted commands, including the one being saved. Only the
first has a storage job. Track controls show the last requested volume
for that track while the lanes and History keep their committed values.
Two distinct releases produce two steps. An identical release produces
no extra step. Appending notes and moving or resizing them preserves
written note indexes. After an operation that can shift indexes, Studio
refuses a follow-up immediately until the refreshed layout is available.

An ordered worker alone cannot protect a request that already captured
stale text. The next command takes its expected text only after the
preceding reply is installed. The worker checks that the returned
revision is still newest and its recorded after-text equals the loaded
song. This costs an extra read of the newest step for a changed song.
A no-op can continue only from unchanged text. The next write uses the
same full document guard, including its check on replanning. A poll
started earlier cannot replace a pending edit's snapshot.

If a save fails or its result cannot be verified, Studio cancels the
remaining submissions and deferred navigation or Undo. Check the
unsaved changes panel, copy the requested values, dismiss the panel,
then verify the current track and reapply manually. The panel also
appears during blocked recovery. This avoids blindly replaying old
indexes after a track move or deletion. No pending inputs persist
through forced process termination.

**Volume drags across a refresh.** A held pointer has no queued
command yet. egui remembers the pointer and precise value by widget
ID. A lane number can start referring to another instrument when the
watcher refreshes the song. Clearing `volume_drag` alone lets the old
pointer resume on that row.

The watcher keeps running. When changed text or a missing song arrives,
`SongView::install` gives the volume widgets a new ID generation. An
active edit stops at the last value seen on the old track. Studio shows
that name and value in the unsaved changes panel and cancels any pending
navigation or Undo. A stationary press has no value to rescue. Only a
verified local reply that preserves indexes can carry the gesture across
a changed document. This also means an agent's tempo-only change cancels
the drag. If release wins the race with the watcher, the existing full
document guard still checks the original text at save time.

**Large songs** (`duck-echo-core/src/tree.rs`). TOML source positions
use a temporary index of line and column every 256 bytes, avoiding a
scan from byte zero for every key and value. The index observes UTF-8
boundaries. Only parser bookkeeping changes. Song timing, synthesis and
the real-time callback are independent of the index and storage queue.

**The sound editor runs commands too.** A slider runs `sound_set`, typing
runs `file_set_text` (0.6 s after the last key, and only when the text
works), and the "+" and "x" buttons run `sound_add_layer`,
`sound_remove`, `sound_add_effect` and the rest. While a slider is held,
the editor saves at most every 200 ms and once more on release, all with
one stroke number (one Undo step), because the Documents folder is often
synced by OneDrive and every save is an upload. The sliders are made from
`recipe_schema()` (`controls.rs`), so they have the ranges validation
enforces. Each change is rendered on a background thread with the same
code as `render` (the newest change wins), and the same render draws the
analyze picture (`picture::draw_image`, the
pixels of the PNG agents get) and the summary line. Export WAV writes the
bytes `render` writes, through `Root::write` in the chosen folder.

**Live changes** (`editor::Live`). Play and Loop play a live voice
(`Sound::from_recipe_mastered`, the file's samples exactly). After each
edit, `ParamUpdate::between(playing, new)` (in `duck-echo-synth`) says
whether the change is only to a layer's volume, a filter's cutoff or the
master gain. If so, the updates go to the playing voice at once and slide
over 10 ms; when the edit's render arrives, only the level slides to the
file's new level (a normalized sound keeps its loudness). Any other
change waits for its render, and the new voice takes over at the same
place with a 10 ms cross-fade (`Player::replace`). A render that is not
the newest change's is shown but never played.

**The song timeline draws the arrangement** (`song_view.rs`): the list
of notes `arrange` gives the renderer, with patterns placed, chords split
and bars turned into beats, so what you see is what you hear. Play and
Loop use the background song player; Mute and Solo play the stem of the
tracks heard at their level in the full mix (`SongPlayback::set_heard`,
the same stem as `render --solo`). The note check runs on a background
thread with `measure_song` and outlines the notes it finds a problem
with. Its edits (add, move, stretch and delete notes; place, move and
take off clips; a track's instrument and volume) are built as the shared
song commands in `song_edit.rs` and run as the person, one Undo step
each; a drag runs its command once, on release. A test makes a song with
these commands and checks it renders the same WAV bytes as the same song
written by hand. The screen counts beats from 1; files and commands
count from 0.

**A person and an agent together** (`together.rs`). The Studio and the
MCP server share only the project folder: its files and its history. The
editor and the timeline look at the open file twice a second; when it
changed, `Project::notice_outside` first records a change no Duck Echo
program made ("Changed outside Duck Echo", by `outside`), then the
newest steps someone else made to that file give the three-second note,
with Undo. The note, its button and the list of seen changes use the
displayed revision. A click is valid only for that revision. If an
edit is pending locally, the note leaves it alone and asks the person
to finish first. The editor passes the exact text it started from as
`file_set_text.expected_text`. The shared command checks that optional
string every time it plans the save, including a retry under the lock.
If the text changed, the person chooses Keep mine or Use theirs. For an
older caller that omits the argument, the first read serves as the base
for any retry. Settings >
Connect an AI assistant (`connect.rs`) writes the lines for Claude
Desktop: `duck-echo-mcp` next to the Studio (or the AppImage with `mcp`)
and `--root` set to the sounds folder. The test
`studio/crates/app/tests/together.rs` runs the real MCP server and the
Studio code on one sound (playtest 3, `docs/playtest-3.md`).

**Home runs commands, nothing else.** Every button on Home that changes a
file (New sound, New song, Make a copy, Rename, Duplicate, Delete, Undo,
Redo) runs one of these commands as `Who::Person`, so the Studio holds no
file logic an agent cannot reach. Home reads the project folder again
every second, so a file an agent makes appears by itself.

The tests: every command undone and redone gives back every file byte for
byte (`crates/duck-echo-tools/tests/commands.rs`), and the real CLI and
the real MCP server add 40 layers each to one file at the same moment
while a reader checks the file always parses; every change is there, in
each program's order, as one step each, and undoing all 80 gives back the
first text exactly (`crates/duck-echo-mcp/tests/shared_undo.rs`). The
MCP `create` and `edit` tools save through the same path, so they are
steps too.

## Duck Ear bridge

The Duck Ear is a separate program that listens with machine-learning
models (Phase 4; the plan is `docs/phase4-design.md`). It is optional:
every feature of Duck Echo works without it, a render never waits for it,
and nothing in core, synth or analyze knows it exists. `duck-echo-ear` is
the bridge; `duck-echo-tools` decides what to ask (step 2).

* **Transport**: the bridge starts the Ear as a child process and speaks
  JSON Lines over its stdin and stdout: one request per line, one answer
  per line, matched by `id`. stderr is the Ear's log; the bridge keeps its
  last 64 KB and can write it to `ear.log` (started again past 1 MB). A
  `.py` Ear is run by Python (`DUCK_ECHO_EAR_PYTHON`, else `python3`, or
  `python` on Windows).
* **Three threads** (writer, reader, log reader), so the Ear can never
  stop Duck Echo by filling a pipe, and every wait has a deadline. The
  reader keeps at most 1 MB of a line: a longer line is a broken answer.
* **Messages**: `{"id":1,"method":"score","params":{...}}` in;
  `{"id":1,"result":{...}}`, `{"id":1,"error":{"code","message"}}` or
  `{"id":1,"progress":{"message","done"}}` out. Progress never gives a
  request more time. Sounds go by path, never as bytes. Inside protocol
  version 1 an answer's unknown fields are skipped (a newer Ear may add
  some); recipes and tool calls stay strict.
* **Handshake**: `hello` with `{"protocol": 1, "describe_idle_seconds":
  120}`; the answer (`protocol::Hello`) names the Ear's version, its
  capabilities (`score`, `describe`, `ask`), its device and its models
  with their revisions, and `stub: true` for the stub.
* **Timeouts**: one table (`times::Times`): 20 s for `hello`, 60 s and
  180 s for `load` (score, describe), 15 s for `score`, 60 s for `describe`
  and `ask` on a graphics card and 240 s on the CPU, 3 s for `bye`.
  `DUCK_ECHO_EAR_TIMEOUT_SCALE` multiplies them all, from 0.25 to 10: no
  value makes a wait endless. When time runs out the Ear is stopped and
  the failure says it starts again on the next question.
* **Failures**: the Ear cannot be asked at all (`Unavailable`:
  `not_installed`, `will_not_start`, `no_hello`, `broken_hello`,
  `protocol`), or one question failed (`Failure`: `timeout`,
  `broken_answer`, `ear_stopped` with its exit code and last log lines,
  the Ear's own error code, `not_running`). Every failure but the Ear's
  own error stops the Ear.
* **Stopping everything it started**: the Ear will start `llama-server`
  (step 4). On Linux the Ear heads its own process group and the bridge
  stops the whole group (`kill -KILL -- -<group>`); on Windows it is put
  in a job object that kills everything in it when stopped or when Duck
  Echo ends. And every Ear exits as soon as its stdin closes. A test
  starts a pretend Ear with a child of its own and checks the child stops
  after `stop`, after a drop and after a timeout.
* **Determinism**: the Ear's answers are descriptions, never audio, and
  are never written into a sound or its facts, so renders stay
  byte-for-byte the same.

### What agents get (`duck-echo-tools/src/ear.rs`)

* **Where the Ear is**: `--ear-program PROGRAM` (the MCP server, `listen`
  and `ear status`; the old spelling `--ear PROGRAM` still works, with a
  note), else `DUCK_ECHO_EAR`, else the installed Ear in the Ear's
  folder (`package/duck_ear_run.py`, run by the Ear's private Python in
  `env`). Duck Echo starts the Ear with `DUCK_ECHO_EAR_HOME` set to that
  folder, so both look in the same place.
  The Ear's folder is `DUCK_ECHO_EAR_HOME`, else
  `%LOCALAPPDATA%\DuckEcho\ear` on Windows and
  `$XDG_DATA_HOME/duck-echo/ear` (usually `~/.local/share/duck-echo/ear`)
  elsewhere. It holds `ear.log` and the answer cache.
* **One Ear, kept** (`EarKeeper`): the MCP server's `Root` holds one
  (`Root::with_ear`); a CLI command makes its own and stops it when done.
  It starts the Ear on the first question and a background thread stops
  it after 10 minutes with none. Duck Echo sends `describe_idle_seconds:
  120` in `hello`: the Ear lets go of its describe model (`llama-server`,
  and the graphics card's memory) after 2 minutes with no describe
  question, and Duck Echo sends `load` before every `describe` or `ask`,
  so starting it again has `load`'s own time limit.
* **The answer cache**: every answer is a file in `answers/` (named by the
  SHA-256 of its key, written whole then renamed). The key is the sound's
  SHA-256, the method and its parameters without the sound's path, the
  Ear's version and every model's revision. Duck Echo greets the Ear
  before every question (starting it takes well under a second; models
  load only when needed), so the revisions are always the Ear's own: a
  new model, word list or calibration misses the cache. Each section says
  `cached: true` when every answer came from it. Errors are never cached.
* **The sound heard**: the render (or the WAV or OGG file) is written as a
  16-bit WAV, at most its first 30 s, into the keeper's own temporary
  folder, and deleted as soon as it was heard; the folder goes with the
  keeper.
* **Verdicts**: the score model's `match` says yes from its `yes_from`
  and no below its `no_below`, which the Ear reports in `hello` with the
  model (0.662 and 0.338 for LAION-CLAP, set from the test set:
  `docs/ear-check.md`; 0.6 and 0.3 when an Ear gives none, as the stub);
  with the describe model's answer, both must agree for a yes or a no,
  otherwise `unsure`.
* **`duck-echo ear check`** (`ear_check.rs`): renders every sound of a
  test set, asks the Ear to score every text, and measures the parts in
  `docs/phase4-design.md` section 8 against their bars. It suggests yes
  and no lines, and writes `ear-check.json` and `ear-check.md`. When the
  Ear has a describe model (`--part all`, the default, or `--part
  describe`), it also asks what the model hears in every sound and a yes
  or no for every true and wrong text, and measures: yes on true texts,
  no on wrong texts, silence and noise, the verdict of both models with
  its mistakes, the same words when asked again of an Ear started
  afresh, and the times. `--fresh` asks the Ear everything again,
  whatever the answer cache holds, so the times are that run's own.
  `ear/tools/measure_describe_model.py` wraps it for a person: it
  downloads a size's model (after asking) and runs the check.
* **`closest`** (the Ear's own words that fit a sound best) is left out
  of `listen`'s answer and summary unless asked for with `closest: true`
  (`--closest`), and `analyze` never gives it: for short sounds it is
  often wrong (`docs/ear-check.md`).

### Installing the Ear (`ear_install.rs`, `ear_net.rs`, `ear_cards.rs`, `ear_try.rs`, `ear_home.rs`, `ear_test.rs`)

Only a person starts any of this (the command line's `duck-echo ear
...`, or the Studio's Settings > Duck Ear), after seeing the size. None
of it is a command an AI assistant can run: it is not in
`commands::TABLE`, so the MCP server does not have it.

* **`ear/manifest.toml`**, built into Duck Echo: uv's wheel for each
  kind of PC (address, size, SHA-256), the private Python's version, the
  score model's release and files, where llama.cpp's releases are listed
  and how its files are named, and the describe models (the same as
  `ear/duck_ear/catalog.py`; a test compares them).
* **Downloads** (`ear_net.rs`): the system's `curl` (Windows 10 and 11
  and Linux have it; the Studio's update check uses it too), into
  `<name>.part`, carried on from where it stopped (`--continue-at -`),
  renamed only when the SHA-256 matches. A wrong file is deleted and
  fetched once more, then refused by name. Free room is checked before a
  download (`df` on Linux, PowerShell on Windows). Every failure has a
  code and words: `no_curl`, `no_internet`, `not_found`, `no_room`,
  `wrong_sha256`, `cancelled`. SHA-256 is Duck Echo's own, a piece at a
  time (`asset::Sha256`), so a model file never has to fit in memory.
* **Install** (`ear_install::install`): uv from its wheel; the Ear's own
  code (built in with `include_str!`) written into `package/`; `uv sync
  --frozen --no-dev --no-install-project` with `UV_PROJECT_ENVIRONMENT`,
  `UV_PYTHON_INSTALL_DIR` and `UV_CACHE_DIR` inside the Ear's folder and
  `UV_PYTHON_PREFERENCE=only-managed`, so a private Python is installed
  and no Python on the PC is used; the score model, each file checked
  against the release's `SHA256SUMS`; the self-test (a coin must score
  higher for "a coin pickup" than for "an explosion"); then `ear.json`.
  `installed()` is true only with `ear.json` and the program it names.
  Installing again is updating: what is there and right is kept.
  `DUCK_ECHO_EAR_SCORE_URL` points the score model's download elsewhere
  (tests, CI, a mirror); `DUCK_ECHO_EAR_INSTALL_PYTHON` names a Python
  to use instead of a private one (for building where the private one
  cannot be downloaded).
* **A stopped install** (`ear_install::state`): `installing.json` is
  there while an install runs (who began it: the Studio or the command
  line) and stays when it does not finish (how: stopped by a person, or
  failed, with why). A running install writes the time into it every 3
  seconds from a second thread, so 20 seconds without it means its
  program was closed. `state()` reads installed, broken (what is
  missing: the Python, the Ear's code, a score model file), stopped,
  being installed now, or nothing. `install_from` takes uv's address for
  tests that must not reach the internet.
* **Remove** deletes only the Ear's own files and folders, by name.
* **What the Ear's folder keeps besides the Ear** (`ear_home.rs`): the
  person's device choice (`device.txt`: `cpu` for CPU only; every Ear
  Duck Echo starts gets `DUCK_EAR_DEVICE=cpu` from it, unless that is
  set already), the kept answers (counted and cleared here), and
  `wanted.json`, which `listen` and `analyze` write when an assistant
  asked and the installed Ear was missing (`EarConfig::notes_wanted`;
  false for the Studio's own Ear). The Studio reads it and shows a note
  once. Plain files, so the command line, the MCP server and the Studio
  never need to talk to each other.
* **Test** (`ear_test.rs`): the coin preset with "a coin pickup" and the
  Duck Craft night song with "calm music", asked afresh (no kept answer
  used or written), with each word, match and time. The Studio's
  Settings > Duck Ear and `duck-echo ear test` both use it.
* **The Studio's own Ear**: an `EarKeeper` made for Test with the usual
  settings, so it keeps the MCP server's two rules (stopped 10 minutes
  after its last question; a describe model let go after 2). Only the
  real Studio looks at the person's Ear folder by itself (a test's
  Studio has settings that are not saved to a file, and leaves it
  alone).
* **Graphics cards** (`ear_cards.rs`): the registry's display adapters
  on Windows (`reg query`: name and memory for every maker),
  `nvidia-smi` and the kernel's `mem_info_vram_total` on Linux. Graphics
  built into the processor do not count. `DUCK_ECHO_EAR_CARDS` names
  pretend cards for tests.
* **Try a describe model** (`ear_try.rs`): offered by `needs_card_mb`
  (Large: 16 GB). It downloads llama.cpp's newest build for this PC
  (from the newest of its last ten releases that holds one, since a
  release such as `v1.0.0` holds no programs; the Vulkan build with a
  card, else the CPU build; the file is checked against the `digest`
  GitHub lists), the model's files from Hugging
  Face at their pinned revision, writes the built-in test set into the
  Ear's folder, and runs `ear_check::check_watched` (`Part::Describe`,
  fresh) with the model named to the Ear by `DUCK_EAR_DESCRIBE_MODEL`.
  The results stay beside the model. **It never writes
  `models/describe.txt`**: `use_model` does, and only for a model whose
  last check on this PC reached every describe bar on the whole set.

### The real Ear (`ear/duck_ear/`)

A Python package, run as `duck-ear` (`duck_ear.server:main`). The score
model answers `score`. The describe model, when one is installed with
`llama-server`, answers `describe` and `ask`; without one they answer
`not_available`, and `hello` says why in `not_available`.

* **No PyTorch.** The models run in ONNX Runtime. The audio is prepared
  in numpy (`audio.py`: the WAV reader, a sinc resampler and the mel
  spectrogram, the same sums as the PyTorch code the models were trained
  with), and texts are cut into tokens by `tokenizers`. Three libraries,
  each needed: numpy for the sums, ONNX Runtime to run the models on any
  PC (and graphics cards later), tokenizers for the exact tokens each
  model was trained on.
* **The score model** (`score.py`): a model folder holds `audio.onnx`,
  `text.onnx`, the mel filters, the tokenizer, `reference.npy` (the
  embeddings of Duck Echo's 43 presets and examples) and `model.json`
  (source, revision, licence, settings, calibration, lines, every file's
  SHA-256). `match` comes from the text's z-score against the reference
  sounds. A sound quieter than -60 dBFS is not given to the model.
* **Converting** (`ear/convert/convert_clap.py`, PyTorch): downloads a
  model at a pinned revision, exports its audio part (from the mel
  spectrogram on) and text part to ONNX, and fails unless the Ear's path
  gives the original's embeddings (closeness 0.999 or more). Its own
  `pyproject.toml`, so the Ear never needs PyTorch.
* **Nothing leaves the PC** (`guard.py`): an audit hook refuses every
  connection and name lookup that is not to this PC.
* **The describe model** (`describe.py`): the Ear starts `llama-server`
  (llama.cpp) on `127.0.0.1` with `--offline`, a free port and its own
  log file (`llama-server.log`; never the Ear's pipes), and talks to its
  `/v1/chat/completions`. No new Python library: the standard library's
  `http.client`. The sound goes as data in the request (one channel, 16
  kHz, 16-bit, padded with silence to at least 1 second).
  * **Evidence first, in two turns.** First "What do you hear?", with no
    hint; `describe` returns those words. A question (`ask`) is a second
    turn after the model's own words. Asked in one turn, these models
    hear whatever the question names. `llama-server` keeps what it worked
    out for a sound (`cache_prompt`), so a second question about the same
    sound does not listen to it all again.
  * **The same words each time**: temperature 0, `top_k` 1, seed 42, and
    a yes or no answer forced into the shape `{"answer": "yes" | "no" |
    "partly", "reason": "..."}` (a JSON schema, which `llama-server` turns
    into a grammar).
  * **The graphics card is let go**: a thread stops `llama-server` after
    `describe_idle_seconds` (120) with no describe question; `describe`
    and `ask` then answer `model_not_loaded` until the next `load`, which
    Duck Echo sends before each of them. The Ear stops it too when its
    stdin closes.
  * **Device**: `llama-server --list-devices` names the graphics cards
    and their memory. The biggest real card is used, by name (`--device
    Vulkan0`), so a model is never spread over a processor's built-in
    graphics (which share the PC's memory and do not count as a card);
    `hello` reports it (`device`, `device_name`, `device_memory_mb`). If
    `llama-server` will not start on the card, it is started on the CPU
    (`--device none`) and `hello` says why. `DUCK_EAR_DEVICE=cpu` asks
    for the CPU, `DUCK_EAR_DEVICE=Vulkan1` for one device.
  * **Why llama.cpp**: one program with ready builds for Windows and
    Linux (Vulkan for any maker's card, or CPU only), MIT licence, and
    it runs the GGUF files these models are published as. It is started
    as a program, never linked: Duck Echo's Rust workspace gains no
    library.
  * **Models that think** before an answer in a forced shape (Gemma 4)
    have `plain_answers` in their settings: they are asked plainly and
    the Ear reads "Yes, ..." itself.
  * **Silence** (peak below -60 dBFS) is answered without the model,
    unless a request says `guard: false` (`ear check` does, to see what
    the model itself says to silence).
* **Three sizes** (`catalog.py`): Small has no describe model (scores
  only: no describe model passed the listening test, so this is what
  the Ear ships as), Full is Qwen2.5-Omni-7B, Large is
  Qwen3-Omni-30B-A3B, offered only when a graphics card with 16 GB or
  more is found. Each model's `listening_test` line says how it did. Each model is
  two GGUF files at a pinned Hugging Face revision with their sizes and
  SHA-256. `ear/tools/get_describe_model.py` (run by a person) downloads
  one, checks it, writes its `model.json`, and names it in
  `models/describe.txt`, which is the model the Ear uses
  (`DUCK_EAR_DESCRIBE_MODEL` names another folder). The installer of step
  5 takes this over.
* **`analyze` with `ear: true`** adds an `ear` section after the numbers
  (which do not change), puts the verdict on `expect.sounds_like`, and
  ends the summary with the Ear's words, marked as advice (or "stub, not
  listening"). `listen` and `ear_status` are commands
  (`commands::TABLE`), so the MCP server and `duck-echo do` have them too.

## Diagnostics format

One `validate` call reports every problem: structural ones from the schema
walk and range ones from semantic validation, in document order, each with
a line and column. The schema walk is driven by the JSON Schema generated
from the Rust types, so it cannot drift from them; a unit test
fails if schemars ever emits a schema keyword the walker does not handle.

**Ranges live in one table**, `duck-echo-core/src/ranges.rs`: the smallest
and largest value of every number in a recipe and a song. Semantic
validation reads its limits from the table, and the published schema
(`duck-echo schema`, `get_schema`, `schema/*.json`) is the schema of the
types plus each range written in as `minimum` and `maximum` (or
`exclusiveMinimum`), so agents and the Studio's sliders see the very
limits that validation enforces. The walker reads the schema *without*
the ranges, so a range error is still reported once, by validation, in
the same words as before. A test puts every field of the table just
outside its range and reads the table's limits back from the error.
**"Only for this source" rules live in one table too**,
`duck-echo-core/src/applies.rs`: `duty` only for `square`, `aliasing`
for `square` and `saw`, `noise_mode` for `noise`, `pitch` for every wave
and pitched noise. Validation's `unused` warnings read it, the schema
carries each rule on its field as `x-applies-when`, and the Studio's
panel hides a setting whose rule does not hold. A test checks the table
against `Layer::has_pitch`, which the renderer uses.

Two rules keep the report free of echoes: a value replaced by a placeholder
suppresses later issues at or under its path, and a misspelled field with a
suggestion suppresses complaints about the suggested field's default.

When a misspelled key or enum value has a *confident* suggestion (a known
alias, a case or separator slip, or at most two typos that are few
relative to the length), its contents are checked as the suggested name in
the same call: `[[layer]]` is checked as `layers`, an effect with
`type = "delay"` as an echo. Problems inside are reported at the name
actually written (`layer[0].pich.strat`). If the intended key is not also
present, the contents are decoded under the suggested name so range checks
run on them too, and their paths are mapped back to the written name.
Weaker guesses are still offered as a suggestion but their contents are
not checked, to avoid misleading nested errors. A number written in quotes
(`"440"`, `"440hz"`) gets a suggestion to write it without quotes.

```json
{
  "ok": false,
  "errors": [
    {
      "severity": "error",
      "code": "unknown_field",
      "path": "layers[0].pich",
      "message": "unknown field `pich`",
      "got": "pich",
      "allowed": { "options": ["name", "source", "volume", "..."] },
      "suggestion": "pitch",
      "line": 3,
      "column": 1
    }
  ],
  "warnings": []
}
```

Codes for recipes: `syntax`, `unknown_field`, `unknown_variant`,
`missing_field`, `type_mismatch`, `out_of_range`, `invalid_format`,
`unsupported_version`, `invalid`, `duplicate_field`. For files and tool
arguments: `not_found` (a file, folder or preset), `already_exists`,
`conflict` (the expected revision or original text is stale),
`path_refused` (outside the root, absolute, `..`, a preset as a write
target, the wrong extension), `io` (exists but cannot be read, decoded or
written) and `invalid_argument` (a value or combination that cannot be
used); wrong types and ranges of arguments reuse `type_mismatch`,
`out_of_range` and `unknown_variant`. Warnings: `unused`, `suspicious`.
There is no catch-all code: a new kind of failure gets a new code. Human
output is one line per issue in the same order.

## Dependencies and why

| Crate | Used by | Why |
|---|---|---|
| serde, serde_json, toml | core | One schema, two syntaxes. |
| schemars | core, tools | JSON Schema from the same types, with docs and defaults; in tools, the argument schemas of the commands, so the MCP tools and the Rust types cannot disagree. |
| serde_path_to_error | core | Field path for the rare serde error the schema walk does not pre-empt. |
| strsim | core | "Did you mean" suggestions. |
| hound | audio | WAV read and write, zero dependencies of its own. |
| fs4 | tools | Cross-platform OS file locks keep a paused writer safe and release on process exit. The equivalent standard library API needs Rust 1.89. The workspace supports 1.87. Only the synchronous API is used. |
| getrandom | tools | Generate history revisions from the operating system across independent processes and restarts, even when the clock and edited bytes match. This runs only on the project writer, independent of every audio seed. |
| vorbis_rs 0.5 | audio (`ogg` feature), tools | Writes OGG Vorbis, for music sent to a game (Phase 3: about 14 times smaller than a WAV, streamed by Duck Forge). There is no mature Vorbis encoder in Rust, so it builds Xiph's `libvorbis`, with the aoTuV tuning, from C (about 37,700 lines, through `aotuv_lancer_vorbis_sys` and `ogg_next_sys`): building Duck Echo from source now needs a C compiler. BSD-3-Clause. Its default feature (a random stream serial, through `getrandom`) is off: Duck Echo makes the serial from the recipe's hash. It needs Rust 1.87, so the libraries' `rust-version` went from 1.80 to 1.87 (Duck Forge needs 1.87 as well). |
| lewton 0.10 | audio (`ogg` feature), tools | Reads OGG Vorbis: `analyze`, `compare` and `mix_check` take `.ogg`, and every OGG Duck Echo writes is decoded again and checked before it is kept. Pure Rust (about 6,400 lines, with `ogg` 0.8, `tinyvec` and `byteorder`), MIT or Apache-2.0, and the decoder Duck Forge streams music with, so Duck Echo checks its files with the code that will play them. |
| clap | cli | Argument parsing. |
| rtrb | live | A lock-free ring buffer with one writer and one reader, made for audio threads: the audio thread takes and sends messages without ever waiting on a lock or allocating. No dependencies of its own. Writing one ourselves needs `unsafe` code, which the workspace forbids. |
| eframe (egui) 0.37 | studio | The window and every widget: the same library and version as Duck Quill and Duck Forge Studio, so the three apps look alike. Its default wgpu renderer draws on Direct3D 12 (or its software fallback, WARP) on Windows and on Vulkan or OpenGL on Linux. |
| egui_kittest 0.37 | studio (tests only) | Draws every screen with no window and finds things by their words, as a person would; with wgpu it also saves pictures of the screens. The same as Duck Forge Studio. |
| tinyaudio 2 | studio | Plays the mixer's blocks through the speakers: DirectSound on Windows, ALSA on Linux, linked in the normal way (ALSA reaches PipeWire and PulseAudio too), with no `unsafe` code of ours. The lightest crate that does it, and Duck Forge's choice. Building on Linux needs `libasound2-dev`. |
| dirs 6 | studio | Where Documents and the settings folder really are: Windows' own answer (OneDrive often moves Documents), the XDG folders on Linux. The design named `windows-sys` for this, as Duck Forge uses; `windows-sys` would need `unsafe` code of ours to call Windows, and would leave Linux to us, so `dirs` (which wraps the same Windows call) does both. |
| sha2 0.10 | studio | The SHA-256 fingerprint of a downloaded update, checked against the release's `SHA256SUMS` before it is used, as Duck Quill does.  The tools crate does not use it: the `recipe_hash` in a render's facts file comes from a 60-line SHA-256 in `tools::asset` (checked against the standard test vectors), so the command line and the MCP server gain no crate for one hash per render. |
| rfd 0.18 | studio | The system's own Save As window for Export WAV: Windows' standard one, and on Linux the desktop's own through the XDG portal (spoken to over D-Bus in Rust, no system library; the AppImage still links only ALSA). Without a portal, "Export WAV to my Duck Echo folder" needs no window. |
| miniz_oxide 0.8 | tools | Unpacks zip files, for the Duck Ear's installer: uv comes from PyPI as a wheel (a zip file) and llama.cpp's Windows builds are zip files. Windows has a `tar` that unzips, but Linux has no `unzip` by default, so the small zip reader in `ear_net.rs` does it on both. Pure Rust with no dependencies of its own (default features off); the Studio already had it through its picture libraries. |
| toml_edit 0.25 | tools | Changes values inside a TOML file's text, so a person's comments and layout survive every command and the `edit` tool. It shares its parser and writer crates (`toml_parser`, `toml_writer`, `toml_datetime`) with `toml`, so it adds one crate. |
| winresource 0.1 | studio (build only) | Puts the icon and the version into `DuckEchoStudio.exe`, as both siblings do. |
| tempfile 3.27 | tools | Publishes a synced registry record without replacement. Wraps MoveFileExW on Windows and prefers renameat2 on Linux. This avoids requiring Windows hard links or adding unsafe code. Already in the Studio lockfile. See [registration storage requirements](phase5-design.md#registration-storage-requirements-501). |
| windows-sys 0.61 | ear (Windows only) | Four Windows calls that make a job object, so stopping the Ear also stops every program it started (`llama-server`, holding the graphics card's memory), even after a crash. It was already in `Cargo.lock` through other crates. These calls need `unsafe` code, the only `unsafe` code in Duck Echo: `duck-echo-ear` denies `unsafe` (the workspace forbids it), and its one module `windows_job.rs` allows it, with a comment on why each call is safe. On Linux the same is done with the system's `kill` program and a process group, with no `unsafe` code. |
| assert_no_alloc | live (tests only) | Replaces the test program's allocator and counts every allocation and free inside a marked section, so a test fails if the audio block touches the allocator. Its default features switch the check off in release builds; here they are off and the counting ones are on, so it always runs. |

The Studio's crates live only in `studio/`, a workspace of its own (its own
lock file and `target`), so the command-line tool and the MCP server gain
none of them. Two programs are used to package it, not linked: **Inno
Setup 6** builds `DuckEchoStudioSetup.exe` from
`studio/release/DuckEchoStudio.iss` (as both siblings do), and
**appimagetool** (downloaded by CI) builds `DuckEchoStudio.AppImage` with
its static runtime, so a person's Linux does not need the old FUSE 2
library. The Studio checks for new versions with the system's own `curl`
(Windows 10 and later have it; so does nearly every Linux), as Duck Forge
does: no web library.

The MCP protocol layer uses plain `serde_json` (see above), and
`toml` and `toml_edit` write edited recipes. Pictures add none either: `analyze::png` is a small PNG encoder
(palette image, zlib with fixed-Huffman deflate and LZ77, CRC-32 and
Adler-32, about 240 lines plus a test-only inflater that proves round
trips), and the server's base64 is twenty lines. An image crate would pull
in a compression crate and more for one 480×254 palette image.

Synth and analyze bring no external dependencies beyond serde for the
analysis report. No `rand`, no DSP crates, no async runtime.
