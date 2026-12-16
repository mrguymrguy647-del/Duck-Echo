//! What Home shows, without a window: the person's sounds and songs in the
//! project folder, a small picture and the length of each, and the gallery
//! of built-in sounds, instruments and example songs to start from.
//!
//! The pictures are made on a background thread, with the same rendering
//! and analysis an agent's `analyze` uses: each card's picture is the
//! sound's level over time (`energy_over_time`), 20 bars from start to end.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use duck_echo_core::{DocumentKind, Format, document_kind};
use duck_echo_tools::measure::{Options, measure_document};
use duck_echo_tools::root::Root;
use duck_echo_tools::song::{Document, Library};
use duck_echo_tools::{examples, instruments, presets};

/// A sound or a song.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A recipe.
    Sound,
    /// A song.
    Song,
}

/// One of the person's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MyFile {
    /// The file, relative to the project folder, with `/` between parts.
    pub rel: String,
    /// Its name: the file name without `.toml` or `.json`.
    pub name: String,
    /// A sound or a song.
    pub kind: Kind,
    /// Its text when it was read.
    pub text: String,
}

/// The project folder's sounds and songs, sorted by name. Hidden files
/// and folders (such as `.duck-echo`, the Undo history) are left out, and
/// so is anything that is not a recipe or a song.
pub fn scan(project: &Path) -> Vec<MyFile> {
    let Ok(listing) = duck_echo_tools::files::list(project, project, true) else {
        return Vec::new();
    };
    let mut files: Vec<MyFile> = listing
        .entries
        .into_iter()
        .filter(|e| e.kind == "recipe")
        .filter_map(|e| {
            let path = project.join(&e.path);
            let text = std::fs::read_to_string(&path).ok()?;
            let kind = match document_kind(&text, Format::from_path(&path)) {
                DocumentKind::Recipe => Kind::Sound,
                DocumentKind::Song => Kind::Song,
            };
            let name = path.file_stem()?.to_string_lossy().into_owned();
            Some(MyFile {
                rel: e.path.replace('\\', "/"),
                name,
                kind,
                text,
            })
        })
        .collect();
    files.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.rel.cmp(&b.rel))
    });
    files
}

/// A free file name in `folder` (relative to the project) for `stem`:
/// `coin.toml`, or `coin 2.toml` if that is taken, and so on.
pub fn free_name(project: &Path, folder: &str, stem: &str, extension: &str) -> String {
    let join = |name: String| {
        if folder.is_empty() {
            name
        } else {
            format!("{folder}/{name}")
        }
    };
    let taken = |rel: &str| project.join(rel).exists();
    let first = join(format!("{stem}.{extension}"));
    if !taken(&first) {
        return first;
    }
    (2..)
        .map(|n| join(format!("{stem} {n}.{extension}")))
        .find(|rel| !taken(rel))
        .expect("some number is free")
}

/// The folder part of a file's name in the project (`""` at the top).
pub fn folder_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// The extension of a file's name (`toml` or `json`).
pub fn extension_of(rel: &str) -> &str {
    rel.rsplit_once('.').map_or("toml", |(_, ext)| ext)
}

/// What a card shows of a file once it has been rendered.
#[derive(Debug, Clone, PartialEq)]
pub struct Thumb {
    /// "0.31 s", or for a song "8 bars" (with ", loops" for a loop).
    pub length: String,
    /// The level over time, 20 values from 0 (silence or -60 dBFS) to 1
    /// (full scale).
    pub levels: Vec<f32>,
    /// Why it could not be rendered, in a few words, if it could not.
    pub problem: Option<String>,
}

/// Render and measure one file for its card.
fn make_thumb(project: &Path, rel: &str) -> Thumb {
    let failed = |problem: String| Thumb {
        length: String::new(),
        levels: Vec::new(),
        problem: Some(problem),
    };
    let Ok(root) = Root::new(project) else {
        return failed("the project folder cannot be read".into());
    };
    let path = match root.read("file", rel) {
        Ok(path) => path,
        Err(e) => return failed(first_line(&e.into_report().to_string())),
    };
    let files = root.song_files(root.folder_of(&path));
    let doc = match duck_echo_tools::song::load_document(&path, &files) {
        Ok(doc) => doc,
        Err(e) => return failed(first_line(&e.into_report().to_string())),
    };
    match measure_document(&doc, None, &Options::default(), "") {
        Ok(m) => {
            let analysis = &m.measured.analysis;
            let length = match (&doc, &m.measured.song) {
                (Document::Song(_), Some(song)) => format!(
                    "{} bar{}{}",
                    song.bars,
                    if song.bars == 1 { "" } else { "s" },
                    if song.loop_ { ", loops" } else { "" }
                ),
                _ => format!("{:.2} s", analysis.duration_seconds),
            };
            let levels = analysis
                .energy_over_time
                .rms_dbfs
                .iter()
                .map(|db| db.map_or(0.0, |db| ((db + 60.0) / 60.0).clamp(0.0, 1.0)))
                .collect();
            Thumb {
                length,
                levels,
                problem: None,
            }
        }
        Err(e) => failed(first_line(&e.into_report().to_string())),
    }
}

/// The first line of a report, without its "error[code]" start.
fn first_line(report: &str) -> String {
    let line = report.lines().next().unwrap_or("it has a problem");
    line.split_once("] ")
        .map_or(line, |(_, rest)| rest)
        .chars()
        .take(120)
        .collect()
}

// Count queued, rendering and completed but uncollected pictures together.
// Home asks again on the next frame while the worker is busy.
const THUMB_LIMIT: usize = 8;

/// The cards' pictures, made on a background thread and kept by file name
/// and text, so a file is rendered again only when its text changes.
pub struct Thumbs {
    done: BTreeMap<String, (String, Thumb)>,
    // Only one job per path. A rescan can discard its text but leaves
    // the slot occupied until the obsolete reply has been collected.
    asked: BTreeMap<String, Option<String>>,
    todo: SyncSender<(PathBuf, String)>,
    results: Receiver<(String, Thumb)>,
}

impl Thumbs {
    /// Start the thread that makes the pictures.
    pub fn new() -> Thumbs {
        let (todo, jobs) = sync_channel::<(PathBuf, String)>(THUMB_LIMIT);
        let (send, results) = sync_channel(THUMB_LIMIT);
        std::thread::Builder::new()
            .name("duck-echo-thumbnails".into())
            .spawn(move || {
                while let Ok((project, rel)) = jobs.recv() {
                    let thumb = make_thumb(&project, &rel);
                    if send.send((rel, thumb)).is_err() {
                        break;
                    }
                }
            })
            .expect("start the thumbnail thread");
        Thumbs {
            done: BTreeMap::new(),
            asked: BTreeMap::new(),
            todo,
            results,
        }
    }

    /// Take in finished pictures.
    pub fn poll(&mut self) {
        while let Ok((rel, thumb)) = self.results.try_recv() {
            if let Some(Some(text)) = self.asked.remove(&rel) {
                self.done.insert(rel, (text, thumb));
            }
        }
    }

    /// The picture of `file`, if it is made; asks for it if not.
    pub fn get(&mut self, project: &Path, file: &MyFile) -> Option<&Thumb> {
        if let Some((text, thumb)) = self.done.get(&file.rel)
            && text == &file.text
        {
            return Some(thumb);
        }
        if self.asked.len() < THUMB_LIMIT
            && !self.asked.contains_key(&file.rel)
            && self
                .todo
                .try_send((project.to_path_buf(), file.rel.clone()))
                .is_ok()
        {
            self.asked.insert(file.rel.clone(), Some(file.text.clone()));
        }
        None
    }

    /// True while pictures are being made.
    pub fn busy(&self) -> bool {
        !self.asked.is_empty()
    }

    /// Forget pictures of files that are gone or changed.
    pub fn keep_only(&mut self, files: &[MyFile]) {
        let current: BTreeMap<_, _> = files
            .iter()
            .map(|f| (f.rel.as_str(), f.text.as_str()))
            .collect();
        self.done
            .retain(|rel, (text, _)| current.get(rel.as_str()).copied() == Some(text.as_str()));
        for (rel, text) in &mut self.asked {
            if current.get(rel.as_str()).copied() != text.as_deref() {
                *text = None;
            }
        }
    }
}

impl Default for Thumbs {
    fn default() -> Thumbs {
        Thumbs::new()
    }
}

/// Which part of the gallery is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shelf {
    /// The 30 built-in sounds.
    Presets,
    /// The built-in instruments and the drum kit.
    Instruments,
    /// The example songs.
    Songs,
}

/// One card of the gallery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalleryItem {
    /// What `file_copy_from` copies: `preset:coin`, `instrument:piano`,
    /// `example:four_bars`. `None` for the drum kit, which is not one file.
    pub source: Option<String>,
    /// Its name.
    pub name: String,
    /// A sentence about it.
    pub description: String,
    /// The preset's category (`pickup`...), or what it is.
    pub category: String,
    /// Words to search by.
    pub tags: Vec<String>,
}

/// The gallery's categories of presets, in the order of the design, with
/// their names for people.
pub const CATEGORIES: &[(&str, &str)] = &[
    ("pickup", "Pickup"),
    ("impact", "Impact"),
    ("weapon", "Weapon"),
    ("alert", "Alert"),
    ("movement", "Movement"),
    ("ui", "UI"),
    ("ambient", "Ambient"),
];

/// Every item of a shelf, in order.
pub fn gallery(shelf: Shelf) -> Vec<GalleryItem> {
    match shelf {
        Shelf::Presets => {
            let mut items: Vec<GalleryItem> = presets::list(None)
                .unwrap_or_default()
                .into_iter()
                .map(|p| GalleryItem {
                    source: Some(format!("preset:{}", p.name)),
                    name: p.name,
                    description: p.description,
                    category: p.category,
                    tags: p.tags,
                })
                .collect();
            items.sort_by(|a, b| a.name.cmp(&b.name));
            items
        }
        Shelf::Instruments => instruments::list()
            .unwrap_or_default()
            .into_iter()
            .map(|i| GalleryItem {
                source: (i.kind != "kit").then(|| format!("instrument:{}", i.name)),
                name: i.name,
                description: i.description,
                category: i.kind,
                tags: i.tags,
            })
            .collect(),
        Shelf::Songs => examples::EXAMPLES
            .iter()
            .map(|e| GalleryItem {
                source: Some(format!("example:{}", e.name)),
                name: e.name.to_string(),
                description: examples::description(e),
                category: "song".into(),
                tags: Vec::new(),
            })
            .collect(),
    }
}

/// True when `item` matches the search words (each word somewhere in its
/// name, description, category or tags; no words matches everything).
pub fn matches(search: &str, texts: &[&str]) -> bool {
    let all = texts.join(" ").to_lowercase();
    search
        .split_whitespace()
        .all(|word| all.contains(&word.to_lowercase()))
}

/// A song from its text, ready to play: the song and its arrangement.
/// `folder` is where its instrument files are (relative to the project).
pub fn load_song(
    root: &Root,
    folder: &str,
    text: &str,
) -> Result<(duck_echo_core::Song, duck_echo_core::Arrangement), String> {
    let files = root.song_files(folder.to_string());
    duck_echo_core::load_song_str(text, Format::Toml, &Library::new(&files))
        .map(|loaded| (loaded.song, loaded.arrangement))
        .map_err(|report| first_line(&report.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("duck-echo-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_scan_finds_sounds_and_songs_and_skips_the_rest() {
        let dir = folder("scan");
        std::fs::create_dir_all(dir.join("sfx")).unwrap();
        std::fs::create_dir_all(dir.join(".duck-echo/history")).unwrap();
        std::fs::write(
            dir.join("sfx/Coin.toml"),
            presets::get("coin").unwrap().source,
        )
        .unwrap();
        std::fs::write(
            dir.join("tune.toml"),
            examples::get("four_bars").unwrap().source,
        )
        .unwrap();
        std::fs::write(dir.join(".duck-echo/history/000001.json"), "{}").unwrap();
        std::fs::write(dir.join("notes.txt"), "hello").unwrap();
        let files = scan(&dir);
        let names: Vec<(&str, &str, Kind)> = files
            .iter()
            .map(|f| (f.rel.as_str(), f.name.as_str(), f.kind))
            .collect();
        assert_eq!(
            names,
            [
                ("sfx/Coin.toml", "Coin", Kind::Sound),
                ("tune.toml", "tune", Kind::Song)
            ]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn free_names_count_up() {
        let dir = folder("free");
        assert_eq!(free_name(&dir, "", "coin", "toml"), "coin.toml");
        std::fs::write(dir.join("coin.toml"), "").unwrap();
        assert_eq!(free_name(&dir, "", "coin", "toml"), "coin 2.toml");
        std::fs::write(dir.join("coin 2.toml"), "").unwrap();
        assert_eq!(free_name(&dir, "", "coin", "toml"), "coin 3.toml");
        assert_eq!(free_name(&dir, "sfx", "coin", "json"), "sfx/coin.json");
        assert_eq!(folder_of("sfx/a/coin.toml"), "sfx/a");
        assert_eq!(folder_of("coin.toml"), "");
        assert_eq!(extension_of("x/coin.json"), "json");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_thumbnail_has_a_length_and_twenty_levels() {
        let dir = folder("thumb");
        std::fs::write(dir.join("coin.toml"), presets::get("coin").unwrap().source).unwrap();
        std::fs::write(
            dir.join("tune.toml"),
            examples::get("duck_craft_day").unwrap().source,
        )
        .unwrap();
        std::fs::write(dir.join("broken.toml"), "version = 0\nlayers = 5\n").unwrap();
        let coin = make_thumb(&dir, "coin.toml");
        assert_eq!(coin.length, "0.31 s");
        assert_eq!(coin.levels.len(), 20);
        assert!(coin.levels.iter().any(|l| *l > 0.5), "{:?}", coin.levels);
        assert_eq!(make_thumb(&dir, "tune.toml").length, "8 bars, loops");
        let broken = make_thumb(&dir, "broken.toml");
        assert!(broken.problem.is_some(), "{broken:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn thumbnail_jobs_are_bounded_and_a_rescan_discards_stale_replies() {
        fn finish(thumbs: &mut Thumbs) {
            let start = std::time::Instant::now();
            while thumbs.busy() {
                assert!(start.elapsed() < std::time::Duration::from_secs(10));
                thumbs.poll();
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }

        let dir = folder("thumb-queue");
        for i in 0..=THUMB_LIMIT {
            std::fs::write(
                dir.join(format!("{i}.toml")),
                presets::get("coin").unwrap().source,
            )
            .unwrap();
        }
        let mut files = scan(&dir);
        assert_eq!(files.len(), THUMB_LIMIT + 1);
        let mut thumbs = Thumbs::new();
        for file in &files {
            assert!(thumbs.get(&dir, file).is_none());
            assert!(thumbs.get(&dir, file).is_none());
        }
        assert_eq!(thumbs.asked.len(), THUMB_LIMIT);
        assert!(!thumbs.asked.contains_key(&files[THUMB_LIMIT].rel));

        files[0].text.push_str("\n# changed\n");
        std::fs::write(dir.join(&files[0].rel), &files[0].text).unwrap();
        thumbs.keep_only(&files);
        assert_eq!(thumbs.asked.len(), THUMB_LIMIT);
        finish(&mut thumbs);
        assert_eq!(thumbs.done.len(), THUMB_LIMIT - 1);
        assert!(!thumbs.done.contains_key(&files[0].rel));

        assert!(thumbs.get(&dir, &files[0]).is_none());
        assert!(thumbs.get(&dir, &files[THUMB_LIMIT]).is_none());
        finish(&mut thumbs);
        thumbs.keep_only(&files);
        for file in &files {
            assert_eq!(thumbs.get(&dir, file).unwrap().length, "0.31 s");
        }
        assert!(!thumbs.busy());
        thumbs.keep_only(&files[1..]);
        assert_eq!(thumbs.done.len(), THUMB_LIMIT);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_gallery_holds_every_preset_instrument_and_example() {
        assert_eq!(gallery(Shelf::Presets).len(), 30);
        let instruments = gallery(Shelf::Instruments);
        assert_eq!(instruments.len(), 9);
        assert!(
            instruments
                .iter()
                .any(|i| i.name == "drums" && i.source.is_none())
        );
        assert!(
            instruments
                .iter()
                .any(|i| i.source.as_deref() == Some("instrument:piano"))
        );
        let songs = gallery(Shelf::Songs);
        assert_eq!(songs.len(), 3);
        assert!(songs.iter().all(|s| !s.description.is_empty()));
        for (category, _) in CATEGORIES {
            assert!(
                gallery(Shelf::Presets)
                    .iter()
                    .any(|p| p.category == *category),
                "{category}"
            );
        }
        assert!(matches("EXPLO", &["big_explosion", "Large"]));
        assert!(matches("coin pickup", &["coin", "Classic coin pickup."]));
        assert!(!matches("coin laser", &["coin", "Classic coin pickup."]));
        assert!(matches("", &["anything"]));
    }
}
