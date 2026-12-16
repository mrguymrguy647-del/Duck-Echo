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
- `instrumental` forbids lyrics. A synth plays the selected melody over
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

## Edit the melody | version 1

**Inspect, edit one number, then render.** No external score file is read
by the app. You send a plain JSON object. The editable score is separate
from the diagnostic timing and from the project's song file format.
Without a score, the same one-shot CLI and MCP requests as 5.3 still
produce just a mix using the original melody.

### CLI

After the setup and environment steps above, work from the private
disposable project. These examples use Bash and jq. Keep the plan
outside the project. It includes the exact words.

```bash
bin="$root/target/release/duck-echo"
brief=$(cat "$root/examples/song-preview/last-train.json")
"$bin" model song-preview night-pop-v1 "$brief" --plan-only > "$lab/plan.json"
jq -e '.ok and .lines[4].notes[5].word == "turns" and .score.notes[37].midi == 62' "$lab/plan.json"
jq '.score.notes[37], .lines[4].notes[5]' "$lab/plan.json"
original=$(jq -c '.intent + {score}' "$lab/plan.json")
higher=$(jq -c '(.score.notes[] | select(.line==5 and .syllable==6) | .midi) = 67' <<< "$original")
"$bin" model song-preview night-pop-v1 "$higher" --plan-only > "$lab/higher-plan.json"
"$bin" model song-preview night-pop-v1 "$original" > "$lab/a.json"
"$bin" model song-preview night-pop-v1 "$higher" > "$lab/b.json"
refrain=$(cat "$root/examples/song-preview/refrain.json")
"$bin" model song-preview night-pop-v1 "$refrain" > "$lab/c.json"
synth=$(jq -c 'del(.lyrics) | .mode="instrumental"' <<< "$refrain")
"$bin" model song-preview night-pop-v1 "$synth" > "$lab/synth.json"
jq '.manifest,.preview,.lead,.backing' "$lab/b.json"
```

The [original](../examples/song-preview/original.json) and
[one-note revision](../examples/song-preview/turns.json) are complete
briefs. The [refrain](../examples/song-preview/refrain.json) changes
both the rhythm and the pitches of the final two lines. Read each
response and check success before continuing. The CLI exits 2 on error.

### MCP

Use the same model tool and job protocol as above. Send this argument
object to inspect the vocal line mapping. Poll status until completion.

```json
{
  "action": "song_preview",
  "id": "night-pop-v1",
  "plan_only": true,
  "song": {
    "mode": "vocal",
    "description": "nocturnal synth pop with glass keys",
    "duration_ms": 32500,
    "lyrics": "The last train left a line of light\nAcross the river, out of sight\nI heard a laugh behind the door\nMy shadow moved one beat before\nStay till the signal turns to gold\nStay till the rails turn cold"
  }
}
```

On success use the terminal result's `intent` as the next `song` and
copy the returned `score` into `song.score`. Never submit the diagnostic
`lines` as score data. The following client-side Python accepts the
terminal structured content as a dictionary and builds the arguments
for the edit and the render. Submit each object separately. The render
revalidates everything, even if planning was skipped.

```python
from copy import deepcopy

def edit_turns(result):
    assert result["ok"] and not result["pending"]
    assert result["lines"][4]["notes"][5]["word"] == "turns"
    song = dict(result["intent"], score=deepcopy(result["score"]))
    target, = (n for n in song["score"]["notes"]
               if (n["line"], n["syllable"]) == (5, 6))
    assert target["midi"] == 62
    target["midi"] = 67
    render = dict(action="song_preview", id="night-pop-v1", song=song)
    return dict(render, plan_only=True), render
```

A synth lead uses the same score. Remove lyrics, set mode to
`instrumental` and submit again. It plays one octave higher.
The note numbers in the editable score never change automatically.

### Rules and timing

- Supply only `version` (integer 1), `ticks_per_beat` (100 or 84000)
  and `notes`. The 52-beat timeline has six eight-beat phrases and
  four final backing beats. One beat is `duration_ms / 52` milliseconds.
  Absolute positions count from zero. 100 ticks per beat represents
  the original tune exactly. The finer grid preserves all interpolated
  subdivisions when the original template fits different syllable counts.
- Every note contains five integers. Lines 1–6 each have 5–9 syllables
  starting at 1. Use consecutive `line`, `syllable` pairs in order,
  one note per syllable. `midi` is 48–76 inclusive with A4 = 69.
  `start` is the intended vowel position in ticks and `length` is
  the distance to note release, from 0.2 through 4 beats. End by
  beat 7.6 of each phrase to allow a release. No overlaps, ties,
  chords, repeated syllables or hidden transpositions. Shorten a note
  without moving the next onset to write a rest. A note example is
  `{"line":5,"syllable":6,"start":3600,"length":100,"midi":67}`.
- Vocal planning verifies the pinned CMUdict dictionary and associates
  the supplied words with the note IDs. A multisyllable word appears once
  for each syllable. Instrumental planning needs no dictionary and checks
  the timeline only. Planning needs the opt-in, private home and lease.
  It starts no Python worker, opens no neural session and creates no audio.
- `score` contains the nominal ticks. `lines[].notes[]` gives absolute
  sample frames in the preview. Ends are exclusive. `start_frame` and
  `end_frame` mark the resolved pitch interval. The corresponding
  `start_error_frames` and `end_error_frames` are actual minus nominal.
  For singing, `onset_frame` includes preceding consonants,
  `start_frame` is the vowel target, and `vowel_end_frame` precedes the
  coda and any incoming consonants. These are model inputs. Listen to
  judge the acoustic result. Each line also reports its grid origin,
  phonemes and durations in 512-sample hops. The first origin can be
  negative because the provider renders a short preroll.
- A legato onset borrows sustain from the preceding vowel. A rest
  must fit the following onset and at least two silent hops.
  Every vowel needs two hops. The vocal grid uses nearest-even rounding.
  The synth uses sample-accurate starts and independently rounded lengths,
  so its end can differ by a sample. Both modes retain the 44.1 kHz grid.
- A misspelled score field or unsupported value returns `invalid_score`
  with a zero-based location such as `arguments.song.score.notes[37].midi`.
  For `invalid_lyrics` look for `line_index` and, for an unknown word,
  `word_index` (both zero-based). Correct the request and inspect again.
  A rejected score is never replaced by a default score.

### Reading a scored preview

A supplied score enables a three-file export. Resolve all returned
paths against the private model home. Only trust a set with a complete
`manifest.file` and matching SHA-256 for that file and all three WAVs.
An interrupted job can leave an unmarked directory. Ignore it. Do not
scan for loose files or delete another writer's output.

| Reply | Contents |
|---|---|
| `preview` | Stereo mix with the normal master and alternating lead delays |
| `lead` | Mono singing or mono synth from this very pass, before mix delays |
| `backing` | Stereo accompaniment before the lead, delays and master |

All three start at frame zero and have equal length. The singer uses
the same phrase taper, leveling and saturation as the original preview.
The dry lead includes its final level setting. The two parts use a
reported `export_gain` of at most 1 for PCM16 headroom. The stereo mix
adds alternating delayed copies at 63 and 91 ms and 0.75 and 1.5 beats,
then applies saturation, peak scaling to 0.87 and a boundary envelope.
Adding the exported parts cannot reproduce this nonlinear master.

Run `scripts/offline-score-demo.py` with the same arguments as the
regression driver below and a different new output directory to test
inspection, exact scores, cancellation, failed export, successful retry,
four real renders, hashes, History and guarded Undo on Linux.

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

## Check the completed take

Keep the terminal `review` object private. Pass it to
[`model review`](preview-review.md) for local measurements, optional
evidence and a short list of listening regions. Wait for the generation
job to finish first. The review never changes the preview or project.
