# Last Train, Empty Sky | offline song preview

This experiment gives a person and an agent the same small set of
controls. The built-in `night-pop-v1` engine pairs an original, fixed
13-bar arrangement with a singing synthesizer or a synth lead. It works
like a song template. It cannot turn arbitrary prose into a new score.

The vocal path uses the **Alemon DiffSinger v3.5** virtual instrument
from [tuskinekinase](https://github.com/tuskinekinase/alemon_ds/tree/36c6534e4e4ce15a110d35f0e47993dda58364e0).
Its [license](https://github.com/tuskinekinase/alemon_ds/blob/36c6534e4e4ce15a110d35f0e47993dda58364e0/LICENSE)
is **CC BY-NC-SA 4.0**. Use this path only for noncommercial review.
Keep the attribution and review the license, voice-bank and output
rights before sharing anything. No weights are included. Use original
words. No recording, performer prompt, cloning, speech input, seed,
reference track, GPU, project import or remote inference.

## Optional setup

Only the operator can choose trusted binaries and an isolated runtime.
Never take these from a project, client or model download. These Linux
Bash commands assume Python 3.12, cgroup v2, a populated Cargo cache
and permission to download the two public assets and Python packages.
Use fresh private local directories outside any project. Leave all
downloads, environments and generated WAVs out of Git.

```bash
cargo build --release --locked --offline -p duck-echo-cli -p duck-echo-mcp
root=$PWD
lab=$(mktemp -d)
mkdir "$lab/project"
python3.12 -m venv "$lab/runtime"
"$lab/runtime/bin/python" -m pip install --only-binary=:all: -r scripts/song-requirements.txt
curl -fL --proto '=https' https://github.com/tuskinekinase/alemon_ds/releases/download/v3.5/Alemon_CN.EN.JP_v3.5.zip -o "$lab/bank.zip"
curl -fL --proto '=https' https://raw.githubusercontent.com/cmusphinx/cmudict/74790861f652b15e4ac49015a90074ad62a27690/cmudict.dict -o "$lab/cmudict.dict"
python3 -I scripts/stage-song.py "$lab/bank.zip" "$lab/cmudict.dict" "$lab/models"
```

The staging script creates a **new** directory. It checks the 526,312,536
byte ZIP against SHA-256
`47acc0112c236b51a230de71f0a6cf2c167d346b1eeed2853cd68a7a64958e19`.
Only the exact catalog entries and dictionary are copied. See
[the ten byte pins](../crates/duck-echo-tools/src/models/song/pins.json)
and the [CMUdict license](https://github.com/cmusphinx/cmudict/blob/74790861f652b15e4ac49015a90074ad62a27690/LICENSE).
Leave a failed staging directory alone and retry with a new one after
checking the source. Instrumental-only use needs NumPy 2.2.6 and an empty
private model home, and can skip the bank, dictionary and staging.

## Offline calls

Deny networking before inference. Close Duck Ear and other model
workloads. Use one model home for all active hosts. Only set the
exclusive flag after those checks. The lease covers hosts sharing
that home. It cannot see other homes or unrelated applications.
At least 4096 MiB of reported free memory is required. Unknown capacity
fails closed. Use a trusted client, as each job consumes CPU and disk.

```bash
export DUCK_ECHO_MODEL_HOME="$lab/models"
export DUCK_ECHO_SONG_PYTHON="$lab/runtime/bin/python"
export DUCK_ECHO_SONG_EXCLUSIVE=1
cd "$lab/project"
"$root/target/release/duck-echo" model song-preview night-pop-v1 "$(cat "$root/examples/song-preview/last-train.json")"
"$root/target/release/duck-echo" model song-preview night-pop-v1 "$(cat "$root/examples/song-preview/instrumental.json")"
```

Launch `"$root/target/release/duck-echo-mcp" --root .` with those same
environment variables. Supply one of the following argument objects
to the `model` tool. Wait for the first result before the second request.

```jsonl
{"action":"song_preview","id":"night-pop-v1","song":{"mode":"vocal","description":"nocturnal synth pop with glass keys","duration_ms":32500,"lyrics":"The last train left a line of light\nAcross the river, out of sight\nI heard a laugh behind the door\nMy shadow moved one beat before\nStay till the signal turns to gold\nStay till the rails turn cold"}}
{"action":"song_preview","id":"night-pop-v1","song":{"mode":"instrumental","description":"nocturnal synth pop with glass keys","duration_ms":32500}}
```

- `description` selects exactly `nocturnal synth pop with glass keys`
  or `nocturnal synth pop with soft keys`. It controls the keyboard
  timbre. Tempo follows the duration. The 52 beats take 32,500 ms at
  96 BPM. Supply 30,000–35,000 ms in 10 ms increments.
- `vocal` requires six lines of 5–9 singable dictionary syllables each.
  Separate lines with LF. Use English letters, spaces, commas, internal
  apostrophes, ! or ?. Limit each line to 80 characters and the total to
  360. The first dictionary pronunciation is used. Punctuation separates
  words. Unrecognized words, excessive consonant clusters or unsuitable
  meter can fail with a zero-based `line_index`. Nothing rewrites lyrics.
- `instrumental` forbids lyrics. A synth plays the original motif over
  the same backing arrangement. This is a fresh render with its own
  lead and mix. It cannot be used as a phase-matched subtraction stem.
- The CLI waits. MCP returns a job. Poll `{"action":"status"}` until
  `pending` is false and check `ok`. While pending, `target`, `stage`
  and `completed_phrases` report progress. Use
  `{"action":"cancel","job":1}` with the actual job number. No queue.
  A completed publication can win the race. The song deadline is 1 to
  180000 ms inclusive, default 180000. Set `--timeout-ms` on the CLI or
  `timeout_ms` alongside `song` in MCP. Speech stays capped at 30000 ms.
- Success returns requested `intent`, effective `settings`, model identity,
  `job`, `mode`, `stage`, `outcome`, measured `worker` and `preview` facts
  and the released PID. Join `preview.file` to the model home and check
  `preview.sha256`. Outputs are 44.1 kHz stereo PCM16. The singing voice
  can vary between runs. A successful job validates the file. Listen
  separately to check words and musical quality. Keep transcripts private.
  The operator manages preview retention.

## Regression driver

From the checkout root on Linux with libseccomp, set up both release
binaries and data as above. Allow 418 MB for a temporary data copy.
Use a new output directory. The driver denies network calls, creates
a disposable project and model home, tests faults including a killed
test worker, and exercises both modes via both interfaces. The first
lyric variant is in `vocal.json`. The selected listening example is
`last-train.json`.

```bash
python3 scripts/offline-song-demo.py --data "$lab/models" --python "$lab/runtime/bin/python" --exclusive --out "$lab/evidence"
```
