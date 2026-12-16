//! An immutable record per model ID in a user-selected, private local home.
use super::{failure, Result};
use crate::asset::sha256_hex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(super) const HOME: &str = "DUCK_ECHO_MODEL_HOME";
const MAX_RECORD: u64 = 8192;
const MAX_DATA: u64 = 65536;
const RAM: u64 = 64;
const VRAM: u64 = 0;

pub(super) fn budget() -> Value {
    json!({"ram_mib":RAM,"vram_mib":VRAM})
}

pub(super) fn home(project: &Path, forge: Option<&Path>) -> Result<PathBuf> {
    let missing = || {
        failure(
            "not_configured",
            HOME,
            "Model storage is disabled.",
            "Set an absolute, existing local model directory outside the project before launch.",
        )
    };
    let dir = std::env::var_os(HOME)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(missing)?;
    let dir = dir.canonicalize().map_err(|_| missing())?;
    if !dir.is_dir() {
        return Err(missing());
    }
    for boundary in std::iter::once(project).chain(forge) {
        let other = boundary.canonicalize().map_err(|_| missing())?;
        if dir.starts_with(&other) || other.starts_with(&dir) {
            return Err(missing());
        }
    }
    Ok(dir)
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    schema: u32,
    id: String,
    version: String,
    provider: String,
    operations: Vec<String>,
    license: String,
    ram_mib: Option<u64>,
    vram_mib: Option<u64>,
    files: Vec<Data>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Data {
    name: String,
    bytes: u64,
    sha256: String,
}

pub(super) fn check_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 48
        || !id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err(failure(
            "invalid_id",
            "arguments.id",
            "Invalid model ID.",
            "Use 1 to 48 lowercase ASCII letters, digits or hyphens.",
        ));
    }
    Ok(())
}

pub(super) fn regular(path: &Path, field: &str, directory: bool) -> Result<()> {
    let meta = fs::symlink_metadata(path).map_err(|_| {
        failure(
            "missing_file",
            field,
            "Missing or unreadable local model file or folder.",
            "Check the model ID, registration, files and permissions.",
        )
    })?;
    #[cfg(windows)]
    let link = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    };
    #[cfg(not(windows))]
    let link = meta.is_symlink();
    if link
        || (if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        })
    {
        return Err(failure(
            "path_refused",
            field,
            "Links and special files are refused.",
            "Use ordinary local directories and files.",
        ));
    }
    Ok(())
}

fn read(path: &Path, field: &str, limit: u64) -> Result<Vec<u8>> {
    regular(path, field, false)?;
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|_| {
            failure(
                "io",
                field,
                "Cannot read local model file.",
                "Check file permissions.",
            )
        })?;
    if bytes.len() as u64 > limit {
        return Err(failure(
            "too_large",
            field,
            "File exceeds the test provider limit.",
            "Use an 8 KiB or smaller manifest and at most 64 KiB of test data.",
        ));
    }
    Ok(bytes)
}

fn record(home: &Path, id: &str) -> PathBuf {
    home.join(format!("registered-{id}.json"))
}

fn invalid(path: &str, suggestion: &str) -> Value {
    failure(
        "invalid_manifest",
        path,
        "Invalid model manifest.",
        suggestion,
    )
}

impl Manifest {
    pub(super) fn open(home: &Path, id: &str, staged: bool) -> Result<Self> {
        check_id(id)?;
        let file = if staged {
            let dir = home.join(format!("model-{id}"));
            regular(&dir, "package", true)?;
            dir.join("manifest.json")
        } else {
            record(home, id)
        };
        let bytes = read(&file, "manifest", MAX_RECORD)?;
        let m: Self = serde_json::from_slice(&bytes).map_err(|e| {
            invalid(
                "manifest",
                &format!(
                    "Check schema 1 JSON at line {}, column {}.",
                    e.line(),
                    e.column()
                ),
            )
        })?;
        if m.schema != 1 {
            return Err(invalid("schema", "Use manifest schema 1."));
        }
        if m.id != id {
            return Err(invalid("id", "Match the staged folder and registered ID."));
        }
        if m.provider != "duck-test" {
            return Err(failure(
                "provider_unavailable",
                "provider",
                "Only the built-in duck-test provider is available.",
                "Use the test fixtures. No runtime will be installed.",
            ));
        }
        if m.operations != ["probe"] {
            return Err(invalid("operations", "Specify only the probe operation."));
        }
        for (key, val) in [("license", &m.license), ("version", &m.version)] {
            if val.trim().is_empty() || val.len() > 96 || val.chars().any(char::is_control) {
                return Err(invalid(
                    key,
                    "Supply non-empty, printable metadata up to 96 bytes.",
                ));
            }
        }
        if !(1..=8).contains(&m.files.len()) {
            return Err(invalid("files", "Supply one to eight tiny data files."));
        }
        let mut remaining = MAX_DATA;
        for (i, f) in m.files.iter().enumerate() {
            if !f.name.starts_with("data-")
                || f.name.len() > 64
                || f.name.ends_with('.')
                || !f
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-._".contains(&b))
                || m.files[..i].iter().any(|p| p.name == f.name)
            {
                return Err(invalid(
                    &format!("files[{i}].name"),
                    "Use distinct flat names starting with data- as in data-test.bin.",
                ));
            }
            if f.bytes == 0 || f.bytes > remaining {
                return Err(invalid(
                    &format!("files[{i}].bytes"),
                    "Use non-empty files totaling at most 65536 bytes.",
                ));
            }
            remaining -= f.bytes;
            if f.sha256.len() != 64 || !f.sha256.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(invalid(
                    &format!("files[{i}].sha256"),
                    "Supply 64 hexadecimal digits.",
                ));
            }
        }
        Ok(m)
    }

    pub(super) fn summary(&self) -> Value {
        json!({"id":self.id,"version":self.version,"provider":self.provider,"declared_mib":{"ram":self.ram_mib,"vram":self.vram_mib}})
    }

    pub(super) fn fingerprint(&self) -> String {
        sha256_hex(&serde_json::to_vec(self).expect("serializable manifest"))
    }

    pub(super) fn admit(&self) -> Result<()> {
        for (field, need, limit) in [
            ("ram_mib", self.ram_mib, RAM),
            ("vram_mib", self.vram_mib, VRAM),
        ] {
            let mut error = match need {
                None => failure(
                    "unknown_resources",
                    field,
                    "Memory requirement is unknown.",
                    "Use a package with declared requirements.",
                ),
                Some(n) if n > limit => failure(
                    "insufficient_resources",
                    field,
                    "Declaration exceeds the simulated test budget.",
                    "Choose a smaller verified test model.",
                ),
                _ => continue,
            };
            error["requested"] = self.summary();
            return Err(error);
        }
        Ok(())
    }

    // The worker keeps exactly the bytes it checked. It never reopens a
    // path for the probe. File order is part of the pinned manifest.
    pub(super) fn data(&self, home: &Path) -> Result<Vec<u8>> {
        let dir = home.join(format!("model-{}", self.id));
        regular(&dir, "package", true)?;
        let mut output = Vec::new();
        for (i, f) in self.files.iter().enumerate() {
            let bytes = read(&dir.join(&f.name), &format!("files[{i}].name"), MAX_DATA)?;
            let fix = "Restore the exact local data file and verify again.";
            if bytes.len() as u64 != f.bytes {
                return Err(failure(
                    "size_mismatch",
                    &format!("files[{i}].bytes"),
                    "File length differs from the manifest.",
                    fix,
                ));
            }
            if !sha256_hex(&bytes).eq_ignore_ascii_case(&f.sha256) {
                return Err(failure(
                    "checksum_mismatch",
                    &format!("files[{i}].sha256"),
                    "SHA-256 differs from the manifest.",
                    fix,
                ));
            }
            output.extend(bytes);
        }
        Ok(output)
    }

    pub(super) fn register(&self, home: &Path) -> Result<()> {
        let fail = || {
            failure(
                "registry_io",
                "registry",
                "Cannot publish the local record.",
                "Check permissions, free space and hard link support.",
            )
        };
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| fail())?;
        let tmp = home.join(format!("register-{:032x}.tmp", u128::from_ne_bytes(random)));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|_| fail())?;
        let target = record(home, &self.id);
        let publish = || -> Result<()> {
            let bytes = serde_json::to_vec(self).map_err(|_| fail())?;
            if bytes.len() as u64 > MAX_RECORD {
                return Err(invalid("manifest", "Shorten the manifest."));
            }
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| fail())?;
            drop(file);
            match fs::hard_link(&tmp, target) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if &Self::open(home, &self.id, false)? == self {
                        Ok(())
                    } else {
                        Err(failure(
                            "id_conflict",
                            "id",
                            "Another manifest already owns this ID.",
                            "Use a different ID. Existing records are immutable.",
                        ))
                    }
                }
                Err(_) => Err(fail()),
            }
        };
        let result = publish();
        let _ = fs::remove_file(tmp);
        result
    }
}

pub(super) fn list(home: &Path) -> Result<Value> {
    let fail = || {
        failure(
            "registry_io",
            "registry",
            "Cannot list the registry.",
            "Check model home permissions.",
        )
    };
    let mut ids = Vec::new();
    for entry in fs::read_dir(home).map_err(|_| fail())? {
        let name = entry.map_err(|_| fail())?.file_name();
        if let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_prefix("registered-"))
            .and_then(|s| s.strip_suffix(".json"))
        {
            check_id(id)?;
            ids.push(id.to_owned());
        }
    }
    ids.sort();
    let models = ids
        .iter()
        .map(|id| Manifest::open(home, id, false).map(|m| m.summary()))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"models":models}))
}
