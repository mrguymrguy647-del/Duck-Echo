# Recovering a project

Open the same project root with the updated Studio, or run
`duck-echo do edit_history --root <project>`. A pending change normally
rolls back automatically. Once a change commits, it stays in History
even if the program exited before displaying success. Check the newest
revision before resending an interrupted request. A stale guarded Undo
still needs a decision from the person or agent who requested it.

### When recovery stops

1. Stop other writers, including sync software. Preserve any unsaved
   text in another location. Studio keeps the current editor in memory
   during a recovery pause. **Copy unsaved text** puts the draft on the
   clipboard. Paste it into a separate file and verify the copy before
   choosing **Discard draft** or terminating the application. A process
   kill loses unsaved memory.
2. Keep a copy of the **entire project and its storage directory**.
   Normally this is `.duck-echo` under the project. For a Duck Forge
   game opened from Studio it can be in Studio's settings under
   `projects/`. The journal can contain private project text.
3. Release sharing locks, restore directory write access or free space
   on the same volume. Choose **Retry recovery** in Studio or rerun
   `edit_history`. MCP stays available for reference tools and retries
   recovery on the next project request.
4. If the error names unexpected contents, a damaged record or a newer
   journal version, keep both versions. Never delete or edit a real
   `pending.json` to get past the warning. Use a build that understands
   the journal. If needed, restore a known consistent backup to a
   separate folder and compare the files there before resuming work.
   A recovery conflict requires human review.

Use the same project and history folder for all collaborating programs.
Avoid older writers while a journal may be pending. This protocol covers
shared project edits. It cannot bring back a draft that never reached
disk or recover an export. For the commit point and durability limits,
see [the architecture](ARCHITECTURE.md#commands-and-the-shared-undo-history).

### During a delayed save

The status bar shows the operation still in progress. Check History
after it finishes. Studio defers Home, Undo and normal close until the
latest valid draft is saved. If a save fails, inspect the message and
use **Retry save** after fixing the cause. When two versions conflict,
copy the draft before choosing which version to keep. A missing file
can mean that someone renamed or deleted it. Check History first.

Task 3 can recover Task 2 journals. Use matching Task 3 builds for every
writer before editing. A Task 2 reader cannot recover a version 2 journal.
During recovery the current build can remove only complete temporary
writes it can tie to that journal. Other temporary files can remain,
including a partial write or an older stage. Keep uncertain files with
your backup. Never run a wildcard cleanup inside a project.

For delayed saves, large projects and restart checks, see
[Performance verification](PERFORMANCE.md).

## Windows 11 checks

Use a disposable **local NTFS** folder outside OneDrive. In a new
PowerShell window at the repository root, build the CLI, MCP and Studio
with their respective Rust toolchains. Run each command separately and
stop on a failure.

```powershell
cargo build --locked --workspace
cargo test --locked -p duck-echo-tools --test history_recovery -- --nocapture --test-threads=1
cargo test --locked -p duck-echo-tools --lib recovery_tests -- --nocapture --test-threads=1
cargo test --locked --workspace
Push-Location studio
cargo build --locked -p studio_app
cargo test --locked --workspace -- --test-threads=1
Pop-Location
```

The six review tests use actual Windows file handles without delete
sharing. The library tests start disposable child processes. Only the
test build has the interruption hooks. On Unix, run the review tests
as an ordinary user because a privileged process can bypass permissions.

### Prepare a scratch project

```powershell
$work = Join-Path $env:TEMP ("Echo-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $work | Out-Null
$cli = (Resolve-Path .\target\debug\duck-echo.exe).Path
$studio = (Resolve-Path .\studio\target\debug\DuckEchoStudio.exe).Path
$env:DUCK_ECHO_PROJECT = $work
$env:DUCK_ECHO_STUDIO_SETTINGS = "$work-settings.json"
$scriptFile = Join-Path $work "changes.json"
@'
[
  {"do":"file_copy_from","from":"preset:coin","to":"coin.toml"},
  {"do":"sound_set","file":"coin.toml","path":"layers[0].pitch.start","value":"C6"}
]
'@ | Set-Content -Encoding Ascii $scriptFile
$reply = & $cli run changes.json --by agent --root $work | ConvertFrom-Json
$revision = $reply.results[1].revision
if (!$revision) { throw "The pitch change failed" }
& $cli do edit_history --root $work
```

### Hold the history file open and try Undo

```powershell
$file = Join-Path $work "coin.toml"
$step = Join-Path $work ".duck-echo\history\000002.json"
$original = (Get-FileHash $file).Hash
$guard = '[{"do":"edit_undo","expected_revision":"' + $revision + '"}]'
$guard | Set-Content -Encoding Ascii $scriptFile
$handle = [IO.File]::Open($step, 'Open', 'Read', 'ReadWrite')
try {
    & $cli run changes.json --by agent --root $work
    if ($LASTEXITCODE -eq 0) { throw "Undo unexpectedly succeeded" }
    if ((Get-FileHash $file).Hash -ne $original) { throw "Pitch file changed" }
} finally {
    $handle.Dispose()
}
& $cli do edit_history --root $work
& $cli run changes.json --by agent --root $work
& $cli do edit_redo --root $work
Start-Process $studio
```

* While locked, Undo must report a storage error and keep the C6 file and
  its revision. After release the same request succeeds. Redo restores C6
  with the same revision.
* Open `coin.toml` in Studio. Change volume and wait for the save.
  Rerun the guarded `run changes.json` command. Expect a conflict, with
  the volume and pitch intact. Check that Ctrl+Z removes the volume edit
  and Redo brings it back. Restart Studio and verify History.
* In one continuous drag move a slider, wait for a save, and bring it
  back to its exact starting value. If the final document bytes match
  the original, there should be no extra Undo step.
* On another disposable copy with no pending work, create a deliberately
  invalid `.duck-echo/pending.json` containing just `{`. Reopen Studio.
  Expect a recovery warning and no project edits. CLI History and MCP
  startup should also report damage. Move **only this synthetic fixture**
  aside, choose **Retry recovery**, and confirm that History is intact.
* For an additional real interruption test, use a fresh scratch project
  and a series of renames. End the writing process in Task Manager.
  Reopen with the updated CLI or Studio. Confirm that exactly one filename
  exists and that the latest step agrees with it. The automated child
  tests hit precise boundaries that are hard to catch by hand.
