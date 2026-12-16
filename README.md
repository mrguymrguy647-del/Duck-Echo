# Duck Echo

An audio studio for AI agents and humans: retro sound effects and music
now, synthetic voices later, for games and videos. Sibling of the Duck Forge game
engine.

Every sound is a text **recipe**. The recipe is the source of truth; audio
is its output. Renders are deterministic: same recipe plus same seed gives
byte-identical WAV files.

## Duck Echo Studio (no terminal)

**Duck Echo Studio** is the app for people. Its Home shows your sounds
and songs as cards (each with a small picture of its level, its length and
Play) and a gallery to start from: the 30 built-in sounds by category, the
instruments and the example songs, each with Play and **Make a copy**. New
sound, New song, Rename, Duplicate, Delete, Search, and Undo and Redo
(Ctrl+Z, Ctrl+Y) shared with an AI assistant. Click a sound to open it
in the sound editor: its text on the left, sliders on the right, a picture
of the sound below, and Play and Loop, so you hear each slider move. The
text and the sliders always agree, a mistake shows under its line with a
fix to click, and Export WAV saves the sound for a game. Your comments in
a file stay, whatever changes it. Click a song to see it in the song
timeline: a lane per track with its notes and patterns, the bars, the
loop and the play head, with Mute and Solo for each track. Double-click
to add a note, drag notes and pattern clips about, and change a track's
instrument and volume; Ctrl+Z takes any of it back. Settings > Connect
an AI assistant gives the lines to paste into Claude Desktop; then you
and the assistant work on the same sounds, you see its changes within a
second with a note saying so, and History shows who did what.

If you make games with **Duck Forge**, Settings > Duck Forge games finds
your Duck Forge folder (`Documents/Duck Forge`) or lets you Choose... it.
Then a sound's or song's **...** menu has **Send to game**, listing your
games: the sound goes into the game's `assets` folder (a song as OGG
music) with its facts, and its recipe into the game's `art` folder. The
game you last sent a file to comes first next time, and sending again
with no change writes nothing. `DuckEchoStudio --open FILE` opens one
sound or song (Duck Forge Studio's "Open in Duck Echo" will run it): for
a file in a Duck Forge game, that game is the window's project, Home
shows its `art` recipes, Send to game offers that game first, and Duck
Echo's Undo history for it is kept in Duck Echo's settings folder, not
in the game.

* **Windows:** download `DuckEchoStudioSetup.exe` from the
  [Releases page](https://github.com/mrguymrguy647-del/Duck-Echo/releases)
  and double-click it. It installs just for you, with no administrator
  rights. Windows may say "Windows protected your PC": click **More info**,
  then **Run anyway** (the installer is not signed with a paid
  certificate).
* **Linux:** download `DuckEchoStudio.AppImage` from the same page,
  right-click it, choose **Properties**, turn on **Allow executing file as
  program**, and double-click it. The first time, it offers to add itself to
  your app menu.

Your sounds and songs go in `Documents/Duck Echo`, and updating or
uninstalling never touches them. The Studio says when a new version is
out, and **Update** checks the download's SHA-256 fingerprint before it
uses it. Both downloads also hold the command-line tool and the MCP server,
ready to run: no Rust and no build needed (see `studio/release/READ ME
FIRST.txt`).

## Quick start

```bash
cargo build --release
```

```bash
./target/release/duck-echo validate examples/recipes/coin.toml
```

```bash
./target/release/duck-echo render examples/recipes/coin.toml -o coin.wav
```

```bash
./target/release/duck-echo analyze coin.wav
```

A recipe can be tiny:

```toml
version = 0
[[layers]]
source = "square"
[layers.pitch]
start = "A5"        # or a number in Hz, such as 880
end = "A6"
curve = "exponential"
```

A **song** is music as text: tracks of notes, each played by an
instrument, and an instrument is a recipe. The same commands take both:

```bash
./target/release/duck-echo render examples/songs/four_bars.toml -o four_bars.wav
```

```bash
./target/release/duck-echo analyze examples/songs/four_bars.toml --per-track
```

### Music for Duck Craft: day and night

Two looping tracks ship as examples, made for the Duck Craft game:

| File | Mood | Built from |
|---|---|---|
| `examples/songs/duck_craft_day.toml` | Calm and bright, C major | piano tune, pad chords, plucked bass, a light beat |
| `examples/songs/duck_craft_night.toml` | Dark and slow, A minor | low piano tune, pad chords, long bass notes, far-off twinkles, a heartbeat kick, a big reverb |

```bash
./target/release/duck-echo render examples/songs/duck_craft_day.toml -o day.wav
```

```bash
./target/release/duck-echo render examples/songs/duck_craft_night.toml -o night.wav
```

Each is eight bars at 84 beats per minute, 44.1 kHz stereo, levelled to
-18 LUFS, and **exactly 1,008,000 samples** (22.86 seconds) long. Play
either file on repeat: its end joins its start with no click. Because the
two are the same length and tempo, and A minor uses the same notes as
C major, a game can start both together and fade from one to the other at
any moment.

For one instrument alone (a stem, to switch on and off in a game):

```bash
./target/release/duck-echo render examples/songs/duck_craft_night.toml --solo drums -o night_drums.wav
```

Duck Forge currently mixes stereo down to mono, so the left and right
placement of the tracks is lost in a game for now. The loops are tested
to keep their level in mono.

## Commands

| Command | What it does |
|---|---|
| `duck-echo validate <recipe> [--json]` | Reports every problem with its field path, allowed range and a suggestion. Exit 1 when invalid. |
| `duck-echo render <recipe> [-o out.wav\|out.ogg] [--seed N] [--format pcm16\|pcm24\|float32] [--quality Q] [--json]` | Renders to WAV, or to OGG Vorbis for music (`-o theme.ogg`, `--quality` 0 to 10, default 4): the OGG is decoded again and checked (exact length, a loop still joins cleanly) before it is kept. `--json` adds the analysis of the result. Takes the same `--per-layer`, `--solo`, `--mute` and `--picture` options as `analyze`; with `--solo` or `--mute` the WAV holds only the heard layers. Beside the WAV it writes `<out>.wav.json`: its length, loudness, peak, leading silence, `hit_seconds` and a hash of the recipe, for a game engine. |
| `duck-echo analyze <wav-or-recipe> [--compact] [--per-layer] [--solo 0,2] [--mute 1] [--picture out.png]` | JSON measurements headed by a one-line `summary`: duration, peak, RMS, loudness in LUFS with its method, clipping, silence, attack, decay, crest factor, brightness, tonality, a pitch track, energy over time and note onsets. A recipe is rendered in memory. `--per-layer` also analyzes each layer as heard in the mix; `--solo`/`--mute` hear only some layers; `--picture` draws level over time above a spectrogram. See `docs/ANALYSIS.md`. |
| `duck-echo compare <a> <b> [--compact]` | What changed from A to B (loudness, brightness, length, attack, ...), waveform correlation, and both analyses. WAV files or recipes. |
| `duck-echo presets list [--tag T] [--json]` | The 30 built-in presets with category, loudness target and description. |
| `duck-echo presets show <name> [--json]` | A preset's recipe, to copy and edit. |
| `duck-echo instruments list [--json]` | The built-in instruments a song can play (piano, pad, bass, chip_lead and the kit `drums`), with their useful range. |
| `duck-echo instruments show <name> [--json]` | An instrument's recipe, to copy and edit. |
| `duck-echo variations <recipe> [--count N] [--variation V] [-o dir] [--json]` | Render seeds 1..N and print one analysis summary each, to pick a variant by its numbers. |
| `duck-echo set-check <set.toml or folder> [-o out] [--json]` | Render a set of sounds and write a table, a contact sheet of their pictures and a loudness report per tag (`do set_check`). See `examples/film`. |
| `duck-echo mix <cues.json> [--length S] [--sections '[...]'] [--base DIR] [-o out] [--json]` | Mix a cue list (the `log.json` of a Duck Forge headless run, placed and panned as the game does, or a list with times in seconds) and report every moment over full volume with the volumes that fix it, the loudness each second and per section, buried cues, and a picture with each cue marked (`do mix_check`). |
| `duck-echo listen <file> [--like TEXT]... [--ask Q] [--compare-with F] [--quick] [--closest] [--ear-program P] [--json]` | Ask the Duck Ear (an optional program that listens with models on this PC) about a sound: a description, and for each `--like` a match, a yes or no and a verdict. `--closest` adds the Ear's own words that fit best (off by default: often wrong for short sounds). Its answers are advice. `analyze --ear` adds the same `ear` section to an analysis and checks `expect.sounds_like`. `duck-echo ear status` says whether the Ear is there and what it can do (`do listen`, `do ear_status`). |
| `duck-echo ear install [--yes]`, `ear update`, `ear remove` | Install the Duck Ear on this PC (scores only: about 0.9 GB to download, into its own folder, with its own private Python), bring it up to date, or remove it. Each shows what it will do and asks first. Only a person runs these: an AI assistant cannot. Duck Echo Studio has the same in Settings > Duck Ear. |
| `duck-echo ear test`, `ear device [auto\|cpu]`, `ear clear-answers [--yes]` | Let the installed Ear listen to a coin and the Duck Craft night song and say what it heard and how long it took; choose whether its describe model may use a graphics card (`cpu` never does; every Duck Echo program follows the choice); forget its kept answers. The same as Test, Use and Clear kept answers in the Studio's Settings > Duck Ear. |
| `duck-echo ear try large [--quick] [--yes] [--out DIR]`, `ear use large\|none` | On a PC with a graphics card of 16 GB or more: download a bigger describe model (19.9 GB) and llama.cpp after asking, measure it on Duck Echo's test set, and save `ear-check.json` and `ear-check.md`. It never becomes the Ear's model by itself: `ear use large` accepts it only after it reached every bar on this PC. |
| `duck-echo ear check [--testset FILE] [--out DIR] [--part score\|describe\|all] [--fresh] [--ear-program P] [--json]` | Measure the Ear on a test set with known answers (`ear/testset/testset.toml`): how often it tells the right text and the right sound, and the yes and no lines it suggests; with a describe model, also its yes and no answers, the verdict of both models, and its times. Writes `ear-check.json` and `ear-check.md`; the results so far are in `docs/ear-check.md`. |
| `duck-echo send <file> --game G [--name N] [--variants N] [--format wav\|ogg] [--quality Q] [--duck-forge DIR] [--json]` | Send a sound (as WAV), a song (as OGG) or numbered variants into a Duck Forge game: the sound and its facts file into the game's `assets`, the recipe into its `art`. Sending again with no change writes nothing. The Duck Forge folder is `--duck-forge` or `DUCK_ECHO_DUCK_FORGE`; `duck-echo do game_list` lists the games (`do game_send`). |
| `duck-echo guide [topic]` | The agent guide, or a reference page: `recipe_spec`, `song_spec`, `analysis`, `instruments`, `presets`. Built into the program. |
| `duck-echo schema [song\|set]` | The JSON Schema for recipes, songs or sound sets, with descriptions and defaults. |
| `duck-echo commands [--json]` | The named commands: make, copy, rename and delete files, set a field, add a layer, effect, track or note, place a pattern, undo and redo, export variants (`sound_variants`), check a set (`set_check`) and a mix (`mix_check`). The Studio's buttons and the MCP server use the same ones. |
| `duck-echo do <command> ['{json}'] [--root DIR] [--by person\|agent]` | Run one command, such as `duck-echo do sound_set '{"file": "coin.toml", "path": "layers[0].volume", "value": 0.6}'`. Keep the `revision` in the JSON reply for Undo. |
| `duck-echo run <script.json> [--root DIR] [--by person\|agent]` | Run a list of commands from a JSON file, in order; the first failure stops it. |

`validate`, `render`, `analyze` and `compare` also take a song (a document
with `tracks`). For a song, `--per-track` analyzes each track alone and
`--solo`/`--mute` take track names; `render --solo bass` writes that
track's stem, which lines up with the full mix in time and level.
`analyze` on a song also checks it without ears: it listens for every
written note and reports any that is missing, quiet or at the wrong pitch
(`note_check`; `--notes` lists every note), and for a loop whether the end
joins the start cleanly (`loop_seam`).

Studio, the CLI and MCP share one **Undo history** in the project's
`.duck-echo/history` folder. Ctrl+Z and `duck-echo do edit_undo` undo
the newest project step, whoever made it. `duck-echo do edit_history`
lists the steps and who made them.

**To undo a particular change**, copy its `revision` from the original
reply into `duck-echo do edit_undo '{"expected_revision":"<revision>"}'`.
The Undo button on a Studio notification does this for you. If someone
saved another change, even in a different file, Undo reports a `conflict`
and leaves both edits and Redo alone. Review History before deciding
what to do next. If a text editor changed a file Undo would overwrite,
Duck Echo records the outside change and stops.

**After a crash**, reopen the same project with the updated Studio or
run `duck-echo do edit_history` there. Duck Echo rolls back incomplete
edits when it can verify the files. If recovery stops, keep the project
and `.duck-echo/pending.json` together. See
[Recovering a project](docs/HISTORY_RECOVERY.md) before trying again.

Recipes and songs are TOML on disk and JSON in tool calls; both are the same schema.
Anywhere a recipe is expected, `preset:NAME` names a built-in preset, for
example `duck-echo render preset:coin -o coin.wav`, and `instrument:NAME`
a built-in instrument.

## Use it from an agent (MCP)

**Agents: read [`docs/AGENT_GUIDE.md`](docs/AGENT_GUIDE.md) first.** It
is one short page on making sound effects and music without hearing
them: start from a preset or instrument, change one thing, render, read
the numbers, compare.

`duck-echo-mcp` serves the Duck Echo tools over the Model Context Protocol:
`get_guide` (the agent guide and reference pages, built in), `get_schema`, `list_presets`, `get_preset`, `list_instruments`,
`get_instrument`, `list_files`, `validate`,
`create`, `edit`, `render`, `analyze`, `compare` and `variations`, plus
one tool for each command of `duck-echo commands` (`sound_set`,
`song_add_note`, `edit_undo` and the rest), with the same names and
arguments. File
paths are relative to `--root` and cannot leave it: absolute paths, `..`,
any `:` in a path (a drive letter) and symbolic links that lead out are
refused, and `render` only writes `.wav` files. A song's instrument files
are checked the same way. `render` and `analyze` can return a picture of the sound as
an MCP image (`picture: true`) and analyze layers on their own
(`per_layer`, `solo`, `mute`).

### Playtest in this repository (project `.mcp.json`)

The repository ships a project-scoped `.mcp.json` that starts the server
for anyone who opens Claude Code here. It runs
`cargo run --release -q -p duck-echo-mcp -- --root <repo>/playtest`, so
the server is built when needed, and every file the tools write lands in
`playtest/`. Playtest results are committed: give each playtest its own
folder (for example `playtest/2-shooter/`, with the recipes, the WAVs and a
`REVIEW.md`), so playtests do not overwrite each other. The repository's
`*.wav` ignore rule does not apply under `playtest/`, so renders can be
pushed with their recipes. The first playtest's results and review are on
the `playtest-1` branch.

1. Build once before the first session:

   ```bash
   cargo build --release -p duck-echo-mcp
   ```

   A cold release build takes about a minute, longer than Claude Code's
   default 30-second server start timeout. Without this step the first
   start can time out. After the build, starting takes well under a
   second. To let the first start build instead, raise the timeout, for
   example to two minutes:

   ```bash
   MCP_TIMEOUT=120000 claude
   ```

2. Start Claude Code from the repository root and approve the `duck-echo`
   server when asked. Project servers need approval once. Check them with
   `/mcp` in a session, or with:

   ```bash
   claude mcp list
   ```

Only the MCP protocol is written to stdout. Cargo's build output and the
server's log line go to stderr, and the server stops with a message on
stderr if `playtest/` cannot be found (for example when Claude Code is
started from a subdirectory).

### Your own projects

```bash
cargo build --release
```

Claude Code, from the folder where sounds should live:

```bash
claude mcp add duck-echo -- /path/to/Duck-Echo/target/release/duck-echo-mcp --root .
```

Claude Desktop, in `claude_desktop_config.json` (absolute paths):

```json
{
  "mcpServers": {
    "duck-echo": {
      "command": "/path/to/Duck-Echo/target/release/duck-echo-mcp",
      "args": ["--root", "/path/to/my-game/sounds"]
    }
  }
}
```

To let the agent send sounds into your Duck Forge games (`game_list`,
`game_send`), add `"--duck-forge", "/path/to/Duck Forge"` to `args`: the
folder whose `Cargo.toml` names `duckforge`. The agent can then write
only into each game's `assets` and `art` folders. `"--ear-program",
"/path/to/duck-ear"` names the Duck Ear for `listen` and `analyze` with
`ear: true` (without it, `DUCK_ECHO_EAR` or the installed Ear); the server
keeps one Ear and stops it after 10 minutes with no question.

A typical agent loop: `list_presets`, `get_preset`, `create` a file from it,
`edit` fields by path (`master.normalize_lufs` to the preset's
`target_lufs` keeps its level through edits), `render`, then `analyze` or
`compare` to check the result by numbers, and `list_files` to see what is
there. A failed call sets `isError` and returns a report whose errors each
have a code and a path (a recipe field or the argument at fault). Tool
details: `docs/ARCHITECTURE.md`.

## Documents

* `docs/AGENT_GUIDE.md`: how an agent makes sounds and music without
  hearing them. Start here.
* `docs/RECIPE_SPEC.md`: every field, default and range, plus examples,
  for recipes and for songs.
* `docs/phase1-design.md`: why songs work the way they do.
* `docs/ANALYSIS.md`: every `analyze` and `compare` field and how it is measured.
* `docs/ARCHITECTURE.md`: crates, data flow, determinism, realtime rules,
  the planned MCP tools and the Duck Ear bridge.
* `docs/ROADMAP.md`: ordered tasks for the next builder.
* `schema/recipe.schema.json`, `schema/song.schema.json`: generated
  schemas for agents.

## Layout

```
crates/duck-echo-core     recipe types, loading, validation, schema
crates/duck-echo-audio    AudioBuffer and WAV I/O
crates/duck-echo-synth    deterministic renderer
crates/duck-echo-analyze  measurements and compare
crates/duck-echo-tools    operations shared by the CLI and the MCP server
crates/duck-echo-live     realtime mixer for playing through speakers (no
                          allocation or locks on the audio thread)
studio                    Duck Echo Studio, its own workspace: the app
                          (studio/crates/app), its icon (studio/brand), the
                          Windows installer and the Linux AppImage
                          (studio/release)
crates/duck-echo-cli      the duck-echo binary and end-to-end tests
crates/duck-echo-mcp      the duck-echo-mcp binary: MCP server over stdio
presets                   30 tagged starting points (see presets/README.md)
instruments               the starter instruments for songs: piano, pad, bass,
                          chip_lead and a drum kit (see instruments/README.md)
playtest                  root for the project MCP server (.mcp.json); one
                          committed folder per playtest
examples/songs            four_bars (two tracks, instruments written inline),
                          duck_craft_day and duck_craft_night (looping
                          eight-bar themes on the built-in instruments)
examples/recipes          coin, jump, laser, explosion, hit, powerup,
                          ricochet (stereo), chime (note names), fanfare
                          (layers, normalize_lufs), siren (LFOs)
```

## Development

Building from source needs **Rust 1.87** or newer and **a C compiler**:
the OGG Vorbis encoder (`vorbis_rs`) builds Xiph's libvorbis from C. On
Windows the C compiler comes with the Visual Studio Build Tools that Rust
already asks for ("Desktop development with C++"). On Linux install the
usual build tools:

```bash
sudo apt-get install build-essential
```

CI runs the tests on Linux and Windows and checks that both render every
example and preset to identical bytes (see "What is guaranteed to match"
in `docs/ARCHITECTURE.md`). To fingerprint the renders on your machine:

```bash
cargo build --release -p duck-echo-cli && scripts/render-fingerprints.sh
```

```bash
cargo test --workspace
```

```bash
cargo clippy --workspace --all-targets && cargo fmt --all -- --check
```

### Building the Studio

The Studio is its own Cargo workspace in `studio/` (egui needs Rust 1.95;
the libraries above need 1.87, and a C compiler as said above). On Linux it needs ALSA's build files for
the sound:

```bash
sudo apt-get install libasound2-dev pkg-config
```

```bash
cd studio && cargo run --release
```

```bash
cd studio && cargo test --workspace
```

`STUDIO_SCREENSHOTS=<folder>` with the tests saves a picture of every
screen. The `Studio` workflow (`.github/workflows/studio.yml`) builds the
installer and the AppImage, installs and starts them, and publishes a
release from the **Run workflow** button in the Actions tab.

After changing the recipe or song types, regenerate the checked-in schemas
(a test fails when one is stale):

```bash
cargo run -p duck-echo-cli -- schema > schema/recipe.schema.json
```

```bash
cargo run -p duck-echo-cli -- schema song > schema/song.schema.json
```
