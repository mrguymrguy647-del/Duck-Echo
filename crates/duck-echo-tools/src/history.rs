//! The Undo history of a project, kept on disk so that every program
//! working on the project shares it.
//!
//! A person in Duck Echo Studio and an agent through the MCP server are
//! two separate programs. Undo cannot live in one program's memory, so
//! each change becomes one small JSON file:
//!
//! ```text
//! <project>/.duck-echo/history/000041.json   a step that can be undone
//! <project>/.duck-echo/history/undone/        steps that were undone,
//!                                             waiting for Redo
//! ```
//!
//! A step names the files it changed, with their whole text before and
//! after. Undo writes the "before" text back; Redo writes the "after".
//!
//! Changes to history (including the check for guarded Undo) happen
//! under the project lock. A displayed history list can go stale.
//! The project commits the history and document changes together.

use crate::transaction::{no_link, Target, Transaction};
use crate::ToolError;
use duck_echo_core::Code;
use serde::{Deserialize, Serialize};
use std::convert::identity;
use std::path::{Path, PathBuf};

/// Most steps kept. Older ones are deleted when a new one is added.
pub const MOST_STEPS: usize = 500;

/// Who made a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    /// A person: in the Studio, or typing a command.
    Person,
    /// An AI agent, through the MCP server.
    Agent,
    /// Nobody Duck Echo knows: the file changed while no Duck Echo
    /// program was changing it (a text editor, a copy, a git pull).
    Outside,
}

impl Who {
    /// "You", "AI assistant" or "Outside Duck Echo", for people.
    pub fn label(self) -> &'static str {
        match self {
            Who::Person => "You",
            Who::Agent => "AI assistant",
            Who::Outside => "Outside Duck Echo",
        }
    }
}

/// One file's text before and after a step. `None` means the file did
/// not exist (it was made, or deleted, by the step).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    /// The file, relative to the project folder, with `/` between parts.
    pub path: String,
    /// The text before the step (`None`: the file did not exist).
    // Only explicit null denotes absence. A missing field is damaged
    // history, never authorization to delete a file during Undo.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub before: Option<String>,
    /// The text after the step (`None`: the step deleted the file).
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub after: Option<String>,
}

/// One step for Undo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// The step's number, from its file name. Not stored inside the file.
    #[serde(skip)]
    pub number: u64,
    /// Identity of this exact edit, including the latest save of a drag.
    /// Older steps have no such field on disk (see `read_step`).
    #[serde(default)]
    pub revision: String,
    /// What it did, in a few words: "Set layers[0].volume to 0.6".
    pub title: String,
    /// Who made it.
    pub by: Who,
    /// When, in seconds since 1970 (UTC).
    pub time: u64,
    /// Edits made in one press of the mouse share a stroke number, and
    /// join one step (a slider drag is one step, not fifty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<u64>,
    /// The files it changed.
    pub files: Vec<FileChange>,
}

impl Step {
    /// Start a fresh revision before writing any project files. Two edits
    /// can have identical bytes, number, author and time, even across runs.
    pub(crate) fn new(title: String, by: Who, stroke: Option<u64>) -> Result<Self, ToolError> {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|e| {
            ToolError::failed(Code::Io, format!("cannot make an Undo revision: {e}"))
        })?;
        Ok(Self {
            number: 0,
            revision: format!("{:032x}", u128::from_be_bytes(bytes)),
            title,
            by,
            time: now_seconds(),
            stroke,
            files: Vec::new(),
        })
    }
}

/// The history folder of a project.
pub struct History {
    dir: PathBuf,
}

/// Seconds since 1970, for a step's time. Not used for anything that is
/// rendered, so it cannot change a sound.
pub fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn io_error(what: &str, path: &Path, e: std::io::Error) -> ToolError {
    ToolError::failed(Code::Io, format!("cannot {what} {}: {e}", path.display()))
}

impl History {
    /// The history in `dir` (`<project>/.duck-echo/history`).
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn undone_dir(&self) -> PathBuf {
        self.dir.join("undone")
    }

    /// The step numbers in `dir`, oldest first.
    fn numbers_in(dir: &Path) -> Result<Vec<u64>, ToolError> {
        // A missing stack is empty. A failed listing could hide a newer
        // edit, so never use a partial list to pick the step to undo.
        no_link(dir)?;
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_error("list", dir, e)),
        };
        let mut out = Vec::new();
        for entry in entries {
            let name = entry.map_err(|e| io_error("list", dir, e))?.file_name();
            if let Some(n) = name
                .to_string_lossy()
                .strip_suffix(".json")
                .and_then(|s| s.parse::<u64>().ok())
            {
                if n == 0 || name != format!("{n:06}.json").as_str() {
                    return Err(
                        ToolError::failed(Code::Invalid, "Invalid history step file name")
                            .at("history"),
                    );
                }
                out.push(n);
            }
        }
        out.sort_unstable();
        Ok(out)
    }

    fn file_of(dir: &Path, number: u64) -> PathBuf {
        dir.join(format!("{number:06}.json"))
    }

    fn read_step(dir: &Path, number: u64) -> Result<Step, ToolError> {
        Self::read_raw(dir, number).map(|(step, _)| step)
    }

    fn read_raw(dir: &Path, number: u64) -> Result<(Step, String), ToolError> {
        let path = Self::file_of(dir, number);
        no_link(&path)?;
        let text = std::fs::read_to_string(&path).map_err(|e| io_error("read", &path, e))?;
        let mut step: Step = serde_json::from_str(&text).map_err(|e| {
            ToolError::failed(
                Code::Invalid,
                format!("the Undo history file {} is damaged: {e}", path.display()),
            )
        })?;
        step.number = number;
        // Legacy files need a stable identity even after a restart or a
        // move to/from undone/. Don't rewrite them just to read History.
        if step.revision.is_empty() {
            let hash = crate::asset::sha256_hex(text.as_bytes());
            step.revision = format!("legacy-{number}-{hash}");
        }
        Ok((step, text))
    }

    /// Every step that can be undone, newest first.
    pub fn steps(&self) -> Result<Vec<Step>, ToolError> {
        self.recent(usize::MAX, identity)
    }

    /// Convert each step as it is read. A History panel only needs the
    /// titles and identities, so it can release each song's text at once.
    pub(crate) fn recent<T>(
        &self,
        limit: usize,
        convert: impl Fn(Step) -> T,
    ) -> Result<Vec<T>, ToolError> {
        Self::numbers_in(&self.dir)?
            .into_iter()
            .rev()
            .take(limit)
            .map(|n| Self::read_step(&self.dir, n).map(&convert))
            .collect()
    }

    /// Steps that were undone and can be redone, the next to redo first.
    /// Undo takes the newest step first, so the one undone last has the
    /// lowest number: Redo goes up from there.
    pub fn undone(&self) -> Result<Vec<Step>, ToolError> {
        self.to_redo(usize::MAX, identity)
    }

    /// At most `limit` steps, starting with the next Redo.
    pub(crate) fn to_redo<T>(
        &self,
        limit: usize,
        convert: impl Fn(Step) -> T,
    ) -> Result<Vec<T>, ToolError> {
        let dir = self.undone_dir();
        Self::numbers_in(&dir)?
            .into_iter()
            .take(limit)
            .map(|n| Self::read_step(&dir, n).map(&convert))
            .collect()
    }

    /// The newest step, if there is one.
    pub fn newest(&self) -> Result<Option<Step>, ToolError> {
        Ok(self.recent(1, identity)?.pop())
    }

    /// The text of `path` after the newest step that changed it: what
    /// Duck Echo last wrote there. `None` when no step mentions the file.
    pub fn last_known(&self, path: &str) -> Result<Option<Option<String>>, ToolError> {
        for n in Self::numbers_in(&self.dir)?.into_iter().rev() {
            let step = Self::read_step(&self.dir, n)?;
            if let Some(change) = step.files.into_iter().find(|c| c.path == path) {
                return Ok(Some(change.after));
            }
        }
        Ok(None)
    }

    /// Build the entire branch change before touching a file. Deleting
    /// old Redos and installing the new step are one transaction.
    pub(crate) fn plan_record(
        &self,
        tx: &mut Transaction,
        step: Step,
    ) -> Result<Option<u64>, ToolError> {
        if step.files.is_empty() {
            return Ok(None);
        }
        let numbers = Self::numbers_in(&self.dir)?;
        let undone = self.undone_dir();
        for n in Self::numbers_in(&undone)? {
            let (_, raw) = Self::read_raw(&undone, n)?;
            tx.push(Target::Undone(n), Some(raw), None);
        }
        if let (Some(stroke), Some(&n)) = (step.stroke, numbers.last()) {
            let (mut last, raw) = Self::read_raw(&self.dir, n)?;
            if last.stroke == Some(stroke) && last.by == step.by {
                for change in step.files {
                    match last.files.iter_mut().find(|c| c.path == change.path) {
                        Some(earlier) => earlier.after = change.after,
                        None => last.files.push(change),
                    }
                }
                last.files.retain(|c| c.before != c.after);
                last.title = step.title;
                last.time = step.time;
                last.revision = step.revision;
                // Returning the entire drag to its start exposes the
                // previous real edit, with its original revision.
                let keep = !last.files.is_empty();
                tx.push(Target::Active(n), Some(raw), keep.then(|| encode(&last)));
                return Ok(keep.then_some(n));
            }
        }
        let n = numbers
            .last()
            .copied()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| ToolError::failed(Code::Invalid, "Undo step number overflow"))?;
        tx.push(Target::Active(n), None, Some(encode(&step)));
        for &old in numbers
            .iter()
            .take((numbers.len() + 1).saturating_sub(MOST_STEPS))
        {
            let (_, raw) = Self::read_raw(&self.dir, old)?;
            tx.push(Target::Active(old), Some(raw), None);
        }
        Ok(Some(n))
    }

    /// The destination must be absent, even if a previous version left
    /// an old branch behind. A conflict cannot overwrite either record.
    pub(crate) fn plan_move(
        &self,
        tx: &mut Transaction,
        step: &Step,
        undo: bool,
    ) -> Result<(), ToolError> {
        let n = step.number;
        let (dir, source, dest) = if undo {
            (self.dir.clone(), Target::Active(n), Target::Undone(n))
        } else {
            (self.undone_dir(), Target::Undone(n), Target::Active(n))
        };
        let (current, raw) = Self::read_raw(&dir, n)?;
        if &current != step {
            return Err(ToolError::failed(
                Code::Conflict,
                "History changed during Undo or Redo. Review History.",
            ));
        }
        tx.push(source, Some(raw.clone()), None);
        tx.push(dest, None, Some(raw));
        Ok(())
    }

    /// Older builds could leave a stale Redo when invalidation failed.
    /// Never mix it with a different branch, including after another Undo.
    pub(crate) fn check_branch(&self) -> Result<(), ToolError> {
        if let Some(&redo) = Self::numbers_in(&self.undone_dir())?.first() {
            if let Some(&top) = Self::numbers_in(&self.dir)?.last() {
                if top.checked_add(1) != Some(redo) {
                    return Err(ToolError::failed(Code::Conflict,
                        "Undo and Redo history do not line up. No files were changed. Review History before continuing.").at("history"));
                }
            }
        }
        Ok(())
    }
}

fn encode(step: &Step) -> String {
    serde_json::to_string_pretty(step).expect("step serializes")
}
