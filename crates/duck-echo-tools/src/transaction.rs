//! One undo journal per project. Only a holder of the project writer lock
//! can publish, apply or roll back a transaction. Removing the journal is
//! the commit point. No progress counter is needed: individual replacements
//! are atomic, and a file can only be in its exact old or new state.
//!
//! The journal contains only affected files, including history records.
//! History moves preserve their original bytes (legacy revisions depend
//! on them). A new branch includes every invalidated Redo in the journal.

use crate::asset::sha256_hex;
use crate::root::Root;
use crate::{save, ToolError};
use duck_echo_core::{Code, Issue};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[cfg(test)]
use crate::recovery_tests::fault as checkpoint;

// No fault injection, environment switches or callbacks in production.
#[cfg(not(test))]
fn checkpoint(_: &str, _: usize) -> Result<(), ToolError> {
    Ok(())
}

const VERSION: u8 = 1;
const PENDING: &str = "pending.json";
const DIAGNOSTIC: &str = ".duck-echo/pending.json";

fn problem(code: Code, reason: impl std::fmt::Display) -> ToolError {
    ToolError::issue(Issue::error(code, DIAGNOSTIC, format!(
        "Project recovery blocked: {reason}. Keep the journal and project files. Resolve the problem before editing."
    )))
}

fn io(e: std::io::Error) -> ToolError {
    ToolError::failed(Code::Io, format!("cannot update project storage: {e}"))
}

pub(crate) fn read_text(path: &Path) -> Result<Option<String>, ToolError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(ToolError::failed(
            Code::Io,
            format!("cannot read {}: {e}", path.display()),
        )),
    }
}

/// Metadata paths must not be redirected into a different project or
/// user file. Check broken links too, including a dangling journal link.
pub(crate) fn no_link(path: &Path) -> Result<(), ToolError> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_symlink() => Err(problem(Code::Invalid, "a storage path is a symbolic link")),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(problem(Code::Io, e)),
    }
}

pub(crate) fn pending(root: &Root) -> Result<bool, ToolError> {
    let dir = root.own_dir();
    no_link(&dir)?;
    let path = dir.join(PENDING);
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(true),
        Ok(_) => Err(problem(Code::Invalid, "the journal is not a regular file")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(problem(Code::Io, e)),
    }
}

/// Never interpret a journal string as an arbitrary metadata path.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Target {
    Document(String),
    Active(u64),
    Undone(u64),
    Recycle(u64, String),
}

pub(crate) fn document(root: &Root, name: &str) -> Result<PathBuf, ToolError> {
    let path = root.write("file", name)?;
    if root.show(&path) != name || path == root.dir() || path.starts_with(root.own_dir()) {
        return Err(problem(
            Code::Invalid,
            format!("unsafe project path {name:?}"),
        ));
    }
    Ok(path)
}

impl Target {
    fn label(&self) -> String {
        match self {
            Self::Document(name) => name.clone(),
            Self::Active(n) => format!("history/{n:06}.json"),
            Self::Undone(n) => format!("history/undone/{n:06}.json"),
            Self::Recycle(n, name) => format!("recycle/{n:06}-{name}.json"),
        }
    }

    fn path(&self, root: &Root) -> Result<PathBuf, ToolError> {
        let dir = root.own_dir();
        let history = dir.join("history");
        let file = match self {
            Self::Document(name) => return document(root, name),
            Self::Active(n) if *n > 0 => history.join(format!("{n:06}.json")),
            Self::Undone(n) if *n > 0 => {
                no_link(&history)?;
                history.join("undone").join(format!("{n:06}.json"))
            }
            Self::Recycle(n, name) if *n > 0 && crate::file_safe(name) == *name => {
                dir.join("recycle").join(format!("{n:06}-{name}.json"))
            }
            _ => return Err(problem(Code::Invalid, "invalid storage target")),
        };
        no_link(file.parent().expect("metadata folder"))?;
        no_link(&file)?;
        Ok(file)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    target: Target,
    // Missing JSON fields are damage. An explicit null means no file.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    before: Option<String>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    after: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u8,
    sha256: String,
    changes: Vec<Change>,
}

fn digest(changes: &[Change]) -> String {
    sha256_hex(&serde_json::to_vec(changes).expect("journal entries serialize"))
}

#[derive(Default)]
pub(crate) struct Transaction {
    changes: Vec<Change>,
}

impl Transaction {
    pub(crate) fn push(&mut self, target: Target, before: Option<String>, after: Option<String>) {
        if before != after {
            self.changes.push(Change {
                target,
                before,
                after,
            });
        }
    }

    pub(crate) fn execute(self, root: &Root) -> Result<(), ToolError> {
        if self.changes.is_empty() {
            return Ok(());
        }
        let journal = Journal {
            version: VERSION,
            sha256: digest(&self.changes),
            changes: self.changes,
        };
        journal.validate(root, false)?;
        let bytes = serde_json::to_vec(&journal).expect("journal serializes");
        let path = root.own_dir().join(PENDING);
        save::write_checked(&path, &bytes, || {
            if pending(root)? {
                return Err(problem(Code::Conflict, "another journal is present"));
            }
            Ok(())
        })
        .map_err(|e| e.at(DIAGNOSTIC))?;

        // Until commit, an I/O error follows the same rollback path as
        // restart. Preserve the failure if rollback itself succeeds.
        let result = (|| {
            sync_parent(&path)?;
            checkpoint("prepared", 0)?;
            for (i, change) in journal.changes.iter().enumerate() {
                checkpoint("before_write", i)?;
                change
                    .replace(root, &change.before, &change.after)
                    .map_err(|e| e.at(&change.target.label()))?;
                checkpoint("after_write", i)?;
            }
            checkpoint("before_commit", 0)?;
            journal.finish(root, &bytes, false)
        })();
        if let Err(error) = result {
            rollback(root, &journal, &bytes)?;
            return Err(error);
        }
        checkpoint("after_commit", 0)?;
        sync_parent(&path).map_err(|e| ToolError::failed(Code::Io,
            format!("The change committed, but storage durability is uncertain. Check History before retrying. {e}")).at(DIAGNOSTIC))
    }
}

impl Change {
    fn check(&self, root: &Root, expected: &Option<String>) -> Result<(), ToolError> {
        let path = self.target.path(root)?;
        if &read_text(&path)? != expected {
            return Err(ToolError::failed(
                Code::Conflict,
                format!(
                    "{} changed outside this operation. Its contents were preserved.",
                    self.target.label()
                ),
            ));
        }
        Ok(())
    }

    fn replace(
        &self,
        root: &Root,
        from: &Option<String>,
        to: &Option<String>,
    ) -> Result<(), ToolError> {
        let path = self.target.path(root)?;
        let check = || self.check(root, from);
        if let Some(text) = to {
            if from.is_none() {
                ensure_dir(path.parent().expect("project folder"))?;
            }
            save::write_checked(&path, text.as_bytes(), check)?;
        } else {
            check()?;
            fs::remove_file(&path).map_err(io)?;
        }
        sync_parent(&path)
    }
}

impl Journal {
    /// Examine every path and every state before starting any rollback.
    /// An outside edit can never serve as input to a repair.
    fn validate(&self, root: &Root, recovering: bool) -> Result<(), ToolError> {
        let mut paths = HashSet::new();
        if !self
            .changes
            .iter()
            .any(|c| matches!(c.target, Target::Active(_)))
        {
            return Err(problem(Code::Invalid, "missing history change"));
        }
        for c in &self.changes {
            let path = c.target.path(root)?;
            if c.before == c.after || !paths.insert(path.clone()) {
                return Err(problem(Code::Invalid, "duplicate or empty journal change"));
            }
            let current = read_text(&path)?;
            if current != c.before && !(recovering && current == c.after) {
                return Err(ToolError::failed(
                    Code::Conflict,
                    format!(
                        "{} has unexpected contents. Check the file and History",
                        c.target.label()
                    ),
                ));
            }
        }
        Ok(())
    }

    fn finish(&self, root: &Root, bytes: &[u8], rolling_back: bool) -> Result<(), ToolError> {
        for c in &self.changes {
            c.check(root, if rolling_back { &c.before } else { &c.after })?;
        }
        let path = root.own_dir().join(PENDING);
        if fs::read(&path).map_err(io)? != bytes {
            return Err(problem(
                Code::Conflict,
                "the journal changed during the operation",
            ));
        }
        fs::remove_file(path).map_err(io)
    }
}

/// Persist newly created directory entries as well as the files in them.
pub(crate) fn ensure_dir(dir: &Path) -> Result<(), ToolError> {
    if !dir.try_exists().map_err(io)? {
        if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure_dir(parent)?;
        }
        fs::create_dir_all(dir).map_err(io)?;
        sync_parent(dir)?;
    }
    Ok(())
}

// sync_all on the temporary files precedes rename on every platform.
// Unix also supports syncing the directory that records the replacement.
fn sync_parent(path: &Path) -> Result<(), ToolError> {
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::File::open(dir).and_then(|f| f.sync_all()).map_err(io)?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn rollback(root: &Root, journal: &Journal, bytes: &[u8]) -> Result<(), ToolError> {
    let path = root.own_dir().join(PENDING);
    let restore = || {
        if fs::read(&path).map_err(io)? != bytes {
            return Err(problem(Code::Conflict, "the pending journal changed"));
        }
        journal.validate(root, true)?;
        for (i, change) in journal.changes.iter().enumerate().rev() {
            let target = change.target.path(root)?;
            let current = read_text(&target)?;
            if current != change.before {
                change.replace(root, &change.after, &change.before)?;
                checkpoint("after_restore", i)?;
            } else if target
                .parent()
                .expect("project folder")
                .try_exists()
                .map_err(io)?
            {
                // A prior repair could have stopped between restoring the
                // old bytes and syncing the directory entry. A creation
                // that never started can have no parent directory yet.
                sync_parent(&target)?;
            }
        }
        journal.finish(root, bytes, true)?;
        sync_parent(&path)
    };
    restore().map_err(|e| {
        let issue = e.into_report().errors.remove(0);
        if issue.path == DIAGNOSTIC {
            ToolError::issue(issue)
        } else {
            problem(issue.code, issue.message)
        }
    })
}

/// Repeatable after interruption at any replacement, including in rollback.
pub(crate) fn recover_locked(root: &Root) -> Result<(), ToolError> {
    if !pending(root)? {
        return Ok(());
    }
    let bytes = fs::read(root.own_dir().join(PENDING)).map_err(|e| problem(Code::Io, e))?;
    let journal: Journal = serde_json::from_slice(&bytes).map_err(|e| {
        problem(
            Code::Invalid,
            format!("incomplete or damaged journal ({e})"),
        )
    })?;
    if journal.version != VERSION || digest(&journal.changes) != journal.sha256 {
        return Err(problem(
            Code::Invalid,
            "unsupported journal version or checksum mismatch",
        ));
    }
    rollback(root, &journal, &bytes)
}
