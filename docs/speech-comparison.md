# Blind speech comparison | Phase 5.6

**Listen before reading the evidence.** Give a listener only the eight
files under `blind/`. Keep the transcripts, source names, measurements and
answer key away until they have saved their choices. Play A through D in
each set with the same volume and device. On the first pass, write down
unclear words. On replay judge naturalness, emphasis and tension separately.
Choose which delivery to keep per passage, allowing a tie or no decision.
Only the first exposure to a passage is unfamiliar. Repeating the text
and knowing an earlier demo can both influence what someone hears.

## One decision, two comparisons

Should the owner keep the original delivery for both passages? Compare
paragraph versus lines **within the original voice** first. Compare a
single candidate against the original **within the same context** next.
A preference between versions that differ on both axes cannot isolate
the cause. With two short texts this is an audition, not a general
ranking of voices.

- Use the [station passage](../examples/speech/neutral.json) and an
  [original horror passage](../examples/speech/horror.json). Preserve all
  three sentences and their punctuation. Send either a single line joined
  with one space or three lines through the same speech scene operation.
- Keep the [original style](speech-preview.md#direct-a-scene) as control.
  The only candidate is the existing alternate blend. Both use the same
  pinned Kokoro graph and style bank. Set 0.96 speed and zero added pause
  everywhere. Preserve leading and trailing sound, including quiet.
- Before rendering, assign replicate 1 to MCP generation and CLI review
  for listening, replicate 2 to CLI generation and MCP review for
  diagnostics. Generate all 16 in shuffled order. No selection by result.
  The OS supplies a fresh seed for order and labels. Sorting SHA-256 of
  `seed/group/name` permutes each passage separately and the generation
  order independently. This seed does not control inference.
- Keep every mono 24 kHz PCM16 source and its reply. After all renders,
  review each native file with the [independent recognizer](preview-review.md#optional-local-evidence).
  Inspect the aligned neighbors of “Then I heard” and other uncertain
  words. An omission in recognition is only a listening cue. A matching
  word does not guarantee clear pronunciation.
- Check every line hash and inserted frame count. For lines, use total
  quiet at each actual join. Paragraphs have no joins. Any acoustic
  estimate near a sentence boundary must be labeled as such. Context
  includes the natural quiet retained by separate inference calls.
- Match the eight listening copies using Duck Echo's gated BS.1770
  meter. Use a common target of −23 LUFS or lower to leave 4 dB sample
  headroom on every file. Multiply by one constant per take, round to
  PCM16 and remeasure within 0.05 LU of target. Keep frame counts.
  No trimming, compression, pitch processing or crossfades.

## Reproduce offline

Use a private local directory outside the repository. The existing
[trusted speech](speech-preview.md#separate-setup) and
[ASR](preview-review.md#optional-local-evidence) files and two Python
environments must already be present. Close Ear and other heavy jobs.
Run with assertions enabled from the repository root on Linux x86-64.
The driver denies socket creation on Linux. Elsewhere disconnect the
network first. It uses only these public example texts, including in
process arguments. Do not substitute private material.

```bash
cargo build --release --locked --offline -p duck-echo-cli -p duck-echo-mcp
python3 -B scripts/offline-speech-comparison.py \
  --data "$speech_assets" --python "$speech_python" \
  --asr "$asr_assets" --asr-python "$asr_python" \
  --out "$private/new-study" --exclusive
```

Use a new output path each time. The driver stages assets in a disposable
home, removes its generation model copies before recognition and checks
that a disposable project's files and history survive the jobs and a
guarded Undo. Keep the entire study private. `design.json` reconstructs
the assignment, `timings.json` gives execution order and wall times,
`receipts/` and `reports/` bind the files in `native/`, and `levels.json`
maps the listening copies back to their sources. An interrupted run is
incomplete. Keep it separate from a fresh study. TTS samples can vary
between runs, so use archived bytes for an exact replay. The default
voice, project format, renderer and real-time thread are unchanged.
