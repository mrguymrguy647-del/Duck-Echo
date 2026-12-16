//! The interactive editor keeps one current draft. While a save runs,
//! pointer events only replace the desired value. The next job is built
//! from that value when the previous reply arrives, including on release.

use super::*;
use crate::StudioApp;
use crate::together::{Snapshot, Watch};

enum Save {
    Text,
    Slider { stroke: u64, value: Value },
    Panel,
}

impl Editor {
    pub(crate) fn ui_edit(&mut self, app: &mut StudioApp, edit: Edit) -> Result<(), String> {
        if self.panel_pending || app.storage.finishing() {
            return Err("Wait for the current action to finish.".into());
        }
        match edit {
            Edit::Release => {
                if let Some(drag) = &mut self.drag {
                    drag.released = true;
                }
            }
            Edit::Set { path, value, held } => {
                if self
                    .drag
                    .as_ref()
                    .is_some_and(|d| d.path != path || d.released)
                    || (self.drag.is_none() && self.has_local_edits())
                {
                    return Err(
                        "Finish saving the current change before moving another control.".into(),
                    );
                }
                self.move_slider(&path, value)?;
                self.drag.as_mut().expect("slider").released = !held;
            }
            other => {
                if self.has_local_edits() || app.storage.running() {
                    return Err("Wait for the current edit to finish.".into());
                }
                let (name, args) = self.panel_command(other);
                self.send(app, name, args, Save::Panel);
            }
        }
        Ok(())
    }

    // Called again after a reply and every frame. An operation waiting for a
    // final save (Home, Undo, close) bypasses the debounce timers.
    pub(crate) fn drive(&mut self, app: &mut StudioApp, now: Instant, flush: bool) {
        if app.storage.running() || self.conflict.is_some() {
            return;
        }
        if let Some(drag) = &mut self.drag {
            drag.released |= flush;
            if drag.saved.as_ref() == Some(&drag.value) {
                if drag.released {
                    self.drag = None;
                }
                return;
            }
            if !flush
                && drag.attempted.as_ref().is_some_and(|(v, at)| {
                    *v == drag.value
                        || (!drag.released && now.saturating_duration_since(*at) < SAVE_EVERY)
                })
            {
                return;
            }
            drag.attempted = Some((drag.value.clone(), now));
            let args = json!({"file":self.rel,"path":drag.path,"value":drag.value});
            let save = Save::Slider {
                stroke: drag.stroke,
                value: drag.value.clone(),
            };
            self.send(app, "sound_set", args, save);
        } else if flush
            || self
                .typed_at
                .is_some_and(|at| now.saturating_duration_since(at) >= TYPING_PAUSE)
        {
            self.typed_at = None;
            if self.works() && self.text != self.saved {
                let args = json!({"file":self.rel,"text":self.text,"expected_text":self.saved});
                self.send(app, "file_set_text", args, Save::Text);
            }
        } else if now.saturating_duration_since(self.looked_at) >= LOOK_EVERY {
            self.looked_at = now;
            if !self.has_local_edits() {
                app.refresh_sound(self.rel.clone(), (!self.gone).then(|| self.saved.clone()));
            }
        }
    }

    pub(crate) fn finish_draft(&mut self, app: &mut StudioApp, undo: bool) -> bool {
        if !self.has_local_edits() {
            return true;
        }
        if self.conflict.is_some() || !self.works() {
            if undo && self.conflict.is_none() {
                self.text.clone_from(&self.saved);
                self.typed_at = None;
                self.check_text(true);
                app.say("Took back the typing.".into());
            } else {
                app.warn("Finish or resolve your unsaved edit before continuing.".into());
            }
            app.storage.intent = None;
            return false;
        }
        self.drive(app, Instant::now(), true);
        !app.storage.running() && !self.has_local_edits()
    }

    fn send(&mut self, app: &mut StudioApp, name: &'static str, args: Value, save: Save) {
        let rel = self.rel.clone();
        let path = rel.clone();
        let draft = self.text.clone();
        let expected = self.saved.clone();
        let stroke = match save {
            Save::Slider { stroke, .. } => Some(stroke),
            _ => None,
        };
        let panel = matches!(save, Save::Panel);
        let sent = app.submit(
            "Saving…",
            move |root| {
                let project = Project::new(root);
                let result = commands::parse(name, &args, "").and_then(|command| {
                    if panel {
                        commands::run_document_edit(&project, command, Who::Person, &expected)
                    } else if let Some(id) = stroke {
                        commands::run_slider(&project, command, Who::Person, id, &expected)
                    } else {
                        commands::run(&project, command, Who::Person, None, "")
                    }
                });
                (result, Snapshot::load(root, &path, None))
            },
            move |app, (result, read)| {
                let Some(e) = app.editor.as_mut().filter(|e| e.rel == rel) else {
                    return;
                };
                e.panel_pending = false;
                match result {
                    Ok(done) => {
                        e.saves += 1;
                        e.save_failed = false;
                        if let Save::Slider { stroke, value } = save
                            && let Some(d) = e.drag.as_mut().filter(|d| d.stroke == stroke)
                        {
                            d.saved = Some(value);
                            if d.released && d.saved.as_ref() == Some(&d.value) {
                                e.drag = None;
                            }
                        }
                        // Keep the submitted draft as the base for any newer
                        // typing. A no-op first sample has no revision. If
                        // another sample is waiting, only its final save
                        // should decide whether there is a step to undo.
                        e.saved.clone_from(&draft);
                        let revision = done["revision"].as_str().map(str::to_owned);
                        if revision.is_some() || !e.unsaved() || e.text == draft {
                            app.bind_pending_undo(revision);
                        }
                        app.accept_sound(read, Some(&draft), false);
                    }
                    Err(error) => {
                        app.storage.intent = None;
                        e.save_failed = !matches!(save, Save::Panel);
                        if let Ok(Some(snapshot)) = &read
                            && snapshot.disk.as_ref() != Some(&e.saved)
                            && !panel
                        {
                            e.conflict.clone_from(&snapshot.disk);
                            e.drag = None;
                        }
                        app.warn(error.to_string());
                        app.accept_sound(read, None, false);
                    }
                }
            },
        );
        self.panel_pending = sent && panel;
    }

    // A missing file or a blocked journal may never be writable. Allow
    // the person to rescue the draft before explicitly abandoning it.
    pub(crate) fn rescue_draft(&mut self, ui: &mut egui::Ui) {
        if !self.has_local_edits() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Copy unsaved text").clicked() {
                ui.ctx().copy_text(self.text.clone());
            }
            if !self.confirm_discard {
                self.confirm_discard = ui.button("Discard draft…").clicked();
            } else if ui.button("Discard my unsaved changes").clicked() {
                self.text.clone_from(&self.saved);
                self.drag = None;
                self.typed_at = None;
                self.conflict = None;
                self.save_failed = false;
                self.confirm_discard = false;
                self.check_text(true);
            } else if ui.button("Cancel").clicked() {
                self.confirm_discard = false;
            }
        });
    }

    pub(crate) fn resolve(&mut self, keep: bool) {
        if let Some(theirs) = self.conflict.take() {
            self.saved = theirs;
            if keep {
                self.typed_at = Some(Instant::now() - TYPING_PAUSE);
            } else {
                self.text.clone_from(&self.saved);
                self.typed_at = None;
                self.check_text(true);
            }
        }
    }
}

impl StudioApp {
    pub(crate) fn open_sound_async(&mut self, rel: &str) {
        let rel = rel.to_owned();
        self.submit(
            "Opening sound…",
            move |root| Editor::open(root, &rel),
            |app, result| match result {
                Ok(editor) => {
                    app.stop();
                    app.editor = Some(editor);
                    app.note = None;
                }
                Err(why) => app.warn(why),
            },
        );
    }

    pub(crate) fn refresh_sound(&mut self, rel: String, old: Option<String>) {
        let path = rel.clone();
        let notify = old.is_some();
        self.submit(
            "Checking sound…",
            move |root| Snapshot::load(root, &path, old.as_deref()),
            move |app, result| {
                if app.editor.as_ref().is_some_and(|e| e.rel == rel) {
                    app.accept_sound(result, None, notify);
                }
            },
        );
    }

    fn accept_sound(
        &mut self,
        result: Result<Option<Snapshot>, String>,
        draft: Option<&str>,
        notify: bool,
    ) {
        let snap = match result {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => return,
            Err(why) => {
                self.storage.intent = None;
                self.block_project(why);
                return;
            }
        };
        self.undo_title = snap.history.steps.first().map(|s| s.title.clone());
        self.redo_title = snap.history.undone.first().map(|s| s.title.clone());
        let Some(e) = self.editor.as_mut() else {
            return;
        };
        e.history = snap.history.steps;
        e.gone = snap.disk.is_none();
        if let Some(disk) = snap.disk
            && (draft == Some(e.text.as_str()) || !e.has_local_edits())
        {
            if notify {
                if let Some(visit) = e.watch.visit(&e.history, &e.rel, Instant::now()) {
                    e.visit = Some(visit);
                }
            } else {
                e.watch = Watch::from_steps(&e.history);
            }
            if e.text != disk {
                e.text.clone_from(&disk);
                e.check_text(true);
            }
            e.saved = disk;
        }
    }
}
