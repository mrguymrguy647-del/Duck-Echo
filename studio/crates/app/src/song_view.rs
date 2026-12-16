//! The song timeline, without a window: what each lane holds, mute and
//! solo, the note check, and watching the file.
//!
//! The timeline draws a song as it is played: from its **arrangement**
//! (`duck_echo_core::arrange`), where patterns are placed, chords are
//! split and bars are turned into beats, the very list the renderer
//! plays. So what you see is what you hear.
//!
//! * A **track** is a lane.
//! * A **note** is a block, at its beat and as long as it is held, higher
//!   in the lane for a higher pitch (a small piano roll). On a drum kit
//!   each piece has its own row.
//! * A **placed pattern** is a clip: a frame around the notes it adds,
//!   with the pattern's name and its transpose.
//! * The **note check** (the same one `analyze` runs for agents) listens
//!   to each track alone, on a background thread, and marks every note
//!   that is missing, too quiet or at the wrong pitch.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{
    Arc,
    mpsc::{self, Receiver, SyncSender},
};
use std::time::{Duration, Instant};

use duck_echo_core::{Arrangement, Song, Sound};
use duck_echo_tools::project::{HistoryList, Project};
use duck_echo_tools::root::Root;

use crate::library;
use crate::together::{Snapshot, Watch};

/// How often the timeline looks at the file for changes made elsewhere.
pub const LOOK_EVERY: Duration = Duration::from_millis(500);

/// One note block.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// Where it starts, in beats from the start of the song.
    pub beat: f64,
    /// How long it is held, in beats (a drum hit is drawn a quarter beat
    /// long).
    pub length: f64,
    /// Its row in the lane, from 0 at the bottom: semitones above the
    /// lane's lowest row, or the kit piece's row.
    pub row: f32,
    /// What it plays: `E5`, `440 Hz` or `kick`.
    pub label: String,
    /// The field it is written in: `tracks[2].notes[0]`, or
    /// `patterns.walk.notes[1]` for a note a pattern adds.
    pub path: String,
    /// The note's number in its track's `notes`, when it is written there
    /// (a pattern's notes are changed in the pattern, not here).
    pub index: Option<usize>,
    /// The bar it starts in, counted from 1.
    pub bar: u32,
    /// The beat in that bar as the file writes it, counted from 0. The
    /// Studio shows it counted from 1, like bars (see [`shown_beat`]).
    pub beat_in_bar: f64,
    /// How hard it is played, 0 to 1.
    pub velocity: f32,
}

/// A beat as the Studio shows it: counted from 1, like bars. The file
/// counts beats from 0 (`beat = 0` is on the bar line), so `0` shows as
/// `1` and `2.5` as `3.5`.
pub fn shown_beat(beat_in_bar: f64) -> String {
    let b = beat_in_bar + 1.0;
    if b.fract() == 0.0 {
        format!("{}", b as i64)
    } else {
        format!("{b}")
    }
}

/// One placed pattern.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// The pattern's name.
    pub pattern: String,
    /// Where it starts and how long it lasts, in beats.
    pub beat: f64,
    /// Its length in beats: whole bars, enough for its notes.
    pub length: f64,
    /// Semitones it is moved by.
    pub transpose: i32,
    /// The placement's number in the track's `play`.
    pub placement: usize,
    /// The bar it starts at (one of the placement's `bars`).
    pub bar: u32,
}

/// One track's lane.
#[derive(Debug, Clone, PartialEq)]
pub struct Lane {
    /// The track's name.
    pub name: String,
    /// Its instrument, as written.
    pub instrument: String,
    /// Its volume.
    pub volume: f32,
    /// True for a drum kit (rows are pieces, not pitches).
    pub kit: bool,
    /// For a kit: its pieces, one row each, bottom first.
    pub pieces: Vec<String>,
    /// For pitched notes: the note number (69 is A4) of the bottom row.
    pub low: i32,
    /// How many rows the lane has.
    pub rows: u32,
    /// The notes.
    pub blocks: Vec<Block>,
    /// The placed patterns.
    pub clips: Vec<Clip>,
}

/// Rows of room kept above and below a lane's notes, so a note can be
/// added or moved a little higher or lower than the others.
const ROOM: i32 = 2;

/// The note number (69 is A4) of a pitch in Hz, with its fraction.
pub fn note_number(hz: f32) -> f32 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

impl Lane {
    /// What row `row` of this lane plays: a note name, or a kit piece.
    pub fn note_at(&self, row: i32) -> Option<String> {
        if self.kit {
            self.pieces.get(usize::try_from(row).ok()?).cloned()
        } else {
            duck_echo_core::note::note_name(self.low + row)
        }
    }
}

/// Every lane of a song, from its arrangement.
pub fn lanes(song: &Song, arrangement: &Arrangement) -> Vec<Lane> {
    let per_bar = f64::from(song.beats_per_bar);
    song.tracks
        .iter()
        .zip(&arrangement.tracks)
        .enumerate()
        .map(|(t, (track, plan))| {
            // A kit has a row for every piece it has, used or not, so a
            // piece can be added on its row.
            let (kit, pieces): (bool, Vec<String>) = match &plan.instrument {
                duck_echo_core::Instrument::Kit(map) => (true, map.keys().cloned().collect()),
                duck_echo_core::Instrument::Sound(_) => (false, Vec::new()),
            };
            let numbers: Vec<f32> = plan
                .events
                .iter()
                .filter_map(|e| match &e.sound {
                    Sound::Pitch { hz, .. } => Some(note_number(*hz)),
                    Sound::Piece(_) => None,
                })
                .collect();
            let (low, high) = if numbers.is_empty() {
                (60 - 6, 60 + 6)
            } else {
                let low = numbers.iter().copied().fold(f32::INFINITY, f32::min);
                let high = numbers.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                (low.floor() as i32 - ROOM, high.ceil() as i32 + ROOM)
            };
            let rows = if kit {
                pieces.len().max(1) as u32
            } else {
                (high - low + 1) as u32
            };
            let prefix = format!("tracks[{t}].notes[");
            let blocks = plan
                .events
                .iter()
                .map(|e| {
                    let (row, label, length) = match &e.sound {
                        Sound::Pitch { hz, name } => {
                            let label = name.clone().unwrap_or_else(|| format!("{hz:.0} Hz"));
                            (note_number(*hz) - low as f32, label, e.length)
                        }
                        Sound::Piece(piece) => {
                            let row = pieces.iter().position(|p| p == piece).unwrap_or(0);
                            (row as f32, piece.clone(), 0.25)
                        }
                    };
                    let index = e
                        .path
                        .strip_prefix(&prefix)
                        .and_then(|rest| rest.strip_suffix(']'))
                        .and_then(|n| n.parse().ok());
                    Block {
                        beat: e.beat,
                        length,
                        row,
                        label,
                        path: e.path.clone(),
                        index,
                        bar: e.bar,
                        beat_in_bar: e.beat_in_bar,
                        velocity: e.velocity,
                    }
                })
                .collect();
            let clips = track
                .play
                .iter()
                .enumerate()
                .flat_map(|(placement_index, placement)| {
                    let notes = song
                        .patterns
                        .get(&placement.pattern)
                        .map(|p| p.notes.as_slice())
                        .unwrap_or_default();
                    let end = notes
                        .iter()
                        .map(|n| n.beat + n.length.unwrap_or(1.0).max(0.25))
                        .fold(0.0f64, f64::max);
                    let length = ((end / per_bar).ceil().max(1.0)) * per_bar;
                    placement.bars.iter().map(move |bar| Clip {
                        pattern: placement.pattern.clone(),
                        beat: f64::from(bar.saturating_sub(1)) * per_bar,
                        length,
                        transpose: placement.transpose,
                        placement: placement_index,
                        bar: *bar,
                    })
                })
                .collect();
            Lane {
                name: track.name.clone(),
                instrument: track.instrument.clone(),
                volume: track.volume,
                kit,
                pieces,
                low,
                rows,
                blocks,
                clips,
            }
        })
        .collect()
}

/// A note the note check found a problem with.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    /// The track's number.
    pub track: usize,
    /// Where the note is written.
    pub path: String,
    /// Its bar and beat in the bar.
    pub bar: u32,
    /// The beat in that bar.
    pub beat: f64,
    /// What is wrong, in a sentence.
    pub why: String,
}

impl Problem {
    /// True when this is the problem of `block` on track `track`.
    pub fn is_about(&self, track: usize, block: &Block) -> bool {
        self.track == track
            && self.path == block.path
            && self.bar == block.bar
            && (self.beat - block.beat_in_bar).abs() < 1e-6
    }
}

/// What the note check found, from the background thread.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    /// Which version of the file it is the check of.
    pub generation: u64,
    /// The summary line agents read: bars, tempo, loudness, how the loop
    /// joins, how many notes were heard.
    pub summary: String,
    /// The notes with a problem.
    pub problems: Vec<Problem>,
}

/// Check a song's notes: render each track alone and listen for every
/// note, as `analyze` does for agents.
fn check(generation: u64, root_dir: &Path, rel: &str, text: &str) -> Result<Checked, String> {
    let root = Root::new(root_dir)?;
    let files = root.song_files(library::folder_of(rel).to_string());
    let loaded = duck_echo_core::load_song_str(
        text,
        duck_echo_core::Format::Toml,
        &duck_echo_tools::song::Library::new(&files),
    )
    .map_err(|r| r.to_string())?;
    let names: Vec<String> = loaded.song.tracks.iter().map(|t| t.name.clone()).collect();
    let options = duck_echo_tools::Options {
        check_notes: true,
        ..Default::default()
    };
    let extras = options
        .for_song(&names, "")
        .map_err(|e| e.into_report().to_string())?;
    let facts = duck_echo_tools::SongFacts::of(&loaded);
    let measured = duck_echo_tools::measure::measure_song(
        &loaded.song,
        &loaded.arrangement,
        &facts,
        &loaded.report.warnings,
        &extras,
    )
    .map_err(|e| e.into_report().to_string())?
    .measured;
    let mut problems = Vec::new();
    if let Some(check) = &measured.note_check {
        for (track, t) in check.tracks.iter().enumerate() {
            for line in &t.problems {
                let why = match line.status.as_str() {
                    "missing" => "Nothing is heard here.".to_string(),
                    "quiet" => "It is much quieter than the rest of the track.".to_string(),
                    "wrong_pitch" => format!(
                        "It sounds like {} instead.",
                        line.heard.clone().unwrap_or_else(|| "another note".into())
                    ),
                    other => format!("The note check says: {other}."),
                };
                problems.push(Problem {
                    track,
                    path: line.path.clone(),
                    bar: line.bar,
                    beat: line.beat,
                    why,
                });
            }
        }
    }
    Ok(Checked {
        generation,
        summary: measured.analysis.summary,
        problems,
    })
}

type Job = (u64, std::path::PathBuf, String, Arc<str>);

/// The background thread that checks the notes.
struct Checker {
    jobs: SyncSender<Job>,
    // At most one dispatched analysis and the most recent replacement.
    waiting: Option<Job>,
    done: Receiver<(u64, Result<Checked, String>)>,
    asked: u64,
    answered: u64,
}

impl Checker {
    fn new() -> Checker {
        let (jobs, inbox) = mpsc::sync_channel::<Job>(1);
        let (outbox, done) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("song note check".into())
            .spawn(move || {
                while let Ok((generation, dir, rel, text)) = inbox.recv() {
                    let result = check(generation, &dir, &rel, &text);
                    if outbox.send((generation, result)).is_err() {
                        break;
                    }
                }
            })
            .expect("a thread for the note check");
        Checker {
            jobs,
            waiting: None,
            done,
            asked: 0,
            answered: 0,
        }
    }
}

/// A copy of the displayed version, shared with one storage request.
/// Even reopening the same file creates a different version handle.
pub(crate) struct SongRequest {
    rel: String,
    pub(crate) text: Arc<str>,
}

/// Expensive work (loading instruments, parsing and arranging the song)
/// finishes on the worker before the frame replaces its last good view.
struct Timeline {
    song: Song,
    arrangement: Arrangement,
    lanes: Vec<Lane>,
}

impl Timeline {
    fn load(root: &Root, rel: &str, text: &str) -> Result<Self, String> {
        let (song, arrangement) = library::load_song(root, library::folder_of(rel), text)?;
        let lanes = lanes(&song, &arrangement);
        Ok(Self {
            song,
            arrangement,
            lanes,
        })
    }
}

pub(crate) struct SongUpdate {
    previous: Arc<str>,
    gone: bool,
    pub(crate) history: Option<HistoryList>,
    change: Option<(Arc<str>, Result<Timeline, String>)>,
}

impl SongUpdate {
    /// A refresh can include another writer's change even after a successful
    /// save. Match both the returned revision and the exact committed bytes.
    /// The command guard checks those bytes again under the next writer lock.
    pub(crate) fn confirms(&self, project: &Project, revision: Option<&str>) -> bool {
        if self.gone {
            return false;
        }
        let Some(id) = revision else {
            return self.change.is_none();
        };
        let Some((text, Ok(_))) = &self.change else {
            return false;
        };
        let Ok(_reader) = project.read_lock() else {
            return false;
        };
        let Ok(Some(step)) = project.history().newest() else {
            return false;
        };
        step.revision == id
            && step.files.len() == 1
            && step.files[0].after.as_deref() == Some(text.as_ref())
    }
}

impl SongRequest {
    /// A periodic check only reads History when the song changed.
    /// A command (including Undo in another file) always refreshes it.
    pub(crate) fn read(self, root: &Root, force: bool) -> Result<SongUpdate, String> {
        let previous = (!force).then_some(self.text.as_ref());
        let mut snapshot = Snapshot::load(root, &self.rel, previous)?;
        let disk = snapshot.as_mut().and_then(|s| s.disk.take());
        let gone = snapshot.is_some() && disk.is_none();
        let history = snapshot.map(|s| s.history);
        let change = disk.filter(|text| text != self.text.as_ref()).map(|text| {
            let loaded = Timeline::load(root, &self.rel, &text);
            (Arc::from(text), loaded)
        });
        Ok(SongUpdate {
            previous: self.text,
            gone,
            history,
            change,
        })
    }
}

/// One song open in the timeline.
pub struct SongView {
    pub(crate) edits: crate::song_queue::SongEdits,
    /// The file, relative to the project folder.
    pub rel: String,
    /// The text the file held when last read.
    text: Arc<str>,
    /// The song and its arrangement, when the text works.
    pub loaded: Option<(Song, Arrangement)>,
    /// Why the song cannot be shown, when it cannot.
    pub problem: Option<String>,
    /// The lanes of [`SongView::loaded`].
    pub lanes: Vec<Lane>,
    /// Muted tracks, by number.
    pub muted: BTreeSet<usize>,
    /// Solo tracks, by number. When any is solo, only those are heard.
    pub solo: BTreeSet<usize>,
    /// Play repeats the song.
    pub looping: bool,
    /// The newest note check.
    pub checked: Option<Checked>,
    /// Why the note check failed, if it did.
    pub check_problem: Option<String>,
    checker: Checker,
    looked_at: Instant,
    /// True when the file is no longer there.
    pub gone: bool,
    /// How tall the rows are: 1 is the normal height (the "Height"
    /// slider).
    pub zoom: f32,
    /// The grid notes snap to, in beats.
    pub snap: f64,
    /// The note picked by a click: its track and its number in the
    /// track's `notes`. Delete takes it out.
    pub selected: Option<(usize, usize)>,
    /// A note being dragged.
    pub note_drag: Option<NoteDrag>,
    /// A clip being dragged.
    pub clip_drag: Option<ClipDrag>,
    /// A track volume being dragged: the track and the value shown.
    pub volume_drag: Option<(usize, f32)>,
    // egui keeps pointer capture and the precise value by widget ID.
    // A replacement document must not inherit either from the old row.
    pub(crate) volume_generation: u64,
    /// Where a right-click on a lane happened: its track and beat (for
    /// "Place pattern" in the menu that opens).
    pub menu_at: Option<(usize, f64)>,
    /// The History panel is open.
    pub history_open: bool,
    /// The steps of the shared history, newest first.
    pub history: Vec<duck_echo_tools::project::HistoryLine>,
    /// What the timeline has seen of the shared history.
    pub(crate) watch: crate::together::Watch,
    /// Someone else's change to this song, for the three-second note.
    pub visit: Option<crate::together::Visit>,
}

/// A note being dragged: moved (in time and pitch) or stretched.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteDrag {
    /// Its track.
    pub track: usize,
    /// Its number in the track's `notes`.
    pub index: usize,
    /// True when its right edge is dragged (it gets longer or shorter).
    pub stretch: bool,
    /// Where the pointer was pressed.
    pub origin: (f32, f32),
    /// Its start and length before the drag, in beats.
    pub beat: f64,
    /// Its length before the drag.
    pub length: f64,
    /// Its row before the drag.
    pub row: f32,
    /// Where it is now: start, length and rows moved.
    pub new_beat: f64,
    /// Its length now.
    pub new_length: f64,
    /// Rows moved up (down when negative).
    pub rows: i32,
}

/// A clip being dragged to another bar.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipDrag {
    /// Its track.
    pub track: usize,
    /// The clip.
    pub clip: Clip,
    /// Where the pointer was pressed (x).
    pub origin: f32,
    /// The bar it would start at now.
    pub to_bar: u32,
}

impl SongView {
    /// Open the song `rel` of the project.
    pub fn open(root: &Root, rel: &str) -> Result<SongView, String> {
        let (text, list) = Project::new(root)
            .document_history(rel, 50)
            .map_err(|e| e.to_string())?;
        let text = text.ok_or_else(|| format!("{rel} cannot be read."))?;
        let history = list.steps;
        let mut view = SongView {
            edits: Default::default(),
            rel: rel.to_string(),
            text: Arc::from(text),
            loaded: None,
            problem: None,
            lanes: Vec::new(),
            muted: BTreeSet::new(),
            solo: BTreeSet::new(),
            looping: false,
            checked: None,
            check_problem: None,
            checker: Checker::new(),
            looked_at: Instant::now(),
            gone: false,
            zoom: 1.0,
            snap: 0.5,
            selected: None,
            note_drag: None,
            clip_drag: None,
            volume_drag: None,
            volume_generation: 0,
            menu_at: None,
            history_open: false,
            watch: Watch::from_steps(&history),
            history,
            visit: None,
        };
        view.take(root, Timeline::load(root, rel, &view.text));
        Ok(view)
    }

    /// The file's name without its folder or extension.
    pub fn name(&self) -> String {
        Path::new(&self.rel)
            .file_stem()
            .map_or(self.rel.clone(), |s| s.to_string_lossy().into_owned())
    }

    /// Keep mute, solo, zoom and playback choices from the current frame.
    fn take(&mut self, root: &Root, loaded: Result<Timeline, String>) {
        match loaded {
            Ok(Timeline {
                song,
                arrangement,
                lanes,
            }) => {
                self.lanes = lanes;
                let count = song.tracks.len();
                self.muted.retain(|t| *t < count);
                self.solo.retain(|t| *t < count);
                self.loaded = Some((song, arrangement));
                self.problem = None;
                let busy = self.checking();
                self.checker.asked += 1;
                let job = (
                    self.checker.asked,
                    root.dir().to_path_buf(),
                    self.rel.clone(),
                    self.text.clone(),
                );
                if busy {
                    self.checker.waiting = Some(job);
                } else {
                    let _ = self.checker.jobs.try_send(job);
                }
            }
            Err(why) => {
                self.problem = Some(why);
            }
        }
    }

    pub(crate) fn request(&self) -> SongRequest {
        SongRequest {
            rel: self.rel.clone(),
            text: self.text.clone(),
        }
    }

    pub(crate) fn showing(&self, text: &Arc<str>) -> bool {
        Arc::ptr_eq(&self.text, text)
    }

    pub(crate) fn install(&mut self, root: &Root, update: SongUpdate, keep_volume: bool) -> bool {
        if !self.showing(&update.previous) {
            return false;
        }
        self.looked_at = Instant::now();
        if !keep_volume && (update.change.is_some() || update.gone) {
            self.volume_generation = self.volume_generation.wrapping_add(1);
            if let Some((track, value)) = self.volume_drag.take() {
                let name = &self.lanes[track].name;
                let edit = crate::song_edit::set_volume(&self.rel, track, value);
                let label = format!(
                    "Cancelled volume drag on {name} at {value:.2}. Check the track and try again."
                );
                self.edits.remember(std::iter::once((edit, label)));
            }
        }
        self.gone = update.gone;
        if let Some(list) = update.history {
            self.history = list.steps;
        }
        let Some((text, loaded)) = update.change else {
            return false;
        };
        self.visit = self.watch.visit(&self.history, &self.rel, Instant::now());
        // The old selection and drag indexes refer to the previous document.
        self.selected = None;
        self.clip_drag = None;
        self.note_drag = None;
        self.menu_at = None;
        self.text = text;
        let playable = loaded.is_ok();
        self.take(root, loaded);
        playable
    }

    pub(crate) fn collect_checks(&mut self) {
        while let Ok((generation, result)) = self.checker.done.try_recv() {
            self.checker.answered = generation;
            if let Some(job) = self.checker.waiting.take() {
                let _ = self.checker.jobs.try_send(job);
            }
            if generation == self.checker.asked {
                match result {
                    Ok(checked) => {
                        self.checked = Some(checked);
                        self.check_problem = None;
                    }
                    Err(why) => self.check_problem = Some(why),
                }
            }
        }
    }

    pub(crate) fn check_due(&self, now: Instant) -> bool {
        now.duration_since(self.looked_at) >= LOOK_EVERY
    }

    /// Collect analysis and poll the file synchronously for callers without
    /// a window. The frame handler dispatches the same read to its worker.
    pub fn tick(&mut self, root: &Root, now: Instant) -> bool {
        self.collect_checks();
        if !self.check_due(now) {
            return false;
        }
        let changed = self.read_now(root, false);
        self.looked_at = now;
        changed
    }

    /// Read the file and History now, after an edit, Undo or Redo.
    pub fn reload(&mut self, root: &Root) -> bool {
        self.read_now(root, true)
    }

    fn read_now(&mut self, root: &Root, force: bool) -> bool {
        match self.request().read(root, force) {
            Ok(update) => self.install(root, update, false),
            Err(why) => {
                self.watch.recovery_problem = Some(why);
                false
            }
        }
    }

    /// A one-note song: track `track` playing `what` (a note name or a kit
    /// piece) once, for hearing a note as it is added or moved. It is
    /// rendered with the same code as the song, so it sounds as it will
    /// in the song.
    pub fn one_note(&self, _root: &Root, track: usize, what: &str) -> Option<(Song, Arrangement)> {
        // Use the one instrument the timeline already resolved. Dragging
        // a note must not reopen recipe files or clone the full song.
        struct Preview<'a>(&'a duck_echo_core::Instrument);
        impl duck_echo_core::InstrumentSource for Preview<'_> {
            fn find(
                &self,
                _: &str,
            ) -> Result<duck_echo_core::Instrument, Box<duck_echo_core::Issue>> {
                Ok(self.0.clone())
            }
        }
        let (song, plan) = self.loaded.as_ref()?;
        let t = song.tracks.get(track)?;
        let instrument = Preview(&plan.tracks.get(track)?.instrument);
        let note = duck_echo_core::song::Note {
            bar: None,
            beat: 0.0,
            note: duck_echo_core::NoteValue::One(duck_echo_core::NotePitch::Name(what.into())),
            length: Some(1.0),
            velocity: 1.0,
        };
        let alone = Song {
            name: None,
            description: None,
            tags: vec![],
            expect: None,
            tracks: vec![duck_echo_core::Track {
                name: t.name.clone(),
                instrument: t.instrument.clone(),
                notes: vec![note],
                play: vec![],
                ..*t
            }],
            instruments: Default::default(),
            kits: Default::default(),
            patterns: Default::default(),
            bars: None,
            loop_: false,
            master: Default::default(),
            effects: song.effects.clone(),
            ..*song
        };
        let (_, arrangement) = duck_echo_core::arrange(&alone, &instrument);
        Some((alone, arrangement?))
    }

    /// True while the notes are being checked.
    pub fn checking(&self) -> bool {
        self.checker.answered < self.checker.asked
    }

    /// Wait (up to `timeout`) for the newest note check. For the tests.
    pub fn wait_for_check(&mut self, root: &Root, timeout: Duration) -> bool {
        let start = Instant::now();
        while self.checking() && start.elapsed() < timeout {
            self.tick(root, self.looked_at);
            std::thread::sleep(Duration::from_millis(10));
        }
        !self.checking()
    }

    /// The tracks heard, or `None` for all of them: the solo tracks if
    /// any is solo, else every track that is not muted.
    pub fn heard(&self) -> Option<Vec<usize>> {
        let count = self.lanes.len();
        if !self.solo.is_empty() {
            return Some(self.solo.iter().copied().collect());
        }
        if self.muted.is_empty() {
            return None;
        }
        Some((0..count).filter(|t| !self.muted.contains(t)).collect())
    }

    /// True when track `t` is heard now.
    pub fn is_heard(&self, t: usize) -> bool {
        if self.solo.is_empty() {
            !self.muted.contains(&t)
        } else {
            self.solo.contains(&t)
        }
    }

    // Borrow only the selected set while the timeline reads lane data.
    pub(crate) fn toggle_track(tracks: &mut BTreeSet<usize>, t: usize) {
        if !tracks.remove(&t) {
            tracks.insert(t);
        }
    }

    /// Mute or unmute track `t`.
    pub fn toggle_mute(&mut self, t: usize) {
        Self::toggle_track(&mut self.muted, t);
    }

    /// Solo track `t`, or take its solo away.
    pub fn toggle_solo(&mut self, t: usize) {
        Self::toggle_track(&mut self.solo, t);
    }

    /// The problem the note check found with `block` of track `t`.
    pub fn problem_of(&self, t: usize, block: &Block) -> Option<&Problem> {
        self.checked
            .as_ref()?
            .problems
            .iter()
            .find(|p| p.is_about(t, block))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> (Song, Arrangement) {
        let dir = std::env::temp_dir().join(format!("duck-echo-lanes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let root = Root::new(&dir).unwrap();
        let example = duck_echo_tools::examples::get("duck_craft_day").unwrap();
        library::load_song(&root, "", example.source).unwrap()
    }

    #[test]
    fn delayed_song_updates_keep_the_latest_timeline_and_player_settings() {
        let dir = std::env::temp_dir().join(format!("duck-echo-timeline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let root = Root::new(&dir).unwrap();
        let instrument = dir.join("lead.toml");
        let preset = duck_echo_tools::presets::get("coin").unwrap();
        std::fs::write(&instrument, preset.source).unwrap();
        let write = |tempo| {
            let text = format!(
                r#"version = 0
tempo = {tempo}
beats_per_bar = 1
[[tracks]]
name = "lead"
instrument = "lead.toml"
notes = [{{ beat = 0, note = "E5" }}]
"#
            );
            std::fs::write(dir.join("song.toml"), text).unwrap();
        };
        write(300);
        let mut view = SongView::open(&root, "song.toml").unwrap();
        write(301);
        let stale = view.request().read(&root, true).unwrap();
        write(302);
        let newer = view.request().read(&root, true).unwrap();
        // These controls are live while a read is in progress.
        view.toggle_mute(0);
        view.toggle_solo(0);
        view.zoom = 1.5;
        assert!(view.install(&root, newer, false));
        write(303);
        assert!(view.reload(&root));
        assert!(!view.install(&root, stale, false));
        assert_eq!(view.loaded.as_ref().unwrap().0.tempo, 303.0);
        assert!(view.muted.contains(&0) && view.solo.contains(&0));
        assert_eq!(view.zoom, 1.5);
        // Several refreshes between frames only keep one replacement
        // analysis and the running job. A late result must not win.
        assert_eq!(view.checker.waiting.as_ref().unwrap().0, 3);
        assert!(view.wait_for_check(&root, Duration::from_secs(60)));
        assert_eq!(view.checked.as_ref().unwrap().generation, 3);

        // Audition uses the same resolved instrument as playback.
        std::fs::remove_file(instrument).unwrap();
        let (_, preview) = view.one_note(&root, 0, "F5").unwrap();
        assert_eq!(
            preview.tracks[0].instrument,
            view.loaded.as_ref().unwrap().1.tracks[0].instrument
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_day_theme_has_a_lane_per_track_with_its_notes_and_clips() {
        let (song, arrangement) = day();
        let lanes = lanes(&song, &arrangement);
        let names: Vec<&str> = lanes.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            names,
            song.tracks
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>()
        );
        // Every note the renderer plays is a block.
        let blocks: usize = lanes.iter().map(|l| l.blocks.len()).sum();
        assert_eq!(blocks, arrangement.note_count());
        // The pad's first chord: three notes at the start, a bar long.
        let pad = &lanes[0];
        let first: Vec<&Block> = pad.blocks.iter().filter(|b| b.beat == 0.0).collect();
        assert_eq!(first.len(), 3);
        assert!(first.iter().all(|b| b.length == 4.0 && b.bar == 1));
        // Higher notes sit higher: a row per semitone, so a chord's notes
        // never share a row.
        let c4 = first.iter().find(|b| b.label == "C4").unwrap();
        let g4 = first.iter().find(|b| b.label == "G4").unwrap();
        assert_eq!(g4.row - c4.row, 7.0);
        assert_eq!(pad.note_at(c4.row as i32).as_deref(), Some("C4"));
        // Written notes know their number in the track.
        assert!(pad.blocks.iter().all(|b| b.index.is_some()));
        // The bass is clips of its one-bar pattern: bars 1 to 8.
        let bass = &lanes[1];
        assert!(bass.blocks.iter().all(|b| b.path.starts_with("patterns.")));
        let mut starts: Vec<f64> = bass.clips.iter().map(|c| c.beat).collect();
        starts.sort_by(f64::total_cmp);
        assert_eq!(
            starts,
            (0..8).map(|b| f64::from(b) * 4.0).collect::<Vec<_>>()
        );
        assert!(bass.clips.iter().all(|c| c.length == 4.0));
        assert!(
            bass.clips
                .iter()
                .any(|c| c.transpose == 7 && c.pattern == "root_and_fifth")
        );
        // The drums are a kit: rows are pieces.
        let drums = lanes.iter().find(|l| l.kit).expect("a kit lane");
        assert!(drums.blocks.iter().any(|b| b.label == "kick"));
        // A row for every piece of the kit, used or not.
        for piece in ["kick", "snare", "hat", "clap"] {
            assert!(drums.pieces.iter().any(|p| p == piece), "{piece}");
        }
        assert_eq!(drums.rows as usize, drums.pieces.len());
        // Pattern notes are not written on the track.
        assert!(drums.blocks.iter().all(|b| b.index.is_none()));
    }

    #[test]
    fn beats_are_shown_counted_from_one() {
        assert_eq!(shown_beat(0.0), "1");
        assert_eq!(shown_beat(2.5), "3.5");
        assert_eq!(shown_beat(3.0), "4");
    }
}
