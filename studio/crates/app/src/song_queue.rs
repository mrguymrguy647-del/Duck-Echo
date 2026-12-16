//! The timeline stays editable while a save is outstanding. Only the
//! front action has a storage job. A successor gets its expected text
//! from a verified local commit, never from an arbitrary disk refresh.

use crate::{StudioApp, song_edit::Edit, song_view::SongUpdate};
use duck_echo_tools::{commands, history::Who, project::Project};
use eframe::egui;
use std::collections::VecDeque;

type Action = (Edit, String);

#[derive(Default)]
pub(crate) struct SongEdits {
    pending: VecDeque<Action>,
    // Keep failed requests visible even after other status messages.
    pub(crate) unsaved: Option<String>,
}

// These commands preserve existing track and note indexes. In particular,
// adding a note appends to the written array. Never chain past a deletion.
fn preserves_indexes((name, args): &Edit) -> bool {
    match *name {
        "song_add_note" | "song_move_note" | "song_resize_note" => true,
        "song_set" => args["path"]
            .as_str()
            .is_some_and(|p| p.ends_with("].volume")),
        _ => false,
    }
}

impl SongEdits {
    pub(crate) fn saving(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(crate) fn volume(&self, track: usize) -> Option<f32> {
        if !self.saving() {
            return None;
        }
        let path = format!("tracks[{track}].volume");
        self.pending.iter().rev().find_map(|((name, args), _)| {
            if *name == "song_set" && args["path"] == path {
                args["value"].as_f64().map(|v| v as f32)
            } else {
                None
            }
        })
    }

    pub(crate) fn show_unsaved(&mut self, ui: &mut egui::Ui) {
        let Some(detail) = &self.unsaved else { return };
        ui.colored_label(crate::theme::LOOK,
            "Unsaved timeline changes. Copy these values, then check the track before reapplying them.");
        for line in detail.lines() {
            // Copy includes the exact command arguments for manual recovery.
            ui.label(line.split_once('\t').map_or(line, |(label, _)| label));
        }
        if ui.button("Copy unsaved changes").clicked() {
            ui.ctx().copy_text(detail.clone());
        }
        if ui.button("Dismiss unsaved changes").clicked() {
            self.unsaved = None;
        }
    }

    fn remember(&mut self, actions: impl Iterator<Item = Action>) {
        // The UI pauses further editing while this bounded list is shown.
        let mut lines: Vec<_> = actions
            .map(|((_, args), label)| format!("{label}\t{args}"))
            .collect();
        if let Some(other) = self.unsaved.take() {
            lines.push(other);
        }
        self.unsaved = Some(lines.join("\n"));
    }
}

impl StudioApp {
    pub(crate) fn enqueue_song(&mut self, action: Action) {
        let Some(view) = self.song_view.as_mut() else {
            return;
        };
        let edits = &mut view.edits;
        if edits.unsaved.is_some() {
            self.warn("Review the unsaved timeline changes first.".into());
            return;
        }
        // A duplicate release has no new intent and must not consume
        // a queue slot or cancel an Undo bound to the first release.
        let (command, _) = &action;
        if command.0 == "song_set"
            && edits
                .pending
                .back()
                .is_some_and(|(last, _)| last == command)
        {
            return;
        }
        let reason = if view.problem.is_some() || view.gone {
            Some("Fix or restore the song before editing the timeline.")
        } else if self.storage.finishing() {
            Some("Wait for the current action before editing the song.")
        } else if edits.pending.len() >= crate::storage::LIMIT {
            Some("The song queue is full. Wait for the pending changes.")
        } else if edits
            .pending
            .back()
            .is_some_and(|(edit, _)| !preserves_indexes(edit))
        {
            Some("Wait for the timeline layout to update before editing again.")
        } else {
            None
        };
        if let Some(reason) = reason {
            edits.remember(std::iter::once(action));
            self.storage.intent = None;
            self.warn(format!("{reason} Review the unsaved change."));
            return;
        }
        edits.pending.push_back(action);
        if edits.pending.len() == 1 {
            self.save_next_song_edit();
        }
    }

    fn save_next_song_edit(&mut self) {
        let Some(view) = &self.song_view else { return };
        let Some(((name, args), _)) = view.edits.pending.front().cloned() else {
            return;
        };
        let request = view.request();
        let original = request.text.clone();
        let sent = self.submit(
            "Saving song",
            move |root| {
                let project = Project::new(root);
                let result = commands::parse(name, &args, "")
                    .and_then(|cmd| {
                        commands::run_document_edit(&project, cmd, Who::Person, &request.text)
                    })
                    .map(|done| done["revision"].as_str().map(str::to_owned))
                    .map_err(|e| e.to_string());
                let update = request.read(root, result.is_ok());
                let local = match (&result, &update) {
                    (Ok(id), Ok(snapshot)) => snapshot.confirms(&project, id.as_deref()),
                    _ => false,
                };
                (result, update, local)
            },
            move |app, (result, update, local)| {
                // Opening the same file again gives it a fresh Arc. A late
                // reply must never pop a different timeline's first action.
                if app.song_view.as_ref().is_some_and(|v| v.showing(&original)) {
                    app.finish_song_edit(result, update, local);
                }
            },
        );
        if !sent {
            self.stop_song_edits("The song could not be submitted.".into());
        }
    }

    fn stop_song_edits(&mut self, why: String) {
        if let Some(view) = &mut self.song_view
            && view.edits.saving()
        {
            let pending = std::mem::take(&mut view.edits.pending);
            view.edits.remember(pending.into_iter());
        }
        self.storage.intent = None;
        self.warn(why);
    }

    fn finish_song_edit(
        &mut self,
        result: Result<Option<String>, String>,
        update: Result<SongUpdate, String>,
        local: bool,
    ) {
        let Some(view) = &mut self.song_view else {
            return;
        };
        let Some((edit, message)) = view.edits.pending.front() else {
            return;
        };
        let keep_drag = local && preserves_indexes(edit);
        let drag = keep_drag.then_some(view.volume_drag).flatten();
        match result {
            Ok(revision) => {
                let message = message.clone();
                view.edits.pending.pop_front();
                let more = view.edits.saving();
                self.say(message);
                if revision.is_some() || !more {
                    self.bind_pending_undo(revision);
                }
                if more && !local {
                    self.stop_song_edits(
                        "The song changed. Review the remaining unsaved edits before trying again."
                            .into(),
                    );
                }
            }
            Err(why) => self.stop_song_edits(why),
        }
        self.accept_song_update(update);
        if let Some(view) = &mut self.song_view {
            if let Some(drag) = drag {
                view.volume_drag = Some(drag);
            }
            if view.edits.saving() {
                self.save_next_song_edit();
            }
        }
    }
}
