# Measuring Studio responsiveness and storage

Use disposable local projects with the same Rust version, build mode,
drive and power profile on each side. Record the OS build, filesystem,
sync software and antivirus configuration. Keep protection enabled.
Run each checkout separately, without competing builds. Repeat in
alternating order. Record individual samples, median, nearest-rank
p95 and p99, maximum, peak working set and file operations. With few
trials the upper percentiles may just be the maximum.

## Windows 11 verification

Use an x64 Rust toolchain compatible with both workspaces and the locked
dependencies. Run in PowerShell from the repository root. The native
sharing tests use disposable folders under the system temp directory.
Keep the test checkout and temp directory on local NTFS.

```powershell
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo build --locked --workspace
cargo test --locked --workspace
cargo build --locked --release -p duck-echo-cli -p duck-echo-mcp
cargo test --locked -p duck-echo-tools --test history_recovery -- --nocapture --test-threads=1
cargo test --locked -p duck-echo-tools --lib recovery_tests -- --nocapture --test-threads=1
cargo test --locked -p duck-echo-tools --release --test ntfs_reopen -- --nocapture --test-threads=1
cargo test --locked -p duck-echo-tools --release --test ntfs_latency -- --ignored --nocapture --test-threads=1
cargo test --locked -p duck-echo-tools --release --test ntfs_large -- --ignored --nocapture --test-threads=1
Push-Location studio
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace -- --test-threads=1
cargo test --locked -p studio_app --test storage_frames -- --nocapture --test-threads=1
cargo build --locked --release -p studio_app
Pop-Location
```

With the Ear test environment active, run
`python -m unittest discover -s ear/tests -v`. Record any model-dependent
skip. In Git Bash run `bash scripts/render-fingerprints.sh renders-task3`
and compare both manifests with Task 2 under the same toolchain. Compare
WAVs, OGGs and sidecars byte for byte. Investigate any difference.

1. Check the 12 forced exits in `ntfs_reopen`, including six interrupted
   repairs and four external edits. Reopening twice must preserve both
   files and the original History. Inspect `remaining_tmp`. A complete
   verifiable stage should be removed. A process killed during a write
   can leave a partial file that recovery cannot safely remove.
2. Record the 404-byte save, guarded Undo, Redo and saved slider timings.
   `ntfs_large` measures a new edit after 500 Undos and a History read
   during a 350 ms writer delay. The synchronous read must wait. Run the
   same probes in an isolated Task 2 checkout for comparison. Copy only
   the three new test sources into that checkout.
3. Inspect `storage_frames` output. It runs real Studio frames in memory
   and holds the OS writer lock for 750 ms. Frames must continue on Home
   and during a drag. The last slider value must reach disk. The separate
   uninterrupted drag must produce one step. Mixer blocks are timed
   separately from UI work.
4. Follow [the recovery checklist](HISTORY_RECOVERY.md#windows-11-checks)
   to create a disposable coin and exercise locked destinations. Open
   it using `studio\target\release\DuckEchoStudio.exe --open` with the
   absolute path. Loop it through real speakers. Drag volume repeatedly,
   release at a known value, verify History and listen for gaps. Undo
   and Redo once. A drag back to its starting value can leave no step.
5. To hold the project writer from another PowerShell window, substitute
   the disposable project directory below. Begin dragging during the
   delay. Repeat while requesting Home, Ctrl+Z and normal window close,
   one per trial. The status must remain visible and the window should
   keep repainting. Restart and verify the last committed state.

```powershell
$project = 'C:\path\to\disposable-project'
$writer = [IO.File]::Open((Join-Path $project '.duck-echo\writer'), 'Open', 'ReadWrite', 'ReadWrite')
try {
    $writer.Lock(0, 1)
    Start-Sleep -Seconds 5
} finally {
    $writer.Dispose()
}
```

6. While dragging, edit an independent field such as pitch via CLI or
   MCP. Verify both values. An intervening agent step can split a stroke.
   Click an old notification after a newer change. It must refuse.
   Type text while the file is locked, change the file externally, then
   release the lock. Confirm the draft, conflict choices and other
   version survive. Do not force-close an unsaved project.
7. Open a large song with custom instruments, play it, move a note and
   change a track volume. Repeat with an agent changing tempo. Check
   for stale note indexes, missed input, audible glitches and pending
   status. Capture Windows Performance Recorder CPU, disk and file I/O
   traces and process working set. Repeat separately on a synced copy.
   Use only a disposable test volume for space exhaustion and restart
   experiments.

## Linux equivalents

The two ignored timing targets also run on Unix. The contention test
holds the project's exclusive OS lock. The Windows version uses a
destination handle without delete sharing. The standalone Windows
reopen test is compiled only on Windows. On Linux the recovery unit
tests instead interrupt real child processes at write, sync, commit and
restore boundaries. Use the same Studio harness and inspect
`frames_during_lock`, `home_frames_during_lock` and `samples_us`.
A cloud mixer check does not test the Windows audio driver or hardware.
