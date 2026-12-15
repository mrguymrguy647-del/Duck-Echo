//! A project: the folder of sounds and songs that a person (in Duck Echo
//! Studio) and an agent (through the MCP server) work on together, with
//! its shared Undo history.
//!
//! The one rule this file keeps: **no change is ever lost.**
//!
//! 1. A change reads the files it needs, works out their new text, and
//!    checks it. That can be slow (checking a song reads its instruments),
//!    so it happens without holding anything.
//! 2. Then it takes the project's lock (an OS file lock and the marker
//!    used by earlier versions), reads the files again, and writes only if
//!    each one still holds exactly the text it read. The lock makes "is it
//!    still the same?" and "write" happen together, so two programs can
//!    never both see the old text and both write.
//! 3. If a file changed in between (the other program saved first), the
//!    change is worked out again on the new text, once, this time while
//!    holding the lock, so no other Duck Echo program can save in between.
//!    If the file changed even then (only a program that is not Duck Echo
//!    can do that), the change is refused with a plain message, and
//!    nothing is written. The other program's change is always kept.
//! 4. Files are written with [`crate::save::write_atomic`], so nobody ever
//!    reads half of one, and each change becomes one step in the history.
//!
//! A file whose text is not what the history last wrote was changed
//! outside Duck Echo. That change becomes a step of its own ("Changed
//! outside Duck Echo") before anything else happens to the file, so Undo
//! never jumps over it.

use crate::history::{now_seconds, FileChange, History, Step, Who};
use crate::root::Root;
use crate::ToolError;
use duck_echo_core::{Code, Issue};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Only recover a stale legacy marker while holding the OS lock.
const STALE_LOCK: Duration = Duration::from_secs(10);
/// How long a change waits for another program's lock before giving up.
const LOCK_WAIT: Duration = Duration::from_secs(20);

/// A project folder, through the path rules of its [`Root`].
pub struct Project<'r> {
    root: &'r Root,
}

/// Remove the legacy marker before closing the file that holds the OS
/// lock. The file itself stays so all waiters always lock the same file.
struct Lock {
    path: PathBuf,
    _writer: std::fs::File,
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// What one change wants to write: each file's new text (`None` deletes
/// the file), and a title for Undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// What the change does, in a few words, for Undo.
    pub title: String,
    /// Each file to write (relative to the project) and its new text;
    /// `None` deletes the file.
    pub writes: Vec<(String, Option<String>)>,
}

/// What a change did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Done {
    /// Always true; a failure is an error instead.
    pub ok: bool,
    /// What was done, in a few words.
    pub done: String,
    /// The history step that holds the change. `None` when nothing
    /// changed (the file already held that text).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<u64>,
    /// Pass this exact value to `edit_undo.expected_revision`. Absent
    /// when the command made no change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The files it changed, relative to the project folder.
    pub files: Vec<String>,
}

/// One line of the history, for people and agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryLine {
    /// The step's number.
    pub step: u64,
    /// The same identity the change returned, including after Redo.
    pub revision: String,
    /// What it did.
    pub title: String,
    /// Who made it.
    pub by: Who,
    /// "You", "AI assistant" or "Outside Duck Echo".
    pub who: &'static str,
    /// Seconds since 1970 (UTC).
    pub time: u64,
    /// The files it changed.
    pub files: Vec<String>,
}

/// The history as a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryList {
    /// Steps that can be undone, newest first: `edit_undo` undoes the
    /// first.
    pub steps: Vec<HistoryLine>,
    /// Steps that were undone, the next for `edit_redo` first.
    pub undone: Vec<HistoryLine>,
}

impl From<&Step> for HistoryLine {
    fn from(step: &Step) -> Self {
        Self {
            step: step.number,
            revision: step.revision.clone(),
            title: step.title.clone(),
            by: step.by,
            who: step.by.label(),
            time: step.time,
            files: step.files.iter().map(|c| c.path.clone()).collect(),
        }
    }
}

fn read_text(path: &Path) -> Result<Option<String>, ToolError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(ToolError::failed(
            Code::Io,
            format!("cannot read {}: {e}", path.display()),
        )),
    }
}

impl<'r> Project<'r> {
    /// The project in `root`'s folder.
    pub fn new(root: &'r Root) -> Self {
        Self { root }
    }

    /// The path rules for this project's files.
    pub fn root(&self) -> &'r Root {
        self.root
    }

    fn own_dir(&self) -> PathBuf {
        self.root.own_dir()
    }

    /// The project's Undo history.
    pub fn history(&self) -> History {
        History::new(self.own_dir().join("history"))
    }

    /// A file's full path from its name in the history. The name was
    /// checked by [`Root::write`] when the step was made, and is joined
    /// one plain part at a time.
    fn full(&self, rel: &str) -> PathBuf {
        let mut path = self.root.dir().to_path_buf();
        for part in rel.split('/').filter(|p| !p.is_empty() && *p != ".") {
            path.push(part);
        }
        path
    }

    /// The name a file is kept under in the history: relative to the
    /// project folder, with `/` between parts on every system.
    pub fn name_of(&self, path: &Path) -> String {
        self.root.show(path)
    }

    /// Take the project's lock, waiting while another program holds it.
    fn lock(&self) -> Result<Lock, ToolError> {
        self.lock_with_timeout(LOCK_WAIT)
    }

    fn lock_with_timeout(&self, timeout: Duration) -> Result<Lock, ToolError> {
        let dir = self.own_dir();
        std::fs::create_dir_all(&dir).map_err(|e| {
            ToolError::failed(Code::Io, format!("cannot create {}: {e}", dir.display()))
        })?;
        let started = Instant::now();
        let wait = || {
            if started.elapsed() >= timeout {
                return Err(ToolError::failed(
                    Code::Io,
                    format!("another Duck Echo program has been saving to this project for {} seconds; try again", timeout.as_secs()),
                ));
            }
            std::thread::sleep(Duration::from_millis(2));
            Ok(())
        };
        // A live writer can be suspended for longer than STALE_LOCK.
        // Only the OS can tell that writer from a crashed one.
        let writer = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("writer"))
            .map_err(|e| ToolError::failed(Code::Io, format!("cannot open project lock: {e}")))?;
        loop {
            match fs4::FileExt::try_lock(&writer) {
                Ok(()) => break,
                Err(fs4::TryLockError::WouldBlock) => wait()?,
                Err(fs4::TryLockError::Error(e)) => {
                    return Err(ToolError::failed(
                        Code::Io,
                        format!("cannot lock project: {e}"),
                    ))
                }
            }
        }

        // Stay compatible with programs that only know the marker.
        let path = dir.join("lock");
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => {
                    return Ok(Lock {
                        path,
                        _writer: writer,
                    })
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let old = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > STALE_LOCK);
                    if old && std::fs::remove_file(&path).is_ok() {
                        continue;
                    }
                    wait()?;
                }
                // On Windows, a lock being removed at this moment can say
                // "access denied" for an instant: try again.
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => wait()?,
                Err(e) => {
                    return Err(ToolError::failed(
                        Code::Io,
                        format!("cannot take the project lock {}: {e}", path.display()),
                    ))
                }
            }
        }
    }

    /// Look at `rel` now, and if it was changed outside Duck Echo (a text
    /// editor, a sync tool) since the history last saw it, record that as
    /// a step of its own ("Changed outside Duck Echo"), so it shows in the
    /// History and Undo never jumps over it. The Studio calls this when it
    /// sees a file it has open change on disk. Returns true when a step
    /// was added.
    pub fn notice_outside(&self, rel: &str) -> Result<bool, ToolError> {
        let history = self.history();
        let _lock = self.lock()?;
        let before = history.newest()?.map(|s| s.number);
        let now = read_text(&self.full(rel))?;
        self.note_outside(&history, rel, &now)?;
        let after = history.newest()?.map(|s| s.number);
        Ok(after != before)
    }

    /// Note any change made outside Duck Echo to `rel`, whose text is now
    /// `now`, as a step of its own. Call with the lock held.
    fn note_outside(
        &self,
        history: &History,
        rel: &str,
        now: &Option<String>,
    ) -> Result<(), ToolError> {
        if let Some(known) = history.last_known(rel)? {
            if &known != now {
                history.record_outside(FileChange {
                    path: rel.to_string(),
                    before: known,
                    after: now.clone(),
                })?;
            }
        }
        Ok(())
    }

    /// Make one change, keeping the rule "no change is ever lost".
    ///
    /// `reads` are the files (relative to the project folder) the change
    /// depends on. `plan` gets their text (`None` for a file that does not
    /// exist) and says what to write; every file it writes must be in
    /// `reads`. `plan` may be called twice, if another program changed one
    /// of the files in between.
    pub fn apply(
        &self,
        reads: &[String],
        by: Who,
        stroke: Option<u64>,
        mut plan: impl FnMut(&[Option<String>]) -> Result<Plan, ToolError>,
    ) -> Result<Done, ToolError> {
        let read_all = || -> Result<Vec<Option<String>>, ToolError> {
            reads.iter().map(|rel| read_text(&self.full(rel))).collect()
        };
        let check_writes = |planned: &Plan| {
            for (rel, _) in &planned.writes {
                assert!(
                    reads.contains(rel),
                    "a plan wrote {rel}, which it did not read"
                );
            }
        };
        // First try: work the change out without holding the lock.
        let before = read_all()?;
        let mut planned = plan(&before)?;
        check_writes(&planned);
        let _lock = self.lock()?;
        let mut now = read_all()?;
        if now != before {
            // Another program saved first. Work the change out again on its
            // text, this time holding the lock, so no other Duck Echo
            // program can save in between.
            planned = plan(&now)?;
            check_writes(&planned);
            let again = read_all()?;
            if again != now {
                // Only a program that is not Duck Echo (a text editor, a
                // sync tool) can have saved now. Keep its change.
                let names = reads.join(", ");
                return Err(ToolError::issue(Issue::error(
                    Code::Invalid,
                    "",
                    format!(
                        "{names} kept changing while this change was being saved (another program is saving to it too). Nothing was changed; try again."
                    ),
                )));
            }
            now = again;
        }
        let history = self.history();
        for (rel, text) in reads.iter().zip(&now) {
            self.note_outside(&history, rel, text)?;
        }
        let mut edit = Step::new(planned.title.clone(), by, stroke)?;
        for (rel, text) in &planned.writes {
            let path = self.full(rel);
            let old = &now[reads.iter().position(|r| r == rel).expect("checked")];
            if old == text {
                continue;
            }
            match text {
                Some(text) => crate::save::write_atomic(&path, text.as_bytes())?,
                None => std::fs::remove_file(&path).map_err(|e| {
                    ToolError::failed(Code::Io, format!("cannot delete {rel}: {e}"))
                })?,
            }
            edit.files.push(FileChange {
                path: rel.clone(),
                before: old.clone(),
                after: text.clone(),
            });
        }
        let names = edit.files.iter().map(|c| c.path.clone()).collect();
        let revision = edit.revision.clone();
        let step = history.record(edit)?;
        Ok(Done {
            ok: true,
            done: planned.title,
            step,
            revision: step.map(|_| revision),
            files: names,
        })
    }

    /// Undo the newest step: put each of its files back as it was before.
    ///
    /// If a file no longer holds the text the step wrote, it was changed
    /// outside Duck Echo since. That change is noted as a step of its own,
    /// and this Undo stops with a message saying so: nothing is
    /// overwritten. The next Undo takes the outside change back.
    pub fn undo(&self, by: Who) -> Result<Done, ToolError> {
        self.undo_if(by, None)
    }

    /// With an expected revision, undo only that exact edit if it is
    /// still newest. Checking and undoing must share the same lock.
    pub fn undo_if(&self, by: Who, expected_revision: Option<&str>) -> Result<Done, ToolError> {
        let _lock = self.lock()?;
        let history = self.history();
        let newest = history.newest()?;
        // Check before swap: even recording an outside edit would clear Redo.
        if let Some(expected) = expected_revision {
            if newest.as_ref().map(|s| s.revision.as_str()) != Some(expected) {
                return Err(ToolError::issue(Issue::error(
                    Code::Conflict,
                    "expected_revision",
                    "The project changed. Nothing was undone. Review History before trying again.",
                )));
            }
        }
        let Some(step) = newest else {
            return Err(ToolError::failed(
                Code::Invalid,
                "there is nothing to undo in this project",
            ));
        };
        self.swap(&history, &step, Direction::Undo, by)?;
        history.mark_undone(&step)?;
        Ok(Done {
            ok: true,
            done: format!("Undid: {}", step.title),
            step: Some(step.number),
            revision: Some(step.revision),
            files: step.files.iter().map(|c| c.path.clone()).collect(),
        })
    }

    /// Redo the step undone last.
    pub fn redo(&self, by: Who) -> Result<Done, ToolError> {
        let _lock = self.lock()?;
        let history = self.history();
        let Some(step) = history.to_redo(1)?.pop() else {
            return Err(ToolError::failed(
                Code::Invalid,
                "there is nothing to redo: nothing was undone since the last change",
            ));
        };
        self.swap(&history, &step, Direction::Redo, by)?;
        history.mark_redone(&step)?;
        Ok(Done {
            ok: true,
            done: format!("Redid: {}", step.title),
            step: Some(step.number),
            revision: Some(step.revision),
            files: step.files.iter().map(|c| c.path.clone()).collect(),
        })
    }

    /// Write a step's files back (Undo) or forward (Redo), only if each
    /// file holds exactly what it should. Called with the lock held.
    fn swap(
        &self,
        history: &History,
        step: &Step,
        way: Direction,
        _by: Who,
    ) -> Result<(), ToolError> {
        let expected = |c: &FileChange| match way {
            Direction::Undo => c.after.clone(),
            Direction::Redo => c.before.clone(),
        };
        let wanted = |c: &FileChange| match way {
            Direction::Undo => c.before.clone(),
            Direction::Redo => c.after.clone(),
        };
        let mut changed = Vec::new();
        for change in &step.files {
            let now = read_text(&self.full(&change.path))?;
            if now != expected(change) {
                changed.push((change.path.clone(), now));
            }
        }
        if !changed.is_empty() {
            let names: Vec<&str> = changed.iter().map(|(p, _)| p.as_str()).collect();
            if way == Direction::Undo {
                for (rel, now) in &changed {
                    history.record_outside(FileChange {
                        path: rel.clone(),
                        before: expected(
                            step.files.iter().find(|c| &c.path == rel).expect("listed"),
                        ),
                        after: now.clone(),
                    })?;
                }
                return Err(ToolError::failed(
                    Code::Invalid,
                    format!(
                        "{} changed outside Duck Echo after the step \"{}\". Nothing was undone. That change is now the newest step: undo again to take it back.",
                        names.join(", "),
                        step.title
                    ),
                ));
            }
            return Err(ToolError::failed(
                Code::Invalid,
                format!(
                    "{} changed since the step \"{}\" was undone, so it cannot be redone without losing that change. Nothing was changed.",
                    names.join(", "),
                    step.title
                ),
            ));
        }
        for change in &step.files {
            let path = self.full(&change.path);
            match wanted(change) {
                Some(text) => crate::save::write_atomic(&path, text.as_bytes())?,
                None => {
                    if path.exists() {
                        std::fs::remove_file(&path).map_err(|e| {
                            ToolError::failed(
                                Code::Io,
                                format!("cannot delete {}: {e}", change.path),
                            )
                        })?;
                    }
                }
            }
        }
        Ok(())
    }

    /// The history, newest first, at most `limit` lines of each list.
    pub fn history_list(&self, limit: usize) -> Result<HistoryList, ToolError> {
        let history = self.history();
        Ok(HistoryList {
            steps: history
                .recent(limit)?
                .iter()
                .map(HistoryLine::from)
                .collect(),
            undone: history
                .to_redo(limit)?
                .iter()
                .map(HistoryLine::from)
                .collect(),
        })
    }

    /// Keep a copy of a file that is being deleted in the project's
    /// recycle bin, so it can be restored even after the step that deleted
    /// it is no longer in the history.
    pub fn recycle(&self, rel: &str, text: &str) -> Result<(), ToolError> {
        let dir = self.own_dir().join("recycle");
        let entry = Recycled {
            path: rel.to_string(),
            text: text.to_string(),
            time: now_seconds(),
        };
        let n = std::fs::read_dir(&dir).into_iter().flatten().count();
        let file = dir.join(format!("{:06}-{}.json", n + 1, crate::file_safe(rel)));
        crate::save::write_atomic(
            &file,
            serde_json::to_string_pretty(&entry)
                .expect("json")
                .as_bytes(),
        )
    }

    /// The newest copy of `rel` in the recycle bin.
    pub fn recycled(&self, rel: &str) -> Option<String> {
        let dir = self.own_dir().join("recycle");
        let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        names.sort();
        names.iter().rev().find_map(|p| {
            let entry: Recycled = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
            (entry.path == rel).then_some(entry.text)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Undo,
    Redo,
}

/// A file in the recycle bin.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Recycled {
    path: String,
    text: String,
    time: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("duck-echo-project-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn set(text: &str) -> impl FnMut(&[Option<String>]) -> Result<Plan, ToolError> + '_ {
        move |_| {
            Ok(Plan {
                title: format!("Write {text}"),
                writes: vec![("a.txt".into(), Some(text.to_string()))],
            })
        }
    }

    #[test]
    fn a_change_is_recorded_undone_and_redone_exactly() {
        let dir = project_dir("basic");
        let root = Root::new(&dir).unwrap();
        let p = Project::new(&root);
        let reads = ["a.txt".to_string()];
        p.apply(&reads, Who::Person, None, set("one")).unwrap();
        let done = p.apply(&reads, Who::Agent, None, set("two")).unwrap();
        assert_eq!(done.step, Some(2));
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "two");
        p.undo(Who::Person).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one");
        p.undo(Who::Person).unwrap();
        assert!(!dir.join("a.txt").exists());
        assert!(p.undo(Who::Person).is_err());
        p.redo(Who::Person).unwrap();
        p.redo(Who::Person).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "two");
        assert!(p.redo(Who::Person).is_err());
        let list = p.history_list(10).unwrap();
        assert_eq!(list.steps.len(), 2);
        assert_eq!(list.steps[0].who, "AI assistant");
        // A new change after an undo drops what was waiting for Redo.
        p.undo(Who::Person).unwrap();
        p.apply(&reads, Who::Person, None, set("three")).unwrap();
        assert!(p.redo(Who::Person).is_err());
        assert!(!dir.join(".duck-echo/lock").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_change_made_in_between_is_kept_then_retried_then_refused() {
        let dir = project_dir("retry");
        let root = Root::new(&dir).unwrap();
        let p = Project::new(&root);
        let reads = ["a.txt".to_string()];
        p.apply(&reads, Who::Person, None, set("start")).unwrap();

        // Another program saves once while this change is being worked
        // out: the change is made again on top of its text.
        let path = dir.join("a.txt");
        let mut calls = 0;
        let done = p
            .apply(&reads, Who::Person, None, |texts| {
                calls += 1;
                if calls == 1 {
                    std::fs::write(&path, "other program").unwrap();
                }
                Ok(Plan {
                    title: "Append".into(),
                    writes: vec![(
                        "a.txt".into(),
                        Some(format!("{} + mine", texts[0].as_deref().unwrap())),
                    )],
                })
            })
            .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "other program + mine"
        );
        // The outside change became its own step, before this one.
        let list = p.history_list(10).unwrap();
        assert_eq!(list.steps[1].by, Who::Outside);
        assert_eq!(done.step, Some(list.steps[0].step));

        // It keeps changing: refused, and the other program's text stays.
        let mut n = 0;
        let e = p
            .apply(&reads, Who::Person, None, |_| {
                n += 1;
                std::fs::write(&path, format!("busy {n}")).unwrap();
                Ok(Plan {
                    title: "Mine".into(),
                    writes: vec![("a.txt".into(), Some("mine".into()))],
                })
            })
            .unwrap_err()
            .into_report();
        assert!(e.errors[0].message.contains("kept changing"), "{e}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "busy 2");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn undo_never_overwrites_an_outside_change() {
        let dir = project_dir("outside");
        let root = Root::new(&dir).unwrap();
        let p = Project::new(&root);
        let reads = ["a.txt".to_string()];
        p.apply(&reads, Who::Person, None, set("one")).unwrap();
        p.apply(&reads, Who::Person, None, set("two")).unwrap();
        std::fs::write(dir.join("a.txt"), "edited by hand").unwrap();
        let e = p.undo(Who::Person).unwrap_err().into_report();
        assert!(
            e.errors[0].message.contains("changed outside Duck Echo"),
            "{e}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "edited by hand"
        );
        // The next undo takes the outside change back, then the one after.
        p.undo(Who::Person).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "two");
        p.undo(Who::Person).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_change_made_outside_is_noticed_as_a_step_of_its_own() {
        let dir = project_dir("notice");
        let root = Root::new(&dir).unwrap();
        let project = Project::new(&root);
        project
            .apply(&["a.toml".to_string()], Who::Agent, None, |_| {
                Ok(Plan {
                    title: "Make a".into(),
                    writes: vec![("a.toml".into(), Some("version = 0\n".into()))],
                })
            })
            .unwrap();
        // Nothing changed outside: no step.
        assert!(!project.notice_outside("a.toml").unwrap());
        std::fs::write(dir.join("a.toml"), "version = 0\n# by hand\n").unwrap();
        assert!(project.notice_outside("a.toml").unwrap());
        let steps = project.history_list(5).unwrap().steps;
        assert_eq!(steps[0].by, Who::Outside);
        assert_eq!(steps[0].title, "Changed outside Duck Echo: a.toml");
        // Seen once is enough.
        assert!(!project.notice_outside("a.toml").unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_stroke_is_one_step_and_the_history_is_trimmed() {
        let dir = project_dir("stroke");
        let root = Root::new(&dir).unwrap();
        let p = Project::new(&root);
        let reads = ["a.txt".to_string()];
        p.apply(&reads, Who::Person, None, set("start")).unwrap();
        for i in 0..20 {
            let text = format!("drag {i}");
            p.apply(&reads, Who::Person, Some(7), set(&text)).unwrap();
        }
        assert_eq!(p.history_list(100).unwrap().steps.len(), 2);
        p.undo(Who::Person).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "start");

        for i in 0..(crate::history::MOST_STEPS + 5) {
            let text = format!("n{i}");
            p.apply(&reads, Who::Agent, None, set(&text)).unwrap();
        }
        assert_eq!(
            p.history_list(10_000).unwrap().steps.len(),
            crate::history::MOST_STEPS
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn two_requests_for_one_revision_cannot_undo_two_steps() {
        let dir = project_dir("same-undo");
        let root = Root::new(&dir).unwrap();
        let project = Project::new(&root);
        let reads = ["a.txt".to_string()];
        project
            .apply(&reads, Who::Person, None, set("one"))
            .unwrap();
        let edit = project.apply(&reads, Who::Agent, None, set("two")).unwrap();
        let revision = edit.revision.unwrap();
        let ready = std::sync::Barrier::new(2);
        let undo = || {
            ready.wait();
            project.undo_if(Who::Agent, Some(&revision))
        };
        let results = std::thread::scope(|s| {
            let other = s.spawn(undo);
            [undo(), other.join().unwrap()]
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let error = results
            .into_iter()
            .find_map(Result::err)
            .unwrap()
            .into_report();
        assert_eq!(error.errors[0].code, Code::Conflict);
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one");
        assert_eq!(project.redo(Who::Person).unwrap().revision, Some(revision));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_slow_writer_keeps_its_lock_even_if_the_marker_looks_stale() {
        let dir = project_dir("slow-writer");
        let root = Root::new(&dir).unwrap();
        let p = Project::new(&root);
        let writer = p.lock().unwrap();
        let marker = dir.join(".duck-echo/lock");
        std::fs::File::options()
            .write(true)
            .open(&marker)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        assert!(p.lock_with_timeout(Duration::ZERO).is_err());
        assert!(marker.exists());
        drop(writer);
        drop(p.lock().unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_stale_lock_is_removed() {
        let dir = project_dir("lock");
        let root = Root::new(&dir).unwrap();
        let p = Project::new(&root);
        std::fs::create_dir_all(dir.join(".duck-echo")).unwrap();
        let lock = dir.join(".duck-echo/lock");
        std::fs::write(&lock, "").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&lock)
            .unwrap()
            .set_modified(old)
            .unwrap();
        p.apply(&["a.txt".to_string()], Who::Person, None, set("x"))
            .unwrap();
        assert!(!lock.exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
