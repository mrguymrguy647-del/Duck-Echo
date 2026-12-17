# Phase 5.0 | Local model ownership

The original formant proposal remains a possible extension of the math
synthesizer. The expanded goal also includes optional offline speech and
singing. Keep generation out of playback, rendering and project loading.
5.0 uses no recordings. The optional [5.6D reference voice
path](reference-voice.md) has independent permissions and storage.
Direction cues request delivery without guaranteeing it. Keep provider and listening
evidence separate, and retain the original synthetic controls.
5.0 proves orchestration with a **test-only** Rust provider. It produces
a digest, never a voice. No account, network, installer, Python or GPU.

## Responsibility and trust

* Use the same Rust session in the CLI and MCP. A future Studio model
  panel should own its own session on a background thread, send bounded
  requests and display pending, success and error results on the frame
  thread. Studio has no new controls in 5.0. No file or model operation
  belongs in the audio callback.
* A person sets DUCK_ECHO_MODEL_HOME in the host launch environment to an
  existing, absolute, private local directory outside the project. This is
  a second, explicit capability. Without it model storage is disabled.
  The CLI treats its working directory as the project for this check.
  Keep the directory separate from Duck Forge and Duck Ear too. Never
  point it at an untrusted or shared writable tree. Use a local filesystem
  supporting locks and atomic publication (see below). Do not move files
  or substitute links while in use. Like the project Root checks, this
  assumes no hostile concurrent changes by another local process.
* A person stages a package as `model-ID/manifest.json` and sibling data
  files in that home. Both interfaces accept only IDs, never arbitrary
  paths, commands or URLs. Registration verifies the whole staged package
  and pins a separate manifest snapshot as `registered-ID.json`. Publish
  a synced file in the same directory without replacing an existing name.
  A crash can leave an ignored staging file. Re-registering
  identical metadata is safe. A different version needs a distinct ID or
  a fresh home in 5.0. No automatic upgrades, deletion or project writes.
  An interrupted publication may need re-registration after power loss.
* Only the currently running, trusted Duck Echo binary can be the child.
  No plugin search, shell, code from the package, downloaded weights or
  project configuration. Files are data only. Hashes detect change since
  registration. They cannot certify origin, license or quality. Approval
  of providers and distribution rights must be separate decisions.

## Registration storage requirements (5.0.1)

Use a private local directory with exclusive file creation, writes, sync,
same-directory moves without replacement, deletion and file locking.
On Windows, try a local NTFS directory outside the project and any synced
folders. Hard links are no longer required there. The restricted Windows
review found an access denial on hard links. A policy can also deny moves
or file attribute changes. The 5.0.1 component passed in the restricted Windows review. A full run on the target PC is pending.

The shared Rust code exclusively creates a random staging file, writes
the verified snapshot, syncs and closes it. It uses
`tempfile::TempPath::persist_noclobber`. In the locked version (3.27.0)
Windows normalizes staging attributes and uses
[MoveFileExW](https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-movefileexw)
with flags zero. This permits neither replacement nor cross-volume copy.
Linux uses [renameat2](https://man7.org/linux/man-pages/man2/rename.2.html)
with RENAME_NOREPLACE. On ENOSYS or EINVAL the library can use exclusive
hard-link creation and unlink instead. The destination appears complete
in either case. Readers never use staging names. Both paths require local
filesystem support for the corresponding atomic directory operation.

A collision checks the existing record through the usual bounded reader.
The same manifest succeeds without a rewrite, different metadata returns
`id_conflict`, and unreadable or malformed records stay untouched. On an
I/O failure, look at `errors[0].operation` and `os_error` (native number
when available) for `registry_io`. Check free space and permissions, or
choose a compatible DUCK_ECHO_MODEL_HOME and restart the host. Stage
the original packages and register again. Never hand-create a record.
Cleanup targets only the owned temporary file, on a best-effort basis.
A crash or denied deletion may leave one behind. Do not sweep other
writers' files. There is no guarantee of directory durability on power loss.

## Lifetime and resources

The MCP server owns at most one worker and one in-flight model job.
List and inspect read the registry. Verify reads every file against the
pinned record. Preflight checks integrity and the fixed test admission
budget before switching. Reject unknown needs and excess requirements,
even on a machine with ample memory. These are simulated policy limits
for the fixture, never measurements, reservations or OS memory caps.

Load, switch and probe return a job. Poll status until terminal, or
cancel that job by number. Do not queue a second operation or discard
an unobserved result. The one-shot CLI waits for completion and releases
everything on exit. Another process can inspect the same models, but
cannot control this session. Only the registry and local packages
persist. There is no automatic reload on restart.

A worker takes a nonblocking exclusive fs4 lock on the home's worker.lock
**before loading data** and holds it until exit. Never remove the lock
file. Its existence says nothing about ownership. Switching stops and
waits for A before starting B. There is an intentional gap where another
host can win the lock. In that case report busy and stay unloaded. Never
silently fall back. A rejected preflight leaves A intact. A later failure
can leave no model. Declare which actually holds. Other homes, Duck Ear,
older hosts and unrelated programs can overlap. Close or budget those
separately. A shared GPU scheduler and measured headroom are prerequisites
for heavier providers.

## What to reuse from Duck Ear

The Ear bridge has capped lines, request IDs, time limits, log draining,
process groups on Linux and a Windows job for descendants. The keeper
reuses a child, drops it on transport failure and stops it on idle.
Its installer uses a built-in catalog, sizes and SHA-256 checks, an
installation marker and a self-test before recording success. Its model
choices are distinct from verified availability. The bridge tests cover
shutdown on EOF, timeout and drop including a child of the Ear.

Reuse Duck Echo's SHA-256, the Ear cancellation flag and the same
ownership and bounded-wait principles. Leave its protocols and installer
alone. A test worker needs neither Python nor a process tree. It only
reads one-byte commands and replies in bounded JSON lines, one outstanding
command at a time. No stderr pipe to fill. On EOF it exits, even when
simulating a lost reply. On timeout, cancellation, protocol failure or
shutdown the host terminates and waits for the child. Explicit release
replaces the Ear idle policy. Waiting happens outside MCP dispatch.
Filesystem checks assume responsive local storage. A deadline cannot
interrupt kernel I/O. Future engines with subprocesses must contain the
whole tree, cap logs and authenticate their protocol and dependencies.

## 5.1 preview boundary

The restrictions on package code, project access, model homes and session
jobs still apply. The fixture schema, 64 KiB payload cap and simulated
budget are unchanged. A separate built-in ID for [speech](speech-preview.md)
selects two exact data pins outside the fixture registry. A trusted
operator provisions a private runtime and opts in before launch. For single text,
only English text, that ID and a deadline can come from the tool. Package
data never selects a binary, Python source, custom operator or path.
Standard input carries the text. The working directory is the trusted
runtime directory, isolated mode excludes project imports, and the child
receives a minimal environment. A trusted interpreter and local storage
are required. This is process isolation, not a sandbox for arbitrary code.

A Rust supervisor holds the same home lock through child termination
and WAV publication. On a separate I/O thread it checks reported capacity,
streams 64 KiB chunks through SHA-256 and sends a final authorization
only on success. The child receives immutable bytes once, with no second
path lookup. The ONNX graph is self-contained. The voice array reader
disallows pickle. Native libraries may allocate internal copies and
workspaces. The adapter uses no helper subprocesses. Linux uses a
parent-death signal with a parent PID check. Windows requires the existing
Ear kill-on-close job before the protocol starts. A missed deadline or
cancel terminates the child, closes the pipe and joins the transfer.
A blocked local filesystem call can still delay shutdown. On sudden host
death the host lock can disappear briefly before the terminating process
has fully exited. Confirm exit before restarting after a forced shutdown.

Available RAM is the lower of MemAvailable and visible cgroup v2 headroom
on Linux, or available physical and page-file capacity on Windows. It is
a point-in-time check. The speech threshold is independent of duck-test.
Use CPU only, no concurrent Ear or other heavyweight workloads. A fresh
process per job trades repeated initialization for reliable release.

Rust caps the metadata and audio stream, checks the duration ticks,
sample count, finite values, clipping, speech activity and both edges,
then uses the existing PCM encoder. Only after worker success does it
sync and publish a unique file without replacement. The JSON reply holds
the facts. There is no sidecar transaction. A crash can leave ignored
staging or a complete preview before a reply. Never sweep other writers'
files. The actor who enabled previews manages space and retention.

## 5.2 scene protocol

A [scene](speech-preview.md#direct-a-scene) uses the same session slot,
one lease and one deadline. Rust resolves the bounded lines and allowed
blends before admission. The final authorization carries the whole plan.
The adapter prepares pronunciations together, opens one CPU session and
reads the required synthetic arrays once. Each inference returns one
newline-terminated JSON header followed by the exact count of little-endian
float32 samples. A failure header aborts the job. No worker cache survives.

The host bounds each header to 1024 bytes, checks sequence, tokens, load
count and 600 frames per duration tick, and accounts for cumulative frames
and pauses before extending the buffer. Each segment passes the same edge,
activity, clipping and format checks as single text. Only the host appends
digital silence. An atomic line count lets status report progress without
touching sample memory. Truncation, trailing bytes or a failed exit abort
publication. After clean exit the combined buffer passes validation again
and the host publishes one complete file under the lease. Preview data
never enters project History or the real-time callback.

## 5.3 song preview

The [song preview](song-preview.md) is a sibling of speech. It uses
the same numbered session, one worker lease, capacity check, streaming
digest, prefix-limited control messages and no-replace publication.
There is no new registry provider. Only the host selects an embedded
adapter and the operator selects a trusted interpreter. The CPU worker
uses native threads and no subprocesses. Linux checks its parent after
arming the parent-death signal. Windows assigns a kill-on-close job
before sending the first byte. The deadline and cancellation checks
remain independent of blocking pipe reads. The same local storage and
sudden-death limitations as speech apply.

The vocal path streams 417,721,539 bytes in ten pinned files. The
worker receives sizes, then opaque bytes, then a single authorized
plan after the last digest matches. It cannot reopen any asset by path.
Only that plan permits dictionary processing and model load. The four
CPU sessions cover a linguistic encoder, variance prediction, acoustic
generation and vocoding. Internal note and phoneme times are derived
from the arrangement and dictionary. The instrumental path skips all
weights and renders the motif with a synth lead. Neither path calls
the math renderer. There is no output cache. The original worker
fixture budget still applies only to the fixture.

The worker reports one load event, six ordered phrase completions and
one exact-size stereo float stream. Rust checks the header against the
request before allocating PCM, requires EOF and a successful exit,
checks sample finiteness, clipping, activity and edges, and encodes one
WAV outside the project. One atomic progress value reports stage and
phrase count. A failure cannot publish a fragment. The 180-second
ceiling is specific to song jobs. A Linux CPU pilot needed about 38 s
for six sung phrases alone. Native runtime memory and CPU time vary.

## 5.4 Score and export

The [score](song-preview.md#edit-the-melody--version-1) belongs only to
song_preview. The 5.3 worker description above is historical. The new
planner runs inside the session job under the same exclusive lease.
Rust parses the small integer score, checks its bounds and resolves
the original template when omitted. It verifies only the 3,618,488-byte
dictionary for vocal planning. It retains that bounded buffer briefly,
extracts the needed pronunciations and releases it before graph transfer.
The returned phoneme durations and vowel targets are the exact grid
sent to the embedded adapter. Inspection ends here. No Python or
model weights are needed for this step.

For vocal audio the remaining nine files stream once under the normal
capacity and digest checks. The authorized JSON plan is bounded by the
six lines, 54 notes and fixed dictionary, with a 64 KiB worker read
limit. It contains the computed lines, mode flags, description and
duration. The adapter never reads user-defined program text. The synth
uses the same nominal notes without requiring the lexicon or graphs.
The four CPU sessions and six progress events for a vocal render stay
unchanged. In addition to the stereo mix, scored jobs return the actual
mono lead and stereo accompaniment as little-endian float32 blocks in
that order. Rust expects exactly 20 bytes per frame in total, rejects
truncation or trailing bytes and waits for clean exit. A single-mix job
still uses 8 bytes per frame. No worker lives through publication.

The host validates and encodes each stream before creating a unique
private song-parts directory. It uses exclusive creation and sync for
each WAV, then writes and syncs a manifest with role, frame count and
digest for each file. After a final cancellation and deadline check,
the no-replace move of the marker to complete.json commits the set.
Successful publication wins a cancellation race. All readers must
require this marker and verify hashes. A normal error drops the owned
temporary directory. An abrupt exit may leave an ignored uncommitted
directory, or a complete set before acknowledgment. No global cleanup
or power-loss directory durability is promised. These rules apply only
to scores. A legacy call still uses single-file publication.

## 5.5 Read-only review

Use [the preview review contract](preview-review.md) after receiving
the terminal result. The shared Rust session runs a separate job that
takes the same model-home lease. Scored markers now include an additive
plan field under the original digest boundary. The marker is private
because it includes word labels. Speech binds the retained terminal
timings and reference words to its WAV digest without a new file.
Old receipts can still support partial evidence. A separately requested
comparison can change only pitch targets. It cannot change timing,
replace original intent or write anything back.

The optional ASR child uses the existing supervised bootstrap, capacity
check, pinned data transfer and process lifetime. It receives no text.
The ordinary Ear keeper caches answers and can outlive a call. Private
reviews instead use a one-shot score call through the same bridge with
no answer cache or log. Neither lease protects against independent
services using other homes. Run these checks serially in private.

## 5.6C Voice Designer

[User guide, API and replay](voice-designer.md). This prototype builds
on 5.6. The 5.6B measurements and listening scores were unavailable.
Kokoro is provisional because it already runs offline under supervision
and exposes native style tensors that can be composed and recovered.
No comparison with untested providers, attribution of owner preference,
or change of default follows from that choice.

### Identity, draft and direction

* A v1 `Profile` describes one immutable revision. Its name and original
  English design notes are labels. The speaker contract is the exact
  graph, voice bank, revision, CPU runtime and integer mixture. The
  editable design belongs to an audition. A performance resolves its
  complete pin and ignores the draft blend. Changing one line cannot
  publish a voice.
* The low palette uses `am_puck`, `am_michael`, `am_fenrir`, `am_onyx`
  in that order. High uses `af_bella`, `af_heart`, `af_kore`, `af_sarah`.
  For integers w (warmth) and t (texture) in 0–100 the four weights in
  basis points are `(100-w)*(100-t)`, `w*(100-t)`, `(100-w)*t`, `w*t`.
  The Rust host fixes the keys and recomputes the weights on import.
  The existing adapter combines the corresponding style rows at the
  current token length, in key order, and passes the result to Kokoro.
  The weights sum to 10,000. This permits custom interpolation and
  single-axis changes. Endpoints can reproduce a single bank style.
  The slider names are subjective. The description never becomes an
  arbitrary model instruction. No recording or speaker embedding input.
* Each audition uses the exact draft and two variations, switching one
  axis at a time by 50 points. All use speed 0.96, identical words and
  one supervisor job. Rust slices the verified output and applies a
  fixed gain per take toward a common integrated loudness target of
  −23 LUFS or lower for sample peak headroom. It verifies the quantized
  results within 0.05 LU. These mono 24 kHz PCM16 files stay private.
  Blind listening copies can use a lower common target for true peaks.
* A saved speaker restores a native conditioning recipe. The style rows
  depend on the words and neural inference can vary on repeated runs.
  Hashes detect data drift. They cannot certify perceived continuity.
  A keyword suggestion is approximate. Missing resources allow preview
  only if a verified local take exists. No substitution. Keep owner
  judgments of identity, naturalness and acting separate.

### Publication and trust

One v1 scene in `dialogue.echo` is a normal project document. A write
checks the expected SHA-256 of its exact previous bytes (or `new`),
validates the scene and newly selected pin, then repeats the comparison
under the existing transaction lock. Shared Undo uses the distinct
history revision. Restoring identical bytes restores the same content
token. The token is not a history generation counter. Performance takes
a read-locked snapshot and releases the lock before inference. The
receipt identifies that snapshot even if another actor subsequently
edits the project. A render never writes the scene. Studio serializes
these jobs on its storage queue. Playback reads and validates on that
queue, then uses an owned PCM buffer in a dedicated output stream.

The trusted operator configures `DUCK_ECHO_VOICE_HOME` separately.
The only portable object is `{profile,sha256}`. SHA-256 covers the
compact serde JSON of the v1 Rust profile in declaration order, with
nested fields of provider and weight maps in sorted order. Use the
export operation to encode it. It contains no scene words, take keys,
WAVs, model files, machine paths or executable code. Treat names and
descriptions as public. The checksum is not a signature. Inspect
publisher, rights and local prerequisites separately. Only the pinned
provider is accepted. Importing into an empty library may introduce
an isolated revision without its ancestors.

A pin contains an opaque 128-bit ID in lowercase hex, a positive u32
revision and the exact profile digest. Publication holds the library
writer lock through the latest-parent check and no-replace install of
`voice-ID-REV.json`. Reads use immutable records. A second digest binds
the local record to its optional take. The content-addressed WAV and
receipt under `auditions/` publish before a profile can point to them.
Each publication syncs a private file, installs it in the same directory
without replacing a name and syncs the directory on Unix. A process
crash can leave ignored stages or unreferenced takes. An exact retry
can reuse matching take data or an identical import. Refresh before
retrying an ambiguous save, especially for a fresh ID. Conflicting
imports require cancellation or an explicit independent copy. Keep a
backup of the whole library. No automatic pruning or repair of damaged
data. Process-exit tests do not establish power-loss durability on every
filesystem.

Maximum request size is 32 KiB. Scene and record reads are limited to
16 KiB, names to 60 characters and descriptions to 240. List reads at
most 512 revisions, scans at most 8,192 directory entries and returns
20 records per page. The take directory stays outside that enumeration.
Audio reads cap at 1,440,044 bytes per file. Repeated auditions and
previews consume disk. The trusted-local-filesystem assumptions above
still apply, including no malicious races swapping paths. See
[speech limits](speech-preview.md) for the optional worker environment.

## Later audio and decisions still open

Generate into staging outside the project. Let a person or agent audition
and explicitly accept a local asset. Validate its format, duration, levels,
content hash and rights. Record provenance (provider, model revision,
settings and seed) and commit the asset and reference through shared
transactional edits with guarded Undo. Future renders read only verified
pinned bytes, fail visibly on a missing or changed asset and never call
a model. Regeneration is a separate edit. No recipe field changes here.

For future provider evaluations, review VoxCPM2 for speech and emotion design, ACE-Step for
song generation, DiffSinger for note-level singing and Duck Ear for
evaluation as **candidates only**. Verify code, weights, training and
output rights, provenance and voice safety, offline installation and
operation with networking denied, dependency isolation, device support,
startup, peak RAM and VRAM including concurrent use on the 12 GB RTX 4070
and 32 GB Windows 11 PC, cleanup after faults, and listening quality
with human review. None of these backend claims follows from this test.

## Try it with local data

Build with the cached dependencies. Put a **copy** of the two folders in
`examples/models` into a separate empty directory. The tiny original text
fixtures are dedicated to the public domain under CC0-1.0. Set
`DUCK_ECHO_MODEL_HOME` for this process to that directory's absolute path.
Use a working directory outside that directory. With the binaries on PATH:

```text
duck-echo model list
duck-echo model register a
duck-echo model register b
duck-echo model inspect a
duck-echo model verify b
duck-echo model load a
duck-echo model probe a
duck-echo model switch a b
duck-echo model status
duck-echo model unload
```

Every CLI model command returns JSON. Probe loads its own model. Switch
takes the starting and target IDs. The initial load is a snapshot. The
final state is unloaded. Status and unload only concern that invocation.

With the same environment, launch `duck-echo-mcp --root PROJECT`. Without
the variable there is no additional tool in discovery. Call the single
`model` tool with these arguments. Repeat status while pending after each
load, probe or switch. Check ok and active before continuing.

```jsonl
{"action":"list"}
{"action":"inspect","id":"a"}
{"action":"verify","id":"b"}
{"action":"load","id":"a"}
{"action":"status"}
{"action":"probe","id":"a"}
{"action":"status"}
{"action":"switch","id":"b"}
{"action":"status"}
{"action":"unload"}
```

MCP registration also takes an ID, e.g. `{"action":"register","id":"a"}`.
A worker deadline is 5000 ms by default. Set `timeout_ms` from 1 to
30000 on load, switch or probe. Probe alone accepts deliberate test faults
`stall` and `crash`. Send `{"action":"cancel","job":4}` with the actual
outstanding job number on that connection. Never reuse it after restart.
A completed result wins a cancellation race. Otherwise cancellation,
timeout or failure releases the worker and returns a diagnostic. Status
collects a terminal result once. Pending success only acknowledges the
request. Check errors, state and PID before taking the next step. Other
project tools remain available while waiting. Unload is session-wide.

Schema 1 JSON uses the exact fields in the fixtures. IDs contain 1–48
lowercase ASCII letters, digits or hyphens. Use a printable version and
license string up to 96 bytes each. Operations must be `["probe"]` and
provider `duck-test`. Supply 1–8 distinct flat names beginning with
`data-` (lowercase ASCII letters, digits, hyphens, dots or underscores,
at most 64 bytes, no final dot). Each file has a positive byte count
and a SHA-256 hex digest. Total data is capped at 64 KiB and metadata
at 8 KiB. Probe returns the SHA-256 of the checked bytes concatenated
in manifest order. `ram_mib` and `vram_mib` are optional unsigned
integers. Missing or null is unknown. Zero is an explicit declaration.
The simulated test budget is 64 MiB RAM and 0 MiB VRAM. Inspection
evaluates declarations only. Registration and verification check bytes
even if the model is inadmissible. Restore damaged data from a trusted
copy. The worker checks the pinned manifest and data again under lease.
This small synchronous host preflight must move off the dispatch thread
before supporting large packages.
