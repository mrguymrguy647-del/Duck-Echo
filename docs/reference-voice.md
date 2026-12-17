# Private reference voices · 5.6D

Use a recording of yourself or a speaker who has explicitly permitted this
purpose, these projects, local generation and any agent use. A declaration
cannot establish identity or rights. Keep the original, reference library,
test results and generated audio private. This feature is experimental.
The existing [synthetic designer](voice-designer.md) works independently.

## Set up the library

Use a **dedicated, empty, owner-only local directory** outside every project,
Duck Forge, agent workspace, repository, sync folder, model and runtime
directory. Never grant an agent filesystem access to this directory. Avoid
links, junctions, hard links, network volumes, synchronized backups and
shared OS accounts. Set `DUCK_ECHO_CLONE_HOME` in the host environment
before launch. The library, playback and permissions work without Python
or model weights.

On Windows 11 open PowerShell from the checkout. Use a fresh private
location and check that your user is the only account with granted access.
Keep the account and the computer protected, preferably with disk encryption.

```powershell
$base = Join-Path $env:LOCALAPPDATA DuckEchoPrivate
$env:DUCK_ECHO_CLONE_HOME = Join-Path $base References
New-Item -ItemType Directory -Path $env:DUCK_ECHO_CLONE_HOME -ErrorAction Stop
$me = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
icacls $env:DUCK_ECHO_CLONE_HOME /inheritance:r /grant:r "${me}:(OI)(CI)F"
icacls $env:DUCK_ECHO_CLONE_HOME
cargo build --locked --release -p duck-echo-cli -p duck-echo-mcp
cargo build --locked --release --manifest-path studio/Cargo.toml --bin DuckEchoStudio
.\studio\target\release\DuckEchoStudio.exe
```

On Linux create the directory with mode 0700. Use a real absolute path. A Git worktree ancestor blocks enrollment and library access.
Duck Echo checks mode on Unix. On Windows the operator must check ACLs.
Files use OS permissions and are unencrypted at the application level.
The operator, host OS, interpreter, runtime and model must be trusted.
Any program that can run arbitrary commands as this user can bypass this
interface. Give an agent only the scoped tool transport.

## Studio

1. Confirm the current sounds project. Choose **Reference voice** next to
   **Voice Designer**. Use **New reference** and **Choose WAV**. Choose a
   dry 5–15 second recording of one speaker outside projects and private
   storage. Use 16-bit PCM mono or stereo, 16–48 kHz, at most 4 MiB.
2. Check format, length, near-clipped sample count and quiet-window level.
   Listen with **Play recording**. Use **Stop audio** to release playback.
   A high tenth percentile of 20 ms RMS levels (above −40 dBFS) can mean
   room noise or continuous speech. Listen for echo, distortion and other
   voices. Near-silence, excessive clipping and stereo cancellation can
   block import. A changed PCM digest requires another review.
3. Give a non-sensitive display name. Select the correct speaker declaration.
   Only enter an exact transcript supplied by that speaker. Check punctuation
   and words. Leave it off when uncertain. Keep it out of prompts and logs.
4. Select **Audition**, **Game preview** or **Video preview**. The grant covers
   this project and this use only. Approve trusted agents separately if
   authorized. Check the permission statement and choose **Save reference**.
   Agents with a grant can request transcript assistance if you enabled it.
   Uses describe approved previews. Distribution needs separate rights.
5. After provider setup, select a voice and approved use. Enter up to six
   lines, 240 ASCII characters each, 480 total. Select a direction for each.
   **Generate take** runs one batch. Monitor the stage or cancel. Review
   from **Play take**, using zero-based line indexes. Paste a returned
   `synthetic-…` take ID to review earlier audio. The displayed measurements
   describe the last generated batch. Working fields reset on leaving the
   screen. Nothing on this screen is a shared scene or an Undo step.
6. In a second project, choose the same saved voice. Verify the project and
   purpose and choose **Update this grant** after fresh consent. This replaces
   that single grant, preserves the others and advances the revision globally.
   Clear the agent checkbox and update to remove agent access for that grant.
   Refresh clients and check the new pin before speaking. Moving a project
   can require reapproval. Revoke and re-enroll to remove all permissions.
7. **Revoke and remove** disables the ID everywhere, invalidates pending
   publication and removes the app's recording, transcript and active record.
   The original recording, an opaque tombstone and previously published takes
   remain. Deleting a take directory privately is the operator's decision.
   Revocation cannot recall copies, exported audio, OS caches or backups.
   Use **Refresh library** and retry removal of an incomplete entry after
   closing readers. Never promote pending files manually. An interrupted
   render may leave a private `.rendering-*` or `.cache-*` directory. Only
   inspect those after stopping all hosts. They cannot be selected as takes.

## Stage the optional provider once

No assets ship in the repository. Review the terms, hashes and upstream
code of [VoxCPM2](https://huggingface.co/openbmb/VoxCPM2) and
[VoxCPM 2.0.3](https://pypi.org/project/voxcpm/2.0.3/) before using a
speaker. The Linux review host could not download the upstream snapshot.
It supplies weight pins, a Windows wheel lock and a snapshot sealing tool.
A reviewed **40-character immutable commit** and the complete deployment
digest must be supplied locally. There is no pre-approved cloud snapshot.

Use CPython 3.12 x64, current NVIDIA drivers compatible with CUDA 12.8
and the Visual C++ x64 runtime on Windows. Keep the setup machine separate
from private work if possible. The commands below assume the PowerShell
variables above. Only package installation and explicit fetch need network.
Use a new venv, no inherited packages and adequate disk space.

```powershell
$v = Join-Path $base Runtime
$env:DUCK_ECHO_CLONE_PYTHON = Join-Path $v Scripts\python.exe
$env:DUCK_ECHO_VOXCPM2_DIR = Join-Path $base VoxCPM2
py -3.12 -m venv --copies $v
& $env:DUCK_ECHO_CLONE_PYTHON -I -B -m pip install --no-cache-dir --no-compile --no-deps --only-binary=:all: --require-hashes -r scripts/voxcpm2-windows.txt
$revision = Read-Host 'Reviewed OpenBMB VoxCPM2 Git commit'
py -3.12 -I -B -S scripts/stage-voxcpm2.py fetch $env:DUCK_ECHO_VOXCPM2_DIR $revision
```

Check each command's exit code. Inspect the downloaded configuration,
tokenizer and reported file hashes against that commit. Fetch stages in
a new sibling directory, checks Git blob or LFS identity, rejects missing
required metadata and only then publishes the snapshot. The two additional
weight pins from the supplied brief are fixed in `deployment.py`. Verify
them independently. A change of upstream format requires review.

| File | Required SHA-256 |
|---|---|
| model.safetensors | `f7f964cfa9da23653baec6e6f7750719977ad944ed9f95fe52fe3a620506891d` |
| audiovae.pth | `94b5d51e107e0507d4acc976cfdadb64edd6fd06d1f751dadbf2fd1594274bf1` |

The pinned inference subset uses Torch and torchaudio 2.8.0+cu128,
Transformers 4.57.6, safetensors, NumPy, librosa and dependencies.
Training, hosted UI, normalization, enhancement and optional accelerator
extras are excluded. The model loader uses the fixed safetensors checkpoint
and the pinned AudioVAE checkpoint through Torch's weights-only loader.
Review the lock before installation. Its Windows runtime has yet to run
on the target machine. Linux operators may use an independently reviewed
dedicated CPython 3.12 environment with the corresponding native wheels,
`venv --copies`, VoxCPM 2.0.3 and the same sealing procedure. Windows
wheel hashes are specific to that platform.

Disconnect or block outbound access. Seal the **final installed files**
and review the manifest outside any agent root. Do this once per approved
deployment. Keep the digest separately under operator control.

```powershell
$manifest = Join-Path $base deployment.json
& $env:DUCK_ECHO_CLONE_PYTHON -I -B -S scripts/stage-voxcpm2.py seal $env:DUCK_ECHO_VOXCPM2_DIR $manifest
(Get-FileHash $manifest -Algorithm SHA256).Hash.ToLowerInvariant()
$env:DUCK_ECHO_CLONE_SHA256 = Read-Host 'Reviewed lower-case deployment digest'
$env:DUCK_ECHO_CLONE_DEVICE = 'cuda'
$env:DUCK_ECHO_CLONE_EXCLUSIVE = '1'
```

Do not recompute the trusted value at startup. Each batch recomputes the
inventory before enabling packages. It covers the executable, Python
version, venv configuration, installed distributions, every site-packages
file and every allowed model file including configuration, tokenizer and
revision. The platform Python installation, standard library, native
drivers and Windows DLL search environment remain host responsibilities.
Python must already be trusted before it starts. Keep deployment directories
read-only during use. A sealed inventory detects drift. It cannot validate
the behavior of an untrusted interpreter or prevent concurrent replacement
by the account owner. Install into new locations for upgrades.

Choose `cpu` or `cuda` explicitly. Confirm exclusivity only after stopping
other memory-heavy jobs, including Ear and unrelated model workers.
The lease coordinates this store only. Free host RAM must be reported as
at least 12288 MiB for CPU or 8192 MiB for CUDA. CUDA also requires 7168
MiB free device memory. These thresholds control admission. Actual memory use needs
measurement. Device and memory errors stop the job. No other
provider runs in its place. Reopen Studio with these settings.

## Agent protocol

Launch a separate trusted CLI or MCP host with the same private configuration
and `DUCK_ECHO_CLONE_AGENT=1`. Do not pass the operator flag. The operator
chooses and fixes the project root. A shell with arbitrary environment or
filesystem access is outside this capability model. Use JSON on stdin so
lines stay out of the CLI command arguments. Both transports expose
`list`, `get`, `speak`, `status` and `cancel`. Agent responses include
approved uses for the current project only. Keep external host tracing off.

```powershell
$env:DUCK_ECHO_CLONE_AGENT = '1'
$project = Read-Host 'Absolute approved project folder'
$cli = (Resolve-Path target/release/duck-echo.exe).Path
'{"action":"list"}' | & $cli reference --root $project
.\target\release\duck-echo-mcp.exe --root $project
```

Use the following example as the MCP `reference` arguments or one stdin
request. Copy an actual list pin. The CLI waits for completion. MCP returns
a job number, progress and a terminal receipt after polling
`{"action":"status"}`. Cancel by exact session job with
`{"action":"cancel","job":1}`. Poll before submitting another job.
Client-side disconnection cannot recall an already committed take.

```json
{
  "action": "speak",
  "pin": {"id": "00000000000000000000000000000000", "revision": 1},
  "purpose": "audition",
  "transcript_assisted": false,
  "lines": [
    {"text": "This is my perfect plan, L!", "direction": "neutral"},
    {"text": "This is my perfect plan, L!", "direction": "restrained"},
    {"text": "This is my perfect plan, L!", "direction": "triumphant"}
  ]
}
```

Other cues are `calm`, `urgent`, `amused`. Neutral leaves the text
untouched. The others prepend fixed natural-language instructions only
at inference. A cue is a request. Check for spoken directions, missing
words, extra words, identity drift and leakage before using audio.
Transcripts never come from the client. An assisted take uses the same
reference for both conditioning and the exact continuation prompt.

The local `duck-voice` example is for operator testing in a separate
terminal with `DUCK_ECHO_CLONE_OPERATOR=1` and the agent flag absent.
It reads one operator request from stdin for the current directory.
Studio is the recommended enrollment interface. Keep raw requests and
the private store out of support logs, exports and source control.

## Repeat the comparison

Use FFmpeg on PATH and stage the original [Kokoro setup](speech-preview.md)
in a separate model directory. Verify Kokoro independently first. Use
one approved ID, grant agent audition in the test project and disconnect
the network. Choose a reference whose words differ from the test script.
Leave the same pin and waveform in place across takes.

```powershell
$id = Read-Host 'Approved ID'
$rev = Read-Host 'Current revision'
py -3.12 -B scripts/reference-listen.py --cli $cli --root $project --id $id --revision $rev
```

Add `--assisted` only for an exact speaker-supplied transcript. The private
`study-*` folder holds dry takes, an independent cold restart, measurements,
matched blind WAVs, a blank score sheet and a separate answer key. Pairs
01–03 compare naturalness. Set 04 tests the original line unprompted and
with the two cues. Optional pairs 05–07 compare transcript assistance.
Use headphones, fixed volume and an independent listener. Transcribe first.
Rate identity against the locally available reference, naturalness, emotion
and intelligibility separately from 1 (poor) to 5 (excellent). Mark identity
unavailable without the reference. Reveal the key last. Never upload private
audio or the deployment manifest with a review.
