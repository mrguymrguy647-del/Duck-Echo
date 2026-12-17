# Duck Echo roadmap

Duck Echo makes sound for games and videos from text recipes, for AI agents
and for people. This file is the plan: what is done, what comes next, and
in what order. Each task should fit in one working session and says how to
know it is finished ("Accept").

Task numbers are names, not the order. Old numbers are kept so that
commits and notes that mention them still make sense.

Before starting any task: run `cargo test --workspace`, read `AGENTS.md`,
`docs/ARCHITECTURE.md` and `docs/RECIPE_SPEC.md`, and keep their rules.
After any change to the recipe types, regenerate the schema:

```bash
cargo run -p duck-echo-cli -- schema > schema/recipe.schema.json
```

## The plan at a glance

| Phase | What | Status |
|---|---|---|
| 0 | Sound effects foundation: recipes, renderer, analysis, presets, MCP server, clean oscillators, Linux and Windows CI | done |
| 1 | **Music**: songs, starter instruments, seamless loops, note checks, two Duck Craft loops, the agent guide | done |
| 2 | Duck Echo Studio: an app for people, with no terminal | done |
| 3 | Link with Duck Forge, the game engine | done (Duck Forge's part on its branch `claude/phase3-studio-sounds`) |
| 4 | Duck Ear: listening models | |
| 5 | Synthetic voices and optional offline speech and singing | 5.6D private reference voices integrated, VoxCPM2 and listening review open |
| Later | Sample layers, video editor link | |

Where the unfinished Phase 0 tasks went:

* **Task 4 (pitched noise and LFOs) moved to Phase 1**, before the
  instruments: drums need pitched noise (hi-hats, snares) and pads need
  slow wobble (LFOs).
* **Task 10 (agent guide) moved to the end of Phase 1**, so it is written
  once, for sound effects and music together. Until then, the MCP
  server's instructions, the tool descriptions and `docs/ANALYSIS.md` guide
  agents.
* **Task 5 (random ranges) moved to Phase 3**: it matters most when a game
  plays the same sound many times (footsteps, hits) and wants each one a
  little different. It was then done at the start of Phase 3, with the
  film fixes.

## Phase 0: sound effects foundation (done)

Everything an agent needs to make, check and fix a sound effect without
hearing it: the recipe format (TOML and JSON, one schema, errors with
exact paths and suggestions), a deterministic renderer, analysis with a
summary line and a picture, 30 presets levelled by loudness, an MCP server
with eleven tools, clean (band-limited) oscillators, and CI on Linux and
Windows. Done tasks: 1, 2, 3, 6, 7, 8, 9, 17, plus review fixes R1 to R10
and playtest fixes P1 to P7. Their notes are in "Phase 0 record" at the
end of this file.

## Phase 1: music (done)

Why music now: the Duck Craft game had to fake its music in Python because
Duck Echo had none. Phase 1 makes Duck Echo the place a game gets its
music from, with the same promises as sound effects: text in, the same
file out every time, and numbers an agent can check.

Goals for the whole phase:

* Songs are text documents, like recipes, and render deterministically.
* **44.1 kHz stereo** is the default for songs (recipes stay mono unless
  they say `channels = 2`).
* Loops join with no seam, so a game can play them forever.
* A small set of starter instruments, so an agent can write a tune
  without designing every sound first.

Order: 16, then 4, then 19, then 20, then 21, then 10. All are done.

### 16. Song document and scheduler [done]

Built as designed in `docs/phase1-design.md`; the reference is the
"Songs" part of `docs/RECIPE_SPEC.md`.

- [x] `Song` in `core::song`: `tempo`, `beats_per_bar`, `bars`, `tracks`
  (each with a required `name`, an `instrument`, `volume`, `pan`, `notes`
  and `play`), `patterns`, the song's own `instruments` and `kits`, and
  the same `master` and `effects` as a recipe. Bars count from 1, beats
  from 0. A chord is a list of notes.
- [x] `core::arrange` checks a song and flattens it into events per track.
  The renderer and the analyzer both read that list.
- [x] A note is a `Voice` (`synth::prepare_note`): pitch moved by
  `note / home`, the envelope let go when the note ends, the instrument's
  effects run once per track, the instrument levelled once.
- [x] Seeds by track name and note start sample.
- [x] `validate`, `render`, `analyze`, `compare`, `create` and `edit` take
  songs in the CLI and the MCP server, through one loader
  (`tools::load_document`). `--per-track`, `--solo NAME`, `--mute NAME`.
  `schema/song.schema.json`, `duck-echo schema song`.
- [x] Stems: a track heard alone uses the full song's master gain, so the
  stems add up to the mix (tested to 0.00001).
- [x] A song's instrument files go through `Root::read` in the MCP server
  (tested: no `..`, no absolute paths, no links out).
- [x] `examples/songs/four_bars.toml` is pinned, and CI renders it on
  Linux and Windows.

Lessons for the next builder:

* **A drum kit is its own table.** The design first put kits inside
  `instruments`. They are now `[kits.NAME]`, a map from piece name to an
  instrument reference (a string). Two tables that both hold tables cannot
  be told apart by the schema walker, and one string per piece is shorter
  to write anyway.
* **The structure walker now handles maps.** `additionalProperties` with a
  schema (what `BTreeMap<String, T>` produces) checks every value against
  it. Use `BTreeMap`, never `HashMap`, in document types, so the order is
  always the same.
* **The loader is generic.** `load.rs` runs the same four steps for
  recipes and songs. A third document type needs a `Document` impl and a
  schema, nothing else.
* **Onset pitch is rough when notes touch.** `onsets[].note_hz` reads the
  100 ms after an onset against the 100 ms before. When a note starts
  while the last one, a semitone away, is still fading, the reading can be
  half a semitone off; low notes are also rough. The demo's long notes
  were shortened a little for this. Task 21 reads the held part of each
  written note instead, which is the right tool for "is this the note I
  wrote".
* **Speed.** The four-bar demo (29 notes, 9 seconds) renders in 0.75 s in
  a release build. Song tests run in a few seconds in test builds
  (`opt-level = 1`), so no profile change was needed yet.
* **Stems are exact only for linear song effects.** Echo and reverb on
  the song are fine; distortion or bitcrush on the whole song means the
  stems no longer add up (the same limit as `per_layer`).

### 4. Pitched noise and LFOs [done]

- [x] `noise_mode = "white" | "pitched"` on a layer (default `white`).
  Pitched noise holds each random value for one cycle of the layer's
  pitch, and follows the note in a song.
- [x] `[layers.lfo]`: `target` (`volume`, `cutoff`, `duty`), `rate`,
  `depth`, `shape` (`sine`, `triangle`, `square`), `delay`. One per layer.
- [x] Unit tests on rate and depth; tests that hear the tremolo, the
  moving filter and the moving pulse; validation with paths and
  suggestions; spec and both schemas updated.
- [x] `examples/recipes/siren.toml`, pinned. Every older fingerprint is
  unchanged.

Lessons for the next builder:

* **Defaults must fit every choice.** The first depth range for `duty`
  was 0..0.45, but the default depth is 0.5, so `lfo = { target = "duty" }`
  alone was an error. The range is now 0..0.5 (the duty is clamped
  anyway). When a range depends on another field, check the default
  against each case.
* **New optional things must not touch the old path.** White noise draws
  nothing extra when the oscillator is made, and the layer loop only does
  LFO work when there is an LFO. That is why no old fingerprint moved.
* **The LFO has no state.** Its wave is worked out from the time, so it
  does not matter how a render is cut into blocks.
* **Held noise is never dark.** Even at 200 Hz it keeps a lot of hiss,
  because each step is a sharp edge. For a deep drum, put a low-pass
  filter after it or use a sine.
* An LFO restarts with each note. A slow filter sweep across a whole
  phrase is not possible yet (listed under Deferred).

### 19. Starter instruments [done]

- [x] `instruments/`: `piano`, `pad`, `bass`, `chip_lead`, and the drum
  pieces `kick`, `snare`, `hat`, `clap`, which make up the kit `drums`.
  All are plain recipes, compiled in (`tools::instruments`). See
  `instruments/README.md`.
- [x] The piano needs no new sound source: six sine layers and a noise
  hammer. It sounds like an electric piano, not a grand.
- [x] A track names one plainly (`instrument = "piano"`).
  `duck-echo instruments list|show`, MCP `list_instruments` and
  `get_instrument`. `instrument:NAME` works wherever a recipe path does,
  and in the MCP server it is checked like `preset:NAME`: a known name
  only, read-only, never a path (tested).
- [x] Every pitched instrument plays a C major scale in each octave of its
  range and reads back within 10 cents; every kit piece is found at its
  time; each is at its loudness target; all eight are pinned, and CI
  renders them on Linux and Windows.
- [x] A new precise pitch reader, `analyze::notes::spectrum_peak`, reads a
  steady tone to a fraction of a cent. Task 21 builds on it.

Lessons for the next builder:

* **Detuned layers can cancel.** The first pad had three equal saws, 5
  cents apart. Twice per beat cycle they cancelled, the note dropped away
  for a moment, and its pitch read 12 cents off. The fix is in the recipe:
  the centre layer is louder than the two side layers together, so they
  can never cancel. Keep that rule for any detuned instrument.
* **A pad cannot be tested like a piano.** It swells in slowly and rings
  for a second after each note, so in a fast scale the note before is
  louder than the new one. The scale test plays the pad in three-beat
  notes and reads the second half of each note.
* **White noise is too bright for a snare.** High-passed white noise has
  its centre near 11 kHz, brighter than the hi-hat. The snare uses a wide
  band-pass at 3.2 kHz instead.
* **Levels.** With each instrument at its target and every track at
  `volume = 1`, a five-track test mix came out within 3 LU from track to
  track. That is the reason for the targets in the table.
* **Filters do not follow the note** (Deferred). Each instrument therefore
  has a useful range, listed in the README. Outside it the instrument
  still plays but sounds dull or thin.
* **Still weak:** the piano's fade is a straight line (the envelope has no
  curved decay), so long notes sound a little flat and electric; all
  notes of an instrument have the same tone whatever their `velocity`.

### 20. Loops with no seam [done]

- [x] `loop = true` on a song. The render is exactly the song's bars, to
  the sample, and everything that still rings after the last bar is
  folded onto the start (`synth::song`, `wrap_loop`).
- [x] `analyze` and `render --json` report the join as `loop_seam`
  (`seam_step`, `largest_step`, `clean`), and the summary says "loop joins
  cleanly".
- [x] Tests, from simple to strict: the length is exact at several tempos;
  the join has no jump (and a hard cut of the same song does); played
  twice, no onset is found at the join; and the loop equals the second
  pass of the same song written out twice and rendered without looping.
- [x] A tail longer than the loop wraps round more than once. Stems of a
  loop are loops and add up to it. `trim_silence` with `loop` is an error.

Lessons for the next builder:

* **The strict test is the one to trust.** "No jump at the join" only
  proves the join is smooth. "Equals the second pass of the song played
  twice" proves the folded tail is the true tail. It passes to within the
  reverb's own -60 dB tail.
* **That test needs sounds without noise.** A note's random stream comes
  from the sample it starts on, so the same note in bar 1 and in bar 3
  has different noise. The test instrument is a sine.
* **The fold is offline.** The player does not loop by itself. Live
  looping in the Studio (Phase 2) should start the next turn's notes
  while the last turn's voices and effects keep running, which gives the
  same result without a fold.
* **The first sample of a loop file is an onset** for the analyzer,
  because the file starts mid-ring. That is the start of the file, not a
  click at the join.
* A loop file starts with the ring of a turn that never happened. A
  separate "first time" file is listed under Deferred.

### 21. Checking music without ears [done]

- [x] `analyze` on a song reports `note_check`: per track, the notes
  written, the notes heard, and every note that is `missing`, `quiet`, at
  a `wrong_pitch` or `uncertain`, with its path, bar, beat, both pitches,
  the cents between them and its level. `notes: true` / `--notes` lists
  every note. The summary line says "N of M notes heard".
- [x] Each note is read from the held part of the note on its own track
  (`analyze::notes`), to a fraction of a cent for a steady tone. In the
  demo every note, the low bass included, reads within 10 cents.
- [x] Starts of sound with no written note (an echo's repeats) are listed
  as `extra_onsets`.
- [x] The picture of a song has a line at each bar, and `bar_lines` gives
  their times. A recipe's picture is unchanged.
- [x] Test: a song with one wrong note is reported with its track, bar,
  beat and both pitches (F5 heard where G5 is written, 200 cents flat).
  Also tested: a silent note, a quiet note, a note too short to read, an
  instrument that sounds a fifth higher than written, chords, drum hits,
  and a note held across a loop's join.

Lessons for the next builder:

* **Ask "is my note there?", not "what is the loudest thing?".** The
  check looks for a peak near the written pitch first. Only when there is
  none does it look at the strongest pitch. This is why a chord note
  under louder notes, or a pad note under the tail of the last chord, is
  still heard.
* **Read where the sound is.** A piano note fades, so the middle of a
  long note can be silent. The check reads from just after the start,
  for at most 0.8 s.
* **It costs a render per track.** `analyze` always pays that; `render`
  only with `per_track` or `notes`. If this gets slow on long songs, the
  stems could be made in one pass by keeping each track's bus.
* **What it cannot do:** tell apart two overlapping notes of the same
  pitch; say whether a note is buried under another track (it listens to
  the track alone); read very short low notes (they are `uncertain`).
* The checked audio is the stem at its level in the mix, so "audible"
  means above -60 dBFS in the finished song.

### Duck Craft demo: day and night loops [done]

- [x] `examples/songs/duck_craft_day.toml` (calm, C major) and
  `examples/songs/duck_craft_night.toml` (dark, A minor): eight bars each
  at 84 BPM, looping, 44.1 kHz stereo, on the built-in instruments.
- [x] Both are exactly 1,008,000 samples, join cleanly, sit at -18 LUFS,
  do not clip, and every written note is heard (113 and 92 notes). Both
  are pinned, and CI renders them on Linux and Windows.
- [x] Tested as a pair: the same length to the sample, night darker than
  day, a half-way fade between them does not clip, and each keeps its
  level when mixed down to mono (Duck Forge plays mono for now).

Lessons for the next builder:

* **The tools were enough to write music blind.** Both tracks were
  written as text and checked only with `analyze`: per-track loudness to
  balance them, the note check to see nothing was lost, the summary word
  ("mid" for day, "dark" for night) for the mood. Nobody has listened to
  them yet. A human should, before they go into the game.
* **Balance came from one pass.** The first drafts had the drums 10 LU
  under the tune and the night's twinkles 20 LU under. `per_track`
  showed it at once. A hint in the summary when one track is far under
  the rest would save that step.
* **Speed.** An eight-bar, five-track loop renders in about 2 s and
  analyzes (with the note check) in about 10 s in a release build. Most
  of that is the pad: three saw layers with a filter and an LFO each,
  held for four beats, three notes per chord.
* **Same tempo and bars means same length.** That is the whole trick for
  fading between two themes. Keep it for every pair of themes a game
  fades between.
* **Phase 1 is done except task 10** (the agent guide), which is next.

### Security fix found by CI: drive letters inside a path [done]

The Windows CI job failed on the new song test, and it was right to: the
MCP root guard (from Phase 0) could be left on Windows.

- [x] The hole: `sub/C:\outside\x.wav` has no `..` and does not start
  with a drive, so it passed the checks. But when the part after the
  existing folder `sub` was joined back on, Windows read `C:\outside\x.wav`
  as an absolute path, and `Path::join` with an absolute path *replaces*
  the folder. A write or read could land outside the root. Linux was
  never affected.
- [x] The fix, in `crates/duck-echo-mcp/src/root.rs`: `:` is refused in
  every path on every platform; the resolved path is built one plain
  name at a time instead of joining a multi-part tail; and the result is
  checked once more to be inside the root. A song's instrument file is
  checked by itself before it is joined to the song's folder.
- [x] Tests: a unit test and a stdio test try drive letters at the start
  and in the middle of read paths, write paths and song instrument
  files, and check that nothing outside the root is read or changed.

Lessons for the next builder:

* **Never `join` text that came from outside.** `Path::join` (and
  `push`) replace the whole path when the argument is absolute, and what
  counts as absolute differs by platform. Push single names you have
  checked.
* **Run the security tests on Windows.** This bug could not show on
  Linux. The CI job on Windows is what caught it; keep it.
* **A red CI is a finding, not noise.** The first five pushes of this
  phase had a red Windows job, and the cause was only read at the end.
  Look at CI after every push.

### No false "extra" notes inside held notes [done]

The note check (task 21) reported many extra onsets that were not
there: 9 on the day bass and 16 on the night bass, all inside held notes
at about 55 Hz, plus one in the day pad. An agent would have believed
them and "fixed" notes that were fine.

- [x] An onset inside a note still held on the same track is explained
  by that note when it brings no new pitch (no clear pitch, a reading
  above 5 kHz, or the held note's pitch or one of its overtones) and the
  level does not jump by 6 dB or more (`tools/src/notecheck.rs`,
  `inside_held_note`). In a loop, notes held across the end count at the
  start too.
- [x] `extra_onsets[].beat` is rounded to the nearest eighth of a beat,
  so it reads like a note an agent could write (2.5, not 2.51).
- [x] Tests: both Duck Craft themes and the four-bar demo report zero
  extra onsets on every track; an unwritten E4 played over a held A3 is
  reported as exactly one extra at bar 2, beat 1; the same pitch struck
  again (a jump in level) is still extra; an unwritten hi-hat is found
  by time; the earlier wrong-note test still passes. Analysis only: no
  render or fingerprint changed.

Lessons for the next builder:

* **The onset finder is tuned for sound effects.** It reports any sudden
  change, and a held low note changes all the time. Explain onsets with
  what you know was written before calling them extra.
* **Overtones count as the same note.** The night bass's false onset at
  439 Hz was the 8th overtone of its 55 Hz A1.
* **The onset finder has a blind spot:** a pure sine entering under
  another pure sine makes no detectable start. Real instruments (with an
  attack, a filter or noise) are seen. Test with the built-in
  instruments, not bare sines.

### 10. Agent workflow guide [done]

* `docs/AGENT_GUIDE.md`: how to design a sound or a tune without hearing
  it. Start from a preset or instrument, change one thing, render, read the
  analysis, compare.
* Level targets: the per-category loudness targets in `presets/README.md`
  (impact -16, weapon -17, alert -18, pickup -19, movement -20, ui -22,
  ambient -24 LUFS), and why peak alone is not enough (at equal peak the
  presets once spanned 13 dB of loudness). Teach `master.normalize_lufs`
  set to the target as the way to level a sound.
* Teach `loudness_method` (compare short clips with short clips),
  `picture: true` for texture, `per_layer` when the summary says a recipe
  has several layers, `onsets` (with `note_hz`) for melodies, and
  `aliasing = "retro"` only when a raw chip sound is wanted.
* A music chapter: writing a song, choosing instruments, checking it with
  task 21.
* Try it with a real agent through the repository's `.mcp.json` (root
  `playtest/`), and commit the playtest folder with its review.
* Accept: another agent given only the guide and the MCP server produces a
  usable coin, hit and explosion, and a looping eight-bar tune, in one
  session.

Progress:

- [x] `docs/AGENT_GUIDE.md` written: the loop (start from a preset or
  instrument, change one thing, render, read, compare), loudness targets
  and `master.normalize_lufs` (with the edit that levels a preset copy),
  `loudness_method`, which field answers which question, `per_layer`,
  `picture`, `onsets`, `aliasing`, and a music chapter (a song on one
  screen, instruments and their ranges, loops, stems, matching themes
  for cross-fading, reading the note check, and a "done" checklist).
- [x] Linked from the README and from the MCP server's instructions.
- [x] `tools/tests/agent_guide.rs` keeps it honest: every TOML example
  validates with no warnings, the song example loops cleanly with every
  note heard, the levelling edit holds the target, and the preset and
  instrument tables match the built-ins.
- [x] Playtest 2 (`playtest/playtest-2/`, with `REVIEW.md`): a fresh
  agent given only the guide and the MCP server made a usable coin, hit,
  explosion and looping eight-bar tune in one session: 38 tool calls,
  none failed, every check passed (155 of 155 notes heard, a clean loop).
- [x] Its confusions fixed: two mistakes in the guide (the coin's interval,
  where `loop_seam` sits), the `ops` of `edit`, what `compare` covers,
  what `attack_seconds` measures, a loudness tolerance, making the melody
  lead, defaults for songs, stale preset metadata, MCP-first wording.
  `compare` now says "upside down" for a negative correlation. The note
  check ignores a pitch that was already sounding before an onset (a
  resonant filter sweeping past), tested on the agent's own tune.

Bigger confusions, for Phase 2 (the first four done in Phase 2 step 2):

* [x] Copying a preset means pasting the whole recipe back into `create`.
  Now `create` takes `from` (`preset:NAME`, `instrument:NAME` or a file),
  which runs the `file_copy_from` command: the copy is named after its
  file, its description says "Copy of the coin preset.", and its comments
  are kept.
* [x] A song's summary uses sound-effect words ("pitch rising from 110 to
  784 Hz", an onset count that changes with a track's volume). Songs now
  have their own summary: shape, length, loudness, clipping, the loop
  join or the ending, notes heard, and the loudest and quietest track.
* [x] A number for a click at the end of a one-shot sound, as `loop_seam`
  does for loops. Now `ending` (`jump`, `largest_step_near_end`,
  `last_level_dbfs`, `clean`), and "ends cleanly" or "ENDS WITH A CLICK"
  in the summary. Analysis only: no render changes. Every preset and
  example ends cleanly.
* [x] The guide and the specs cannot be read through the MCP server. Now
  `get_guide` (and `duck-echo guide`) returns the guide and the pages
  `recipe_spec`, `song_spec`, `analysis`, `instruments` and `presets`,
  compiled in from the repository's own files. The server's instructions
  say to call it first.
* A playtest that starts from broken files, to try the error reports and
  the `missing`, `quiet`, `wrong_pitch` and `uncertain` statuses, which
  this one never met.

Lessons for the next builder:

* **Playtest with the binary you are about to ship.** The playtest's
  server was built a little before the branch's last edits, and it showed
  two false extra notes that were already fixed. Rebuild in release right
  before a playtest.
* **The guide test pays off.** `tools/tests/agent_guide.rs` runs every
  example in the guide. The two factual mistakes the agent found were in
  prose, which no test reads; keep prose claims few and checkable.
* **An agent follows the guide literally.** "Change one thing" gave
  sound effects that are presets with one edit. That is safe, and fine
  for a first version; a later guide can show how to build a bigger
  change one step at a time.
* **The project MCP server times out on a cold start** (the 30 s limit
  is shorter than a release build). Build it first, as the README says;
  in a cloud session, a setup script that builds it would fix this.
* One note-check test reads `playtest/playtest-2/music/tune.toml`. If that
  file is ever changed, keep the bar 3 bass line, or move the song into
  the test.

## Phase 2: Duck Echo Studio

An app for people who never open a terminal, built on the same libraries
and commands the agents use.

Order: 25 first (the command layer every button will use, so Undo and the
MCP tools come for free instead of being added to each button later), then
22, 23, 11, 12, 24. This phase brings the first big dependencies (a window
and widget toolkit, audio output to the speakers, an installer builder);
justify each one in `ARCHITECTURE.md`, as `AGENTS.md` asks.

### 22. Launcher and installer [done: Phase 2 step 4]

* A `setup.exe` for Windows (and a matching package for other systems
  later) that installs Duck Echo Studio with a desktop icon. Starting it
  opens the app; no terminal window, no Rust needed.
* Accept: installs and starts on a clean Windows machine; uninstalls
  cleanly.

Done in Phase 2 step 4:

* [x] `studio/`, a workspace of its own: the window (egui 0.37) with the
  Duck Echo icon and brand colours, the Theme menu (Dark, Light, Same as
  Windows or the system), Help > About with the version, Settings (the
  project folder, the new-version tick box, and on Linux the app menu),
  and a first list of the 30 built-in sounds with Play.
* [x] Sound out loud: the step 3 mixer through `tinyaudio`, DirectSound on
  Windows and ALSA linked normally on Linux (no `unsafe` code of ours).
  The speakers open on the first Play, so a PC with none still opens the
  Studio and says "No speakers were found" in plain words.
* [x] The project folder `Duck Echo` in the real Documents (`dirs`), the
  settings in `%APPDATA%\Duck Echo Studio` or
  `~/.config/duck-echo-studio`.
* [x] `DuckEchoStudioSetup.exe` (Inno Setup): per user, no administrator
  rights, Start menu, desktop icon and "add to PATH" tick boxes (both off
  at first, as in Duck Quill), the three ready-made programs.
* [x] `DuckEchoStudio.AppImage`: one file, three programs (`AppRun`
  picks the Studio, `mcp` or `cli` by the first word), the menu entry and
  icon, and the first-start "Add Duck Echo Studio to your app menu?"
  (Settings removes it; a moved AppImage is followed).
* [x] The update banner on both systems: GitHub's release list through
  `curl`; drafts, pre-releases and older versions ignored; **Update**
  checks the download against the release's `SHA256SUMS` and refuses a
  mismatch; Windows starts the installer, Linux swaps the AppImage in one
  rename and starts again.
* [x] The `Studio` workflow: on Windows it tests (with screenshots),
  builds the installer, installs it silently with both tick boxes, starts
  the installed Studio (which draws its window and closes itself),
  installs a newer copy over it, and uninstalls it, checking that
  `Documents\Duck Echo` and the settings stay and the Path is as before.
  On Linux (Ubuntu 22.04, so the AppImage runs on older systems too) it
  tests (with screenshots), builds the AppImage, runs its three programs,
  plays a sound into ALSA's null device, and starts its window on a
  virtual screen. On both, the update check against pretend release lists.
  The **Run workflow** button publishes the setup, the AppImage and
  `SHA256SUMS`.
* [ ] Home (step 5): cards, the gallery, Make a copy.

Lessons for the next builder:

* **ALSA's null device does not keep time.** It took about 70 million
  frames a second, so a sound started and ended between two looks at
  "is it playing?". `Status::starts` counts sounds that started, and the
  wait uses it.
* **egui's own fonts have no ▶.** egui stops with "No glyph" on a missing
  letter, which the screen tests caught. Keep button words plain, or add
  a font.
* **The test harness resets the theme** when it builds an eframe app: set
  the theme after building, or a "light" picture comes out dark.
* **The window needs `libxkbcommon-x11`** at run time on Linux. Every
  desktop has it; a bare container or CI machine does not.
* **Hover text is not a button's name** for the screen tests: thirty
  buttons are all "Play". Find a row by its sound's name instead.
* **`dirs` instead of `windows-sys`** for Documents: the same Windows
  call, without `unsafe` code of ours, and the XDG folders on Linux.
* **The AppImage is built on Ubuntu 22.04**, the oldest GitHub offers: an
  AppImage only runs on systems with the same or a newer C library.
* **GitHub only shows the Run workflow button for a workflow on the main
  branch.** Until this is merged, the installer and the AppImage are
  downloads on each run's page.

### 23. Home screen [done: Phase 2 step 5]

* Sound cards for the user's recipes and songs (name, length, a small
  picture, a play button) and a gallery of presets and instruments to
  start from.
* Accept: a new user can find, play and copy a preset in under a minute.

Done in Phase 2 step 5:

* [x] "My sounds and songs": a card per recipe and song in the project
  folder, with a picture of its level over time (the same render and
  `energy_over_time` agents read, made on a background thread and kept
  until the file changes), its length or bars, Play, and `...` with
  Rename, Duplicate and Delete. The folder is read again every second, so
  an agent's new file appears by itself.
* [x] The gallery: Presets (by category: Pickup, Impact, Weapon, Alert,
  Movement, UI, Ambient), Instruments (and the drum kit) and Example songs,
  each with Play and **Make a copy**. Songs play from a background render.
* [x] New sound, New song, Search, and Undo and Redo (buttons with the
  step's title, Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z). Every change is a named
  command run as the person: one step of the shared history each.
* [x] `example:NAME` for `file_copy_from` and the MCP `create`'s `from`:
  the example songs, compiled into the tools crate.
* [x] Screen tests walk the checklist: Impact, Make a copy of coin with
  its picture and length, Rename to "my coin" (the `name` field follows),
  Delete, Ctrl+Z brings it back, Redo deletes it again, and three steps in
  the history; New sound, New song, Duplicate, Search; instruments and
  example songs copied. `--play` takes songs, and CI plays two into ALSA's
  null device.
* [x] Clicking a card opens it, and Export WAV in `...`: done in step 6,
  with the sound editor.

Lessons for the next builder:

* **egui's wrapping row does not wrap a framed card.** The cards ran off
  the right edge of the window, where they cannot be clicked; a screen
  test caught it because the test clicked a card that was off screen.
  Home makes its own rows (`cards_per_row`).
* **Thirty buttons are all called "Play".** The screen tests find a
  card's button by its position: the nearest one below the card's name
  (`button_on`).
* **A looping song never ends.** `--play` stops a loop after it has gone
  round once.
* **Good news is not a warning.** The status line shows problems in
  orange and everything else plainly (`say` and `warn`).

### 11. Sliders that change the sound while it plays [done: Phase 2 steps 3 and 6]

* A recipe editor with sliders made from the JSON Schema, next to the text
  with validation messages inline, plus waveform and spectrogram views and
  Play through the computer's speakers.
* Playback uses `Voice` on the audio thread, following the realtime rules
  in `ARCHITECTURE.md` (no allocation and no locks there); the audio thread
  clips its own output.
* Accept: moving a slider is heard within one render; the text and slider
  views always agree because both edit the same `Recipe`; no allocation in
  the audio callback (checked by a debug counter).

Done in Phase 2 step 3 (no window yet; see `ARCHITECTURE.md`, "Realtime
playback"):

* [x] `duck-echo-live`: the mixer. A pool of 32 slots, two `rtrb`
  queues, clipping to -1..=1, play heads as atomics. Finished sounds go
  back to the control thread to be dropped.
* [x] No allocation and no free in the audio block, checked by
  `assert_no_alloc` in `crates/duck-echo-live/tests/realtime.rs`: 60
  seconds of busy playback, a stalled control thread with every queue
  full, and two real threads. A first test shows the detector catching
  an allocation and the freeing of a voice.
* [x] What plays is the rendered file, sample for sample, for every
  preset and example, once and repeated (`tests/matches_render.rs`).
* [x] Ranges in one table (`duck-echo-core/src/ranges.rs`) that
  validation and the schema both read; the schema has `minimum` and
  `maximum` for every number, ready for sliders.
* [x] The background song player (`SongPlayback`): plays the song's
  render, and swaps in a new render at the play head after an edit.
* [x] The window: sliders, text, pictures, Play (step 6, below).

Done in Phase 2 step 6 (the sound editor):

* [x] Click a sound's card (or `...` > Open) to open it: the text on the
  left with line numbers, the sliders on the right, the picture and the
  summary line below, and Play, Loop, Stop, History and `...` along the
  top.
* [x] **Sliders made from the schema** (`studio/crates/app/src/controls.rs`):
  each number with a range is a slider with that range (times and Hz move
  by ratio), fixed choices are drop-downs, a pitch is a slider in Hz with
  a note picker, yes-or-no fields are tick boxes, a table that may be left
  out (`filter`, `lfo`, `vibrato`, `arpeggio`) has "+" and "x" buttons,
  and layers and effects have add and remove buttons. Nothing in it names
  a recipe field, so a new field appears by itself.
* [x] **The text and the sliders always agree**: both change the one file
  through commands (`sound_set`, `file_set_text`, `sound_add_layer`...).
  Typing is saved 0.6 s after the last key, and only when the text works;
  a slider shows its value in the text at once. The editor reads the file
  again twice a second, so an Undo, an agent or a text editor shows up.
* [x] **Problems under their line**, in a light band, with the suggestion
  as a button ("Use `volume`").
* [x] **A drag never floods the disk**: while a slider is held the file is
  saved at most every 200 ms and once more on release, all as one stroke
  (one Undo step). A test drags through 200 values in one second: at most
  6 saves, one Undo step, the file ends at the last value, and only that
  number changed.
* [x] **What you hear is the file**: each change is rendered on a
  background thread (the newest change wins), and the new sound takes
  over from the one playing at the same place with the mixer's 10 ms
  cross-fade (`Player::replace`). The same render draws the analyze
  picture and the summary line.
* [x] **Ctrl+Z in the editor** undoes a step of the shared history even
  while the text box is in use, so the text box's own Undo never
  disagrees with it. Typing with a mistake (never saved) is taken back
  instead.
* [x] **History panel**: every step, newest first, with "You" or "AI
  assistant" and how long ago.
* [x] **Export WAV** (`...` in the editor and on a card): the system's
  Save As window (`rfd`), opening in Music; or "Export WAV to my Duck Echo
  folder", which needs no window (`exports/` in the project). The bytes
  are exactly what `duck-echo render` writes, through the path rules of
  the chosen folder and a one-step write.
* [x] **Comments survive every command** (`toml_edit`, in
  `duck-echo-tools/src/edit.rs`): a command changes only the values that
  changed, inside the text. The result is read back and must be exactly
  the new data, else the file is written whole as before. This also
  fixed `to_toml_document` writing an empty list (`effects = []`) after a
  `[table]`, where it belonged to that table.
* [x] `ParamUpdate` for the volume, cutoff and gain sliders: done in step
  7.

Lessons for the next builder (step 6):

* **egui may "change" a slider by drawing it.** A slider rounds its value
  to the decimals it shows and reports a change: opening the coin turned
  `start = "B5"` into `987.8`. The panel only counts a change while the
  person drags, clicks or has focus on the slider, and a screen test
  opens every preset and instrument and checks no file changed.
* **egui draws an underline in the wrong place on a tall line**, and a
  newline's line height is ignored. The problem band and its underline are
  painted by hand.
* **A label takes the click.** egui's labels are selectable, so a click on
  a card's name selected the name instead of opening the card. Card words
  are not selectable.
* **Run the keys before the text box.** Ctrl+Z is taken from the input
  before the text box draws, or the text box's own Undo would run too.
* **The libraries' Rust 1.80 promise is not checked.** `toml` 1.2 and
  `toml_parser` in the lock file already need Rust 1.85, and so does
  `toml_edit` 0.25.18. CI builds with the newest Rust only. Either raise
  `rust-version` to 1.85 or add a CI job on 1.80 and pin older versions.
  *Settled in Phase 3 step 2: `rust-version` is now 1.87 (the OGG encoder
  needs it), which covers these too. CI still builds with the newest Rust
  only.*

### 12. Smooth live changes [done: Phase 2 steps 3 and 7]

* `ParamUpdate` messages let a slider drag change the running `Voice`
  (volume, cutoff, gain) without rebuilding it; structure changes still
  rebuild.
* Accept: no clicks on a volume drag in a recorded loopback test.

Done in Phase 2 step 3:

* [x] `ParamUpdate` (a layer's volume, a filter's cutoff, the master
  gain) slides to its target over 10 ms, in `duck-echo-synth/src/live.rs`.
  `Voice::process` was not edited: `process_live` wraps it.
* [x] Structure changes build a new voice, which takes over at the same
  place with a 10 ms cross-fade (`Player::replace`); Stop, and Play over
  a playing sound, fade out.
* [x] The click test (`crates/duck-echo-live/tests/clicks.rs`): the
  volume dragged from 0.2 to 1.0 and back in 30 steps on a repeating 55
  Hz tone. Smoothed, the biggest step between two samples is 0.00784,
  the tone's own; with smoothing off it is 0.0538, seven times bigger.
  A stop or a swap with no fade steps 0.78 to 0.98, a hundred times
  bigger; faded, 0.00784. Every scene is run both ways, so the test is
  known to fail without smoothing.
* [x] Every render and fingerprint is unchanged: the pinned fingerprint
  tests pass, and all 104 renders of presets, instruments, examples and
  the playtest files hash the same as before the step.
* [x] The sliders in the window send these (step 7, below).

Done in Phase 2 step 7:

* [x] Play and Loop in the editor play a live voice, not finished
  samples, so a slider can change it while it plays.
* [x] `ParamUpdate::between(before, after)`: the live changes between two
  recipes, or `None` when anything else changed. The editor sends a
  volume, cutoff or gain change at once, and slides the level to the
  file's new level when the render arrives. Other changes (a wave, an
  envelope, a filter added) wait for their render and cross-fade.
* [x] The click test through the editor (`studio/.../tests/smooth.rs`):
  the volume slider dragged from 0.2 to 1.0 and back in 30 steps on a
  repeating 55 Hz tone, through `Editor::slide` and `Live::changed` into
  a mixer with no sound card. The biggest step is the tone's own; with
  the 10 ms slide off, the same drag clicks.
* [x] Settings that do nothing for a layer's source are hidden (a square
  has no noise settings, noise has no duty), from `x-applies-when` in
  the schema (`duck-echo-core/src/applies.rs`).
* [x] Every slider, number box, drop-down and tick box is named by its
  field for screen readers (egui_kittest checks it).

Lessons for the next builder:

* **Do not put live changes inside `process`.** The first idea was a
  "smoothed value" read in the sample loop. Moving values between
  one-frame calls of the untouched `process` keeps every render safe by
  construction, and the cost is too small to measure.
* **`assert_no_alloc` is off in release by default.** Its default
  feature `disable_release` makes it do nothing without debug
  assertions. The crate turns default features off and the two `warn`
  features on, so it always counts, and a test can assert the count.
  In abort mode a violation kills the test program with no message.
* **Prove the detector, then break the code on purpose.** While
  building, the mixer was changed to drop a finished sound itself, and
  to allocate in the block; both times the tests failed. Without that a
  green test says little.
* **Freeing is the easy mistake.** Every path that takes a sound out of
  a slot (ended, faded, replaced, refused, never heard) must hand it
  back. The test "every sound sent comes back exactly once" counts them.
* **A lock cannot be counted.** There is no `assert_no_lock`. The rule
  rests on the ring buffer's own guarantee, a source-reading tripwire
  test, the stall test, and review. Say so, do not pretend.
* **Pick the test tone for the measure.** A step measure only sees a
  click if the sound's own steps are small: a 55 Hz sine. A square or a
  saw has steps as big as any click. And stop it near the top of a wave
  (8 blocks in), not at a zero crossing (9 blocks in), where a cut makes
  no step at all.
* **Presets are normalized, so the voice alone is not the file.** The
  mixer needs the mastering gain and the trimmed length (`Sound`), and
  step 7 must refresh the level after a live change (see the design,
  6.4).
* **The structure walker must not read the ranges.** With `minimum` and
  `maximum` in its schema it reported whole-number fields itself, with a
  slightly different `got`, and pruned the value. It now reads the
  schema without ranges; the published schema adds them.

Lessons for the next builder (step 7):

* **A normalized sound fights a volume slider.** Turning a layer up
  makes `normalize` turn the whole sound down, so the speakers would be
  louder than the file. The live volume change is followed, when the
  render arrives, by a slide of the level to the file's new gain.
* **Only the newest render plays.** A drag asks for many renders; an
  older one arriving late would undo the live changes for a moment.
* **Name every control, or the screen tests fail.** egui_kittest checks
  that every widget has a name. A slider's own number box cannot be
  named, so the panel draws its own number box beside the slider.

### 24. Song timeline [done: Phase 2 steps 8 and 9]

* Tracks as lanes, notes as blocks, patterns as reusable clips, a play
  head, and loop markers; edits change the song document.
* Accept: a song made in the timeline renders the same bytes as the same
  song written as text.

Done in Phase 2 step 8 (to look at and play):

* [x] Click a song's card to open it in the timeline
  (`studio/crates/app/src/song_view.rs` for what it knows,
  `song_screen.rs` to draw it). It is drawn from the song's
  arrangement, the very list of notes the renderer plays, so what you
  see is what you hear.
* [x] A lane per track (name, volume, instrument, **Mute** and
  **Solo**); notes as blocks at their beat and length, higher for a
  higher pitch, with their names; a drum kit's pieces on rows of their
  own; each placed pattern as a clip with its name and transpose.
* [x] The ruler of bars, the loop marker ("loop: bars 1 to 8") for a
  song with `loop = true`, and the play head while it plays.
* [x] Play (once, or looping as the song says) and Loop (always
  repeats), through the background song player. Mute and Solo play the
  stem of the tracks heard at their level in the full mix, as `render
  --solo` writes it (`SongPlayback::set_heard`, `set_looping`), and a
  change takes over at the play head.
* [x] The note check, the same one `analyze` runs, on a background
  thread: the summary line under the lanes, and every note that is
  missing, quiet or at the wrong pitch outlined in red with the reason
  in its tooltip.
* [x] Hover over a note: its name, bar and beat, how long it is held and
  how hard it is played.
* [x] The file is read again twice a second, so an agent's change shows
  (and is heard, if it plays).
* [x] Editing in the timeline: step 9, below.

Done in Phase 2 step 9 (editing the song):

* [x] Double-click an empty spot of a lane: a note there, a beat long,
  on the row's pitch (or kit piece), and you hear it.
* [x] Drag a note to move it in time and pitch (you hear each new
  pitch as it moves; a chord moves together); drag its right edge to
  make it longer; click it and press Delete, or right-click > Delete
  note.
* [x] Drag a pattern clip to another bar; right-click it > Take this
  clip off; right-click an empty spot > Place a pattern at bar N.
* [x] Each track's instrument (a drop-down of the built-in instruments
  and the song's own) and its volume (drag or type).
* [x] Every change is one named command run as the person
  (`song_add_note`, `song_move_note`, `song_resize_note`,
  `song_remove_note`, `song_place_pattern`, `song_move_pattern`,
  `song_remove_pattern`, `song_set`), built in
  `studio/crates/app/src/song_edit.rs`, so each is one Undo step shared
  with agents, and a playing song is heard with the change at the play
  head.
* [x] "A song made in the timeline renders the same bytes as the same
  song written as text": `studio/crates/app/tests/song_edit.rs` makes a
  song with the timeline's commands and compares its WAV bytes with a
  hand-written one.
* [x] From the approval of step 8: beats are shown counted from 1, like
  bars ("bar 1, beat 1"), in labels, tooltips and messages; the file
  keeps counting from 0. A lane is as tall as its notes need: a row per
  semitone (with two spare rows above and below), and on a kit a row
  per piece of the kit, named. The Height slider makes the rows taller
  or shorter, and Snap sets the grid (1, 1/2 or 1/4 beat).
* [x] The add-note command's title no longer names a beat ("Add note E5
  to keys in bar 3"), since people and the file count beats
  differently and both read titles.
* [ ] Notes inside a pattern are changed in the pattern's text for now;
  the timeline moves and places whole clips.

Lessons for the next builder (step 8):

* **Draw from the arrangement, not the file.** Patterns, chords,
  transposes and bars are already worked out there; a note's `path`
  says where it was written, so a clip's notes are known by their
  `patterns.` path.
* **Painted shapes are invisible to tests and screen readers.** Each
  note block is also an invisible widget named "keys: E5, bar 1, beat
  0", so a test can hover it and a screen reader can read it.
* **A tooltip waits half a second.** A test that hovers must let that
  much time pass before it looks.

Lessons for the next builder (step 9):

* **A drag starts a few pixels after the press.** Measure it from
  `pointer.press_origin()`, not from where egui says the drag started, or
  every move comes out a row short.
* **egui counts three quick clicks as a triple-click**, even when the
  first was elsewhere moments before; a test that double-clicks lets
  half a second pass first. egui_kittest moves its clock a quarter of a
  second a frame unless told otherwise (`with_step_dt`).
* **Hearing a note is a help, not the change.** With no speakers the
  note is still added and said; only Play says why nothing is heard.

### 25. Every button is a command, with Undo [done: Phase 2 steps 1 to 10]

* Each action in the Studio is a named command (for example
  `set_layer_volume`, `add_note`) with arguments, recorded on an undo
  stack, and the same commands are MCP tools, so a person and an agent can
  work on the same project and undo each other's steps.
* Accept: every button's action can be undone and redone; each command is
  listed by the MCP server with the same name and arguments.

Done in Phase 2 step 1 (see `docs/phase2-design.md`, section 3):

* [x] 30 commands in `duck-echo-tools/src/commands.rs`, one table, in
  four groups: `file_*` (new sound, new song, copy from a preset,
  instrument or file, rename, duplicate, delete, restore, set the whole
  text), `sound_*` (set or remove a field by path, add, remove and move
  layers, add and remove effects), `song_*` (set or remove a field, add
  and remove tracks, add, move, resize and remove notes, place, move and
  remove patterns, set the loop) and `edit_undo`, `edit_redo`,
  `edit_history`. Names use `_` because Claude's tool names cannot hold
  a dot.
* [x] The MCP server lists one tool per command, same name and arguments
  (schemas from `schemars`); the CLI has `duck-echo commands`, `do` and
  `run`. `create` and `edit` are Undo steps too.
* [x] The Undo history is on disk in `<project>/.duck-echo/history`, so
  the Studio, the CLI and the MCP server share it. Steps say who made
  them; slider strokes join one step; 500 are kept; deleted files go to
  `.duck-echo/recycle`. Changes made by other programs become their own
  step, and Undo never overwrites them.
* [x] No change is lost: compare-before-write under a project lock, one
  retry, then a plain refusal; every file is written to a temporary file
  and renamed into place.
* [x] `Root` (the path rules) moved from the MCP server into
  `duck-echo-tools`, and refuses the `.duck-echo` folder.
* [x] Tests: every command undone and redone gives back every file
  exactly; the real CLI and the real MCP server add 40 layers each to one
  file at the same moment and none is lost; retry-then-refuse; a stale
  lock; Undo after an outside change.
* [x] The Studio's buttons build these commands (steps 5 to 9): Home,
  the sound editor and the song timeline run them as the person.

Done in Phase 2 step 10 (a person and an agent together):

* [x] The Studio notices an AI assistant's change to the open sound or
  song (it looks twice a second), and a note says so for three seconds,
  with Undo right there: "AI assistant: Set layers[0].envelope.decay to
  0.5 in coin.toml" (`studio/crates/app/src/together.rs`).
* [x] A change made by a program that is not Duck Echo (a text editor, a
  sync tool) is recorded as its own step, "Changed outside Duck Echo",
  when the Studio sees it (`Project::notice_outside`), noted the same
  way, and undoable.
* [x] History lists every step with "You", "AI assistant" or "Outside
  Duck Echo", in the sound editor and now in the song timeline too.
* [x] Settings > Connect an AI assistant: the lines for Claude Desktop's
  config (the MCP server next to the Studio on Windows, the AppImage with
  `mcp` on Linux, `--root` set to the sounds folder), a Copy button and
  the steps (`studio/crates/app/src/connect.rs`).
* [x] Playtest 3 (`docs/playtest-3.md`): the real MCP server and the real
  Studio code on one sound and one song; scripted in
  `studio/crates/app/tests/together.rs`, so CI plays it on Windows and
  Linux.
* [x] Found in the playtest and fixed: typing saved over an assistant's
  change made meanwhile (now **Keep mine** or **Use theirs**); a new step
  after an Undo was not noticed (the first fix used number, time and
  title together).

#### Stabilization stage 1, task 1 — shared Undo

* [x] Reproduced the failure on the CLI. After an assistant changed
  pitch, its unguarded Undo removed the person's newer volume change,
  even when the volume change was in a different file.
* [x] Return the edit's own `revision` and check `expected_revision`
  under the project lock in `duck-echo-tools`. A stale request leaves
  the files and both history stacks intact. Ctrl+Z, `edit_undo {}` and
  Redo keep their global behavior. Old steps work without migration.
* [x] Bind sound and song notification buttons to the displayed edit.
  Keep unsaved drafts and check the starting text again on a save
  retry. Keep the existing Keep mine and Use theirs choices.
* [x] Protect suspended writers with an OS file lock. Previously the
  ten-second timeout could let a second writer take over a live save.
* [x] Test real CLI and MCP writers, Studio clicks, reused numbers,
  slider updates, no-ops, restarts, older histories and outside edits.
  See [Commands and the shared Undo history](ARCHITECTURE.md#commands-and-the-shared-undo-history).

#### Stabilization stage 1, task 2 — crash recovery and transactional history

* [x] Reproduce all six independent review cases. Four failures covered
  stale Redo, failed Undo, a partial pair save and a net-zero drag.
* [x] Commit each edit, Undo or Redo together with its history changes,
  trimming and recycle entry. Recover under the existing OS writer lock.
  Preserve exact legacy bytes and Task 1 revision checks.
* [x] Refuse recovery over unexpected edits or damaged records. Keep
  Studio drafts when storage is unavailable and offer a retry.
* [x] Exercise child process exits and injected I/O failures during
  edits, deletion, Undo, Redo and repair. Test real Linux permissions,
  concurrent openers and CLI, MCP and Studio paths.
* [ ] Run the [Windows 11 checks](HISTORY_RECOVERY.md#windows-11-checks)
  on NTFS, including the real Windows sharing tests. Follow up with
  controlled disk exhaustion and restart tests on a disposable volume.

#### Stabilization stage 1, task 3 — performance and Studio responsiveness

* [x] Measure direct storage calls and MCP requests on Linux, including
  0, 1, 50 and 500 pending Redos, large songs and a delayed writer.
* [x] Move interactive project operations to a bounded, ordered worker.
  Preserve draft conflicts, pending Undo guards, final slider values,
  interrupted recovery and deterministic audio.
* [x] Group Unix directory syncs before commit, avoid redundant reads
  and copies, index TOML positions and recover verified version 2 stages.
  Read Task 2 journals and legacy History without migration.
* [x] Exercise real Studio frames during a held project lock with live
  mixing, a concurrent agent, continuous sliders and Home refreshes.
* [ ] Run [native Windows 11 verification](PERFORMANCE.md) on the locked
  full build. Profile long-tail delays, NTFS file sharing, OneDrive and
  physical playback. Keep disk exhaustion and machine restart tests on
  a disposable volume.

#### Stabilization stage 1, task 3.1 — rapid timeline edits

* [x] Reproduce two quick volume releases in full Studio and in the
  pointer-driven egui harness with a delayed project writer.
* [x] Chain only verified local results. Test independent tracks, notes,
  failed writes, outside changes, track movement, queue bounds, guarded
  Undo, Home and window close. Preserve rejected inputs for manual retry.
* [x] Repeat the alternating Linux MCP measurements. The Studio change
  leaves the shared storage format and command protocol unchanged.
* [ ] Repeat the [rapid timeline checks](PERFORMANCE.md#rapid-timeline-checks)
  on Windows with locked dependencies and physical playback.

#### Stabilization stage 1, task 3.2 — held track volume

* [x] Reproduce the wrong-track and competing-volume writes in full
  Studio with a held pointer and a real watcher refresh.
* [x] Cancel stale drags, retain the original track and value for retry,
  and preserve verified local replies. Cover direct file changes, track
  changes, tempo, release timing, a stationary press and fresh input.
* [ ] Repeat the [held volume checks](PERFORMANCE.md#held-volume-checks)
  in native Windows Studio on a disposable project.

#### Stabilization stage 1, task 4 — agent workflow efficiency

* [x] Measure release CLI and MCP workflows separately from discovery.
  Record transport and visible text sizes, calls and follow-up reads.
* [x] Add opt-in [short replies](ANALYSIS.md#short-replies-for-agents)
  for analyze, render and compare. Preserve errors, explicit detail,
  warnings, full defaults, file formats and guarded Undo.
* [ ] Repeat on Windows with the target MCP client. Check whether it
  exposes text, structured data or both before estimating model costs.

Lessons for the next builder (step 10):

* **Step numbers come back after an Undo.** The next new step takes the
  undone step's number. Anything that remembers "the steps I have seen"
  should remember the revision. A later save during a slider drag
  changes that revision even though the step number stays the same.
* **Whole-text saves need the original text.** Pass it to
  `file_set_text` as `expected_text` so the check covers a concurrent
  save while the command is waiting for the lock.
* **A new window settles over its first frames.** egui sizes and centres
  a window over a few frames; a test (or a very quick person) clicking
  at once can miss. The tests let it settle for half a second.
* **Test with the real other program.** The playtest found both bugs
  only because the MCP server ran as its own process on the same folder.

### Phase 2 is done

The Studio: install on Windows (setup) or Linux (AppImage), Home with
your sounds and the gallery, the sound editor (text, sliders from the
schema, live sound, Export WAV), the song timeline (look, play, edit),
one Undo history shared with AI assistants, and Connect an AI
assistant. Every change is a named command that agents have too.

Lessons for Phase 3, from the whole of Phase 2:

* **Build the shared layer first.** The command layer (step 1) made
  every later screen small: each button is a command, Undo and agent
  access came free.
* **Every screen gets a screen test that walks its checklist**, with the
  mouse where it can, and pictures in CI. Most bugs of Phase 2 were found
  there, not by hand.
* **egui is quick to build with, but check what it does by itself**:
  rounding slider values, selectable labels, triple clicks, settling
  windows. Each cost an hour once.
* **What you hear must be the file.** Every preview, slider and song
  edit plays the render the file makes; tests compare samples. Keep that
  rule when the game engine plays these files.

Lessons for the next builder:

* **Retry the second time while holding the lock.** The first version
  retried without the lock, and the concurrency test showed two Duck Echo
  programs refusing each other's changes under load. Working the change
  out again under the lock means only a program that is not Duck Echo can
  make a change fail.
* **A test cannot run cargo.** Cargo holds its build lock while tests
  run, so a nested `cargo build` waits forever. The concurrency test
  needs the `duck-echo` binary from another package; it checks the binary
  is newer than every source file and otherwise says to run
  `cargo test --workspace`. An old binary once made this test fail with
  code that was already fixed.
* **Close a child's stdin to end it.** A closure that writes to a child
  only borrows its stdin; dropping the closure does not close the pipe,
  and `wait()` then hangs.
* **Commands rewrite a file from its data, so `#` comments go** (as the
  `edit` tool always did). `file_set_text` and `file_copy_from` keep the
  text. Step 6 added `toml_edit`, so comments now stay on every edit.
* **Errors keep the field path but drop line numbers** when the text was
  made by a command, since nobody has seen those lines.

Phase 2 step 2 (the four playtest-2 items, listed under task 10 above)
is done. Lessons for the next builder:

* **The renderer stops a fading tail at -60 dBFS**, so "near silence" for
  the click check had to be above that: -50 dBFS. At -60 dBFS half the
  presets read as clicks that nobody can hear.
* **A click test needs a cut at the top of a wave.** A 220 Hz tone cut
  at exactly 0.1 s ends on a zero crossing and is clean; the test cuts a
  quarter wave later. A square wave or loud noise never reads as a
  click, because its own steps are as big as the cut: that is the rule
  the design chose, and `ANALYSIS.md` says so.
* **A loop's `ending` is not its click check.** Its last sample leads
  into its first, so `loop_seam` decides, and a loop's summary never says
  "ENDS WITH A CLICK". The `ending` field stays, measured truthfully.
* **One spec file, two pages.** `get_guide` splits `RECIPE_SPEC.md` at
  its "Songs" heading, and a test checks the two parts add up to the
  whole file, so nothing is lost or doubled when the spec grows.
* **Changing summary words means changing the guide.** The guide said
  to check "the summary's brightness word" for a song; songs no longer
  have one, so it now says `spectral_centroid_hz`.

## Phase 3: link with Duck Forge

### Film fixes: what "Pick a Door: Blocks" taught us [done]

Making the sound for "Pick a Door: Blocks", a 58.6 s horror film made with
Duck Forge, showed seven gaps. Each is a named command or a recipe field,
so the CLI, the MCP server and the Studio all have it, and each has tests
in `crates/duck-echo-tools/tests/film_fixes.rs`.

1. **A layer longer than 30 s was cut at 30 s without a word.** Layers
   now run to the 60 s limit; one that would run past it is an error at
   `layers[n].envelope` with the length and a shorter `hold`.
2. **Mix check** (`mix_check`, `duck-echo mix cues.json`): Duck Forge's
   `log.json` as it is, or a plain list in seconds; every moment over full
   volume with the sounds behind it and volumes that fix it; short-term
   loudness each second and per section; buried cues (15 dB under the
   rest) with the volume that lifts them; a picture with a marker and a
   name for each cue; the mix itself as a WAV. Studio: Home > Check >
   Check a mix from a cue list.
3. **Facts beside every WAV** (`<name>.wav.json`, and `asset` in
   `render --json`): length, loudness, peak, leading silence,
   `hit_seconds`, loops, seed, `recipe_hash`. The Studio's Export writes
   it too.
4. **Sound sets** (`set_check`, `duck-echo set-check`): a folder or a set
   file (`schema/set.schema.json`); a table (CSV), a contact sheet (PNG,
   problems in red) and a loudness report per tag with the fix in words.
   Studio: Home > Check > Check all my sounds.
5. **Audio-rate LFO**: volume and the new `pitch` target up to 2000 Hz
   (cutoff and duty stay at 50). Rates up to 50 use the old math, so every
   pinned render is byte-identical.
6. **How it feels**: `roughness`, `sharpness`, `boom`, `movement` and
   `feel` in `analyze`, the words in its summary, and `expect` in a recipe
   (`expect = { roughness = "high", loudness_lufs = [-20, -16] }`) with a
   pass or fail line for each.
7. **Random ranges** (task 5 below) and `sound_variants`: N numbered
   variants with their facts and a `.variants.json` list for Duck Forge to
   pick from at random. Studio: the sound's ... > Export 8 variants.

What the next builder needs to know:

* Ranges ride on the structure walker: a `{ min, max }` table where the
  schema takes a decimal number is recorded on `Recipe::ranges` and
  decoded as its `min`; `structure::check_against` (set files, cue lists)
  keeps them off. Validation checks two corners, all-min and all-max, so a
  rule that joins two ranged fields can still fail at a mixed corner (a
  long ranged attack with a short ranged decay). No such rule bites today;
  check all four corners if one is added.
* The song schema shares its `Master` and `Effect` types with the
  instruments inside it, so it shows the range form on a song's own
  `master` too, where the loader refuses it. Splitting those types would
  make the schema exact.
* The Duck Forge log is read exactly as described when the film was made;
  any other field is an error with its path. When Duck Forge writes more
  (a total frame count, a bus), add it to `mix::ForgeLog` rather than
  loosening the check.
* The mix check holds the whole mix in memory (f32 sides plus f64
  K-weighted copies: about 11 MB a second of mix). It is capped at 600 s;
  a feature film would need it to work in pieces.
* The rest of the mix under a cue is the K-weighted mix minus the cue's
  own K-weighted sound, exact because K-weighting is linear
  (`analyze::k_weighted`). Keep it that way rather than mixing twice.
* The board's font (`analyze::board`) has capital letters only; small
  letters are drawn as capitals. The sound pictures keep their own font,
  so they did not change.
* The Studio shows a ranged field in words ("random, 0.3 to 0.9") instead
  of a slider; ranges are edited in the text. A slider for each end is
  the obvious next step.
* `list_files` now tells `asset_facts`, `variant_list`, `sound_set` and
  `report` files apart from recipes, which keeps them off the Studio's
  Home screen. Any new file Duck Echo writes beside sounds needs a kind.

### 13. Save into a game, with live reload [done: Phase 3 steps 1 to 9]

This section was out of date (it was written before Duck Forge changed,
and before the film fixes). Corrected after reading Duck Forge's `main`
(`src/sound.rs`, `src/engine.rs`, `src/files.rs`, `docs/decisions.md`,
`studio/`):

* **Already done in Duck Echo:** random ranges (task 5 below) and
  `sound_variants` (`<name>_1..N.wav` plus `<name>.variants.json`); a
  facts file beside every WAV (`<name>.wav.json`: length, loudness,
  `hit_seconds`, `loops`, `seed`, `recipe_hash`); `mix_check` reads a cue
  list in Duck Forge's `log.json` form (but see "Found" below).
* **Already done in Duck Forge** (so they are no longer Duck Echo's to
  ask for): stereo WAVs play as stereo (the old "known gap, folded to
  mono" is fixed); volume and pan for each play (`play_with`,
  `play_loop`, `set_loop_volume`); windowed-sinc resampling for WAVs at
  other rates.
* **Still missing:**
  * WAV files are not watched. Only the text files read through
    `files.rs` are, with the game's `reload` hook, and recordings keep
    their text so replays match.
  * No compressed format for long music. Decided: sound effects stay
    WAV; music is OGG Vorbis, streamed while it plays, loops seamless.
  * Duck Forge does not read `.variants.json` or `.wav.json`.
  * No way to pick a Duck Echo sound in Duck Forge Studio, or to open
    one in Duck Echo.
* **Found while reading Duck Forge** (Duck Echo bugs, fixed in step 1
  of the design, along with two more the real log showed: frames start at
  1, and a loop's volume changes in steps): `mix_check` refuses a real `log.json`, because the log has
  many more top-level fields than the cue list and its synthesizer
  sounds have no `file`; it reads sound files from the log's folder,
  where Duck Forge names them from the folder the game ran in; and it
  pans with equal power where Duck Forge turns one side down. A comment
  in `variants.rs` says Duck Forge avoids repeating a variant; it does
  not read the list yet.
* The plan, in nine steps across both repositories, with the measured
  OGG sizes and the open questions: `docs/phase3-design.md`.
* Done: step 1 (`mix_check` reads a real `log.json`), step 2 (Duck Echo
  writes and checks OGG music), step 3 (`game_send` and `game_list`,
  `duck-echo send`), step 4 (Send to game in the Studio, the Duck Forge
  folder in Settings, `DuckEchoStudio --open`). In Duck Forge: step 5
  (WAVs watched and swapped, replays exact through `out/sound-store`),
  step 6 (OGG music streamed with `lewton`, the same samples in a window
  and headless, on Linux and Windows), step 7 (`SoundSet`, `play_landing`,
  facts and their warnings), step 8 (the Inspector lists Duck Echo's
  sounds and opens their recipes). Step 9: Duck Craft uses sent sounds
  end to end, the guide's "Send to a game" chapter, and playtest 4.
* Accept: a Duck Forge game hears a sound change within a second of
  sending it from Duck Echo; sending again with no change writes nothing;
  the recipe and its hash are recorded with the asset; replays stay the
  same; music is OGG and loops with no click.

### 5. Random ranges (moved here from Phase 0) [done: film fixes]

Done as written, with one change: each field picks from its own stream
(the seed mixed with the field's path) rather than one stream in field
order, so adding a range never changes another field's value. Songs take
ranges inside their own instruments, picked note by note.

* Any number in a recipe may be written as `{ min = x, max = y }`;
  `prepare` picks the value from the seed (its own stream, in field
  order). With Duck Forge, a game can ask for a fresh variant each time a
  sound plays.
* Validation applies the field's range to both ends and requires
  `min <= max`.
* Accept: a ranged field stays within bounds across 100 seeds; `variation`
  and ranges work together; errors point at paths like
  `layers[0].volume.max`.

### Phase 3 is done

Duck Echo sends a sound (WAV), a song (OGG) or a set of variants into a
Duck Forge game by name (`game_send`, the Studio's Send to game, `duck-echo
send`), and sending with no change writes nothing. Duck Forge hears the
change within a second, streams OGG music with an exact loop, plays
variants from its seed and lands hits on their frame, and replays sound
the same. `mix_check` checks a game's real headless log. The guide's
"Send to a game" chapter teaches it, and playtest 4
(`playtest/playtest-4/`) did all of it with only the guide: three sounds
sent, the game run, its mix clean, one near-buried step found and fixed.

Lessons from the whole of Phase 3:

* **Design across two repositories, and mark each part with its
  repository.** `docs/phase3-design.md` said which steps were Duck Echo's
  and which Duck Forge's, and the facts file was the one contract between
  them. Nothing had to be redone when the second repository was built.
* **"Unchanged" must be decided from the game's own files**, never from
  this computer's encoder: the OGG bytes differ between Windows and Linux.
  The facts file keeps the recipe's hash and the sound file's SHA-256.
* **A decoder's maths can differ between computers.** `lewton` built its
  tables with the system's `sin` and `cos`, so Windows decoded different
  samples. Duck Forge vendors it with its own fixed maths. Any new
  dependency on the audio path needs a Linux-and-Windows hash test.
* **Decoders give extra frames at the end**, so a loop is trimmed to the
  length written in the file (`DUCKECHO_FRAMES`), or it has a gap.
* **One piece of code fed by two callers** (the window's decoder thread
  and the headless mixer) is how the window and the test give the same
  samples.
* **Paths that cross from one program to the other are plain names
  only.** A game is a name, never a path; a log's sound files are read
  only from plain paths inside the Duck Forge folder.
* **Writing the guide's chapter found a real gap** (`mix_check` could not
  read a game's sounds when Duck Forge sits outside the project). Write
  the chapter, then make its test run it.
* **`cargo fmt` formats vendored code** unless it has a `rustfmt.toml`
  with `disable_all_formatting`.

From playtest 4 (fixed, see `playtest/playtest-4/REVIEW.md`): `game_list`
gives a song's `tempo`, `beats_per_bar` and `bars`; a looping song's tracks
are judged by their join; clearer errors for a file given as `recipe` and
for `example:` outside `create`; "pass per_track to describe each". Still
to do, for whoever next touches `mix_check` and `game_send`:

* `mix_check`: a "nearly buried" list (within 3 dB of the line); a loop's
  highest volume, not its first; a reason when a loop is never heard.
* `game_send`: warn when a new theme's shape differs from a theme the
  game already has.
* One argument name for "the file" across tools (`path`, `file` and
  `cues` today), with the old names still accepted.

## Phase 4: Duck Ear [done, but step 7 (ratings) put off]

What Phase 4 should start with (from playtest 4: the agent made a whole
tune, sent it and checked the mix by numbers alone, and said that nobody
could tell whether it sounded good): write `docs/phase4-design.md` first,
as for Phase 3, then build task 14 in this order. The protocol and the
stub `duck-ear`, with the missing-program, timeout and broken-line tests,
come before any model. Then the `ear` section in `analyze`, and only then
real listening models.

### 14. Duck Ear bridge (`duck-echo-ear`) [done: steps 1 to 6 and 8 of docs/phase4-design.md; step 7, ratings, put off to Later]

* The JSON Lines protocol from `ARCHITECTURE.md`, with a stub Python
  `duck-ear` that answers `hello` and `describe` with fixed text, so the
  Rust side and the "Ear not installed" path can be tested without models.
  Then real listening models behind the same protocol.
* `analyze --ear` and the MCP `analyze` tool add an `ear` section when the
  Ear is available, and `ear: {available: false}` otherwise.
* Accept: tests for handshake, timeout, missing program and a broken line;
  the app never waits on the Ear longer than a set timeout.
* The plan, in eight steps: `docs/phase4-design.md` section 9.
* [x] **Step 1: the bridge and the stub.** `crates/duck-echo-ear` (the
  protocol, the timeout table, three threads, stopping the Ear with every
  program it started: a process group on Linux, a job object on Windows),
  `ear/stub/duck_ear_stub.py`, and `fake-ear`, a test program that breaks
  the protocol in 15 ways. 30 tests; CI runs them on Linux and Windows,
  with Python required, and again on Linux with no network.
* [x] **Step 2: what agents get, with the stub.** `analyze` with `ear: true`
  (`--ear` on the command line) adds an `ear` section and checks
  `expect.sounds_like`; `listen` and `ear_status` (commands, so the MCP
  server and `duck-echo do` have them; `duck-echo listen` and `duck-echo
  ear status` too); songs have `expect`; the MCP server keeps one Ear
  (`--ear-program`), stopped after 10 minutes with no question, and the Ear lets
  go of its describe model after 2 (Duck Echo sends `load` before every
  describe question); the sounds heard are deleted at once; the answer
  cache gives the same question the identical answer without starting
  the Ear. The chime example has a `sounds_like` line.

Lessons from step 2:

* **A cached answer must be found without starting the Ear**, or the
  cache saves nothing. The key needs the models' revisions, which only the
  Ear knows; so the last `hello` was kept beside the answers with its
  program's size and time. (Step 3 undid this: see its lessons.)
* **Keep the Ear's own time, not the wall clock, in an answer** (`seconds`
  is the sum of the Ear's own times): then a cached answer is identical
  to the first, apart from `cached`.
* **A line that was not checked is `pass: null`, never `false`.**
  `ExpectLine::pass` became `Option<bool>`; the summary names the line
  instead ("expect: sounds_like not checked", or "expect: all 2 met
  (sounds_like not checked)").
* **One flag, two meanings, is a trap**: `analyze --ear` asks the Ear, so
  the program is named `--ear-program` everywhere (the MCP server,
  `listen`, `ear status`). Step 2 first spelled it three ways; the
  server's old `--ear PROGRAM` (and `--ear PROGRAM` on `listen` and `ear
  status`) still work, with a note on stderr naming the new spelling.
* **The build folder fills the disk.** A full workspace test with the
  incremental cache grew `target/` past the session's space;
  `CARGO_INCREMENTAL=0` and removing `target/debug/incremental` fixed it.
* [x] **Step 3: the real Ear, part 1: the score model.** `ear/duck_ear/`,
  a Python package (numpy, ONNX Runtime, tokenizers; no PyTorch): reading
  WAVs, resampling and the mel spectrogram in numpy, the score model, the
  word list (about 100 words), "scores you can read", and a guard that
  refuses the network. `ear/convert/convert_clap.py` converts CLAP2-S and
  LAION-CLAP to ONNX and checks them against the originals (closeness
  0.999999 and 0.999664 on 43 sounds; 1.0 on texts). `ear/testset/`
  (41 sounds) and `duck-echo ear check`, which measures a model and
  suggests its yes and no lines. Both measured; **LAION-CLAP chosen**
  (pairs 98% against 88%, the rest level); lines yes from 0.662, no
  below 0.338. Results and weak spots: `docs/ear-check.md`. The Ear's
  Python tests run in CI on Linux and Windows, and with no network.

Lessons from step 3:

* **Measure, don't trust the leaderboard.** The design guessed CLAP2-S
  from its authors' numbers; on Duck Echo's sounds LAION-CLAP told pairs
  apart far better. Keep both in the converter, so the next model can be
  measured the same way.
* **Raw closeness is not a score.** A softmax over the word list gave
  0.00 for everything, and both models put "music" close to every sound,
  silence too. A z-score against Duck Echo's own sounds (the presets and
  examples, saved with the model) made `match` readable; silence is
  caught before the model (peak below -60 dBFS).
* **Never reuse a remembered `hello`.** Step 2 kept the last hello so a
  cached answer could be found without starting the Ear. When the same
  program was pointed at another model folder, it gave the other model's
  cached answers. Now Duck Echo always greets the Ear first (it starts in
  about a second; the models load only when needed), and the Ear's
  revision includes its word list and a hash of its calibration. A test
  changes the stub's model under the same program and checks the cache
  misses.
* **Exporting to ONNX can change the model you still hold.** Checking
  LAION-CLAP against the model that had just been traced gave closeness
  0.28; loading a fresh original for the check gave 0.9997. Check
  against a clean copy.
* **The exporter drops inputs a graph does not use**, and freezes shapes
  it traces. CLAP2's position codes (RoPE) became an input, so any length
  works; the Ear feeds a graph only the inputs it has.
* **Downloads**: Hugging Face's newer download service was blocked here;
  `HF_HUB_DISABLE_XET=1` uses the plain one. PyTorch's CPU wheels and
  torchvision must come from the same index, or torchvision fails to load.
* **Tune the lines on one set, say so.** The lines were chosen on the
  test set they are measured on; `docs/ear-check.md` says that, and a
  leave-one-out check gave the same kind-of-sound score.
* [x] **Step 4: the real Ear, part 2: the describe model.** `duck-ear`
  starts and stops `llama-server` (`ear/duck_ear/describe.py`): this PC
  only, evidence first in two turns, temperature 0 and seed 42, the
  graphics card let go after 2 minutes, a fall back to the CPU. Three
  sizes (`catalog.py`): Small (scores only), Full (Qwen2.5-Omni-7B),
  Large (Qwen3-Omni-30B-A3B, offered only with a graphics card of 16 GB
  or more); `ear/tools/get_describe_model.py` downloads one for a
  person. `duck-echo ear check --part describe` measures a describe
  model. **Measured on the CPU, no describe model passed** (yes on true
  texts: Qwen2.5-Omni-7B 45%, Gemma 4 E4B 34%, Gemma 4 E2B 13%; the bar
  is 80%), so **the Ear ships with scores only**, as agreed.
  `closest` is now left out of answers unless asked for.
  * [ ] Still open: every time on a graphics card, and Large
    altogether (it was downloaded and its SHA-256 matches, but the
    build machine's 15 GB of memory could not load its 19.9 GB). One
    command per size does it on the person's PC:
    `ear/tools/measure_describe_model.py full` and `... large`
    (`docs/ear-check.md`, "Measuring on a PC with a graphics card"). Step 4's checklist runs `ear check` with Full and Large
    on a PC with a big card; its two `ear-check.md` files go into
    `docs/ear-check.md` and decide whether a describe model is offered
    to big cards.

Lessons from step 4:

* **Ask what is heard before asking the question.** Asked "does this
  sound like a coin?" straight away, a model heard a coin in an
  explosion. Two turns (first "What do you hear?", then the question)
  stopped that. Even one word about the sound's maker ("made with a
  synthesizer") changed what the model heard, so the first question says
  nothing.
* **These models say no, not yes.** The research warned of yes-sayers;
  with evidence first, all three were no-sayers on our short synthesizer
  sounds. Count yes on true texts and no on wrong texts apart, always.
* **A model can fail its bar and still help.** With Qwen2.5-Omni-7B
  beside the score model, the verdict never said yes to a wrong text
  (the score alone did 13 times of 137), at the cost of most true
  yeses. `docs/ear-check.md` has that table; it is the case for offering
  Full as an extra check, if someone wants to make it.
* **"No yes to silence" is too weak a test.** Every model passed it, and
  every model described a sound in pure silence ("a high-pitched
  electronic tone", "a low hum"). The Ear's own silence guard stays, and
  the next test set should ask for a yes to "silence".
* **Keep what the model worked out for a sound.** Qwen2.5-Omni-7B pads
  every sound to 30 seconds: 32 s on 4 CPU cores to hear a coin.
  `llama-server` keeps that (`cache_prompt`), so the next question about
  the same sound takes 8 s. The answers stayed the same words, run after
  run, with it on.
* **A forced answer shape makes some models think.** Gemma 4 thought for
  hundreds of words before a JSON answer, even with thinking switched
  off, and ran out of words. A model's settings can say `plain_answers`;
  the Ear then reads "Yes, ..." itself.
* **Name the graphics card.** By default `llama-server` spreads a model
  over every device it finds, a processor's built-in graphics too. The
  Ear passes `--device` with one card, and does not count graphics that
  share the PC's memory as a card.
* **The design's first choice for Small could not run in the Ear.**
  MiDashengLM-0.6B's GGUF needs its makers' own fork of llama.cpp. Asked
  with PyTorch instead, it turned out to write captions (good for music,
  a lottery for sound effects) and not to answer yes or no at all. Check
  that a model runs in the chosen program, and does the job asked of it,
  before planning around it.
* **Say "I could not check" instead of "it cannot".** The first report
  said llama.cpp cannot run MiDashengLM, from a search of one source
  tree; the model's own page named the fork. Look at the model's page
  before writing that something is impossible.
* **A test that copies a program and runs it can meet "Text file
  busy".** Linux will not run a file that any program holds open for
  writing, and another test's child, started in that moment, holds it.
  The bridge's "folder with spaces and accents" test failed once in CI
  that way; it now waits and tries again.
* **Measure where the hardware is.** A describe model takes an hour on
  the build machine's CPU and minutes on a graphics card, and Large does
  not fit the build machine at all. `ear/tools/measure_describe_model.py`
  makes the measurement one command on the person's PC, and writes the
  two files to send back; `--quick` (10 sounds) shows it works first.
* **A killed Ear leaves `llama-server` behind** unless its whole process
  group (Linux) or job (Windows) is stopped, as Duck Echo does. Tests
  must stop the Ear politely (close its stdin), or they leave pretend
  servers running.
* **GitHub was blocked on the build machine.** `llama-server` was built
  from the llama.cpp source inside the `llama-cpp-python` package on
  PyPI (commit `a956a85`). People will use llama.cpp's own release
  builds, which were not tried here.
* [x] **Step 5: installing the Ear.** `duck-echo ear install`, `ear
  update`, `ear remove` and the Studio's Settings > Duck Ear install the
  Ear with scores only: uv from PyPI, the Ear's own code built into Duck
  Echo, a private Python and the locked packages with `uv sync --frozen`,
  the score model from a Duck Echo release (checked against its
  `SHA256SUMS`), a self-test, then `ear.json`. Downloads use the
  system's `curl`, carry on where they stopped, and are refused if their
  SHA-256 is wrong. On a PC with a graphics card of 16 GB or more,
  Settings offers **"Try a bigger model (Large, 19.9 GB)"** (`duck-echo
  ear try large`): after asking it downloads llama.cpp and the model,
  runs the full describe check, shows the results and saves
  `ear-check.json` and `ear-check.md`; it never switches the Ear, and
  only a model that reached every bar is offered for use. The workflow
  `Ear` installs it all for real on Windows and Linux and publishes the
  score model.
  * [x] **The score model is published** as the release `ear-score-v1`
    (by the `Ear` workflow, run with "Publish the score model"; 21
    November 2026). Its six files and `SHA256SUMS` match the manifest
    (783.7 MB; the manifest says about 784 MB), each file's SHA-256 in
    `SHA256SUMS` is the one GitHub lists, and `duck-echo ear install`
    into an empty folder, with nothing pointed elsewhere, installs the
    Ear from it, private Python and all. The workflow's job "Install from
    the published release" does the same on clean Windows and Linux
    machines. (`model.json` and `reference.npy` differ from an earlier
    conversion's by a few bits of the reference sounds' numbers; the two
    ONNX models, the tokenizer and the filters are byte for byte the
    same. An install trusts the release's own `SHA256SUMS`.)

Lessons from step 5:

* **Build the Ear's code into Duck Echo.** No download, no build step,
  no launcher to make: the files are written into the Ear's folder and
  run by its own Python, and "update" is "install again". `uv sync
  --frozen --no-install-project` then installs only locked packages,
  each checked by its hash.
* **uv is on PyPI.** Its wheel is a zip file with the program inside,
  with a SHA-256 in PyPI's own list: no need for GitHub to get it.
* **A release cannot be pinned before it exists.** The score model is
  made by a workflow, so its hashes are in the release's `SHA256SUMS`,
  not in the manifest: the same trust as the Studio's own update.
* **Offer by the hardware, before downloading anything.** The graphics
  card's memory is read from the registry (Windows) or `nvidia-smi` and
  the kernel (Linux), so "Try a bigger model" can be shown or hidden
  without llama.cpp. Once llama.cpp is there, its own list of devices is
  checked before the 19.9 GB download.
* **Trying is not choosing.** The try keeps its results beside the model
  and writes nothing the Ear reads; only `use_model` does, and it refuses
  a model that did not pass on this PC, or was only asked the quick set.
* **Which bars count for "passed".** A describe model must reach its own
  bars (yes on true texts, no on wrong texts, silence, noise, the same
  words twice). The verdict's measures are shown but do not count: they
  also depend on the score model, which says yes to 77% of true texts by
  itself.
* **Test the installer where the systems are.** GitHub was blocked on
  the build machine, so the private Python (which uv fetches from
  GitHub) and llama.cpp's real release list could not be tried there.
  The `Ear` workflow does the whole install, a try and a removal on
  GitHub's Windows and Linux machines.
* **The newest release is not always the newest build.** The first run
  of that workflow failed on both systems: llama.cpp's newest release,
  `v1.0.0`, holds no programs, only a note naming the nightly build it
  was made from. The Ear now reads the newest ten releases and takes the
  first one that holds a file for this PC.
* **A size in a test is one system's size.** "About 912 MB" is Linux's
  download; uv's file for Windows is a different size, so the Studio's
  test failed there. The test now works the size out as the Studio does.
* **A shell `rm -rf *` after a `cd` is never worth it.** One was stopped
  by a safety check here; name the folder to delete, in full.
* [x] **Step 6: the rest of the Studio's Settings > Duck Ear.** Test
  (the coin and the Duck Craft night song, heard afresh, with each
  answer and its time), Use: Automatic or CPU only (kept in the Ear's
  folder, so every Ear Duck Echo starts follows it), Clear kept answers,
  Repair for a broken Ear, an install that carries on after the Studio
  was closed, and the note when an AI assistant wanted to listen while
  the Ear was missing. The Studio's own Ear keeps the MCP server's two
  rules (10 minutes; 2 for a describe model). The same work is on the
  command line: `duck-echo ear test`, `ear device auto|cpu`, `ear
  clear-answers`; `ear_status` says `device_choice`.

Lessons from step 6:

* **One small file per choice, in the Ear's folder.** `device.txt`,
  `installing.json` and `wanted.json` are read by whichever Duck Echo
  starts the Ear or looks: the Studio, the MCP server, the command line.
  No program has to tell another anything.
* **"Still running" needs a heartbeat.** A stopped install and a running
  one look the same on disk; the running one writes the time into
  `installing.json` every few seconds, and 20 seconds without it means
  its program was closed.
* **Carry on by itself only what a person already said yes to.** An
  install the Studio was running when it closed carries on when it opens
  again; one stopped with Stop, or begun in a terminal, waits for a
  button. The note about an assistant never installs anything: its
  Install button asks first, with the size.
* **Tests must not touch the person's own Ear.** Only the real Studio
  (its settings come from a file) looks at the Ear's folder by itself;
  every other test's Studio leaves it alone, and the Ear's tests name a
  folder of their own.
* **A test that installs must not reach the internet.** The Studio's
  carry-on test points uv's download at a closed port on this machine
  (`install_from`), so it fails at once and the test sees how a failed
  install is shown.
* **Words in a screenshot catch what tests do not.** The first pictures
  said "It keeps 0 answers (1 MB)" and "stops after 0 minutes"; both
  are now said in words that fit.
* [ ] Step 7: ratings. **Put off** (21 November 2026), unchanged, to the
  Later list below. Nothing in Phase 4 needs it.
* [x] **Step 8: the guide, playtest 5, the roadmap.** `AGENT_GUIDE.md`
  has the chapter "Listening with the Ear" (a person installs it;
  `listen`, `analyze` with `ear: true`, `expect.sounds_like`; compare
  versions, the Ear is a compass and not a judge; what it is good and
  weak at; scores only), checked by `agent_guide.rs`, and
  `docs/ear-check.md` is the guide page `ear_check`. Playtest 5
  (`playtest/playtest-5/`): a fresh agent with the real Ear (scores only)
  improved `preset:jump`, the footstep and the missile one change at a
  time and judged two tunes' mood; 157 calls, none failed. On its own
  words the Ear went from 0.90 to 0.93 (jump), unsure 0.48 to yes 0.88
  (footstep) and unsure 0.35 to unsure 0.47 (missile). Eleven confusions
  were fixed (`playtest/playtest-5/REVIEW.md`), and `blind/` has the
  before and after pairs to listen to without knowing which is which.

Lessons from Phase 4 as a whole:

* **The Ear is a compass, not a judge.** In playtest 5 its comparisons
  were what helped: which of two versions fits a text better, and the
  gap to an opposite text. Its single answers were weak: a yes to
  opposites ("a heavy jump" and "a soft, bouncy jump" both yes), every
  mood yes on a whole song, a missile it never named. The guide teaches
  the comparison, and the numbers stay the judge.
* **The numbers caught what the Ear missed.** A change it liked put an
  octave jump into the jump's tail; the pitch track showed it, and the
  agent undid it. Keep the rule: a change stays only when the Ear and the
  numbers agree.
* **Measure on our own sounds before choosing a model.** LAION-CLAP beat
  the model the design expected to win, on Duck Echo's own test set
  (98% of pairs against 88%). And no describe model reached its bars on
  the CPU, so the Ear ships with scores only, as agreed, rather than with
  a model that says yes too easily.
* **Say what is not there.** The playtest's biggest confusion was a tool
  description promising a describe model the Ear does not have. Every
  description, summary and guide line now says what a scores-only Ear
  does and does not answer.
* **Only a person installs, and every program reads the same folder.**
  The Ear's folder holds the choices (`device.txt`), the state of an
  install (`installing.json`) and an assistant's wish (`wanted.json`),
  so the command line, the MCP server and the Studio agree without
  talking to each other; an agent can only pass the wish on.
* **Still to do on a person's PC:** Large (Qwen3-Omni-30B-A3B, 19.9 GB)
  has not been measured; it needs a graphics card of 16 GB or more (the
  person's RTX 4090, 24 GB). Settings > Duck Ear > "Try a bigger model"
  measures it and saves the two files to send. Full on a graphics card
  is unmeasured too. Ratings (step 7) wait in Later.

Lessons from step 1, for the next builder:

* **Test that a test can fail.** The "stops what it started" test was run
  once with the group kill switched off: it failed ("the child outlived
  stop()"), so it really checks it.
* **Everything the Ear starts must not hold its pipes.** If a program the
  Ear starts (later, `llama-server`) inherits the Ear's stdout or stderr,
  the bridge's readers would not see the pipes close when the Ear dies.
  The real Ear must start `llama-server` with its own stdout and stderr
  (a file or nothing), as `fake-ear child` does.
* **The workspace forbids `unsafe`**, so `duck-echo-ear` sets its own lints
  (`deny`, the same otherwise) and only `windows_job.rs` allows it. Check
  Windows code here with `rustup target add x86_64-pc-windows-gnu` and
  `cargo clippy -p duck-echo-ear --all-targets --target
  x86_64-pc-windows-gnu`: it needs no Windows linker to check.

## Phase 5 | Synthetic voices and offline providers

### 5.0 Local model management [done]

[Design and usage](phase5-design.md). The CLI and a persistent MCP server
can register, verify and switch two tiny test packages, check declared
limits, run a digest probe, observe and cancel jobs, and release a worker.
A process lock covers cooperating workers in one configured model home.
No change to Studio, Ear, the deterministic renderer or project format.
Run `python scripts/offline-model-demo.py --help` for the offline check.

### 5.0.1 Fresh model registration [component verified on Windows]

Registration publishes a synced same-directory file without replacement.
Windows no longer needs hard links. CLI and MCP share operation-specific
diagnostics. Test fresh registration on the intended Windows volume with
the full binaries before approving the next experiment. See
[storage requirements](phase5-design.md#registration-storage-requirements-501).

The independent Windows review reproduced the original denial and
verified the fix in three locations with reduced Rust hosts. Full target
application sign-off remains open.

### 5.1 First offline speech experiment [Linux CPU preview]

The optional [speech preview](speech-preview.md) uses one fixed synthetic
Kokoro blend through the shared model tool. The CLI and MCP can generate
a dry WAV outside the project. Every request verifies pinned model data,
runs an isolated CPU job and releases the worker. No changes to rendering
or playback. No production provider approval.

The owner compared the original Last Train delivery to Google Translate.
Preserve the private 5.1 take for listening only.
Verify the full locked Windows build, fresh registration, offline coverage,
worker cleanup, available memory and pacing on the target PC. Review data,
output and dependency rights before distribution. Keep project import,
GPU work and larger engines separate.

### 5.2 Directed speech scenes [Linux CPU preview]

- [x] One bounded [scene](speech-preview.md#direct-a-scene) through CLI
  and MCP with line rates, inserted pauses and two fixed style blends.
  Verify and load once per job, preserve every native segment and publish
  only a complete dry WAV. Compare the neutral and directed examples.
- [ ] Repeat both paths, interruption and release with full binaries on
  the target Windows PC. Keep the examples and private 5.1 baseline apart.
- [ ] **After Phase 5.5**, revisit naturalness with the owner. Listen for
  announcement-like pacing, emphasis and the turn after "alone". Timing
  controls and automatic word checks cannot establish emotional delivery.
  No voice replacement or realism processing in this milestone.

### 5.3 First offline song [Linux CPU preview]

- [x] [Last Train, Empty Sky](song-preview.md) uses a private CLI and MCP
  job with a fixed synth-pop arrangement, original melody and either
  a DiffSinger lead or an instrumental synth lead. Raw stereo output,
  fault tests and deadline are independent of speech. The vocal model
  has a noncommercial license. No production or distribution sign-off.
- [ ] Check the full Windows binaries, worker tree, memory, pacing and
  playback on the target PC. ACE-Step and GPU fit remain unverified.
- [x] In Phase 5.5, compare the 5.2 “Then I heard” paragraph and third
  line. Independent listeners and transcripts missed “I” in separately
  generated lines. The join preserved the native segment. Flag uncertain
  words for listening and keep the user's text intact. Distinguish added
  silence from estimated total quiet. Keep review audio private and out
  of model inputs. Defer speech realism until after 5.5.

### 5.4 Editable singer notes [Linux CPU preview]

- [x] Inspect dictionary syllables and an editable integer-tick score
  using CLI or MCP. Use the same plan for singing and the synth lead.
  Keep the existing unscored workflow. Commit aligned lead, backing
  and mix from one pass and exercise interrupted publication.
- [x] Compare the original D4 and edited G4 on “turns” in isolation.
  [Rephrase the refrain](../examples/song-preview/refrain.json) with
  two breaths and the same backing. Keep the existing bank pins.
- [ ] Verify full Windows 11 jobs, cancellation, export and playback.
  Include “laugh”, “one beat before”, “Stay till” and the final words
  “gold” and “cold” in later listening checks. Use isolated singing
  for pitch evidence. Keep realism work for a separate decision.

### 5.5 Offline preview review [Linux CPU]

- [x] [Review a completed preview](preview-review.md) on request through
  CLI or MCP. Validate the three roles and bind original timing to new
  song markers. Label external legacy plans and comparison targets.
- [x] Return bounded PCM, rest, pitch, line and optional blind speech
  evidence with listening intervals. Exercise real fresh synthetic
  takes, controlled faults, cancellation, retry and guarded Undo.
- [ ] Verify the optional real Ear score model, full Windows 11 hosts,
  hardware playback and blind listening. Check the short pronoun,
  consonants in the refrain and raw backing edge separately. Decide on
  any realism work only after the owner listens.

### 5.6 Blind speech comparison [Linux CPU]

- [x] Prepare a [blind listening set](speech-comparison.md) with the
  original control and one existing alternate blend. Vary paragraph
  versus separate sentences at fixed speed and added silence for the
  station and horror passages. Keep repeats, native files and receipts
  separate from the level-matched copies.
- [x] Recheck the same sources through CLI and MCP. Prioritize final mix
  warnings in the listening guide. Probe 10–80 ms mutes against real
  rests and percussion. Retain the threshold given a gated rhythm false
  alarm and the risk of classifying musical gaps as faults.
- [x] Record the owner's historical 5.6 picks, station D and horror C.
  Both were only decent. These are controls for later comparisons.
- [ ] Verify Windows playback, CLI, MCP and the optional real Ear scorer
  with the same recordings. Keep the original default in the meantime.

### 5.6C Voice Designer and speech direction [Linux CPU prototype]

[Voice Designer](voice-designer.md) starts from the verified 5.6
snapshot. No 5.6B results or scores were available. Treat the existing
offline Kokoro provider as provisional. Keep identity, naturalness and
acting separate.

- [x] Offer English design notes, editable blends and three matched
  auditions of the same words in Studio, CLI and MCP. Explain keyword
  and control limits. Preserve prior takes during refinement.
- [x] Save a named, versioned voice with a private recognition preview.
  Search across projects, duplicate, compare, rename, pin, upgrade and
  roll back explicitly. Keep scene direction in guarded project history.
- [x] Restore a custom synthetic speaker from pinned provider data.
  Distinguish approximate recreation, saved speaker and preview only.
  Refuse altered identity data and missing generation resources.
- [x] Reuse offline after restart with the originating project unavailable.
  Exercise Studio to MCP, MCP to Studio and CLI using new dialogue.
  Verify version isolation, directed lines, explicit pace and pauses.
  Prepare blinded reference and decoy trials in two directions per voice.
- [x] Export and inspect data-only profiles, import into a clean library,
  reuse identical revisions and handle conflicting IDs. Test interrupted
  publication and keep the historical renderer and default intact.
- [ ] Obtain 5.6B provider measurements and any actual owner feedback
  before deciding provider suitability. No comparative result is inferred.
- [ ] Collect the owner's blind continuity, naturalness and acting judgments.
  Direction currently controls timing only. No trained emotional delivery
  or word emphasis. Keep perceptual acceptance open.
- [ ] Verify Windows 11, native audio playback, restart and transfer on
  the intended PC. Keep optional CPU inference and local rights limits.

### 5.6D Private reference voices [integrated, provider validation open]

- [x] Retain the 5.6C designer and its exports. Keep Kokoro and the historical
  station D and horror C results in perspective. No confirmed 5.6B winner.
- [x] Separate local enrollment, review, playback, approval and revocation
  from scoped Studio, CLI and MCP requests. Require a project, purpose
  and current pin. Allow agent access only by explicit grant.
- [x] Add offline asset sealing, runtime inventory, one bounded VoxCPM2
  worker, progress, cancellation, private receipts and fail-closed errors.
- [x] Exercise interrupted operations, CLI and MCP parity, multiple projects,
  stale pins, revocation during generation and the Studio controls on Linux.
- [x] Supply a fixed-text, loudness-matched blind audition with separate
  scores for naturalness, identity, emotion and intelligibility. The Linux
  ZipVoice feasibility study is supplementary. Its edited contours cannot
  establish provider acting.
- [ ] Independently verify an immutable OpenBMB snapshot, seal the Windows
  installation and test the real worker offline on the intended RTX 4070.
  Measure cold and subsequent lines, memory, cancellation and restart.
- [ ] Have the owner hear the same words, neutral and both directions.
  Check letter L, voice consistency, leaked instructions, missing or invented
  words and reference leakage. Compare assistance only with an exact supplied
  transcript. Retain the default pending a decision. If identity holds and
  delivery falls short, evaluate acted speech-to-speech separately.

[Operator guide and audition protocol](reference-voice.md)

### Historical proposal | Voices from math only

This earlier proposal remains an option for synthetic voices. It no
longer defines the first milestone or limits the whole phase.


What Phase 5 should start with (from playtest 5: the agent could hear
nothing itself, and the Ear helped only by comparing two versions on
words): write `docs/phase5-design.md` first, as for Phases 3 and 4, and
start with what can be checked without ears. A voice's vowels are
formants, so the first step is a formant layer whose vowels Duck
Echo's own analysis can tell apart (formant peaks in `peaks`, a vowel
check like `note_check`), deterministic as every render, before any
phrase or "voice" words. The Ear is a second opinion only: test whether
it tells "a robot voice" from "a synth pad" on the first renders before
relying on it, and never ask it whether a voice sounds like a person.

* Formant synthesis (see "Voice (roadmap Phase 5)" in `ARCHITECTURE.md`):
  gibberish and robot voices first, invented natural voices later.
* The original math-only proposal used no speaker recordings.
* Accept for the first step: a recipe makes a short gibberish phrase with
  vowels an analysis can tell apart; every render deterministic.

## Later

* **Ratings (Phase 4's step 7, put off on 21 November 2026, unchanged).**
  The design is `docs/phase4-design.md` section 7. Nothing in Phase 4
  needs it.

  ### Step 7: your ratings, and measuring the Ear

  * Thumbs and the word on the sound and song screens; `ratings/`;
    `ratings_list`; `ear_agreement` and its line in Settings.
  * Tests: a rating's line and its stored sound; the last rating wins; the
    measure on made-up ratings gives the right counts, range and "always
    yes" line; agents have no way to write a rating.

  What you test on Windows:
  - [ ] Rate five sounds; `ratings/ratings.jsonl` has five lines and the sounds are stored.
  - [ ] Change a recipe: the thumbs are empty again.
  - [ ] "Measure" with fewer than 20 ratings says how many more are needed.

  What you test on Linux:
  - [ ] The same.

* **15. Sample layers:** `source = "sample"` with `[layers.sample]` (`path`,
  `hash`, `start`, `loop`), playback rate from the pitch curve; a missing
  or changed file is an error at `layers[n].sample.path`.
* **Video editor link:** render sounds and music to a video's timeline
  (cue points from the editor, files back at the right frames).
* A `delete` tool for the MCP server (same root rules as `create`, only
  recipes, WAVs and pictures).
* Housekeeping: add a `LICENSE` once chosen (MIT + Apache-2.0 dual was
  discussed); publish crates only after the schema has been stable for a
  phase; move the CI's `actions/checkout`, `upload-artifact` and
  `download-artifact` to their Node 24 versions (GitHub warns that the v4
  ones run on deprecated Node 20).

## Phase 0 record

What was built in Phase 0, with the choices made and the lessons for
later work. The original task texts are in the git history.

### 1. Stereo output and per-layer pan

Done. Decision worth knowing: layer effects run on the mono layer signal
*before* the pan, and only master effects run per channel. Running a
nonlinear layer effect (distortion, bitcrush) after the pan would make its
sound depend on the pan position, because the pan gain changes how hard it
is driven; linear ones (echo, reverb) give the same result either way. A
per-layer `spread` for stereo echo and reverb is still open. `analyze` now
reports `per_channel` levels and sums loudness over channels. Example:
`ricochet.toml`.

### 2. Note names for pitch

Done. Choices made: bad names use a new
`invalid_format` code rather than `unknown_variant` (a note is not an
enum), with suggestions for common slips (`H4`, missing octave, `♯`/`♭`);
note-to-Hz uses a literal semitone-ratio table and exact octave scaling,
so it is platform-independent; lower-case letters are accepted; filter
cutoffs stay Hz-only. Existing examples keep their Hz values because
rewriting them as notes would change their pinned bytes; `chime.toml`
shows note names. For the music phase: `core::note::note_number` gives
MIDI numbers, which the song timeline can reuse.

### 3. Band-limited oscillators

Done: `layers[].aliasing`, `clean` by default. Choices and numbers:

* **A 4-point B-spline BLEP, not the usual 2-point PolyBLEP.** Measured on
  a 2 kHz saw at 44.1 kHz, the worst folded tone (at 20.1 kHz, from the
  24 kHz harmonic) is -21.6 dB raw, -31.0 dB with 2-point PolyBLEP and
  -40.4 dB with the cubic B-spline correction, so only the wider one meets
  the 40 dB goal. A 2 kHz square measures -44.9 dB. The price is a softer
  top end (-3 dB at 10 kHz, -7 dB at 15 kHz). Getting both flat highs and
  40 dB would need oversampling or a long filter with delay; not worth it
  for a light, realtime-ready oscillator.
* **No memory and no delay.** The correction is worked out from the phase
  and pitch step alone (`dsp::blep_near`), so `Voice::process` stays
  allocation-free and nothing is delayed against the envelope.
* **Triangle stays raw:** it has no jumps, so it aliases far less.
* **Examples stay retro, presets go clean.** Every square and saw layer in
  `examples/recipes/` says `aliasing = "retro"`, so the examples still
  match their first renders and pin the retro path. The 14 presets with a
  square or saw layer changed sound and were re-pinned; 8 of them also
  needed a new `normalize_peak_db` to stay within 0.1 LU of their target
  (coin moved most, 0.48 LU, because clean high notes lose the folded
  tones' energy). The other 16 presets did not change.
* Tests: `clean_oscillators.rs` (spectrum, saw and square, and that the
  same measurement catches retro), plus unit tests in `dsp.rs`.

### 6. Richer analysis for agents

Done. `analyze` gained `summary`, `crest_factor_db`, `attack_seconds`,
`decay_seconds`, `spectral_centroid_hz`, `tonality` and `pitch_track`;
`compare` gives b-minus-a deltas, a cross-correlation with lag, and a
summary line. Every field and threshold is defined in `docs/ANALYSIS.md`.
Choices: `tonality` (share of power in prominent spectral peaks) was added
because a dominant frequency means nothing for noise and the summary needs
to say which it is; decay starts at the last moment at 90% so held notes
are not counted; `compare` only gives a loudness delta when both sides use
the same loudness method. The FFT lives in `duck_echo_analyze::fft` for
task 3 to reuse. Both commands accept recipes as well as WAV files. A new
`duck-echo-tools` crate holds operations shared with the MCP server.
Known limits, worth knowing when writing the agent guide: `attack_seconds`
measures time to the loudest moment, so a sound whose second layer is
loudest reads as a slow attack (powerup); naive square and saw waves read
"very bright".

### 7. Presets and `variations`

Done. 30 presets in `presets/` across seven categories (the six planned
plus `movement`), compiled into the tools crate so the CLI and MCP server
find them anywhere. Choices: tags live in the recipe as new metadata
fields `description` and `tags` rather than in comments or an index, so
JSON tool calls see them; presets are levelled to per-category loudness
targets (R10) and trimmed; `preset:NAME` works wherever a recipe path does. Every preset's
render is pinned like the examples. `variations` reports `seeds_matter:
false` with a note when nothing depends on the seed, instead of writing
identical files. Conventions and how to add a preset: `presets/README.md`.
Note: presets were first peak-normalized to -3 dBFS, which left their
loudness from -4 to -17.5 LUFS; R10 re-levelled them by loudness per
category.

### 8. Cross-platform determinism in CI

Done. `.github/workflows/ci.yml` runs on every push: on Linux and Windows
it runs clippy (warnings are errors) and every test (and `cargo fmt` on
Linux), then renders every example and preset with a release build
(`scripts/render-fingerprints.sh`) and uploads the SHA-256 of each WAV; a
last job compares the two lists. The guarantees are written down in
`ARCHITECTURE.md`, "What is guaranteed to match".

First run (run 1, commit 610bc5b): all tests passed on both, and the
Linux and Windows lists (40 files each: 10 example files, 30 presets) were
identical, so no fix in `synth::math` was needed. Windows also passed the
golden tests, which compare unoptimized renders with fingerprints made by
a release build on Linux.

Choices: macOS was left out (the plan said Linux and Windows); add it as
a third matrix entry when needed. `.gitattributes` keeps LF line endings on
Windows checkouts, and the MCP server shows paths with `/` on every
platform, so the same tests pass on both. Lesson: keep the render path to
`+ - * /`, `sqrt`, `floor` and bit tricks (see `synth::math`); one call to
the platform's `sin` or `powf` there would break this check.

### 9. MCP server crate (`duck-echo-mcp`)

Done: ten tools over stdio, documented in `ARCHITECTURE.md`, with setup for
Claude Code and Claude Desktop in the README. Choices that differ from the
plan below:

* **No SDK.** The stdio protocol layer is written directly on `serde_json`
  instead of the official Rust MCP SDK, which is async and would add tokio
  and a large dependency tree. Only `protocol.rs` would change to adopt the
  SDK later, for example to add resources or HTTP transport.
* **`get_preset` added**, and `list_presets` returns metadata only, so a
  listing stays small.
* **`--root`** confines all file access to one directory, since clients
  like Claude Desktop give the server no other sandbox.
* **`export` waits for task 13.**

Shared operations (presets, variations, edits, render-to-file) live in
`duck-echo-tools` so the CLI and server behave the same. For task 10: the
`instructions` string sent at `initialize` is the shortest description of
the agent loop; keep it in step with the guide.

### 17. Loudness normalization in the recipe

Done with the playtest 1 fixes, as `master.normalize_lufs` (a number, so
there is no `normalize = "loudness"` mode). Choices that differ from the
plan below:

* **The peak ceiling is fixed at -1 dBFS** (`core::LOUDNESS_CEILING_DBFS`)
  instead of using `normalize_peak_db`. Presets set `normalize_peak_db` to
  whatever peak hits their target (-9.4 for coin), so using it as the
  ceiling capped an agent who added `normalize_lufs = -16` to a preset at
  the preset's old level: the first MCP test of the feature failed that
  way. `normalize` and `normalize_peak_db` are now unused while
  `normalize_lufs` is set, with an `unused` warning on `normalize = true`.
  A target the ceiling does not allow renders quieter with a `suspicious`
  render warning.
* **It measures the finished render** (scaled, clipped, trimmed) and
  corrects over up to four passes, because trimming and the short-clip
  active span move with the gain; the result is within 0.1 LU of the target
  as `analyze` reads the 16-bit WAV.
* **Presets keep their peak levels** (`normalize_peak_db`), so their pinned
  renders are unchanged; the test
  `normalize_lufs_hits_every_category_target_in_one_render` adds
  `normalize_lufs` to every preset as written and checks it lands on its
  category target. Moving presets to `normalize_lufs` would change every
  preset fingerprint; do it only on purpose.
* The deterministic meter is `synth::loudness`; the test
  `render_loudness_meter_matches_the_analyzer` holds it within 0.001 LU of
  the analyzer on every preset and example, at 44.1 and 48 kHz.

### Phase 0 review fixes (R1 to R10)

Found in a review of Phase 0 and fixed before task 1.

- [x] **R1. Report every problem in one validate call.** Validation used to
  stop at the first structural (serde) error, so a recipe with four typos
  and two bad values took five calls. A schema-driven walker
  (`core::structure`) now reports all unknown fields, enum values, missing
  fields and type mismatches with paths, lines and suggestions, and range
  checks run in the same call on a pruned copy. Range errors now carry
  lines too. Test: `one_call_reports_all_six_mistakes_in_toml_and_json`.
  Lesson for later tasks: new recipe types need no walker changes unless
  schemars starts emitting a new keyword, which a unit test catches.
- [x] **R2. Loudness for short sounds.** `analyze` returned
  `loudness_lufs: null` under 400 ms, which covers most sound effects.
  Clips under 400 ms now get an ungated K-weighted loudness over their
  active span (first to last sample above -60 dBFS), and the output names
  the method in `loudness_method` (`bs1770_gated` or
  `k_weighted_ungated`). For a steady tone the two methods agree within
  0.2 dB. Loudness is computed per channel and summed, ready for stereo.
  Note for task 10: the Phase 0 coin reads about -5 LUFS, far louder than
  typical UI targets, so the guide's targets will drive preset levels.
- [x] **R3. Trailing silence.** Computed lengths left 25 to 28% silence
  at the end of explosion, laser and powerup because effect tails are
  worst-case estimates. Added opt-in `master.trim_silence` (cuts after the
  last sample above -60 dBFS, offline, after clipping). The default path
  is unchanged and pinned by `default_render_path_is_byte_identical_to_phase0`,
  which fingerprints every example's WAV against Phase 0. The three
  examples now use trimming. Use that golden test to prove later changes
  (stereo, note names) leave existing renders alone.
- [x] **R4. Coin comment.** `coin.toml` said "a fifth" for steps
  `[0, 5]`, which is a fourth.
- [x] **R5. Check inside misspelled entries.** An unknown key or effect
  `type` with a confident suggestion (`[[layer]]` for `layers`, `"delay"`
  for `echo`) now has its contents validated as the suggested name in the
  same call, reported at the written path; range checks run on it too.
  Confidence comes from `load::suggest`; weak guesses only suggest.
  Test: `misspelled_entries_are_checked_as_the_suggested_name`.
- [x] **R6. Quoted numbers.** `"440"` or `"440hz"` for a pitch (and a
  quoted number for any numeric field) now suggests the bare number.
- [x] **R7. Top-level keys under a table.** Writing `seed = 4` after
  `[master]` in TOML makes it `master.seed`; the error now says the field
  is top-level and must go above the first table header. Found while
  writing the presets, where the template made exactly this mistake.
- [x] **R8. MCP write paths could leave the root (security).** The
  `preset:` prefix skipped the root guard, so `render` with output
  `preset:/../../x.wav` wrote outside the root, and `render` overwrote an
  unrelated `important.txt`; `create` and `variations` had the same hole,
  and `variations` also used the recipe `name` in file names. Fixed in
  `duck-echo-mcp/src/root.rs`: separate read and write resolvers;
  `preset:` only for reads and only with a known name; no `..` or absolute
  paths; symbolic links resolved and kept inside the root; render writes
  only `.wav`; names made file-safe. Tests:
  `write_paths_cannot_leave_the_root`, `read_paths_cannot_leave_the_root`.
  Lesson: every new tool argument that names a file must go through
  `Root::read` or `Root::write`, never `PathBuf::from`.

- [x] **R9. Summary words on noisy sounds.** Tonality used raw power, so
  a low thump dominated: the shotgun read "tonal" and big_explosion read
  "pitch rising" from a window 45 dB below its loudest. Tonality is now
  A-weighted, measured at 46 ms and 186 ms (the longer frame keeps low
  harmonic tones such as engine_hum tonal), the "tonal" bar moved from 0.7
  to 0.6 because weighting lowers fast sweeps, and pitch words ignore
  windows more than 20 dB below the loudest. Shotgun, both explosions and
  missile now read noisy; hit and land (noise bursts over short tones)
  read "tone and noise"; every pitched preset keeps "tonal". Test:
  `summary_words_match_what_the_presets_are`. Analysis only; no render
  changed.
- [x] **R10. Presets levelled by loudness.** At -3 dBFS peak the presets
  ranged from -4 LUFS (ui_error, alarm) to -17.5 LUFS (explosions), so
  feedback sounds were 13 dB louder than explosions. Each preset's
  `normalize_peak_db` is now set so it hits its category's loudness
  target within 0.25 LU (table in `presets/README.md`, constants in
  `presets::LOUDNESS_TARGETS`), with at least 1 dB of peak headroom. All
  preset fingerprints were re-pinned on purpose; example renders are
  unchanged. Tail-heavy presets needed a second pass because
  `trim_silence` uses an absolute -60 dBFS threshold, so a quieter render
  is trimmed sooner. Follow-up: task 17.

### Playtest 1 fixes (P1 to P7)

An agent made eight platformer sounds through the MCP tools only and
reviewed the experience (`playtest/REVIEW.md` on branch `playtest-1`,
rated 8/10). Its findings, fixed together:

- [x] **P1. A picture of the sound.** `render` and `analyze` take
  `picture: true` (CLI `--picture out.png`) and return a 480×254 PNG as an
  MCP image block: level over time (peak, RMS, onset ticks) above a
  log-frequency spectrogram, with a `picture` object describing the axes.
  Drawn in `analyze::picture`, encoded by the in-house `analyze::png` (no
  new dependency). Every analysis also gained `energy_over_time`, RMS in
  20 slices. The reviewer could not tell whether coin's brightness was
  aliasing; the picture shows the alias lines.
- [x] **P2. Per-layer analysis and onsets.** `per_layer`, `solo` and `mute`
  on `render` and `analyze` (CLI `--per-layer`, `--solo 0,2`, `--mute 1`).
  Layers are isolated after `prepare` (`Voice::keep_layers`) and finished
  with the mix's gain and length (`synth::render_layers`), so a layer reads
  as it sounds in the mix. Every analysis gained `onsets`: the start of
  the sound, then spectral-flux peaks, each with the pitch that starts
  there (`note_hz`, the strongest *new* frequency, so a melody over a bass
  reads as the melody). The summary says "N onsets". On the playtest's
  level_complete jingle, one `analyze` call with `per_layer` now gives six
  onsets in the mix (0.1 s steps, the chord at 0.55 s) and reads the lead
  as C5 E5 G5 C6 E6 and the chord as C6, E6 and G6, which the reviewer
  could not verify. Tests pin the note counts of the presets.
- [x] **P3. `master.normalize_lufs`.** Task 17, below.
- [x] **P4. `list_files`.** Lists the server root or a folder in it with
  kinds, sizes and WAV lengths; hidden files skipped, links not followed.
  Logic in `tools::files`. No delete tool yet (the review asked for one
  too; see Open below).
- [x] **P5. Error polish.** `Code::Other` is gone: new codes
  `duplicate_field`, `not_found`, `already_exists`, `path_refused`, `io`,
  `invalid_argument`, and argument errors reuse `type_mismatch`,
  `out_of_range`, `unknown_variant`. `ToolError::Io(String)` became
  `ToolError::Failed(Issue)`; front ends name the argument with
  `ToolError::at`, so no MCP error has an empty path. Shared messages name
  no CLI command (a missing preset lists every name in `allowed`), a
  missing file suggests the closest name and `list_files`, and the server
  replaces its absolute root in every message. Tool descriptions and the
  server instructions explain `isError` (validate answers a bad recipe
  with `isError: false`, `ok: false`) and the two loudness methods. Test:
  `every_error_has_a_code_a_path_and_no_absolute_path` calls each tool
  wrongly 29 ways.
- [x] **P6. Playtest results are committed.** `.gitignore` no longer
  ignores `playtest/`, and WAVs under it are not ignored either. Give each
  playtest its own folder (README, "Playtest in this repository").

Lessons for later tasks:

* Onsets were tuned on every preset, example and playtest sound; the
  thresholds are in `analyze::timeline` with the numbers that chose them.
  If a new source (pitched noise, LFOs in task 4) adds false onsets, check
  the share of new spectrum and the frame tonality first, and add the
  preset to `onsets_count_the_notes_of_each_preset`.
* Isolating layers by removing them from the `Voice` keeps seed streams
  and jitter only because both are drawn per layer index in `prepare`.
  Keep it that way, or solo renders will stop matching the mix.
* A new failure gets a new `Code`, never a catch-all; and every tool
  argument that names a file goes through `Root::read`, `Root::write` or
  `Root::folder` with its argument name.

- [x] **P7. Two small agent helps** (after the playtest). The summary of
  a recipe with several layers ends with "N layers; per_layer describes
  each", because the rest of the summary describes only the whole mix;
  with `solo`/`mute` it says "K of N layers heard". `list_presets` with a
  tag no preset has returns a `not_found` error suggesting the closest
  real tag, instead of an empty list. Tests: `agent_hints.rs` and
  `tag_typos_and_layer_counts_help_the_agent`.

Open, from the same review:

* A note-list layer for melodies (proposed as task 18; now part of task
  16, the song document, in Phase 1).
* A `delete` tool (it needs the same root rules as `create`, and a way to
  refuse deleting anything but recipes, WAVs and pictures).
* `attack_seconds` still measures the time to the loudest moment, so a
  layered sound whose last part is loudest reads "slow attack"; the first
  onset and `per_layer` now show the real start. Task 10's guide should say
  so.
* "Is this brightness real or aliasing?" is answered by the picture, and
  since task 3 the default `clean` oscillators keep folded tones more than
  40 dB down.
