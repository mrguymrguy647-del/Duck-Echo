//! Per-window storage worker. The UI owns all live editor and player state.
//! Jobs receive an immutable project binding and return a UI continuation.
//! The bound includes completed replies that the window has not picked up.
//! In particular a stalled disk cannot accumulate one job per pointer move.

use crate::StudioApp;
use duck_echo_tools::root::Root;
use eframe::egui;
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

pub(crate) const LIMIT: usize = 4;
type Reply = Box<dyn FnOnce(&mut StudioApp) + Send>;
type Work = Box<dyn FnOnce() -> Reply + Send>;

pub(crate) enum Intent {
    Home,
    Undo(Option<String>),
    Visit(String),
    Redo,
    Close,
}

pub(crate) struct Storage {
    sender: SyncSender<Work>,
    replies: Receiver<Reply>,
    labels: VecDeque<&'static str>,
    // Actions requiring the last edit to be committed wait here. Never
    // run a pending Undo or close if that save was refused.
    pub(crate) intent: Option<Intent>,
    changing_history: bool,
    closing: bool,
}

impl Storage {
    pub(crate) fn new() -> Self {
        let (sender, work) = mpsc::sync_channel::<Work>(LIMIT);
        let (results, replies) = mpsc::sync_channel(LIMIT);
        std::thread::spawn(move || {
            while let Ok(job) = work.recv() {
                if results.send(job()).is_err() {
                    break;
                }
            }
        });
        Self {
            sender,
            replies,
            labels: VecDeque::new(),
            intent: None,
            changing_history: false,
            closing: false,
        }
    }

    pub(crate) fn label(&self) -> Option<&'static str> {
        self.labels.front().copied()
    }

    pub(crate) fn running(&self) -> bool {
        !self.labels.is_empty()
    }

    pub(crate) fn finishing(&self) -> bool {
        self.intent.is_some() || self.changing_history || self.closing
    }
}

impl StudioApp {
    /// Includes replies waiting for the window and queued navigation.
    pub fn storage_busy(&self) -> bool {
        self.storage.running() || self.storage.intent.is_some()
    }

    pub(crate) fn submit<R: Send + 'static>(
        &mut self,
        label: &'static str,
        work: impl FnOnce(&Root) -> R + Send + 'static,
        done: impl FnOnce(&mut StudioApp, R) + Send + 'static,
    ) -> bool {
        let Some(root) = self.root.clone() else {
            self.warn("Your sounds folder cannot be read.".into());
            return false;
        };
        if self.storage.labels.len() >= LIMIT {
            self.warn("Storage is busy. Wait for the pending changes and try again.".into());
            return false;
        }
        let job: Work = Box::new(move || {
            let result = work(&root);
            Box::new(move |app| {
                // Never apply a delayed reply to a different project, including
                // a game with storage outside its assets folder.
                if app
                    .root
                    .as_ref()
                    .is_some_and(|r| r.dir() == root.dir() && r.own_dir() == root.own_dir())
                {
                    done(app, result);
                } else {
                    app.storage.intent = None;
                }
            })
        });
        if self.storage.sender.try_send(job).is_err() {
            self.block_project(
                "The storage worker stopped. Reopen the project and check History.".into(),
            );
            return false;
        }
        self.storage.labels.push_back(label);
        true
    }

    fn receive_storage(&mut self, wait: bool) {
        while self.storage.running() {
            let result = if wait {
                self.storage
                    .replies
                    .recv()
                    .map_err(|_| TryRecvError::Disconnected)
            } else {
                self.storage.replies.try_recv()
            };
            match result {
                Ok(done) => {
                    self.storage.labels.pop_front();
                    done(self);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.storage.labels.clear();
                    self.storage.intent = None;
                    self.block_project(
                        "The storage worker stopped. Reopen the project and check History.".into(),
                    );
                    break;
                }
            }
        }
        if !self.storage.running() {
            self.storage.changing_history = false;
        }
    }

    // A queued Ctrl+Z follows the last save including a final slider flush.
    // A notification always targets the revision printed on that note.
    pub(crate) fn bind_pending_undo(&mut self, revision: Option<String>) {
        if matches!(self.storage.intent, Some(Intent::Undo(_))) {
            self.storage.intent = revision.map(|id| Intent::Undo(Some(id)));
            if self.storage.intent.is_none() {
                self.say("No new change to undo.".into());
            }
        }
    }

    pub(crate) fn request_home(&mut self) {
        self.request(Intent::Home);
    }

    pub(crate) fn request_undo_visit(&mut self, revision: &str) {
        if self.editor.as_ref().is_some_and(|e| e.has_local_edits()) {
            self.warn("Nothing was undone. Finish your edits, then review History.".into());
            return;
        }
        self.request(Intent::Visit(revision.to_owned()));
    }

    fn unsaved_song(&self) -> bool {
        self.song_view
            .as_ref()
            .is_some_and(|view| view.edits.unsaved.is_some())
    }

    pub(crate) fn request(&mut self, action: Intent) {
        if self.designer.dirty() {
            self.warn("Save the shared scene or discard your Voice Designer edits first.".into());
            return;
        }
        if self.unsaved_song() {
            self.warn("Review your unsaved timeline changes first.".into());
            return;
        }
        if self.storage.intent.is_some() {
            self.warn("Wait for the current action to finish.".into());
            return;
        }
        self.storage.intent = Some(action);
        self.advance_intent();
    }

    fn advance_intent(&mut self) {
        if self.storage.intent.is_none() || self.storage.running() {
            return;
        }
        if self.project_problem.is_some() {
            self.storage.intent = None;
            return;
        }
        if let Some(mut e) = self.editor.take() {
            let undo = matches!(self.storage.intent, Some(Intent::Undo(_) | Intent::Redo));
            let ready = e.finish_draft(self, undo);
            self.editor = Some(e);
            if !ready {
                return;
            }
        }
        match self.storage.intent.take() {
            Some(Intent::Home) => {
                self.stop();
                self.editor = None;
                self.song_view = None;
                self.scan_async();
            }
            Some(Intent::Close) => self.storage.closing = true,
            Some(Intent::Undo(revision)) => self.history_async(false, revision),
            Some(Intent::Visit(revision)) => self.history_async(false, Some(revision)),
            Some(Intent::Redo) => self.history_async(true, None),
            None => {}
        }
    }

    pub(crate) fn poll_storage(&mut self, ctx: &egui::Context) -> bool {
        self.receive_storage(false);
        self.advance_intent();
        if ctx.input(|i| i.viewport().close_requested())
            && !self.storage.closing
            && (self.storage_busy()
                || self.designer.dirty()
                || self.unsaved_song()
                || self.editor.as_ref().is_some_and(|e| e.has_local_edits()))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.request(Intent::Close);
        }
        if self.storage.closing {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.storage_busy() {
            ctx.request_repaint_after(Duration::from_millis(10));
        }
        self.storage.closing
    }

    // Final fallback for hosts calling on_exit directly. Only orderly
    // shutdown can wait. A normal frame always uses try_recv.
    pub(crate) fn drain_storage(&mut self) {
        self.receive_storage(true);
        self.advance_intent();
        self.receive_storage(true);
        if let (Some(e), Some(root)) = (&mut self.editor, &self.root)
            && e.has_local_edits()
            && e.works()
            && e.conflict.is_none()
        {
            e.before_undo(root, Instant::now());
        }
    }
}

impl StudioApp {
    fn history_async(&mut self, redo: bool, revision: Option<String>) {
        use duck_echo_tools::{commands, history::Who, project::Project};
        let name = if redo { "edit_redo" } else { "edit_undo" };
        let args = revision.map_or_else(
            || serde_json::json!({}),
            |r| serde_json::json!({"expected_revision":r}),
        );
        self.storage.changing_history = self.submit(
            "Updating History…",
            move |root| {
                commands::parse(name, &args, "")
                    .and_then(|cmd| commands::run(&Project::new(root), cmd, Who::Person, None, ""))
            },
            |app, result| {
                match result {
                    Ok(v) => app.say(v["done"].as_str().unwrap_or("History updated.").to_string()),
                    Err(e) => app.warn(e.into_report().errors[0].message.clone()),
                }
                if app.designer.open {
                    app.read_voice();
                } else if let Some(e) = &app.editor {
                    app.refresh_sound(e.rel.clone(), None);
                } else if app.song_view.is_some() {
                    app.refresh_song_async();
                } else {
                    app.scan_async();
                }
            },
        );
    }
}

#[cfg(test)]
mod tests;
