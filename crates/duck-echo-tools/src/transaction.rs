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

mod stage;

#[cfg(test)]
use crate::recovery_tests::fault as checkpoint;

// No fault injection, environment switches or callbacks in production.
#[cfg(not(test))]
fn checkpoint(_: &str, _: usize) -> Result<(), ToolError> {
    Ok(())
}

const VERSION: u8 = 2;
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
/// Return whether the entry exists so an absent file needs no second probe.
pub(crate) fn no_link(path: &Path) -> Result<bool, ToolError> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_symlink() => Err(problem(Code::Invalid, "a storage path is a symbolic link")),
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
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

    /// Resolve afresh at each check. Metadata link checks also tell us
    /// if the file is already absent. Always read document contents.
    fn resolve(&self, root: &Root) -> Result<(PathBuf, bool), ToolError> {
        let dir = root.own_dir();
        let history = dir.join("history");
        let file = match self {
            Self::Document(name) => return Ok((document(root, name)?, true)),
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
        let exists = no_link(&file)?;
        Ok((file, exists))
    }

    fn path(&self, root: &Root) -> Result<PathBuf, ToolError> {
        self.resolve(root).map(|(path, _)| path)
    }

    fn read(&self, root: &Root) -> Result<(PathBuf, Option<String>), ToolError> {
        let (path, needs_read) = self.resolve(root)?;
        let text = if needs_read { read_text(&path)? } else { None };
        Ok((path, text))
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
    /// A fresh identity even for a repeated Undo of identical step bytes.
    /// Task 2 journals have no nonce and cannot identify abandoned stages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nonce: Option<[u8; 16]>,
    sha256: String,
    changes: Vec<Change>,
}

fn digest(nonce: Option<[u8; 16]>, changes: &[Change]) -> String {
    let bytes = match nonce {
        None => serde_json::to_vec(changes),
        Some(id) => serde_json::to_vec(&(id, changes)),
    };
    sha256_hex(&bytes.expect("journal entries serialize"))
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
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce)
            .map_err(|e| problem(Code::Io, format!("cannot identify transaction: {e}")))?;
        let journal = Journal {
            version: VERSION,
            nonce: Some(nonce),
            sha256: digest(Some(nonce), &self.changes),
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
            let mut parents = Parents::default();
            for (i, change) in journal.changes.iter().enumerate() {
                checkpoint("before_write", i)?;
                let target = change
                    .replace(root, &change.before, &change.after, journal.stage(i, false))
                    .map_err(|e| e.at(&change.target.label()))?;
                parents.add(target);
                checkpoint("after_write", i)?;
            }
            parents.flush(false)?;
            checkpoint("before_commit", 0)?;
            journal.finish(root, &bytes, false)
        })();
        if let Err(error) = result {
            rollback(root, &journal, &bytes, false)?;
            return Err(error);
        }
        checkpoint("after_commit", 0)?;
        sync_parent(&path).map_err(|e| ToolError::failed(Code::Io,
            format!("The change committed, but storage durability is uncertain. Check History before retrying. {e}")).at(DIAGNOSTIC))
    }
}

impl Change {
    fn check(&self, root: &Root, expected: &Option<String>) -> Result<PathBuf, ToolError> {
        let (path, current) = self.target.read(root)?;
        if &current != expected {
            return Err(ToolError::failed(
                Code::Conflict,
                format!(
                    "{} changed outside this operation. Its contents were preserved.",
                    self.target.label()
                ),
            ));
        }
        Ok(path)
    }

    fn replace(
        &self,
        root: &Root,
        from: &Option<String>,
        to: &Option<String>,
        stage: Option<stage::Stage<'_>>,
    ) -> Result<PathBuf, ToolError> {
        if let Some(text) = to {
            let path = self.target.path(root)?;
            let check = || self.check(root, from).map(|_| ());
            if from.is_none() {
                ensure_dir(path.parent().expect("project folder"))?;
            }
            if let Some(stage) = stage {
                stage.write(&path, text.as_bytes(), check)?;
            } else {
                save::write_checked(&path, text.as_bytes(), check)?;
            }
            Ok(path)
        } else {
            let path = self.check(root, from)?;
            fs::remove_file(&path).map_err(io)?;
            Ok(path)
        }
    }
}

impl Journal {
    /// Examine every path and every state before starting any rollback.
    /// An outside edit can never serve as input to a repair.
    fn validate(&self, root: &Root, recovering: bool) -> Result<HashSet<PathBuf>, ToolError> {
        let mut paths = HashSet::with_capacity(self.changes.len());
        if !self
            .changes
            .iter()
            .any(|c| matches!(c.target, Target::Active(_)))
        {
            return Err(problem(Code::Invalid, "missing history change"));
        }
        for c in &self.changes {
            let (path, current) = c.target.read(root)?;
            if c.before == c.after || !paths.insert(path) {
                return Err(problem(Code::Invalid, "duplicate or empty journal change"));
            }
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
        Ok(paths)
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

/// Until the journal is removed, every replacement can be rolled back.
/// A single directory sync covers all preceding entries in that folder.
/// File flushes before rename and the journal's own barriers are unchanged.
#[derive(Default)]
struct Parents {
    #[cfg(unix)]
    dirs: std::collections::BTreeSet<PathBuf>,
}

impl Parents {
    fn add(&mut self, path: PathBuf) {
        #[cfg(unix)]
        {
            let mut dir = path;
            dir.pop();
            self.dirs.insert(dir);
        }
        #[cfg(not(unix))]
        let _ = path;
    }

    fn flush(self, rolling_back: bool) -> Result<(), ToolError> {
        #[cfg(unix)]
        for (i, dir) in self.dirs.iter().enumerate() {
            checkpoint(
                if rolling_back {
                    "restore_sync"
                } else {
                    "write_sync"
                },
                i,
            )?;
            match fs::File::open(dir) {
                Ok(file) => file.sync_all().map_err(io)?,
                // A creation interrupted before it began might not even
                // have a parent. Final verification still checks absence.
                Err(e) if rolling_back && e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(io(e)),
            }
        }
        #[cfg(not(unix))]
        let _ = rolling_back;
        Ok(())
    }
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

fn rollback(
    root: &Root,
    journal: &Journal,
    bytes: &[u8],
    interrupted: bool,
) -> Result<(), ToolError> {
    let path = root.own_dir().join(PENDING);
    let restore = || {
        if fs::read(&path).map_err(io)? != bytes {
            return Err(problem(Code::Conflict, "the pending journal changed"));
        }
        let targets = journal.validate(root, true)?;
        if interrupted && journal.nonce.is_some() {
            journal.clean_stages(root, &targets);
        }
        drop(targets);
        let mut parents = Parents::default();
        for (i, change) in journal.changes.iter().enumerate().rev() {
            let (target, current) = change.target.read(root)?;
            if current != change.before {
                change.replace(root, &change.after, &change.before, journal.stage(i, true))?;
                checkpoint("after_restore", i)?;
            }
            // Include already restored files. A previous recovery could
            // have stopped before flushing their directory entries.
            parents.add(target);
        }
        parents.flush(true)?;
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
    if !matches!(
        (journal.version, journal.nonce),
        (1, None) | (VERSION, Some(_))
    ) || digest(journal.nonce, &journal.changes) != journal.sha256
    {
        return Err(problem(
            Code::Invalid,
            "unsupported journal version or checksum mismatch",
        ));
    }
    rollback(root, &journal, &bytes, true)
}
