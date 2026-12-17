//! Append-only records. Only a synced, published revision is selectable.
//! A local take is evidence that a particular blend was actually rendered.
//! Portable profiles never contain preview audio, text or a local file name.
use super::{design, failure, invalid, registry, speech, Design, Result};
use crate::asset::sha256_hex;
use crate::root::Root;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Host variable naming an existing private library.
pub const HOME: &str = "DUCK_ECHO_VOICE_HOME";
const LIMIT: u64 = 16 * 1024;
const MAX_PROFILES: usize = 512;

pub(super) fn bytes(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("bounded voice record")
}
fn hash(value: &impl Serialize) -> String {
    sha256_hex(&bytes(value))
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn io() -> Value {
    failure(
        "voice_io",
        HOME,
        "Cannot access private voice storage.",
        "Check local permissions, free space and atomic no-replace support. Keep existing records.",
    )
}
fn damaged() -> Value {
    failure(
        "integrity",
        "profile",
        "Voice data does not match its revision or digest.",
        "Keep the original and restore from a verified backup. No fallback was selected.",
    )
}
fn conflict() -> Value {
    failure("conflict","pin","This voice revision already exists or has changed.","Refresh and compare the revisions. Cancel the import or explicitly request a new ID with as_new.")
}
fn missing() -> Value {
    failure(
        "missing_voice",
        "pin",
        "The requested voice or audition is unavailable.",
        "Check the ID, revision and library. Import the exact profile if needed.",
    )
}
fn id() -> Result<String> {
    let mut b = [0; 16];
    getrandom::fill(&mut b).map_err(|_| io())?;
    Ok(format!("{:032x}", u128::from_ne_bytes(b)))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
/// Exact library reference. Never follow a display name or a moving latest version.
pub struct Pin {
    /// Stable 128-bit identifier in lowercase hex.
    pub id: String,
    /// One-based immutable revision.
    pub revision: u32,
    /// Digest of the canonical portable payload.
    pub sha256: String,
}
impl Pin {
    pub(super) fn check(&self) -> Result<()> {
        if !hex(&self.id, 32) || !hex(&self.sha256, 64) || self.revision == 0 {
            return Err(invalid(
                "pin",
                "Copy the complete pin returned by list or save.",
            ));
        }
        Ok(())
    }
    fn file(&self) -> String {
        format!("voice-{}-{}.json", self.id, self.revision)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub version: u8,
    /// Stable 128-bit identifier in lowercase hex.
    pub id: String,
    /// One-based immutable revision.
    pub revision: u32,
    pub name: String,
    pub design: Design,
    pub provider: Value,
    pub weights_bp: Value,
}
impl Profile {
    fn new(name: String, design: Design) -> Result<Self> {
        design::label(&name, "name", 60)?;
        design.validate()?;
        Ok(Self {
            version: 1,
            id: id()?,
            revision: 1,
            name,
            weights_bp: json!(design.weights()),
            design,
            provider: speech::identity(),
        })
    }
    pub fn pin(&self) -> Pin {
        Pin {
            id: self.id.clone(),
            revision: self.revision,
            sha256: hash(self),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Package {
    profile: Profile,
    sha256: String,
}
impl Package {
    fn new(profile: Profile) -> Self {
        Self {
            sha256: hash(&profile),
            profile,
        }
    }
    pub(super) fn check(&self) -> Result<()> {
        let p = &self.profile;
        if p.version != 1 {
            return Err(invalid(
                "profile.version",
                "Use an exported version 1 voice.",
            ));
        }
        design::label(&p.name, "profile.name", 60)?;
        p.design.validate()?;
        p.pin().check()?;
        if self.sha256 != hash(p) || p.weights_bp != json!(p.design.weights()) {
            return Err(damaged());
        }
        if p.provider != speech::identity() {
            return Err(failure(
                "unsupported_provider",
                "profile.provider",
                "Unknown model, runtime or asset digests.",
                "Use the exact pinned Kokoro release supported by this host.",
            ));
        }
        Ok(())
    }
}

// The local association is deliberately outside the portable checksum.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub package: Package,
    pub take: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    entry: Entry,
    sha256: String,
}
impl Entry {
    pub fn profile(&self) -> &Profile {
        &self.package.profile
    }
    pub fn info(&self) -> Value {
        json!({"profile":self.profile(),"pin":self.profile().pin(),"take":self.take})
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Take {
    version: u8,
    design: Design,
    provider: Value,
    wav_sha256: String,
}

pub(super) struct Library(pub(super) PathBuf);

pub(super) fn check_separate(home: &Path, other: &Path) -> Result<()> {
    if home.starts_with(other) || other.starts_with(home) {
        return Err(failure(
            "path_refused",
            HOME,
            "Voice storage overlaps a project or another store.",
            "Choose a separate private local folder and restart the host.",
        ));
    }
    Ok(())
}

pub(super) fn read(path: &Path, max: u64) -> Result<Vec<u8>> {
    if !path.try_exists().map_err(|_| io())? {
        return Err(missing());
    }
    registry::regular(path, "voice", false)?;
    let mut b = Vec::new();
    File::open(path)
        .and_then(|f| f.take(max + 1).read_to_end(&mut b))
        .map_err(|_| io())?;
    if b.len() as u64 > max {
        return Err(failure(
            "too_large",
            "voice",
            "Oversized record.",
            "Use a bounded Duck Echo voice record.",
        ));
    }
    Ok(b)
}

impl Library {
    pub fn open(root: &Root) -> Result<Self> {
        let disabled = || {
            failure("not_configured",HOME,"Voice library disabled.","Set DUCK_ECHO_VOICE_HOME to an existing absolute private folder outside all projects and models. Restart the host.")
        };
        let path = std::env::var_os(HOME)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(disabled)?;
        registry::regular(&path, HOME, true).map_err(|_| disabled())?;
        let home = path.canonicalize().map_err(|_| disabled())?;
        if crate::models::reference::overlaps_home(&home) {
            return Err(disabled());
        }
        check_separate(&home, root.dir())?;
        if let Some(f) = root.duck_forge() {
            check_separate(&home, f.dir())?;
        }
        if let Ok(other) = root.own_dir().canonicalize() {
            check_separate(&home, &other)?;
        }
        if let Some(other) =
            std::env::var_os(registry::HOME).and_then(|p| PathBuf::from(p).canonicalize().ok())
        {
            check_separate(&home, &other)?;
        }
        Ok(Self(home))
    }

    fn publish(&self, file: &str, data: &[u8]) -> Result<()> {
        let mut stage = tempfile::Builder::new()
            .prefix(".voice-")
            .tempfile_in(&self.0)
            .map_err(|_| io())?;
        stage
            .write_all(data)
            .and_then(|_| stage.as_file().sync_all())
            .map_err(|_| io())?;
        #[cfg(test)]
        tests::interrupt(&self.0, "staged");
        stage
            .into_temp_path()
            .persist_noclobber(self.0.join(file))
            .map_err(|e| {
                if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                    conflict()
                } else {
                    io()
                }
            })?;
        #[cfg(test)]
        tests::interrupt(&self.0, "committed");
        #[cfg(unix)]
        File::open(&self.0)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| {
                failure(
                    "check_commit",
                    "library",
                    "Directory sync failed after publication.",
                    "Refresh the library before retrying. A complete record may exist.",
                )
            })?;
        Ok(())
    }

    fn entry(&self, name: &str) -> Result<Entry> {
        let data = read(&self.0.join(name), LIMIT)?;
        let r: Record = serde_json::from_slice(&data).map_err(|_| damaged())?;
        if r.sha256 != hash(&r.entry) || r.entry.profile().pin().file() != name {
            return Err(damaged());
        }
        r.entry.package.check()?;
        Ok(r.entry)
    }
    pub fn get(&self, pin: &Pin) -> Result<Entry> {
        pin.check()?;
        let e = self.entry(&pin.file())?;
        if &e.profile().pin() != pin {
            return Err(conflict());
        }
        Ok(e)
    }

    // Enumerate at most 512 revisions. Do not open audio or load any model.
    pub fn entries(&self) -> Result<Vec<Entry>> {
        let mut values = Vec::new();
        for (i, file) in fs::read_dir(&self.0).map_err(|_| io())?.enumerate() {
            if i >= 8192 {
                return Err(io());
            }
            let name = file.map_err(|_| io())?.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("voice-") && name.ends_with(".json") {
                if values.len() >= MAX_PROFILES {
                    return Err(io());
                }
                values.push(self.entry(&name)?);
            }
        }
        values.sort_by_key(|e| {
            (
                e.profile().name.to_ascii_lowercase(),
                e.profile().id.clone(),
                std::cmp::Reverse(e.profile().revision),
            )
        });
        Ok(values)
    }

    fn write(&self, mut entry: Entry, parent: Option<&Pin>, import: bool) -> Result<Value> {
        // Serialize the head comparison with publication, even for imports
        // bringing nonconsecutive revisions from another installation.
        let lock = self.0.join("catalog.lock");
        match fs::symlink_metadata(&lock) {
            Ok(_) => registry::regular(&lock, "catalog", false)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(io()),
        }
        let guard = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock)
            .map_err(|_| io())?;
        fs4::FileExt::try_lock(&guard).map_err(|_| {
            failure(
                "busy",
                "catalog",
                "Another library writer is active.",
                "Wait for publication, then refresh.",
            )
        })?;
        let existing = self.entries()?;
        if let Some(pin) = parent {
            self.get(pin)?;
            if existing
                .iter()
                .any(|e| e.profile().id == pin.id && e.profile().revision > pin.revision)
            {
                return Err(conflict());
            }
            entry.package.profile.id = pin.id.clone();
            entry.package.profile.revision = pin.revision.checked_add(1).ok_or_else(conflict)?;
            entry.package.sha256 = hash(entry.profile());
        }
        entry.package.check()?;
        let pin = entry.profile().pin();
        if let Some(old) = existing
            .iter()
            .find(|e| e.profile().id == pin.id && e.profile().revision == pin.revision)
        {
            if import && old.profile() == entry.profile() {
                let mut reply = old.info();
                reply["reused"] = true.into();
                return Ok(reply);
            }
            return Err(conflict());
        }
        if existing.len() >= MAX_PROFILES {
            return Err(failure(
                "library_full",
                HOME,
                "The 512 revision limit was reached.",
                "Choose another private library. Preserve existing data.",
            ));
        }
        if let Some(t) = &entry.take {
            if self.take(t)?.0 != entry.profile().design {
                return Err(damaged());
            }
        }
        let data = bytes(&Record {
            sha256: hash(&entry),
            entry: entry.clone(),
        });
        if data.len() > LIMIT as usize {
            return Err(io());
        }
        self.publish(&pin.file(), &data)?;
        let mut reply = entry.info();
        reply["reused"] = false.into();
        Ok(reply)
    }
    pub fn save(&self, name: String, key: String, parent: Option<&Pin>) -> Result<Value> {
        let (design, _) = self.take(&key)?;
        self.write(
            Entry {
                package: Package::new(Profile::new(name, design)?),
                take: Some(key),
            },
            parent,
            false,
        )
    }
    pub fn copy(&self, pin: &Pin, name: String, rename: bool) -> Result<Value> {
        let old = self.get(pin)?;
        let p = Profile::new(name, old.profile().design.clone())?;
        self.write(
            Entry {
                package: Package::new(p),
                take: old.take,
            },
            rename.then_some(pin),
            false,
        )
    }
    pub fn import(&self, mut package: Package, as_new: bool) -> Result<Value> {
        package.check()?;
        if as_new {
            let p = package.profile;
            package = Package::new(Profile::new(p.name, p.design)?);
        }
        self.write(
            Entry {
                package,
                take: None,
            },
            None,
            true,
        )
    }

    // Keep audition history out of the bounded profile index. The
    // subdirectory is fixed by the host, never a caller-provided prefix.
    fn audio_store(&self, create: bool) -> Result<Library> {
        let dir = self.0.join("auditions");
        if create {
            match fs::create_dir(&dir) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(_) => return Err(io()),
            }
        }
        registry::regular(&dir, "auditions", true)?;
        Ok(Library(dir))
    }

    pub fn keep(&self, design: &Design, wav: &[u8]) -> Result<Value> {
        let audio = self.audio_store(true)?;
        let t = Take {
            version: 1,
            design: design.clone(),
            provider: speech::identity(),
            wav_sha256: sha256_hex(wav),
        };
        let key = hash(&t);
        let file = format!("take-{key}.wav");
        // Content-addressed. A retry can adopt the exact WAV orphaned by
        // an interruption. Only a complete matching receipt enables save.
        for (name, data) in [
            (file.clone(), wav),
            (format!("take-{key}.json"), &bytes(&t)[..]),
        ] {
            match audio.publish(&name, data) {
                Ok(()) => (),
                Err(e)
                    if e["errors"][0]["code"] == "conflict"
                        && read(&audio.0.join(&name), data.len() as u64)? == data => {}
                Err(e) => return Err(e),
            }
        }
        Ok(
            json!({"take":key,"file":format!("auditions/{file}"),"directory":HOME,"sha256":t.wav_sha256,"design":design,"weights_bp":design.weights()}),
        )
    }
    pub fn take(&self, key: &str) -> Result<(Design, Vec<u8>)> {
        if !hex(key, 64) {
            return Err(invalid(
                "take",
                "Use a take identifier from a completed audition.",
            ));
        }
        let audio = self.audio_store(false)?;
        let data = read(&audio.0.join(format!("take-{key}.json")), LIMIT)?;
        let t: Take = serde_json::from_slice(&data).map_err(|_| damaged())?;
        t.design.validate()?;
        if t.version != 1 || hash(&t) != key || t.provider != speech::identity() {
            return Err(damaged());
        }
        let wav = read(&audio.0.join(format!("take-{key}.wav")), 1440044)?;
        if sha256_hex(&wav) != t.wav_sha256 {
            return Err(damaged());
        }
        Ok((t.design, wav))
    }
}

#[cfg(test)]
mod tests;
