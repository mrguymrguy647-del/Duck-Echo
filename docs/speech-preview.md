# Dry English speech previews | experimental 5.1 and 5.2

Use a disposable project and a separate, private model home. Do not enable
this option for an untrusted client. It grants the ability to spend CPU
and create files. A **single** preview creates at most 30 seconds of mono
24 kHz signed 16-bit PCM. Repeated jobs consume disk until you remove the
previews. No implicit import, music, reverb, voice reference, cloning, GPU,
downloads, telemetry or renderer change. Treat text, shell history, tool
transcripts and output as potentially sensitive. Use original short lines.

For custom blends, a private library and pinned revisions in Studio, CLI
and MCP, see [Voice Designer](voice-designer.md).

For a fixed-speed comparison of paragraph and separate sentence
delivery, see the [blind listening protocol](speech-comparison.md).

## Separate setup

Linux x86-64 with cgroup v2 and CPython 3.12 was tested. Windows x64 support
is experimental and awaits verification on the intended PC. Use a trusted
Python runtime outside projects and model storage. Close Duck Ear, other
model homes and other heavy applications first. Use a single shared model
home. The exclusive flag confirms this operator check. It cannot stop
unrelated programs from starting. Below 4096 MiB of reported available
RAM or on unknown capacity, the operation refuses to run. This is headroom
for CPU inference, not a memory reservation or a measure of VRAM.

Build the full CLI and MCP with the cached Rust dependencies. The next
commands are an example for Bash. Run the setup only with permission to
download public packages. Review the [model release](https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.1)
and [provider terms](https://github.com/hexgrad/kokoro) first. Use a new
private local directory. Leave models and the environment out of Git.

```bash
cargo build --locked --offline --release -p duck-echo-cli -p duck-echo-mcp
bin="$PWD/target/release"
lab=$(mktemp -d)
mkdir "$lab/models" "$lab/project"
python3.12 -m venv "$lab/runtime"
"$lab/runtime/bin/python" -m pip install --only-binary=:all: -r scripts/speech-requirements.txt
for file in kokoro-v1.0.onnx voices-v1.0.bin; do
  curl -fL "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/$file" -o "$lab/models/$file"
done
(cd "$lab/models" && sha256sum kokoro-v1.0.onnx voices-v1.0.bin)
```

Match both pins below. The release tag alone is insufficient because
assets have been replaced upstream. The operation checks every byte on
every run. No registration records or Python files go in the model folder.

| File | Bytes | SHA-256 |
|---|---:|---|
| kokoro-v1.0.onnx | 325505369 | `beb0d1848dee9a49da392cc3df26958d46cfa35d321edf434f52949153f0df3a` |
| voices-v1.0.bin | 28214398 | `bca610b8308e8d99f32e6fe4197e7ec01679264efed0cac9140fe9c29f1fbf7d` |

## Offline use

Disconnect or deny networking for verification. No setup command runs
during generation. The CLI treats the current directory as the project.
The trusted operator chooses the Python executable and model home before
launch. The speech ID is independent of registry IDs and the fixed test
budget only applies to duck-test. Do not put the Python environment in
any folder writable by a project, model package or agent.

```bash
export DUCK_ECHO_MODEL_HOME="$lab/models"
export DUCK_ECHO_SPEECH_PYTHON="$lab/runtime/bin/python"
export DUCK_ECHO_SPEECH_EXCLUSIVE=1
cd "$lab/project"
"$bin/duck-echo" model speech-preview kokoro-v1 "Could you put the blue cup on the kitchen table?"
"$bin/duck-echo" model speech-preview kokoro-v1 "At seven forty-five, the last train left the station. I thought we were alone. Then I heard someone laughing on the empty platform." --timeout-ms 30000
```

The CLI waits for its numbered job and prints one JSON object. On success
join `preview.file` to the configured model home. Save the reply for
provenance. It contains text, a fixed synthetic style blend, speed, provider,
pins, measurements, SHA-256 and the released PID. The model offers no
seed input here. Expect variation. On failure check `errors[0]` for code,
path and suggestion. No fallback. CLI exit 2 denotes refusal or failure.

For MCP launch `"$bin/duck-echo-mcp" --root .` with the same environment.
Call the **model** tool. These are argument objects in call order.

```jsonl
{"action":"speech_preview","id":"kokoro-v1","text":"Could you put the blue cup on the kitchen table?","timeout_ms":30000}
{"action":"status"}
```

Poll status until pending is false, then check ok. To stop a pending job
use `{"action":"cancel","job":1}` with its actual number. No queue.
An unread result occupies the slot. A completed publication can win the
race. Unload refuses while pending. After completion the worker is already
gone. Explicitly unload a test model before starting a preview.
The deadline range is 1–30000 ms. Spell out numbers. Use up to 180 English
ASCII letters, spaces, apostrophes, hyphens and basic punctuation (. , ! ?).
The adapter rejects unknown phones and more than 240 tokens.

## Direct a scene

Use the same opt-in, model home and runtime. The single-text command and
MCP action above still take only one text with fixed settings. The two
scene examples change only the speed of "I thought we were alone." and
the silence added immediately afterwards. The CLI takes the JSON itself.
To read the examples in Bash, start at the repository root with the
variables from setup and offline use.

```bash
for version in neutral directed; do
  scene=$(cat "examples/speech/$version.json")
  (cd "$lab/project" && "$bin/duck-echo" model speech-scene kokoro-v1 "$scene")
done
```

For MCP send **one** of these argument objects to the **model** tool,
then poll with `{"action":"status"}` before starting another job.

```jsonl
{"action":"speech_scene","id":"kokoro-v1","scene":{"style":"original","lines":[{"text":"At seven forty-five, the last train left the station."},{"text":"I thought we were alone.","speed":0.96,"pause_after_ms":0},{"text":"Then I heard someone laughing on the empty platform."}]}}
{"action":"speech_scene","id":"kokoro-v1","scene":{"style":"original","lines":[{"text":"At seven forty-five, the last train left the station."},{"text":"I thought we were alone.","speed":0.72,"pause_after_ms":650},{"text":"Then I heard someone laughing on the empty platform."}]}}
```

- Supply 1–6 ordered objects in `lines`. Each needs a `text` with at
  least one letter. The English rules above apply across the whole
  scene, including a space per break for the 180-character limit.
  Pronunciation has a shared 240-token budget.
- Line `speed` is a finite Kokoro rate from 0.70 through 1.30, default
  0.96. Smaller values generally slow speech. Actual length depends on
  the model. Splitting a paragraph also changes phrasing and padding.
- Line `pause_after_ms` adds 0–2000 whole milliseconds of digital
  silence, default zero. Only zero is allowed on the last line.
  The host preserves the model's own quiet edges in full. A requested
  650 ms adds 15,600 zero frames to whatever quiet is already there.
- Scene `style` defaults to `original`. A line may override it.
  In the order af_heart, af_bella, af_sarah the fixed synthetic blends
  are 52/31/17 percent for `original` and 20/20/60 for `alternate`.
  These control the style vector. There is no trained emotion control.
  Unsupported fields, presets and nulls are errors. Never combine a
  top-level `text` with a scene.
- The **whole job** has the same 1–30000 ms deadline as single text,
  default 30000 (`--timeout-ms` or `timeout_ms`). Audio including added
  silence cannot exceed 720,000 frames. A slow machine may time out
  even on a valid scene. Shorten the request and submit a fresh job.

Pending scene replies include `target.line_count` and `completed_lines`
validated in memory. Cancel by job as above. Only final success returns
a WAV. A line failure can report zero-based `line_index`. No partial WAV
is available. On success `lines` lists effective settings, token counts,
inference milliseconds and half-open frame boundaries. Slice from
`start_frame` up to but excluding `end_frame` to recover the entire native
segment. Its PCM16 WAV digest is `wav_sha256`. Skip `inserted_frames`
before the next line. The full result includes `preview.frames`,
`preview.sha256`, model identity, `worker` counters and times, and
`completion_ms` from worker startup through publication. Repeated runs
can yield different bytes even with identical settings.

## Recheck

From the repository root with both binaries built, an isolated runtime,
verified data and other heavy applications stopped, use Linux and
libseccomp. Supply a new output path. The driver copies the two assets
to a disposable folder before testing corruption and cancellation.

```bash
python3 scripts/offline-speech-demo.py --data "$lab/models" --python "$lab/runtime/bin/python" --exclusive --out "$lab/evidence"
python3 scripts/offline-scene-demo.py --data "$lab/models" --python "$lab/runtime/bin/python" --exclusive --out "$lab/scenes"
```

Listen for timing, intelligibility, tone changes and cut-off syllables.
Automated level and duration checks cannot establish natural delivery.
No production or redistribution approval follows from these tests.

## Check the completed take

Keep the terminal `review` object private. Pass it to
[`model review`](preview-review.md) for local measurements, optional
evidence and a short list of listening regions. Wait for the generation
job to finish first. The review never changes the preview or project.
