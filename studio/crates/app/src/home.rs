//! Home: the person's sounds and songs as cards, and the gallery to start
//! from. Every change is a named command (`duck_echo_tools::commands`),
//! the same ones an AI assistant uses, so each is one step of the shared
//! Undo history.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use duck_echo_live::Sound;
use duck_echo_tools::commands;
use duck_echo_tools::history::Who;
use duck_echo_tools::project::{HistoryList, Project};
use duck_echo_tools::root::Root;
use duck_echo_tools::{instruments, presets};
use eframe::egui::{self, Color32, RichText, Sense};
use serde_json::{Value, json};

use crate::app::StudioApp;
use crate::library::{self, CATEGORIES, GalleryItem, Kind, MyFile, Shelf};
use crate::storage::Intent;
use crate::theme;

/// How often Home looks at the project folder again, to show files an AI
/// assistant (or another program) made or changed.
const RESCAN: Duration = Duration::from_secs(1);

/// The width of a card.
const CARD_WIDTH: f32 = 186.0;

// Drawing a card needs its display data, not a copy of the whole song
// or sound on every frame.
struct Card {
    rel: String,
    name: String,
    kind: Kind,
    thumb: Option<library::Thumb>,
}

type Scan = Result<(HistoryList, Vec<MyFile>), duck_echo_tools::ToolError>;

fn scan(root: &Root) -> Scan {
    // A game's History can live outside the folder containing its files.
    let project = Project::new(root);
    let list = project.history_list(1)?;
    let _reader = project.read_lock()?;
    Ok((list, library::scan(root.dir())))
}

fn command(root: &Root, name: &str, args: Value) -> Result<Value, String> {
    commands::parse(name, &args, "")
        .and_then(|command| commands::run(&Project::new(root), command, Who::Person, None, ""))
        .map_err(|e| {
            e.into_report().errors.first().map_or_else(
                || "That did not work.".to_string(),
                |i| sentence(&i.message),
            )
        })
}

// Only small command arguments cross to the worker. Looking for a free
// name can involve many disk probes, so it belongs with the edit itself.
enum Action {
    New(Kind),
    Copy { source: String, name: String },
    Duplicate(String),
    Delete(String),
    Rename { rel: String, name: String },
    CheckAll,
    Mix(PathBuf),
}

impl Action {
    fn run(
        &self,
        root: &Root,
        folder: &str,
        revision: &mut Option<String>,
    ) -> Result<String, String> {
        let mut edit = |name: &str, args| {
            let result = command(root, name, args)?;
            *revision = result["revision"].as_str().map(str::to_owned);
            Ok::<(), String>(())
        };
        match self {
            Self::New(kind) => {
                let (op, stem) = match kind {
                    Kind::Sound => ("file_new_sound", "new sound"),
                    Kind::Song => ("file_new_song", "new song"),
                };
                let rel = library::free_name(root.dir(), folder, stem, "toml");
                edit(op, json!({ "file": rel }))?;
                Ok(format!(
                    "Made {}. Rename it with ... on its card.",
                    stem_of(&rel)
                ))
            }
            Self::Copy { source, name } => {
                let rel = library::free_name(root.dir(), folder, name, "toml");
                edit("file_copy_from", json!({ "from": source, "to": rel }))?;
                Ok(format!(
                    "Made a copy of {name}: {} is under My sounds and songs.",
                    stem_of(&rel)
                ))
            }
            Self::Duplicate(rel) => {
                let stem = format!("{} copy", stem_of(rel));
                let to = library::free_name(
                    root.dir(),
                    library::folder_of(rel),
                    &stem,
                    library::extension_of(rel),
                );
                edit("file_duplicate", json!({ "file": rel, "to": to }))?;
                Ok(format!("Made {}.", stem_of(&to)))
            }
            Self::Delete(rel) => {
                edit("file_delete", json!({ "file": rel }))?;
                Ok(format!(
                    "Deleted {}. Undo (Ctrl+Z) brings it back.",
                    stem_of(rel)
                ))
            }
            Self::Rename { rel, name } => {
                let name = name.trim();
                if name.is_empty() {
                    return Err("A name needs at least one letter.".into());
                }
                if name.contains(['/', '\\', ':']) || name.starts_with('.') {
                    return Err(
                        "A name cannot hold / \\ or :, or start with a dot. Letters, numbers, spaces, - \
                         and _ are fine."
                            .into(),
                    );
                }
                let folder = library::folder_of(rel);
                let file = format!("{name}.{}", library::extension_of(rel));
                let to = if folder.is_empty() {
                    file
                } else {
                    format!("{folder}/{file}")
                };
                if to != *rel {
                    edit("file_rename", json!({ "file": rel, "to": to }))?;
                    Ok(format!("Renamed {} to {name}.", stem_of(rel)))
                } else {
                    Ok("The name is unchanged.".into())
                }
            }
            Self::CheckAll => {
                let answer = command(
                    root,
                    "set_check",
                    json!({ "set": ".", "out": "checks/all" }),
                )?;
                Ok(format!(
                    "{} The table, the contact sheet and the loudness report are in checks/all.",
                    sentence(answer["summary"].as_str().unwrap_or_default())
                ))
            }
            Self::Mix(path) => {
                let rel = if path.is_absolute() {
                    path.canonicalize()
                        .ok()
                        .and_then(|p| p.strip_prefix(root.dir()).ok().map(|rel| rel.to_owned()))
                        .ok_or_else(|| {
                            format!(
                                "Put the cue list and its sounds in your Duck Echo folder ({}) first.",
                                root.dir().display()
                            )
                        })?
                } else {
                    path.clone()
                };
                let answer = command(
                    root,
                    "mix_check",
                    json!({ "cues": rel.to_string_lossy().replace('\\', "/") }),
                )?;
                Ok(format!(
                    "{} Listen to {}; its picture is {}.",
                    sentence(answer["summary"].as_str().unwrap_or_default()),
                    answer["mix_wav"].as_str().unwrap_or_default(),
                    answer["picture_png"].as_str().unwrap_or_default(),
                ))
            }
        }
    }
}

impl StudioApp {
    /// Say something in the status line.
    pub fn say(&mut self, text: String) {
        self.note = Some(text);
        self.note_is_problem = false;
    }

    /// Say a problem in the status line (in the colour for problems).
    pub fn warn(&mut self, text: String) {
        self.note = Some(text);
        self.note_is_problem = true;
    }

    pub(crate) fn block_project(&mut self, why: String) {
        self.project_problem = Some(why);
        self.undo_title = None;
        self.redo_title = None;
    }

    /// Refresh synchronously for callers outside the frame loop.
    pub fn rescan(&mut self) {
        if let Some(root) = &self.root {
            self.show_scan(scan(root), false);
        }
    }

    /// Polls are expendable. A long wait should never queue a second scan.
    pub(crate) fn scan_async(&mut self) {
        if self.root.is_some() && !self.storage.running() {
            self.submit("Reading project...", scan, |app, result| {
                app.show_scan(result, true)
            });
        }
    }

    fn show_scan(&mut self, result: Scan, background: bool) {
        self.last_scan = Some(Instant::now());
        let (list, files) = match result {
            Ok(result) => result,
            Err(why) => {
                self.block_project(why.to_string());
                return;
            }
        };
        self.project_problem = None;
        self.undo_title = list.steps.first().map(|s| s.title.clone());
        self.redo_title = list.undone.first().map(|s| s.title.clone());
        self.files = files;
        if let Some(file) = self.file_to_open.take() {
            let song = self
                .files
                .iter()
                .any(|f| f.rel == file && f.kind == Kind::Song);
            match (background, song) {
                (true, true) => self.open_song_async(&file),
                (true, false) => self.open_sound_async(&file),
                (false, true) => self.open_song(&file),
                (false, false) => self.open_sound(&file),
            }
        }
        if self.game.is_some() {
            // A Duck Forge game: only its recipes, in art/ (its other
            // .json files are the game's own: scenes, sheets, tunes).
            self.files.retain(|f| f.rel.starts_with("art/"));
        }
        self.thumbs.keep_only(&self.files);
    }

    /// Run a command synchronously and refresh the project.
    pub fn run_command(&mut self, name: &str, args: Value) -> Option<Value> {
        let Some(root) = &self.root else {
            self.note = self.project_problem.clone();
            self.note_is_problem = true;
            return None;
        };
        let answer = match command(root, name, args) {
            Ok(answer) => Some(answer),
            Err(why) => {
                self.warn(why);
                None
            }
        };
        self.rescan();
        answer
    }

    fn finish_action(&mut self, action: Action, result: Result<String, String>) -> bool {
        match result {
            Ok(message) => {
                match action {
                    Action::Rename { .. } => self.rename = None,
                    Action::Delete(rel)
                        if self.playing.as_deref() == Some(&format!("my:{rel}")) =>
                    {
                        self.stop()
                    }
                    _ => {}
                }
                self.say(message);
                true
            }
            Err(why) => {
                self.storage.intent = None;
                self.warn(why);
                false
            }
        }
    }

    fn run_now(&mut self, action: Action) -> bool {
        let Some(root) = &self.root else {
            self.warn("Your sounds folder cannot be read.".into());
            return false;
        };
        let result = action.run(root, self.sounds_folder(), &mut None);
        let ok = self.finish_action(action, result);
        self.rescan();
        ok
    }

    // Keep the card the person clicked tied to its displayed file. Two
    // pending opens could replace an editor after typing has started.
    fn ready_for_action(&mut self) -> bool {
        if self.storage_busy() {
            self.warn("The project is busy. Try again when the current action finishes.".into());
            return false;
        }
        true
    }

    fn open_card(&mut self, file: &Card) {
        if self.ready_for_action() {
            match file.kind {
                Kind::Sound => self.open_sound_async(&file.rel),
                Kind::Song => self.open_song_async(&file.rel),
            }
        }
    }

    fn run_async(&mut self, action: Action) {
        if !self.ready_for_action() {
            return;
        }
        let folder = self.sounds_folder().to_owned();
        let label = match action {
            Action::Mix(_) | Action::CheckAll => "Checking sounds...",
            _ => "Saving project...",
        };
        self.submit(
            label,
            move |root| {
                let mut revision = None;
                let answer = action.run(root, &folder, &mut revision);
                (action, answer, revision)
            },
            |app, (action, answer, revision)| {
                let edit = !matches!(action, Action::Mix(_) | Action::CheckAll);
                if app.finish_action(action, answer) && edit {
                    app.bind_pending_undo(revision);
                }
                // A pending Undo or Redo refreshes the list after its own
                // commit. Don't make it wait for a redundant scan.
                app.last_scan = None;
                if app.storage.intent.is_none() {
                    app.scan_async();
                }
            },
        );
    }

    /// Check every sound and song of the project together.
    pub fn check_all_sounds(&mut self) {
        self.run_now(Action::CheckAll);
    }

    /// Choose a cue list with the system's Open window and check its mix.
    fn choose_and_check_mix(&mut self) {
        let Some(root) = &self.root else {
            return;
        };
        let chosen = rfd::FileDialog::new()
            .set_title("Check a mix from a cue list")
            .add_filter("Cue list", &["json"])
            .set_directory(root.dir())
            .pick_file();
        let Some(path) = chosen else {
            return;
        };
        self.run_async(Action::Mix(path));
    }

    /// Check a cue list and write the mix, its picture and its report.
    pub fn check_mix(&mut self, rel: &str) {
        self.run_now(Action::Mix(rel.into()));
    }

    /// Make a new sound or song, with a free name.
    pub fn new_file(&mut self, kind: Kind) {
        self.run_now(Action::New(kind));
    }

    /// Copy a gallery item to a project file.
    pub fn make_copy(&mut self, source: &str, name: &str) {
        self.run_now(Action::Copy {
            source: source.into(),
            name: name.into(),
        });
    }

    /// Duplicate one of the person's files.
    pub fn duplicate(&mut self, rel: &str) {
        self.run_now(Action::Duplicate(rel.into()));
    }

    /// Move a file to the recycle bin.
    pub fn delete(&mut self, rel: &str) {
        self.run_now(Action::Delete(rel.into()));
    }

    /// Rename a file and its internal name.
    pub fn rename_to(&mut self, rel: &str, new_name: &str) -> bool {
        self.run_now(Action::Rename {
            rel: rel.into(),
            name: new_name.into(),
        })
    }

    /// Undo the newest step, whoever made it.
    pub fn undo(&mut self) {
        self.request(Intent::Undo(None));
    }

    /// Redo the step undone last.
    pub fn redo(&mut self) {
        self.request(Intent::Redo);
    }

    /// Play a gallery item (`preset:coin`, `instrument:piano`,
    /// `example:four_bars`) or one of the person's files (`my:coin.toml`).
    pub fn play(&mut self, key: &str) {
        self.loading_song = None;
        let result = self.start_playing(key);
        match result {
            Ok(()) => {
                self.playing = Some(key.to_string());
                self.note = None;
            }
            Err(why) => {
                self.playing = None;
                self.warn(why);
            }
        }
    }

    // Reading a song can also read every custom instrument it references.
    // Stop or another Play cancels the delayed start.
    fn play_card(&mut self, file: &Card, key: &str) {
        if file.kind == Kind::Sound {
            self.play(key);
            return;
        }
        if !self.ready_for_action() {
            return;
        }
        let rel = file.rel.clone();
        let name = key.to_owned();
        if self.submit(
            "Loading song…",
            move |root| {
                let _reader = Project::new(root).read_lock().map_err(|e| e.to_string())?;
                let path = root.read("file", &rel).map_err(|e| e.to_string())?;
                let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
                library::load_song(root, library::folder_of(&rel), &text)
            },
            move |app, result| {
                if app.loading_song.take().as_ref() != Some(&name) || app.storage.finishing() {
                    return;
                }
                match result
                    .and_then(|(song, arrangement)| app.speakers.play_song(song, arrangement))
                {
                    Ok(()) => {
                        app.playing = Some(name);
                        app.note = None;
                    }
                    Err(why) => app.warn(why),
                }
            },
        ) {
            self.loading_song = Some(key.to_owned());
        }
    }

    fn start_playing(&mut self, key: &str) -> Result<(), String> {
        let report = |e: duck_echo_tools::ToolError| sentence(&e.into_report().to_string());
        if let Some(name) = key.strip_prefix("preset:") {
            let recipe = presets::get(name)
                .and_then(presets::load)
                .map_err(report)?
                .recipe;
            return self.play_recipe(key, &recipe);
        }
        if let Some(name) = key.strip_prefix("instrument:") {
            let recipe = instruments::get(name)
                .and_then(instruments::load)
                .map_err(report)?
                .recipe;
            return self.play_recipe(key, &recipe);
        }
        let root = self
            .root
            .as_ref()
            .ok_or("The project folder cannot be read.")?;
        if let Some(name) = key.strip_prefix("example:") {
            let example = duck_echo_tools::examples::get(name).map_err(report)?;
            let (song, arrangement) = library::load_song(root, "", example.source)?;
            return self.speakers.play_song(song, arrangement);
        }
        let rel = key.strip_prefix("my:").ok_or("Nothing to play.")?;
        let file = self
            .files
            .iter()
            .find(|f| f.rel == rel)
            .cloned()
            .ok_or("That file is gone.")?;
        match file.kind {
            Kind::Song => {
                let (song, arrangement) =
                    library::load_song(root, library::folder_of(rel), &file.text)?;
                self.speakers.play_song(song, arrangement)
            }
            Kind::Sound => {
                let format = duck_echo_core::Format::from_path(std::path::Path::new(rel));
                let recipe = duck_echo_core::load_str(&file.text, format)
                    .map_err(|r| sentence(&r.to_string()))?
                    .recipe;
                let sound = Sound::from_recipe(&recipe).map_err(|r| sentence(&r.to_string()))?;
                self.speakers.play(sound, false)
            }
        }
    }

    fn play_recipe(&mut self, key: &str, recipe: &duck_echo_core::Recipe) -> Result<(), String> {
        let mastering = match self.masterings.get(key) {
            Some(m) => *m,
            None => {
                let (_, m) = duck_echo_synth::render_mastered(recipe)
                    .map_err(|report| sentence(&report.to_string()))?;
                self.masterings.insert(key.to_string(), m);
                m
            }
        };
        let sound = Sound::from_recipe_mastered(recipe, &mastering)
            .map_err(|r| sentence(&r.to_string()))?;
        self.speakers.play(sound, false)
    }

    /// Ctrl+Z and Ctrl+Y (or Ctrl+Shift+Z). On Home they wait while the
    /// search box is typed in (it has its own Undo). In the sound editor
    /// they always undo a step of the shared history, even while the text
    /// is typed in, so the text box's own Undo never disagrees with it.
    pub(crate) fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() && self.editor.is_none() {
            return;
        }
        let undo = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Z);
        let redo = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Y);
        let redo_too = egui::KeyboardShortcut::new(
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            egui::Key::Z,
        );
        // The longer shortcut first, so Ctrl+Shift+Z is not taken as Ctrl+Z.
        if ctx.input_mut(|i| i.consume_shortcut(&redo_too) || i.consume_shortcut(&redo)) {
            self.redo();
        } else if ctx.input_mut(|i| i.consume_shortcut(&undo)) {
            self.undo();
        }
    }

    /// Undo and Redo, for the top bar.
    pub(crate) fn undo_buttons(&mut self, ui: &mut egui::Ui) {
        let undo = ui
            .add_enabled(self.undo_title.is_some(), egui::Button::new("Undo"))
            .on_hover_text(match &self.undo_title {
                Some(t) => format!("Undo: {t} (Ctrl+Z)"),
                None => "Nothing to undo".into(),
            })
            .on_disabled_hover_text("Nothing to undo");
        let redo = ui
            .add_enabled(self.redo_title.is_some(), egui::Button::new("Redo"))
            .on_hover_text(match &self.redo_title {
                Some(t) => format!("Redo: {t} (Ctrl+Y)"),
                None => "Nothing to redo".into(),
            })
            .on_disabled_hover_text("Nothing to redo");
        if undo.clicked() {
            self.undo();
        }
        if redo.clicked() {
            self.redo();
        }
    }

    /// Home, in the middle of the window.
    pub(crate) fn home(&mut self, ui: &mut egui::Ui) {
        self.thumbs.poll();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.add(theme::primary_button("New sound")).clicked() {
                        self.run_async(Action::New(Kind::Sound));
                    }
                    if ui.add(theme::primary_button("New song")).clicked() {
                        self.run_async(Action::New(Kind::Song));
                    }
                    if self.game.is_none()
                        && ui
                            .add_enabled(!self.storage_busy(), egui::Button::new("Voice Designer"))
                            .clicked()
                    {
                        self.stop();
                        self.designer.open = true;
                        self.read_voice();
                    }
                    if self.game.is_none()
                        && ui
                            .add_enabled(!self.storage_busy(), egui::Button::new("Reference voice"))
                            .clicked()
                    {
                        self.stop();
                        self.reference.open = true;
                        self.reference_command(serde_json::json!({"action":"list"}));
                    }
                    let mut check_sounds = false;
                    let mut check_mix = false;
                    ui.menu_button("Check", |ui| {
                        if ui
                            .button("Check all my sounds")
                            .on_hover_text(
                                "Render every sound and song side by side: a table, a picture \
                                 of each, and their loudness against the targets of their tags.",
                            )
                            .clicked()
                        {
                            check_sounds = true;
                            ui.close();
                        }
                        if ui
                            .button("Check a mix from a cue list...")
                            .on_hover_text(
                                "Choose Duck Forge's log.json (or a list of cues in seconds) in \
                                 your Duck Echo folder: hear the mix, and see where it is too \
                                 loud and which sounds are buried.",
                            )
                            .clicked()
                        {
                            check_mix = true;
                            ui.close();
                        }
                    });
                    if check_sounds {
                        self.run_async(Action::CheckAll);
                    }
                    if check_mix {
                        self.choose_and_check_mix();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut self.search)
                                .hint_text("name, sound or word")
                                .desired_width(200.0),
                        );
                        let label = ui.label("Search:");
                        edit.labelled_by(label.id);
                    });
                });
                ui.add_space(8.0);
                self.my_files(ui);
                ui.add_space(14.0);
                self.gallery(ui);
            });
        if self.rename.is_some() {
            self.rename_dialog(ui.ctx());
        } else if self.last_scan.is_none_or(|t| t.elapsed() >= RESCAN) {
            // Prioritize clicks from this frame over periodic refreshes.
            self.scan_async();
        }
    }

    fn my_files(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new("My sounds and songs")
                .strong()
                .size(17.0)
                .color(theme::NIGHT_INDIGO_TEXT),
        );
        let shown: Vec<Card> = self
            .files
            .iter()
            .filter(|f| library::matches(&self.search, &[&f.name, &f.rel]))
            .map(|file| Card {
                rel: file.rel.clone(),
                name: file.name.clone(),
                kind: file.kind,
                thumb: self.thumbs.get(&self.project, file).cloned(),
            })
            .collect();
        if self.last_scan.is_none() && self.storage.running() && self.files.is_empty() {
            ui.label("Looking for sounds and songs...");
            return;
        }
        if self.files.is_empty() {
            ui.label(
                RichText::new(
                    "Nothing here yet. Press Make a copy on a sound below, or New sound. Your \
                     sounds are saved in your Duck Echo folder.",
                )
                .weak(),
            );
            return;
        }
        if shown.is_empty() {
            ui.label(RichText::new("None of your sounds or songs match the search.").weak());
            return;
        }
        for row in shown.chunks(cards_per_row(ui)) {
            ui.horizontal_top(|ui| {
                for file in row {
                    self.my_card(ui, file);
                }
            });
        }
    }

    fn my_card(&mut self, ui: &mut egui::Ui, file: &Card) {
        let key = format!("my:{}", file.rel);
        let playing = self.playing.as_deref() == Some(key.as_str())
            || self.loading_song.as_deref() == Some(key.as_str());
        // The whole card is clickable; its buttons, drawn on top, keep
        // their own clicks.
        let card = ui
            .scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
                // Words on the card are not selectable, so a click on the
                // name opens the card rather than selecting the name.
                ui.style_mut().interaction.selectable_labels = false;
                self.my_card_inside(ui, file, &key, playing)
            })
            .response;
        let card = card.on_hover_cursor(egui::CursorIcon::PointingHand);
        let card = match file.kind {
            Kind::Sound => card.on_hover_text("Click to open it"),
            Kind::Song => card.on_hover_text("Click to open it in the song timeline"),
        };
        if card.clicked() {
            self.open_card(file);
        }
    }

    fn my_card_inside(&mut self, ui: &mut egui::Ui, file: &Card, key: &str, playing: bool) {
        let thumb = file.thumb.as_ref();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(CARD_WIDTH);
            ui.push_id(&file.rel, |ui| {
                ui.vertical(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(CARD_WIDTH, 38.0), Sense::hover());
                    draw_levels(ui, rect, thumb.map(|t| t.levels.as_slice()));
                    ui.label(RichText::new(&file.name).strong());
                    match thumb {
                        Some(t) if t.problem.is_some() => {
                            ui.label(
                                RichText::new(t.problem.clone().unwrap_or_default())
                                    .small()
                                    .color(theme::LOOK),
                            );
                        }
                        Some(t) => {
                            let what = match file.kind {
                                Kind::Sound => "sound",
                                Kind::Song => "song",
                            };
                            ui.label(RichText::new(format!("{what}, {}", t.length)).weak());
                        }
                        None => {
                            ui.label(RichText::new("measuring...").weak());
                        }
                    }
                    ui.horizontal(|ui| {
                        if playing {
                            if ui.button("Stop").clicked() {
                                self.stop();
                            }
                        } else if ui.button("Play").clicked() {
                            self.play_card(file, key);
                        }
                        ui.menu_button("...", |ui| {
                            if file.kind == Kind::Sound {
                                if ui.button("Open").clicked() {
                                    self.open_card(file);
                                    ui.close();
                                }
                                if ui.button("Export WAV...").clicked() {
                                    ui.close();
                                    self.export(&file.rel, true);
                                }
                                if ui.button("Export WAV to my Duck Echo folder").clicked() {
                                    ui.close();
                                    self.export(&file.rel, false);
                                }
                            }
                            if ui.button("Rename...").clicked() {
                                if self.ready_for_action() {
                                    self.rename = Some((file.rel.clone(), file.name.clone()));
                                }
                                ui.close();
                            }
                            if ui.button("Duplicate").clicked() {
                                self.run_async(Action::Duplicate(file.rel.clone()));
                                ui.close();
                            }
                            if ui.button("Delete").clicked() {
                                self.run_async(Action::Delete(file.rel.clone()));
                                ui.close();
                            }
                        });
                    });
                });
            });
        });
    }

    fn gallery(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new("Start from")
                .strong()
                .size(17.0)
                .color(theme::NIGHT_INDIGO_TEXT),
        );
        ui.horizontal(|ui| {
            for (shelf, title) in [
                (Shelf::Presets, "Presets"),
                (Shelf::Instruments, "Instruments"),
                (Shelf::Songs, "Example songs"),
            ] {
                if ui.selectable_label(self.shelf == shelf, title).clicked() {
                    self.shelf = shelf;
                }
            }
        });
        let searching = !self.search.trim().is_empty();
        if self.shelf == Shelf::Presets && !searching {
            ui.horizontal_wrapped(|ui| {
                for (category, title) in CATEGORIES {
                    if ui
                        .selectable_label(self.category == *category, *title)
                        .clicked()
                    {
                        self.category = category;
                    }
                }
            });
        }
        ui.add_space(4.0);
        let items: Vec<GalleryItem> = library::gallery(self.shelf)
            .into_iter()
            .filter(|item| {
                if searching {
                    let tags = item.tags.join(" ");
                    library::matches(
                        &self.search,
                        &[&item.name, &item.description, &item.category, &tags],
                    )
                } else {
                    self.shelf != Shelf::Presets || item.category == self.category
                }
            })
            .collect();
        if items.is_empty() {
            ui.label(RichText::new("Nothing here matches the search.").weak());
            return;
        }
        for row in items.chunks(cards_per_row(ui)) {
            ui.horizontal_top(|ui| {
                for item in row {
                    self.gallery_card(ui, item);
                }
            });
        }
    }

    fn gallery_card(&mut self, ui: &mut egui::Ui, item: &GalleryItem) {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(CARD_WIDTH);
            ui.push_id(&item.name, |ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&item.name).strong());
                    ui.add(
                        egui::Label::new(RichText::new(&item.description).small().weak()).wrap(),
                    );
                    let Some(source) = &item.source else {
                        ui.label(
                            RichText::new("Play its pieces: kick, snare, hat and clap.")
                                .small()
                                .weak(),
                        );
                        return;
                    };
                    let playing = self.playing.as_deref() == Some(source.as_str());
                    ui.horizontal(|ui| {
                        if playing {
                            if ui.button("Stop").clicked() {
                                self.stop();
                            }
                        } else if ui.button("Play").clicked() {
                            self.play(source);
                        }
                        if ui.button("Make a copy").clicked() {
                            self.run_async(Action::Copy {
                                source: source.clone(),
                                name: item.name.clone(),
                            });
                        }
                    });
                });
            });
        });
    }

    fn rename_dialog(&mut self, ctx: &egui::Context) {
        let Some((rel, mut name)) = self.rename.take() else {
            return;
        };
        let mut answer: Option<bool> = None;
        egui::Modal::new(egui::Id::unique("rename")).show(ctx, |ui| {
            if self.storage.running() {
                ui.disable();
            }
            ui.set_width(360.0);
            ui.heading(format!("Rename {}", stem_of(&rel)));
            ui.add_space(6.0);
            let label = ui.label("New name:");
            let edit = ui
                .add(egui::TextEdit::singleline(&mut name).desired_width(320.0))
                .labelled_by(label.id);
            if !edit.has_focus() && !edit.lost_focus() {
                edit.request_focus();
            }
            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                answer = Some(true);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(theme::primary_button("Rename")).clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
        match answer {
            Some(true) => {
                // Leave the window and typed name intact until confirmed.
                self.rename = Some((rel.clone(), name.clone()));
                self.run_async(Action::Rename { rel, name });
            }
            Some(false) => {}
            None => self.rename = Some((rel, name)),
        }
    }
}

/// How many cards fit side by side. (egui's wrapping rows do not wrap a
/// framed card, so the rows are made here.)
fn cards_per_row(ui: &egui::Ui) -> usize {
    let spacing = ui.spacing().item_spacing.x;
    // A card is its width, the frame's margin and stroke on both sides, and
    // the space between cards.
    let card = CARD_WIDTH + 2.0 * 8.0 + spacing;
    ((ui.available_width() + spacing) / card).floor().max(1.0) as usize
}

/// The file name of `rel`, without its folder or extension.
fn stem_of(rel: &str) -> String {
    let file = rel.rsplit_once('/').map_or(rel, |(_, f)| f);
    file.rsplit_once('.').map_or(file, |(s, _)| s).to_string()
}

/// A report's message as a sentence for the status line: its first line,
/// without "error[code]".
fn sentence(text: &str) -> String {
    let line = text.lines().next().unwrap_or("That did not work.");
    let line = line.split_once("] ").map_or(line, |(_, rest)| rest);
    let mut out: String = line.chars().take(200).collect();
    if let Some(first) = out.get(..1) {
        out = first.to_uppercase() + &out[1..];
    }
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

/// The card's picture: the level over time as bars, or a faint empty
/// strip while it is being measured.
fn draw_levels(ui: &egui::Ui, rect: egui::Rect, levels: Option<&[f32]>) {
    let painter = ui.painter_at(rect);
    let back = ui.visuals().extreme_bg_color;
    painter.rect_filled(rect, 3.0, back);
    let Some(levels) = levels.filter(|l| !l.is_empty()) else {
        return;
    };
    let gap = 1.0;
    let width = (rect.width() - gap * (levels.len() as f32 - 1.0)) / levels.len() as f32;
    let color: Color32 = theme::ECHO_CYAN;
    for (i, level) in levels.iter().enumerate() {
        let height = (rect.height() - 4.0) * level.clamp(0.0, 1.0);
        let x = rect.left() + i as f32 * (width + gap);
        let bar = egui::Rect::from_min_max(
            egui::pos2(x, rect.bottom() - 2.0 - height),
            egui::pos2(x + width, rect.bottom() - 2.0),
        );
        painter.rect_filled(bar, 1.0, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_sentences() {
        assert_eq!(stem_of("sfx/my coin.toml"), "my coin");
        assert_eq!(stem_of("coin.json"), "coin");
        assert_eq!(
            sentence(
                "error[already_exists] to: `coin.toml` already exists; choose another name\nmore"
            ),
            "To: `coin.toml` already exists; choose another name."
        );
    }
}
