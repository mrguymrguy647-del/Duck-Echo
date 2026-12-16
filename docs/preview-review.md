# Review an offline preview | Phase 5.5

Use the **terminal** reply from a [speech or scene](speech-preview.md) or
[song](song-preview.md) job. Wait for the generator to exit. Save its
`review` object privately alongside the reply. It contains either a
single WAV name and SHA-256 (plus a speech receipt when appropriate),
or the name and SHA-256 of a completion marker. These are disposable
private outputs, outside the project. No Studio control or automatic
listening was added.

## Ask once, then listen

Set `DUCK_ECHO_MODEL_HOME` at host launch as for generation. A local
directory dedicated to one trusted user is required. No other setting,
model, network, installation or project edit is needed for PCM review.
With the terminal result in a private file called `reply.json` outside
your project, in a shell with Python 3 and Duck Echo on the path, run

```sh
python3 -c 'import json,sys; print(json.dumps(json.load(sys.stdin)["review"]))' < reply.json | duck-echo model review -
```

The CLI accepts a JSON argument or `-` for stdin. Prefer stdin to avoid
putting words in command history and process listings. Allow at most
32 KiB UTF-8. The optional `--timeout-ms` accepts 1–30000, default 30000.
In MCP call the existing `model` tool with the same object and poll
`status` until `pending` is false. In Python, given a connected MCP
client and the terminal generation reply, the arguments are

```python
args = {"action": "review", "review": reply["review"], "timeout_ms": 30000}
poll = {"action": "status"}
# To interrupt, use the job number returned by THIS review submission.
cancel = {"action": "cancel", "job": submission["job"]}
```

Read `report.summary`, then play the specified `role` over each
`report.listen[].listen.seconds` interval. `evidence` is the precise
interval and `action` suggests what to check. Use `integrity`,
`speech_timing`, `words`, `notes` and `ear` for the details. The report
is version 1, at most 128 KiB compact JSON, with up to four listening
regions. All intervals are zero-based and half-open. Channels, lines and
syllables start at one. Note indices and original whitespace word indices
within each line start at zero. Success means the check ran. A measured
value can itself indicate a problem. Suspected means listen first,
inconclusive means insufficient evidence, unavailable means missing
support or inputs, and inapplicable means the check does not fit the
source. There is no composite score. Keep reports private.

The four suggestions put warnings about the finished mix ahead of
isolated part warnings. Within each group, higher priority comes first.
A clean mix does not displace an actual part warning. When reviewing
a specific part, inspect its own integrity and note evidence even if
the short list is full. For human evaluation of speech, use the
[blind listening protocol](speech-comparison.md) before reading words.

For an explicit pitch comparison on the **same** grid, copy
`edited_reply["review"]` and set its `comparison` to
`original_reply["score"]`. Only MIDI may differ. Check
`notes.evaluated`, both score digests, each original MIDI and the
effective target including any offset. Remove `comparison` to recheck the
source. The comparison never changes the recording or its provenance.

## Evidence and boundaries

* The issuer uses only `preview-<32 lowercase hex>.wav` or
  `song-parts-<24 ASCII alphanumerics>/complete.json`. No user path, URL,
  model option, scan or fallback file. Speech is 24 kHz mono, 0.2–30 s.
  Songs are 44.1 kHz, 30–35 s in 10 ms increments. The only accepted WAV
  is the producer's canonical 44-byte header and exact PCM16 payload.
  Regular-file, directory and link checks precede bounded reads. One
  checked snapshot supplies analysis and optional workers. Missing,
  changed, malformed, misaligned or uncommitted data fails the operation.
* New version-1 song markers also carry a `plan` with the explicit score,
  offset and ordered resolved intervals, including the word label when
  sung. Treat the marker as private text. Its digest binds the plan,
  roles, paths and three file hashes to the retained terminal response.
  Role, frame zero, channel count, sample rate, length, digest, score
  structure, grid and interval bounds are checked. Lead is mono. Both
  backing and mix are stereo. The delayed, saturated and faded master
  cannot be checked by summing the stems. The raw backing can have a
  nonzero last sample even when the master ends cleanly.
* With older single files pass just `file` and `sha256` from
  `reply.preview`. Expect PCM measurements only. With a 5.4 set pass
  `reply.manifest`. All three parts are checked even without a score.
  To also supply authentic older timing from the same retained reply,
  the following adapter is explicit and always labeled `external_legacy`.
  A new marker refuses a legacy plan. No score is guessed or regenerated.

```python
review = dict(reply["manifest"])
keys = ("start_frame", "end_frame", "onset_frame", "vowel_end_frame", "word")
review["legacy_plan"] = {
    "score": reply["score"],
    "offset": reply["grid"]["octave_offset_semitones"],
    "targets": [{k: note.get(k) for k in keys}
                for line in reply["lines"] for note in line["notes"]],
}
```

* Speech uses a terminal receipt with a SHA-256 over the compact sorted
  JSON array of file name, WAV digest and line descriptions. Its text,
  line frames, pause settings and slice hashes come from generation.
  Retain the original receipt. Digests catch accidental substitutions.
  They provide no authentication against someone who replaces both
  evidence and receipt. The same trust requirement applies to the model
  directory and host-configured executables. Do not allow concurrent
  hostile filesystem writers. An existing project's recipe, History and
  text never participate in review.
* A per-home worker lock spans the request. A second job, unread result
  or loaded fixture blocks review. Progress moves through opening,
  integrity, timing, ASR, Ear and summarizing. Optional steps can be
  skipped. The supervisor checks deadlines and cancellation during
  reads, analysis, transfers and worker waits. OS file I/O and individual
  decoder operations can delay cancellation. Closing an MCP session
  cancels and joins the job. Reopen with the same home and receipt.
  A forced host termination can leave private staging files. Review
  neither searches for nor adopts them.

## Interpreting measurements

**Integrity.** Peak and RMS are linear full-scale ratios and dBFS
(`null` for zero). The Duck Echo clip threshold is 0.99. Full-scale
rail samples and the longest run per channel are separate. The quiet
peak threshold is 0.001. The edge check uses the Duck Echo ending test
and the 0.03 boundary threshold. The longest digital gap of at least
40 ms with 10 ms flanks above 0.03 RMS and the first isolated impulse
with both jumps above 0.5 and similar neighbors are heuristics. They can
miss a soft splice, or flag a deliberate silence or percussion attack.

**Speech.** Exact frame accounting and WAV slice hashes check assembly.
Measure consecutive complete 10 ms windows below −45 dBFS RMS at each
line boundary. Add this tail and head to verified inserted zeros to
estimate acoustic quiet. Quantization loses less than 20 ms across both
edges. Noise and threshold choice can change it further. A nonzero
insert has no reported total. A slice match establishes identical bytes
even if a word sounds blurred.

**Notes.** For each isolated lead sustain take five positions between
10% and 90% of the valid window starts. Overlapping windows give
correlated evidence. A short sustain can have fewer distinct windows.
Low-pass by averaging triples. At 14.7 kHz take the first deep local
minimum of the cumulative mean normalized squared difference, then
interpolate the lag. The target pitch never enters the estimator.
Report up to five [start frame, Hz or null] pairs. Require at least
three voiced windows. Only then compare the log-frequency median to
equal temperament with A4 at 440 Hz. Synth targets include +12 semitones.
A deviation over 50 cents, a span over 100 cents or an octave error
warrants checking. A null frequency means weak, short or unvoiced
evidence. Harmonics can yield a wrong octave.

Keep nominal ticks, resolved onset, vowel sustain and end distinct.
A dry-lead rest runs from the resolved end to the next planned onset.
Show every complete 10 ms block count. Flag three consecutive active
blocks or whole-rest RMS at or above −45 dBFS. Short releases can cross
the threshold at an edge. Energy alone cannot locate phonemes or prove
pronunciation. Listen to the same interval in isolation and in the mix.

## Optional local evidence

Stop other model workloads, including any regular Duck Ear keeper, and
set `DUCK_ECHO_REVIEW_EXCLUSIVE=1` at launch. The ordinary Ear keeper,
other homes and unrelated processes have separate lifetimes. This flag
is a human assertion. Never rely on it as a global lock. The reviewer
runs ASR and then Ear sequentially, after generation has released its
worker. It performs no installation. No client-selected executable,
prompt, asset path or network service is accepted.

* Add `"asr":true` to a **speech** review. Point
  `DUCK_ECHO_REVIEW_PYTHON` at an absolute trusted external Python with
  sherpa-onnx 1.12.40 and NumPy 2.2.6. Use the LibriSpeech small
  Zipformer transducer dated 2023-05-16. Place the four flat files named
  and SHA-256 pinned in
  [words.rs](../crates/duck-echo-tools/src/models/review/words.rs)
  in the private model home. The supervised CPU child checks at least
  4096 MiB available RAM. Allow another 95 MB of temporary disk for
  verified copies because Sherpa opens paths. It receives only staged
  asset names, frame count and the speech PCM. Inference uses the
  model's 16 kHz features, modified beam search and two threads. The host
  aligns after exit using unit edit distance, lowercase English letters,
  split hyphens and retained word indices. A two-word split with the
  same concatenated letters gets a separate uncertain boundary label.
  Token starts are approximate. A deletion is bracketed by recognized
  neighbors. Short words, contractions and punctuation are ambiguous.
  No singing transcription or text rewriting.
* Add `"ear":true` for the installed Duck Ear score bridge or a trusted
  host-named absolute program. A named Python script also needs an
  absolute `DUCK_ECHO_EAR_PYTHON`. The temporary first 30 seconds or less
  of speech or mix are scored against a fixed broad category. This is a
  preset-relative semantic match only. A stub is always unavailable.
  A model may crop the input further. No separate description server,
  logging, answer cache or automatic model download. A missing model
  cannot confer a pass. An incomplete ASR installation or crashed ASR
  worker yields an explicit error. Retry without the optional flag for
  independent PCM checks.

Run `python3 -B scripts/offline-review-demo.py --out NEW_FOLDER` after
building both release binaries. It drives CLI and MCP on controls.
For the full Linux test run the existing offline demos into fresh
subfolders `score`, `single` and `scenes`, then add
`--fresh PARENT --asr TRUSTED_FILES --python TRUSTED_PYTHON --exclusive`.
Only fresh synthetic speech enters the recognizer. Keep these private
outputs outside source control.
