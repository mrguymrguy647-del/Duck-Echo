//! Local operator screen. Nothing here is saved in Studio settings or project history.
use crate::{StudioApp, theme};
use duck_echo_tools::models::reference;
use eframe::egui::{self, Ui};
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Default)]
pub(crate) struct Panel {
    pub open: bool,
    adding: bool,
    voices: Vec<Value>,
    selected: Value,
    source: Option<PathBuf>,
    quality: Value,
    name: String,
    own: bool,
    consent: bool,
    agent: bool,
    purpose: usize,
    supplied: bool,
    transcript: String,
    assisted: bool,
    confirm_removal: bool,
    lines: Vec<(String, usize)>,
    take: String,
    index: usize,
    measurements: Value,
    progress: Option<reference::Progress>,
    note: String,
    command: Option<Value>,
}
const USES: [&str; 3] = ["audition", "game_preview", "video_preview"];
const CUES: [&str; 6] = [
    "neutral",
    "restrained",
    "triumphant",
    "calm",
    "urgent",
    "amused",
];
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

impl Panel {
    fn reset_consent(&mut self) {
        self.consent = false;
        self.agent = false;
        self.confirm_removal = false;
        self.assisted = false;
    }
    fn select(&mut self, v: Value) {
        self.reset_consent();
        self.selected = v;
        self.adding = false;
        self.source = None;
        self.quality = Value::Null;
        self.transcript.clear();
        self.supplied = false;
        self.name.clear();
        self.note.clear();
    }
    fn inspect(&mut self, path: PathBuf) {
        self.consent = false;
        self.quality = Value::Null;
        self.transcript.clear();
        self.supplied = false;
        self.source = Some(path);
        self.command = Some(json!({"inspect":true,"play":{"wav":self.source}}));
    }
    fn reply(&mut self, action: &str, r: Value) {
        self.progress = None;
        if r["ok"] != true {
            let e = &r["errors"][0];
            self.note = format!("{}  {}", text(&e["code"]), text(&e["suggestion"]));
            return;
        }
        match action {
            "list" => {
                let previous = self.selected["pin"]["id"].clone();
                self.voices = r["voices"].as_array().cloned().unwrap_or_default();
                if let Some(incomplete) = r["needs_cleanup"].as_array() {
                    self.voices.extend(
                        incomplete
                            .iter()
                            .map(|id| json!({"pin":{"id":id},"name":"Incomplete entry"})),
                    );
                }
                let voice = self
                    .voices
                    .iter()
                    .find(|v| v["pin"]["id"] == previous)
                    .or(self.voices.first())
                    .cloned()
                    .unwrap_or_default();
                self.select(voice);
                self.adding = self.voices.is_empty();
            }
            "enroll" | "approve" => {
                self.select(r["voice"].clone());
                self.voices
                    .retain(|v| v["pin"]["id"] != self.selected["pin"]["id"]);
                self.voices.push(self.selected.clone());
                self.note = "Permission saved. Share only the current ID and revision.".into();
            }
            "revoke" => {
                self.voices
                    .retain(|v| v["pin"]["id"] != self.selected["pin"]["id"]);
                self.select(self.voices.first().cloned().unwrap_or_default());
                self.adding = self.voices.is_empty();
                self.note = "Revoked. Your source recording and previous takes remain.".into();
            }
            "speak" => {
                self.take = text(&r["take"]).into();
                self.index = 0;
                self.measurements = r["receipt"]["measurements"].clone();
                self.note =
                    "Synthetic take saved privately. Check the words, voice and delivery.".into();
            }
            _ => {}
        }
    }
    fn permissions(&mut self, ui: &mut Ui) {
        ui.heading("Permission for this project");
        ui.horizontal_wrapped(|ui| {
            for (n, name) in ["Audition", "Game preview", "Video preview"]
                .iter()
                .enumerate()
            {
                if ui.selectable_value(&mut self.purpose, n, *name).changed() {
                    self.consent = false;
                }
            }
        });
        if ui
            .checkbox(&mut self.agent, "Also allow trusted agents for this use")
            .changed()
        {
            self.consent = false;
        }
        ui.checkbox(&mut self.consent,"I have permission for this private use, including any selected agent and transcript access.");
    }
    fn enroll(&mut self, ui: &mut Ui) {
        ui.heading("Add a reference");
        ui.label("Choose 5–15 seconds of one authorized speaker. Use a clean, dry, 16-bit PCM WAV outside projects and shared folders.");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Choose WAV…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("PCM WAV", &["wav"])
                    .pick_file()
            {
                self.inspect(path);
            }
            if self.quality.is_object() {
                let q = &self.quality;
                ui.label(format!(
                    "PCM16  ·  {} Hz  ·  {} channel(s)  ·  {} ms",
                    q["sample_rate"], q["channels"], q["duration_ms"]
                ));
                if ui.button("Play recording").clicked() {
                    self.command = Some(json!({"play":{"wav":self.source}}));
                }
            }
        });
        if self.quality.is_object() {
            let q = &self.quality;
            ui.label(format!(
                "Near-clipped samples {}   ·   Quiet windows {} dBFS",
                q["near_clip_samples"], q["quiet_dbfs"]
            ));
            if q["noise_warning"] == true || q["near_clip_samples"] != 0 {
                ui.colored_label(theme::LOOK,"Possible background noise, continuous speech or clipping. Listen before saving.");
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Display name");
            ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(40));
            if ui.radio_value(&mut self.own, true, "My voice").changed()
                | ui.radio_value(&mut self.own, false, "Authorized speaker")
                    .changed()
            {
                self.consent = false;
            }
        });
        if ui
            .checkbox(
                &mut self.supplied,
                "The speaker supplied an exact transcript (optional, private)",
            )
            .changed()
        {
            self.consent = false;
        }
        if self.supplied
            && ui
                .add(
                    egui::TextEdit::multiline(&mut self.transcript)
                        .desired_rows(2)
                        .char_limit(600),
                )
                .changed()
        {
            self.consent = false;
        }
        self.permissions(ui);
        if ui
            .add_enabled(
                self.consent
                    && self.quality.is_object()
                    && !self.name.is_empty()
                    && (!self.supplied || !self.transcript.is_empty()),
                theme::primary_button("Save reference"),
            )
            .clicked()
        {
            self.command = Some(
                json!({"action":"enroll","name":self.name,"wav":self.source,"reviewed":self.quality["reviewed"],
                "permission":if self.own{"self_voice"}else{"speaker_authorized"},"confirm_private_local_use":self.consent,
                "purpose":USES[self.purpose],"allow_agent":self.agent,"exact_transcript":self.supplied.then_some(&self.transcript)}),
            );
        }
    }
    fn direct(&mut self, ui: &mut Ui) {
        let pin = self.selected["pin"].clone();
        ui.horizontal_wrapped(|ui| {
            ui.heading(text(&self.selected["name"]));
            ui.monospace(format!(
                "{}  ·  revision {}",
                text(&pin["id"]),
                pin["revision"]
            ));
        });
        if pin["revision"].is_number() {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Play reference").clicked() {
                    self.command = Some(json!({"play":{"pin":pin}}));
                }
                ui.label(format!(
                    "Here {}   ·   Agents {}   ·   Total grants {}",
                    self.selected["uses"],
                    self.selected["agent_uses"],
                    self.selected["grant_count"]
                ));
            });
            self.permissions(ui);
            if ui.add_enabled(self.consent,egui::Button::new("Update this grant")).on_hover_text("Replace this project's selected grant and advance the revision everywhere. Other grants stay in place.").clicked(){
                self.command=Some(json!({"action":"approve","pin":pin,"confirm_private_local_use":true,"purpose":USES[self.purpose],"allow_agent":self.agent}));
            }
            ui.separator();
            ui.heading("Direct a private take");
            ui.label("Neutral sends only the words. Restrained asks for quiet confidence. Triumphant opens up on the last word.");
            if self.lines.is_empty() {
                self.lines.push(Default::default());
            }
            let mut remove = None;
            for (n, (line, cue)) in self.lines.iter_mut().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(line)
                            .hint_text("Spoken English")
                            .char_limit(240)
                            .desired_width(390.),
                    );
                    egui::ComboBox::from_id_salt(("direction", n))
                        .selected_text(CUES[*cue])
                        .show_ui(ui, |ui| {
                            for (i, label) in CUES.iter().enumerate() {
                                ui.selectable_value(cue, i, *label);
                            }
                        });
                    if ui.button("Remove line").clicked() {
                        remove = Some(n);
                    }
                });
            }
            if let Some(n) = remove {
                self.lines.remove(n);
            }
            if self.selected["transcript_available"] == true {
                ui.checkbox(
                    &mut self.assisted,
                    "Use the speaker's exact transcript for this take",
                );
            }
            ui.horizontal_wrapped(|ui|{
                if ui.add_enabled(self.lines.len()<6,egui::Button::new("Add line")).clicked(){self.lines.push(Default::default());}
                let size:usize=self.lines.iter().map(|l|l.0.len()).sum();
                ui.label(format!("{size} / 480"));
                let approved=self.selected["uses"].as_array().is_some_and(|v|v.contains(&json!(USES[self.purpose])));
                if ui.add_enabled(approved&&size<=480&&size>0,theme::primary_button("Generate take")).clicked(){
                    let lines=self.lines.iter().map(|(text,i)|json!({"text":text,"direction":CUES[*i]})).collect::<Vec<_>>();
                    self.command=Some(json!({"action":"speak","pin":pin,"lines":lines,"purpose":USES[self.purpose],"transcript_assisted":self.assisted}));
                }
                if !approved{ui.label("Approve this use first.");}
            });
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(
                &mut self.confirm_removal,
                "Disable this ID everywhere and delete its private copy. Earlier takes remain.",
            );
            if ui
                .add_enabled(self.confirm_removal, egui::Button::new("Revoke and remove"))
                .clicked()
            {
                self.command = Some(json!({"action":"revoke","id":pin["id"]}));
            }
        });
    }
    fn draw(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Back to sounds").clicked() {
                self.open = false;
            }
            if ui.button("Refresh library").clicked() {
                self.command = Some(json!({"action":"list"}));
            }
            if ui.selectable_label(self.adding, "New reference").clicked() {
                self.select(Value::Null);
                self.adding = true;
            }
            let mut next = None;
            for (i, v) in self.voices.iter().enumerate() {
                ui.push_id(i, |ui| {
                    if ui
                        .selectable_label(self.selected == *v, text(&v["name"]))
                        .clicked()
                    {
                        next = Some(v.clone());
                    }
                });
            }
            if let Some(v) = next {
                self.select(v);
            }
        });
        ui.separator();
        if self.adding {
            self.enroll(ui);
        } else if self.selected.is_object() {
            self.direct(ui);
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label("Private take");
            ui.add(
                egui::TextEdit::singleline(&mut self.take)
                    .hint_text("Paste a take ID")
                    .desired_width(335.)
                    .char_limit(42),
            );
            ui.add(
                egui::DragValue::new(&mut self.index)
                    .range(0..=5)
                    .prefix("Index "),
            );
            if ui
                .add_enabled(!self.take.is_empty(), egui::Button::new("Play take"))
                .clicked()
            {
                self.command = Some(json!({"play":{"take":self.take,"index":self.index}}));
            }
        });
        if self.measurements.is_object() {
            ui.collapsing("Last generation measurements", |ui| {
                ui.monospace(self.measurements.to_string());
            });
        }
    }
}

impl StudioApp {
    pub(crate) fn reference_panel(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.heading("Reference voice");
            if ui.button("Stop audio").clicked() {
                self.stop();
            }
            if let Some(progress) = &self.reference.progress {
                ui.spinner();
                ui.label(progress.label());
                if ui.button("Cancel generation").clicked() {
                    progress.cancel();
                }
            }
        });
        ui.label(format!("Project  ·  {}", self.project.display()));
        ui.label("Keep recordings and takes private. Nothing on this screen is added to project history.");
        if !self.reference.note.is_empty() {
            ui.strong(&self.reference.note);
        }
        ui.add_enabled_ui(!self.storage_busy(), |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.reference.draw(ui));
        });
        if !self.reference.open {
            self.stop();
            self.reference = Panel::default();
        } else if let Some(req) = self.reference.command.take() {
            self.reference_command(req);
        }
    }
    pub(crate) fn reference_command(&mut self, req: Value) {
        self.stop();
        if let Some(source) = req.get("play").cloned() {
            self.submit(
                "Reading audio…",
                move |root| reference::audition(root, &source),
                move |app, reply| match reply {
                    Ok((rate, samples, info)) => {
                        if req["inspect"] == true {
                            app.reference.quality = info;
                            app.reference.note =
                                "Ready to review. Listen for clipping and background sound.".into();
                        } else {
                            if info.is_object() && info != app.reference.quality {
                                app.reference.quality = Value::Null;
                                app.reference.consent = false;
                                app.reference.note = "Recording changed. Choose it again.".into();
                                return;
                            }
                            app.designer.play(samples, rate as usize);
                            app.reference.note = app.designer.note.clone();
                        }
                    }
                    Err(e) => app.reference.reply("play", e),
                },
            );
            return;
        }
        let action = text(&req["action"]).to_owned();
        let progress = (action == "speak").then(reference::Progress::default);
        self.reference.progress = progress.clone();
        if !self.submit(
            "Reference voice…",
            move |root| {
                if let Some(p) = progress {
                    reference::execute(root, req.to_string().as_bytes(), Some(&p))
                } else {
                    reference::local(root, &req)
                }
            },
            move |app, reply| app.reference.reply(&action, reply),
        ) {
            self.reference.progress = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppMenu, settings::Settings};
    use egui_kittest::{Harness, kittest::Queryable};
    use std::time::{Duration, Instant};

    fn click(h: &mut Harness<'_, StudioApp>, name: &str) {
        h.get_by_label(name).click();
        h.run_steps(3);
        let start = Instant::now();
        while h.state().storage_busy() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
            h.run_steps(1);
        }
        h.run_steps(3);
    }
    #[test]
    fn scope_change_clears_consent_and_private_fields() {
        let mut p = Panel {
            consent: true,
            agent: true,
            supplied: true,
            confirm_removal: true,
            transcript: "private".into(),
            ..Default::default()
        };
        p.select(json!({"name":"Other"}));
        assert!(
            !p.consent && !p.agent && !p.supplied && !p.confirm_removal && p.transcript.is_empty()
        );
        p.reply("speak", json!({"ok":false,"errors":[{"code":"conflict"}]}));
        assert!(p.note.contains("conflict"));
        assert!(p.take.is_empty());
    }

    #[test]
    #[ignore = "requires a disposable private home and tone from offline-reference-demo.py --studio"]
    fn local_consent_lifecycle() {
        let dir = PathBuf::from(std::env::var_os("ECHO_TEST_PROJECT").unwrap());
        assert!(dir.is_absolute() && dir.join("test-only").is_file());
        let source = dir.parent().unwrap().join("secret-test-tone.wav");
        let app = StudioApp::new(
            Settings {
                project_folder: Some(dir),
                check_for_updates: false,
                ..Default::default()
            },
            AppMenu::none(),
        );
        let mut h = Harness::builder()
            .with_size(egui::vec2(1200., 950.))
            .with_step_dt(1. / 60.)
            .with_context_setup(theme::apply_brand)
            .build_eframe(|_| app);
        click(&mut h, "Reference voice");
        assert!(h.state().reference.adding, "{}", h.state().reference.note);
        h.state_mut().reference.inspect(source);
        h.run_steps(3);
        click(&mut h, "Stop audio");
        assert_eq!(h.state().reference.quality["duration_ms"], 6000);
        assert_eq!(h.state().reference.quality["near_clip_samples"], 0);
        assert_eq!(h.state().reference.quality["noise_warning"], true);
        h.state_mut().reference.name = "Local fixture".into();
        click(&mut h, "My voice");
        click(&mut h, "Also allow trusted agents for this use");
        let consent = "I have permission for this private use, including any selected agent and transcript access.";
        click(&mut h, consent);
        click(&mut h, "Save reference");
        assert_eq!(
            h.state().reference.selected["pin"]["revision"],
            1,
            "{}",
            h.state().reference.note
        );
        click(&mut h, "Game preview");
        click(&mut h, consent);
        click(&mut h, "Update this grant");
        assert_eq!(h.state().reference.selected["pin"]["revision"], 2);
        assert_eq!(
            h.state().reference.selected["agent_uses"],
            json!(["audition"])
        );
        click(&mut h, "Add line");
        for line in &mut h.state_mut().reference.lines {
            line.0 = "Hello there.".into();
        }
        click(&mut h, "Generate take");
        assert!(
            h.state().reference.note.contains("provider_missing"),
            "{}",
            h.state().reference.note
        );
        assert_eq!(h.state().reference.lines.len(), 2);
        click(
            &mut h,
            "Disable this ID everywhere and delete its private copy. Earlier takes remain.",
        );
        click(&mut h, "Revoke and remove");
        assert!(h.state().reference.voices.is_empty());
        click(&mut h, "Back to sounds");
        assert!(!h.state().reference.open);
    }
}
