# Voice Designer | Phase 5.6C

Design an original English-speaking synthetic character, audition three
interpretations, and use a chosen revision in a second project. A project
has **one shared scene** in `dialogue.echo`. A scene has one speaker and
one to six lines. The separate private library can hold many speakers
and revisions. The regular speech preview still uses its original voice.

## Prepare the host

Use a trusted local directory for each of the project, voice library,
model files and Python environment. Keep them separate. Set
`DUCK_ECHO_VOICE_HOME` to an existing absolute private directory before
launching each host. Keep it outside every project, its history, Duck
Forge and the model store. An enabled MCP client can read, export and
publish profiles in this library. Grant it only to trusted clients.
Avoid shared accounts, network drives, symlinks and cloud sync.

The library works without model assets. For generation use the
[verified speech setup](speech-preview.md#separate-setup), with the two
exact model hashes and the trusted CPU environment. Close competing
workers first. The 5.6C designer makes original synthetic voices.
For recordings use [reference voices](reference-voice.md) separately.
Keep private lines out of public notes.
The description and name travel with the export. Local audition WAVs,
performance receipts, shell history and project history can reveal text.

With cached Rust dependencies and the speech setup's `lab` folder, run
from the repository root in Bash. Use fresh directories for the example.

```bash
cargo build --locked --offline --release -p duck-echo-cli -p duck-echo-mcp
bin="$PWD/target/release"
mkdir -m 700 "$lab/voices" "$lab/A" "$lab/B"
export DUCK_ECHO_VOICE_HOME="$lab/voices"
export DUCK_ECHO_MODEL_HOME="$lab/models"
export DUCK_ECHO_SPEECH_PYTHON="$lab/runtime/bin/python"
export DUCK_ECHO_SPEECH_EXCLUSIVE=1
export DUCK_ECHO_PROJECT="$lab/A"
(cd studio && cargo run --locked --offline --bin DuckEchoStudio)
```

## Studio in a minute

1. On Home in a normal project, open **Voice Designer → Create**. Describe
   your character. **Suggest blend** uses a small keyword list. Choose
   register, warmth and texture by ear. Enter a short audition line.
2. **Save shared scene**, then **Audition three**. Play the level-matched
   takes. Click the take number to select it. **Refine this blend** copies
   its design back to your draft. Change one slider, save and audition
   again. The first take of each round uses the current settings. The next
   two change one axis each. Earlier takes remain available during the
   session, up to 60 in this window.
3. Enter a name and **Save new voice**. This saves the selected take's
   design, description and recognition preview. To save a revision,
   select its parent in **Library** first and use **New revision of…**.
   The library changes only on explicit publication.
4. Choose **Use in scene**. In **Direct**, set the words, mood, optional
   pace override and pause before the next line. Click a mood to clear
   an override. **Save shared scene**, then **Perform saved scene** and
   **Play last render**. A new WAV goes in the model home. No project
   render or library entry is replaced.
5. Quit, open B with the same library, search by name and choose the
   exact ID and revision. **Start from design** copies traits only.
   **Compare with scene** compares speaker settings. **Use in scene**
   followed by a save upgrades or rolls back this one project. Rename
   publishes a revision. Duplicate makes an independent ID.
6. Use **Export JSON → Copy JSON** for the selected revision. On the
   other host paste into **Transfer**, **Check package** and examine
   dependencies before **Import**. A conflict offers **Import as new ID**
   or **Cancel transfer**. An identical import reuses its revision.
   Imported profiles omit private previews. To audition one, start from
   its design using local text and the required assets.

A Studio draft stays local until saved. After an agent edits, use **Reload
scene**. On conflict preserve your changes separately, then **Discard
local edits**, reload and reconcile them. Discard restores the last local
snapshot without disk access. Unsaved edits block navigation, Undo and
ordinary close. A crash can lose unsaved edits. A committed scene is
covered by shared Undo and [history recovery](HISTORY_RECOVERY.md).
Undo cannot revoke a library publication.

## What gets restored

| State | Meaning |
|---|---|
| Saved speaker | A validated revision specifies an exact synthetic blend against a pinned provider. Generation rechecks model identity. New words can sound different. Judge continuity by ear. |
| Approximate recreation | A description or suggestion approximates traits. Words such as warm or rough indicate interpolation choices. No learned trait or acting guarantee. |
| Preview only | A verified local audition remains playable when generation dependencies are absent. Restore the listed resources for new dialogue. |
| Unavailable | Missing generation resources and no local preview, as on a fresh profile-only import. |

Use `get` for the current state. Preflight checks file presence and sizes,
the runtime path and the operator's exclusive-use flag. A file of the
right size can still be corrupt. Generation checks the actual bytes,
runtime, lease and RAM. Failure never chooses a replacement speaker.
A missing or damaged pin, package or linked local preview is an error.

Moods provide **pace cues only**. Neutral uses 96%, calm 85%, amused
105%, urgent 118% and restrained 90%. Set `pace_percent` to a whole
number from 70 through 130 for a direct override. Set `pause_after_ms`
to 0–2000 between lines and zero after the last. Added silence is
independent of the model's own quiet. Word emphasis is unsupported.
Try splitting the words into separate lines with a pause or pace change.
The `direction` reports include effective pace and explicit false flags
for emotion and emphasis. The speech plan contains only the spoken words,
rates, gaps and resolved style data.

## CLI walkthrough

Run this Bash example with jq, the variables above, and an **empty** B.
It stops on the first error. After listening, change `pick` to 2 or 3
before running the second block if desired. In normal use keep replies
private. Commands accept inline JSON or `-` for stdin. Exit 2 signals
refusal. Use `--by person` when operating as a person.

```bash
set -eu -o pipefail
voice_request() {
  "$bin/duck-echo" voice - --root "$lab/B" --by agent
}
draft=$(echo '{"action":"read"}' | voice_request)
test "$(jq -r .token <<<"$draft")" = new
proposal=$(echo '{"action":"propose","description":"A low, clear observatory keeper."}' | voice_request)
saved=$(jq -c --argjson p "$proposal" '
  {action:"write",expected:.token,scene:(.scene |
    .design=$p.design | .audition="The sky is clear tonight.")}' <<<"$draft" | voice_request)
takes=$(jq -c '{action:"audition",expected:.token}' <<<"$saved" | voice_request)
jq -r '.voice.takes[] | [.file,.matched_lufs] | @tsv' <<<"$takes"
```

Open the three files relative to `DUCK_ECHO_VOICE_HOME`.

```bash
pick=1
voice=$(jq -c --argjson i "$pick" '
  {action:"save",name:"Night Keeper",take:.voice.takes[$i-1].take}' <<<"$takes" | voice_request)
scene=$(jq -c --argjson v "$voice" '
  {action:"write",expected:.token,scene:(.scene | .pin=$v.pin |
    .lines=[{text:"I see the light.",delivery:"calm",pause_after_ms:150},
            {text:"It moved again.",delivery:"urgent"}])}' <<<"$saved" | voice_request)
jq -c '{action:"perform",expected:.token}' <<<"$scene" | voice_request
jq -c '{action:"export",pin:.pin}' <<<"$voice" | voice_request | jq .package
```

Perform uses the saved **pin**, even if the editable design differs.
Keep the write's `revision` for guarded Undo. Never retry an Undo
without the guard. A no-op has no revision. Use the scene `token` for
write, audition and perform. These are different guards. A stale token
requires a fresh read and reconciliation.

## MCP and command reference

Start `"$bin/duck-echo-mcp" --root "$lab/B"` with the same host
environment. After initialization, send these JSON-RPC calls one at a
time. In a tool client pass just the arguments to **voice**.

```jsonl
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"voice","arguments":{"action":"list","query":"Night Keeper"}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"voice","arguments":{"action":"propose","description":"A warm guide with a slight rasp."}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"voice","arguments":{"action":"read"}}}
```

For a fresh project only, this complete **voice** argument creates a draft.
On an existing project retain the other fields from `read`, use its
`token` as `expected` and coordinate with the editor before changing a pin.

```json
{"action":"write","expected":"new","scene":{"version":1,"design":{"description":"A warm guide with a slight rasp.","palette":"high","warmth":77,"texture":72},"audition":"I know a shortcut.","pin":null,"lines":[{"text":"Take the bridge.","delivery":"restrained","pace_percent":92,"pause_after_ms":0}]}}
```

| Action | Arguments and result |
|---|---|
| `propose`, `read` | Use `description` for propose. Read takes no other fields and returns scene, token, direction and resources. |
| `write` | Complete `scene` and `expected`. Include `pin` explicitly, even for an uncast draft. Keep the returned revision for `edit_undo` as `expected_revision`. |
| `audition`, `perform` | Supply `expected`. Poll `{"action":"status"}` on the same MCP connection while pending. Keep the job number and use `cancel` with `job` if required. CLI waits for completion. |
| `save` | `name`, `take` from `voice.takes[i].take`, optional latest `parent` pin for a revision. The first index is zero. |
| `list`, `get` | Optional `query` and `offset` for list, 20 entries per page. Get uses `pin`, the entire returned object with `id`, `revision`, `sha256`. |
| `rename`, `duplicate`, `compare` | Give a `pin` and a `name` for rename or duplicate. Compare takes `pin` and `other`, both exact pins. |
| `export`, `inspect`, `import` | Export takes `pin`. Pass only its `package` value as `package` to inspect or import. Explicit `as_new:true` makes an independent ID. |

Read `result.structuredContent`. Check `ok`, `errors`, `pending` and
`job`. One supervised job at a time shares the model session. Copy
`voice.direction`, `voice.weights_bp` and the returned pin from a
completed performance for review. Read the new WAV relative to the
host model directory. MCP receives no authority to choose host paths.

## Reproduce the offline handoffs

With the release binaries built above, a trusted Python 3.10+ test driver
and both speech assets ready, close competing workers. On Linux the
test requires libseccomp. It denies sockets before creating any host.
On Windows disconnect networking. Use a new output folder each time.
For screenshots set `ECHO_VOICE_SHOTS` to an existing private directory
on a host with a working graphics backend.

```bash
kit=$(cd studio && cargo test --locked --offline --lib --no-run --message-format json |
  jq -r 'select(.executable != null) | .executable')
python3 -B scripts/offline-voice-demo.py --studio-test "$kit" \
  --data "$DUCK_ECHO_MODEL_HOME" --python "$DUCK_ECHO_SPEECH_PYTHON" \
  --out "$lab/hand-off" --exclusive
```

The test uses temporary copies of the two approved assets. It exercises
a real headless Studio test executable, separate CLI processes and live
MCP sessions. It assigns candidates before rendering and keeps the first
take as a test selection, without assuming owner preference. Hardware
playback and human listening remain separate checks. See the
[storage and identity contract](phase5-design.md#56c-voice-designer).
