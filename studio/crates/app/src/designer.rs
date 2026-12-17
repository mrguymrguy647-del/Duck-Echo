//! One background command at a time on the existing Studio storage queue.
//! A local draft is never replaced on a failed save or a conflicting edit.
use crate::{StudioApp, theme};
use duck_echo_tools::{
    history::Who,
    models::voice::{self, Delivery, Design, Line, Palette, Pin, Scene},
};
use eframe::egui::{self, Ui};
use serde_json::{Value, json};

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Tab {
    #[default]
    Design,
    Library,
    Direct,
    Transfer,
}

#[derive(Default)]
pub(crate) struct Designer {
    pub(crate) open: bool,
    tab: Tab,
    scene: Scene,
    saved: Scene,
    token: String,
    name: String,
    query: String,
    page: Value,
    selected: Value,
    takes: Vec<Value>,
    chosen: Option<usize>,
    latest: Value,
    package: String,
    checked: Option<String>,
    pub(crate) note: String,
    resources: Value,
    command: Option<Value>,
    device: Option<tinyaudio::OutputDevice>,
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn title(row: &Value) -> String {
    let pin = &row["pin"];
    format!(
        "{} · r{} · {}",
        text(&row["profile"]["name"]),
        pin["revision"],
        text(&pin["id"]).get(..8).unwrap_or("?")
    )
}

impl Designer {
    pub(crate) fn dirty(&self) -> bool {
        self.open && self.scene != self.saved
    }
    pub(crate) fn stop(&mut self) {
        self.device = None;
    }

    pub(crate) fn play(&mut self, samples: Vec<f32>, sample_rate: usize) {
        self.stop();
        let mut pos = 0;
        let params = tinyaudio::OutputDeviceParameters {
            sample_rate,
            channels_count: 2,
            channel_sample_count: crate::speaker::block_frames(),
        };
        // All samples are owned before opening the stream. Only copy and
        // advance the cursor here. The device owns the buffer until Stop.
        match tinyaudio::run_output_device(params, move |block: &mut [f32]| {
            for frame in block.chunks_mut(2) {
                frame.fill(samples.get(pos).copied().unwrap_or(0.));
                pos = pos.saturating_add(1);
            }
        }) {
            Ok(device) => {
                self.device = Some(device);
                self.note = "Playing local audio.".into();
            }
            Err(e) => self.note = format!("Could not open the audio device. {e}"),
        }
    }

    fn reply(&mut self, action: &str, r: Value) {
        if r["ok"] != true {
            let err = &r["errors"][0];
            self.note = format!(
                "{} — {} {}",
                text(&err["code"]),
                text(&err["message"]),
                text(&err["suggestion"])
            );
            return;
        }
        if r["resources"].is_object() {
            self.resources = r["resources"].clone();
        }
        match action {
            "read" | "write" => {
                self.scene = serde_json::from_value(r["scene"].clone()).expect("validated scene");
                self.saved = self.scene.clone();
                self.token = text(&r["token"]).into();
                self.note = if action == "write" {
                    "Shared scene saved. Earlier renders stay unchanged."
                } else {
                    "Shared scene loaded."
                }
                .into();
            }
            "propose" => {
                self.scene.design =
                    serde_json::from_value(r["design"].clone()).expect("proposed design");
                self.note =
                    "Approximate recreation from keywords. Save the scene and audition the result."
                        .into();
            }
            "list" => {
                self.page = r;
                self.note = "Select a revision to view its exact settings.".into();
            }
            "get" | "save" | "duplicate" | "rename" | "import" => {
                self.name = text(&r["profile"]["name"]).into();
                self.note = format!(
                    "Selected {}. Use in scene to change the project.",
                    title(&r)
                );
                self.selected = r;
                if action != "get" {
                    self.tab = Tab::Library;
                }
            }
            "compare" => {
                self.note = format!(
                    "{} vs {}. {}.",
                    title(&r["left"]),
                    title(&r["right"]),
                    if r["same_speaker_settings"] == true {
                        "Identical speaker settings"
                    } else {
                        "Different speaker settings"
                    }
                );
            }
            "audition" => {
                self.takes.extend(
                    r["voice"]["takes"]
                        .as_array()
                        .expect("takes")
                        .iter()
                        .cloned(),
                );
                self.chosen = Some(self.takes.len() - 3);
                self.note = "Three level-matched takes ready. Select one to keep or refine.".into();
            }
            "perform" => {
                self.latest = r["preview"].clone();
                self.note = format!(
                    "Rendered {} seconds in the model folder. {}",
                    self.latest["duration_s"],
                    text(&self.latest["file"])
                );
            }
            "export" | "inspect" => {
                self.package = serde_json::to_string_pretty(&r["package"]).unwrap();
                self.checked = Some(self.package.clone());
                self.note = if action == "export" {
                    "Copy this profile to a private JSON file. Description included, audio excluded."
                } else {
                    "Package verified. Review the required provider and missing resources before import."
                }.into();
            }
            _ => (),
        }
    }
    fn list(&mut self, offset: usize) {
        self.command = Some(json!({"action":"list","query":self.query,"offset":offset}));
    }
    fn draw(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!self.dirty(), egui::Button::new("Back to sounds"))
                .clicked()
            {
                self.stop();
                self.open = false;
            }
            ui.heading("Voice Designer");
            ui.separator();
            for (tab, label) in [
                (Tab::Design, "Create"),
                (Tab::Library, "Library"),
                (Tab::Direct, "Direct"),
                (Tab::Transfer, "Transfer"),
            ] {
                if ui.selectable_label(self.tab == tab, label).clicked() {
                    self.tab = tab;
                    if tab == Tab::Library {
                        self.list(0);
                    }
                }
            }
            if ui.button("Stop voice").clicked() {
                self.stop();
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.token.is_empty(),
                    theme::primary_button("Save shared scene"),
                )
                .clicked()
            {
                self.command =
                    Some(json!({"action":"write","scene":self.scene,"expected":self.token}));
            }
            if self.dirty() {
                if ui.button("Discard local edits").clicked() {
                    // Always allow escape, even if the library disappeared or
                    // the on-disk scene can no longer be read.
                    self.scene = self.saved.clone();
                    self.note = "Local changes discarded. Reload to check the shared scene.".into();
                }
            } else if ui.button("Reload scene").clicked() {
                self.command = Some(json!({"action":"read"}));
            }
            ui.strong(if self.dirty() {
                "Unsaved changes"
            } else if self.token == "new" {
                "New scene"
            } else if self.token.is_empty() {
                "Offline library required"
            } else {
                "Saved snapshot"
            });
            if let Some(pin) = &self.scene.pin {
                ui.label(format!("Scene uses {} · r{}", &pin.id[..8], pin.revision));
            }
        });
        ui.label(&self.note);
        if let Some(missing) = self.resources["missing"]
            .as_array()
            .filter(|v| !v.is_empty())
        {
            ui.label(format!(
                "Generation needs {}",
                missing.iter().map(text).collect::<Vec<_>>().join(", ")
            ));
        }
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("designer")
            .show(ui, |ui| match self.tab {
                Tab::Design => self.design(ui),
                Tab::Library => self.library(ui),
                Tab::Direct => self.direct(ui),
                Tab::Transfer => self.transfer(ui),
            });
    }

    fn design(&mut self, ui: &mut Ui) {
        ui.heading("Character");
        ui.label("Describe an original synthetic character in English. Use only public design notes in the description.");
        ui.add(
            egui::TextEdit::multiline(&mut self.scene.design.description)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .char_limit(240),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.button("Suggest blend").clicked() {
                self.command =
                    Some(json!({"action":"propose","description":self.scene.design.description}));
            }
            ui.label("Register");
            ui.selectable_value(&mut self.scene.design.palette, Palette::Low, "Low");
            ui.selectable_value(&mut self.scene.design.palette, Palette::High, "High");
            ui.add(egui::Slider::new(&mut self.scene.design.warmth, 0..=100).text("Warmth"));
            ui.add(egui::Slider::new(&mut self.scene.design.texture, 0..=100).text("Texture"));
        });
        ui.label(voice::LIMITS);
        ui.separator();
        ui.heading("Audition");
        ui.label(
            "A short line for all three takes. A saved voice keeps this synthetic preview locally.",
        );
        ui.add(
            egui::TextEdit::singleline(&mut self.scene.audition)
                .desired_width(f32::INFINITY)
                .char_limit(59),
        );
        if ui
            .add_enabled(
                !self.dirty()
                    && !self.token.is_empty()
                    && self.token != "new"
                    && self.takes.len() < 60,
                theme::primary_button("Audition three"),
            )
            .clicked()
        {
            self.command = Some(json!({"action":"audition","expected":self.token}));
        }
        ui.label("Save the shared scene first. Each round keeps the current blend, a warmth alternative and a texture alternative.");
        if self.takes.len() >= 60 {
            ui.label("60 takes in this window. Reopen Studio to start another session. Files remain private.");
        }
        if let Some(i) = self.chosen {
            let row = &self.takes[i];
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("Selected take {}", i + 1));
                if ui.button("Refine this blend").clicked() {
                    self.scene.design = serde_json::from_value::<Design>(row["design"].clone())
                        .expect("take design");
                }
                ui.label("Name");
                ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .desired_width(160.)
                        .char_limit(60),
                );
                if ui.button("Save new voice").clicked() {
                    self.command = Some(json!({
                        "action":"save","name":self.name,"take":row["take"]
                    }));
                }
                if self.selected.is_object()
                    && ui
                        .button(format!("New revision of {}", title(&self.selected)))
                        .clicked()
                {
                    self.command = Some(json!({
                        "action":"save","name":self.name,"take":row["take"],
                        "parent":self.selected["pin"]
                    }));
                }
            });
        }
        for i in (0..self.takes.len()).rev() {
            let row = &self.takes[i];
            let d = &row["design"];
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(self.chosen == Some(i), format!("Take {}", i + 1))
                    .clicked()
                {
                    self.chosen = Some(i);
                }
                if ui.button(format!("Play take {}", i + 1)).clicked() {
                    self.command = Some(json!({"play":{"take":row["take"]}}));
                }
                ui.label(format!(
                    "{} · warmth {} · texture {} · {:.1} LUFS",
                    text(&d["palette"]),
                    d["warmth"],
                    d["texture"],
                    row["matched_lufs"].as_f64().unwrap_or_default()
                ));
            });
        }
    }
    fn library(&mut self, ui: &mut Ui) {
        ui.heading("Private voices");
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Name, ID or description")
                    .char_limit(240),
            );
            if ui.button("Search library").clicked() {
                self.list(0);
            }
            let offset = self.page["offset"].as_u64().unwrap_or_default() as usize;
            if offset >= 20 && ui.button("Previous").clicked() {
                self.list(offset - 20);
            }
            if self.page["total"].as_u64().unwrap_or_default() as usize > offset + 20
                && ui.button("Next").clicked()
            {
                self.list(offset + 20);
            }
        });
        if self.selected.is_object() {
            let s = &self.selected;
            ui.group(|ui| {
                ui.strong(title(s));
                let profile = &s["profile"];
                ui.label(text(&profile["design"]["description"]));
                ui.label(format!(
                    "{} · weights in basis points {}",
                    text(&profile["provider"]["revision"]), profile["weights_bp"]
                ));
                ui.label(text(&s["pin"]["id"]));
                let has_preview = s["take"].is_string();
                let missing = self.resources["missing"].as_array().is_some_and(|v| !v.is_empty());
                ui.label(if missing && has_preview {
                    "Preview only. Restore the missing generation resources to speak new words."
                } else if missing {
                    "Preview unavailable. Restore the required generation resources."
                } else {
                    "Saved speaker settings. Generation checks model hashes. Confirm continuity by listening."
                });
                ui.horizontal_wrapped(|ui| {
                    if has_preview && ui.button("Play preview").clicked() {
                        self.command = Some(json!({"play":{"take":s["take"]}}));
                    }
                    if ui.button("Use in scene").clicked() {
                        self.scene.pin = Some(serde_json::from_value::<Pin>(s["pin"].clone())
                            .expect("library pin"));
                        self.tab = Tab::Direct;
                        self.note = "Selection staged. Save the scene to pin it to this revision.".into();
                    }
                    if ui.button("Start from design").clicked() {
                        self.scene.design = serde_json::from_value(profile["design"].clone())
                            .expect("profile");
                        self.tab = Tab::Design;
                    }
                    if let Some(pin) = &self.scene.pin
                        && ui.button("Compare with scene").clicked()
                    {
                        self.command = Some(json!({"action":"compare","pin":pin,"other":s["pin"]}));
                    }
                    if ui.button("Export JSON").clicked() {
                        self.tab = Tab::Transfer;
                        self.command = Some(json!({"action":"export","pin":s["pin"]}));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("New name");
                    ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(60));
                    for (label, action) in [("Duplicate","duplicate"), ("Rename as new revision","rename")] {
                        if ui.button(label).clicked() {
                            self.command = Some(json!({"action":action,"pin":s["pin"],"name":self.name}));
                        }
                    }
                });
            });
        }
        if let Some(rows) = self.page["profiles"].as_array() {
            if rows.is_empty() {
                ui.label("No matches. Audition a character or import a profile.");
            }
            for row in rows {
                ui.horizontal_wrapped(|ui| {
                    if ui.button(title(row)).clicked() {
                        self.command = Some(json!({"action":"get","pin":row["pin"]}));
                    }
                    ui.label(text(&row["profile"]["design"]["description"]));
                });
            }
        }
    }
    fn direct(&mut self, ui: &mut Ui) {
        ui.heading("Direct this scene");
        ui.label("Pin a revision in Library. Mood sets pace, with no trained emotion or word emphasis. Pauses add to natural quiet.");
        let count = self.scene.lines.len();
        let mut remove = None;
        for (i, line) in self.scene.lines.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(format!("Line {}", i + 1));
                    if count > 1 && ui.button("Remove").clicked() {
                        remove = Some(i);
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut line.text)
                            .desired_width(f32::INFINITY)
                            .char_limit(180),
                    );
                });
                ui.horizontal_wrapped(|ui| {
                    for cue in Delivery::OPTIONS {
                        if ui
                            .selectable_value(&mut line.delivery, cue, format!("{cue:?}"))
                            .clicked()
                        {
                            line.pace_percent = None;
                        }
                    }
                    ui.label("Pace");
                    let mut value = line.pace();
                    if ui
                        .add(egui::DragValue::new(&mut value).range(70..=130).suffix("%"))
                        .changed()
                    {
                        line.pace_percent = Some(value);
                    }
                    if i + 1 < count {
                        ui.label("Add pause");
                        ui.add(
                            egui::DragValue::new(&mut line.pause_after_ms)
                                .range(0..=2000)
                                .suffix(" ms"),
                        );
                    }
                });
                ui.separator();
            });
        }
        if let Some(i) = remove {
            self.scene.lines.remove(i);
            self.scene.lines.last_mut().unwrap().pause_after_ms = 0;
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(count < 6, egui::Button::new("Add line"))
                .clicked()
            {
                self.scene.lines.push(Line::default());
            }
            let used = self
                .scene
                .lines
                .iter()
                .map(|l| l.text.len() + 1)
                .sum::<usize>()
                - 1;
            ui.label(format!("{used} / 180 characters"));
            if ui
                .add_enabled(
                    !self.dirty() && self.scene.pin.is_some(),
                    theme::primary_button("Perform saved scene"),
                )
                .clicked()
            {
                self.command = Some(json!({"action":"perform","expected":self.token}));
            }
            if self.latest.is_object() && ui.button("Play last render").clicked() {
                self.command = Some(json!({"play":{"preview":self.latest}}));
            }
        });
    }
    fn transfer(&mut self, ui: &mut Ui) {
        ui.heading("Portable profile");
        ui.label("Use Export JSON in Library, or paste a package below. Only the profile travels. Install its pinned model and runtime separately.");
        ui.add(
            egui::TextEdit::multiline(&mut self.package)
                .code_editor()
                .desired_rows(14)
                .desired_width(f32::INFINITY)
                .char_limit(16384),
        );
        let ready = self.checked.as_ref() == Some(&self.package);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Copy JSON").clicked() {
                ui.ctx().copy_text(self.package.clone());
            }
            for (label, action, new_id) in [
                ("Check package", "inspect", false),
                ("Import", "import", false),
                ("Import as new ID", "import", true),
            ] {
                if ui
                    .add_enabled(action == "inspect" || ready, egui::Button::new(label))
                    .clicked()
                {
                    if let Ok(package) = serde_json::from_str::<Value>(&self.package) {
                        let mut req = json!({"action":action,"package":package});
                        if new_id {
                            req["as_new"] = true.into();
                        }
                        self.command = Some(req);
                    } else {
                        self.note = "Paste one complete JSON package.".into();
                    }
                }
            }
            if ui.button("Cancel transfer").clicked() {
                self.checked = None;
                self.package.clear();
                self.tab = Tab::Library;
            }
        });
    }
}

impl StudioApp {
    pub(crate) fn read_voice(&mut self) {
        self.voice_command(json!({"action":"read"}));
    }
    pub(crate) fn designer_panel(&mut self, ui: &mut Ui) {
        ui.add_enabled_ui(!self.storage_busy(), |ui| self.designer.draw(ui));
        if let Some(cmd) = self.designer.command.take() {
            self.voice_command(cmd);
        }
    }
    fn voice_command(&mut self, req: Value) {
        if let Some(source) = req.get("play").cloned() {
            self.stop();
            self.submit(
                "Reading preview…",
                move |root| voice::playback(root, &source),
                |app, reply| match reply {
                    Ok(samples) => app.designer.play(samples, 24000),
                    Err(e) => app.designer.reply("play", e),
                },
            );
            return;
        }
        let action = text(&req["action"]).to_owned();
        let label = match action.as_str() {
            "audition" => "Generating three voices…",
            "perform" => "Performing dialogue…",
            _ => "Voice Designer…",
        };
        self.submit(
            label,
            move |root| voice::execute(root, Who::Person, &req),
            move |app, reply| {
                let ok = reply["ok"] == true;
                if action == "write" {
                    if ok {
                        app.bind_pending_undo(reply["revision"].as_str().map(String::from));
                    } else {
                        app.storage.intent = None;
                    }
                }
                app.designer.reply(&action, reply);
                if ok && matches!(action.as_str(), "read" | "write") {
                    app.scan_async();
                }
            },
        );
    }
}

#[cfg(test)]
mod tests;
