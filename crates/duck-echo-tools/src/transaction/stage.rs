//! Identify a completed temporary write after a crash. Only a validated
//! pending transaction can claim a stage. A name alone is never sufficient.
//! Project writers hold the exclusive writer lock throughout recovery.

use super::{sha256_hex, Journal};
use crate::root::Root;
use crate::{save, ToolError};
use std::collections::HashSet;
use std::fs;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub(super) struct Stage<'a> {
    digest: &'a str,
    index: usize,
    restoring: bool,
}

impl Stage<'_> {
    fn path(&self, target: &Path, pid: u32) -> PathBuf {
        // Bind the name to the entire journal (including its random nonce),
        // the process, the entry and the direction. A repair can run under
        // a different PID each time. Leave room for long target filenames.
        let direction = if self.restoring { 'r' } else { 'w' };
        let slot = format!("{direction}{}", self.index);
        let id = sha256_hex(format!("{}.{pid}.{slot}", self.digest).as_bytes());
        let name = target
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| s.len() <= 180)
            .unwrap_or("duck-echo");
        target.with_file_name(format!(".{name}.{pid}.{slot}.{}.tmp", &id[..32]))
    }

    pub(super) fn write(
        &self,
        path: &Path,
        bytes: &[u8],
        check: impl Fn() -> Result<(), ToolError>,
    ) -> Result<(), ToolError> {
        let temp = self.path(path, std::process::id());
        save::write_staged(path, &temp, bytes, || {
            #[cfg(test)]
            super::checkpoint(
                if self.restoring {
                    "restore_staged"
                } else {
                    "staged"
                },
                self.index,
            )?;
            check()
        })
    }
}

impl Journal {
    pub(super) fn stage(&self, index: usize, restoring: bool) -> Option<Stage<'_>> {
        self.nonce.map(|_| Stage {
            digest: &self.sha256,
            index,
            restoring,
        })
    }

    /// A temporary file may have been replaced by an editor. Keep anything
    /// ambiguous, unreadable, partial or locked, even if it means a leftover.
    /// Cleanup is best effort and must never prevent the actual repair.
    pub(super) fn clean_stages(&self, root: &Root, targets: &HashSet<PathBuf>) {
        let mut seen = HashSet::new();
        for parent in targets.iter().filter_map(|path| path.parent()) {
            if !seen.insert(parent) {
                continue;
            }
            let Ok(entries) = fs::read_dir(parent) else {
                continue;
            };
            for entry in entries.flatten() {
                let temp = entry.path();
                if targets.contains(&temp) {
                    continue;
                }
                if let Some(expected) = self.staged_text(root, &temp) {
                    discard_if_complete(&temp, expected.as_bytes());
                }
            }
        }
    }

    fn staged_text(&self, root: &Root, temp: &Path) -> Option<&str> {
        // Use the suffix only as a lookup hint. Recompute the exact
        // parent, filename and token from the checked journal.
        let mut fields = temp
            .file_name()?
            .to_str()?
            .strip_suffix(".tmp")?
            .rsplit('.');
        if fields.next()?.len() != 32 {
            return None;
        }
        let (direction, index) = fields.next()?.split_at_checked(1)?;
        let restoring = match direction {
            "r" => true,
            "w" => false,
            _ => return None,
        };
        let index: usize = index.parse().ok()?;
        let pid = fields.next()?.parse().ok()?;
        let entry = self.changes.get(index)?;
        let target = entry.target.path(root).ok()?;
        if self.stage(index, restoring)?.path(&target, pid) != temp {
            return None;
        }
        if restoring {
            entry.before.as_deref()
        } else {
            entry.after.as_deref()
        }
    }
}

fn discard_if_complete(path: &Path, expected: &[u8]) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if !meta.is_file() || meta.len() != expected.len() as u64 {
        return;
    }
    let Ok(mut file) = fs::File::open(path) else {
        return;
    };
    if fs4::FileExt::try_lock(&file).is_err() {
        return;
    }
    // Bound scratch space even when a large song is being restored.
    let mut buffer = [0; 8192];
    for block in expected.chunks(buffer.len()) {
        let bytes = &mut buffer[..block.len()];
        if file.read_exact(bytes).is_err() || bytes != block {
            return;
        }
    }
    let Ok(current) = fs::symlink_metadata(path) else {
        return;
    };
    if !current.is_file() || current.len() != meta.len() {
        return;
    }
    #[cfg(unix)]
    if current.nlink() != 1 || current.dev() != meta.dev() || current.ino() != meta.ino() {
        return;
    }
    let _ = fs::remove_file(path);
}
