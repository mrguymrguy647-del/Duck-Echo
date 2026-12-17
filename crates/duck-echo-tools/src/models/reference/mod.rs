//! A private, operator-managed library with a separate scoped client protocol.
//! Separate from synthetic profiles, recipes, projects and the MCP transport.
pub(super) mod client;
mod store;
#[cfg(test)]
mod tests;
mod wav;
mod worker;
use crate::asset::sha256_hex;
use crate::root::Root;
pub use client::{audition, configured, execute, local, Progress};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use store::*;

type Result<T> = std::result::Result<T, Value>;
const LIMIT: u64 = 4 * 1024 * 1024;
/// Operator-controlled library. Neither a tool nor a scene selects this path.
pub const HOME: &str = "DUCK_ECHO_CLONE_HOME";

fn err(code: &str, field: &str, fix: &str) -> Value {
    json!({"ok":false,"errors":[{"code":code,"path":field,"message":"Reference voice request refused.","suggestion":fix}],"warnings":[]})
}
fn io_error(_: std::io::Error) -> Value {
    err(
        "storage",
        "private_home",
        "Use a private writable local directory. Check free space and file permissions.",
    )
}
fn unavailable() -> Value {
    err(
        "unavailable",
        "id",
        "Choose an active voice or enroll the speaker again with permission.",
    )
}
fn integrity() -> Value {
    err(
        "integrity",
        "id",
        "The saved voice is damaged. Revoke it and enroll again.",
    )
}
fn invalid() -> Value {
    err(
        "invalid_request",
        "request",
        "Check fields, scope, and permission. Use the local operator interface.",
    )
}
fn bad_home() -> Value {
    err(
        "unsafe_home",
        "private_home",
        "Use a private absolute folder outside projects, Git worktrees and shared folders, without links.",
    )
}
fn new_id() -> Result<String> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random)
        .map_err(|_| err("random", "id", "OS randomness is unavailable."))?;
    Ok(random.iter().map(|i| format!("{i:02x}")).collect())
}
fn id_valid(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
fn name_valid(s: &str) -> bool {
    (1..=40).contains(&s.len())
        && s.trim() == s
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" _-".contains(&c))
}
fn now() -> Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| err("clock", "system", "Check the computer clock."))
}
fn local_absolute(p: &Path) -> bool {
    #[cfg(windows)]
    let local = matches!(p.components().next(), Some(std::path::Component::Prefix(c)) if matches!(c.kind(),std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
        && !p.components().any(|v| matches!(v, std::path::Component::Normal(name) if name.to_string_lossy().contains(':')));
    #[cfg(not(windows))]
    let local = !p.to_string_lossy().starts_with(r"\\");
    p.is_absolute()
        && local
        && !p.to_string_lossy().starts_with("//")
        && !p
            .components()
            .any(|s| matches!(s, std::path::Component::ParentDir))
}
fn link(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    m.file_type().is_symlink()
}
fn plain_dir(p: &Path) -> bool {
    local_absolute(p)
        && p.ancestors()
            .all(|a| fs::symlink_metadata(a).is_ok_and(|m| m.is_dir() && !link(&m)))
}
fn plain_file(p: &Path) -> bool {
    p.parent().is_some_and(plain_dir)
        && fs::symlink_metadata(p).is_ok_and(|m| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.nlink() != 1 {
                    return false;
                }
            }
            m.is_file() && !link(&m)
        })
}
fn read_limited(p: &Path, cap: u64) -> Result<Vec<u8>> {
    if !plain_file(p) {
        return Err(integrity());
    }
    let mut b = Vec::new();
    File::open(p)
        .map_err(io_error)?
        .take(cap + 1)
        .read_to_end(&mut b)
        .map_err(io_error)?;
    if b.len() as u64 > cap {
        return Err(err(
            "oversize",
            "audio",
            "Use a short PCM WAV without artwork.",
        ));
    }
    Ok(b)
}
fn save(p: &Path, b: &[u8]) -> Result<()> {
    let mut f = File::create_new(p).map_err(io_error)?;
    f.write_all(b).and_then(|_| f.sync_all()).map_err(io_error)
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Permission {
    SelfVoice,
    SpeakerAuthorized,
}

#[derive(Deserialize, Serialize, Copy, Clone, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
enum Purpose {
    #[default]
    Audition,
    GamePreview,
    VideoPreview,
}
#[derive(Deserialize, Serialize, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Direction {
    Neutral,
    Restrained,
    Triumphant,
    Calm,
    Urgent,
    Amused,
}
impl Direction {
    fn prompt(self, s: &str) -> String {
        let cue = match self {
            Self::Neutral => return s.into(),
            Self::Restrained => {
                "quiet confidence, controlled and intimate, pause slightly before the final word"
            }
            Self::Triumphant => {
                "barely contained triumph, opening up exuberantly on the final word"
            }
            Self::Calm => "calm, gentle and reassuring",
            Self::Urgent => "urgent and tense, speak quickly",
            Self::Amused => "amused, with a smile",
        };
        format!("({cue}){s}")
    }
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Pin {
    id: String,
    revision: u32,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Line {
    text: String,
    direction: Direction,
}
fn words(s: &str, limit: usize) -> bool {
    s.len() <= limit
        && s.trim() == s
        && s.bytes().any(|b| b.is_ascii_alphabetic())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" .,!?'\"-:".contains(&c))
}
fn consent(confirmed: bool) -> Result<()> {
    if !confirmed {
        return Err(err(
            "permission_required",
            "confirm_private_local_use",
            "Confirm permission for this project, purpose and any agent or transcript use.",
        ));
    }
    Ok(())
}
fn stale() -> Value {
    err(
        "conflict",
        "pin",
        "The authorization changed. Refresh the list and check the exact revision before using it.",
    )
}
fn key(path: &Path) -> Result<String> {
    // Canonical filesystem identity, never a project-supplied label or file.
    let path = path.canonicalize().map_err(io_error)?;
    let meta = path.metadata().map_err(io_error)?;
    if !meta.is_dir() {
        return Err(bad_home());
    }
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", meta.dev(), meta.ino())
    };
    #[cfg(windows)]
    let identity = {
        use std::os::windows::fs::MetadataExt;
        meta.creation_time().to_string()
    };
    #[cfg(not(any(windows, unix)))]
    let identity = String::new();
    let mut b = path.as_os_str().as_encoded_bytes().to_vec();
    b.push(0);
    b.extend_from_slice(identity.as_bytes());
    Ok(sha256_hex(&b))
}
fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}
pub(crate) fn overlaps_home(root: &Path) -> bool {
    std::env::var_os(HOME)
        .map(PathBuf::from)
        .is_some_and(|h| h.is_absolute() && overlaps(root, &h.canonicalize().unwrap_or(h)))
}

// A project selected in another application can be outside this Root.
// Refuse Git worktrees too, including linked worktrees with a .git file.
fn inside_checkout(path: &Path) -> bool {
    path.ancestors().any(|p| {
        let marker = p.join(".git");
        // Some hosts reserve empty, read-only .git directories. A real
        // checkout has metadata. Treat unreadable directories as unsafe.
        match marker.symlink_metadata() {
            Ok(m) if m.is_dir() && !link(&m) => {
                fs::read_dir(marker).map_or(true, |mut d| d.next().is_some())
            }
            Ok(_) => true,
            Err(e) => !matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ),
        }
    })
}
fn validate_home(root: &Root, home: &Path) -> Result<()> {
    if !plain_dir(home) || home.parent().is_none() {
        return Err(bad_home());
    }
    let home = home.canonicalize().map_err(io_error)?;
    if inside_checkout(&home)
        || overlaps(&home, root.dir())
        || root
            .own_dir()
            .canonicalize()
            .is_ok_and(|p| overlaps(&home, &p))
        || root.duck_forge().is_some_and(|f| overlaps(&home, f.dir()))
    {
        return Err(bad_home());
    }
    for var in [
        super::voice::HOME,
        super::registry::HOME,
        "DUCK_ECHO_EAR_HOME",
        "DUCK_ECHO_VOXCPM2_DIR",
        "DUCK_ECHO_CLONE_PYTHON",
    ] {
        if let Some(p) = std::env::var_os(var).map(PathBuf::from) {
            if overlaps(&home, &p.canonicalize().unwrap_or(p)) {
                return Err(bad_home());
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if home.metadata().map_err(io_error)?.permissions().mode() & 0o077 != 0 {
            return Err(err(
                "unsafe_home",
                "private_home",
                "Use an owner-only private directory (mode 0700).",
            ));
        }
    }
    Ok(())
}
fn home(root: &Root) -> Result<PathBuf> {
    let h=std::env::var_os(HOME).map(PathBuf::from).ok_or_else(||err("no_store","private_home","Set DUCK_ECHO_CLONE_HOME to an existing private local folder outside projects, then restart."))?;
    validate_home(root, &h)?;
    Ok(h)
}

// Only local human interfaces call this protocol. It is deliberately disjoint
// from the typed client request accepted from CLI and MCP.
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Operator {
    List {},
    Enroll {
        name: String,
        wav: PathBuf,
        permission: Permission,
        confirm_private_local_use: bool,
        purpose: Purpose,
        allow_agent: bool,
        exact_transcript: Option<String>,
        reviewed: Option<String>,
    },
    Approve {
        pin: Pin,
        purpose: Purpose,
        allow_agent: bool,
        confirm_private_local_use: bool,
    },
    Revoke {
        id: String,
    },
}
fn parse<T: serde::de::DeserializeOwned>(request: &[u8]) -> Result<T> {
    if request.len() > 8192 {
        return Err(invalid());
    }
    serde_json::from_slice(request).map_err(|_| invalid())
}
fn admin(root: &Root, h: &Path, req: Operator) -> Result<Value> {
    validate_home(root, h)?;
    let s = Store(h);
    let project = key(root.dir())?;
    match req {
        Operator::List {} => s.list(&project, true),
        Operator::Revoke { id } => s.revoke(&id),
        Operator::Enroll {
            name,
            wav,
            permission,
            confirm_private_local_use,
            purpose,
            allow_agent,
            exact_transcript,
            reviewed,
        } => {
            consent(confirm_private_local_use)?;
            let (data, rate, frames) = wav::check(&read_source(root, h, &wav)?, true)?;
            if reviewed.is_some_and(|x| x != sha256_hex(&data)) {
                return Err(err(
                    "changed",
                    "wav",
                    "The recording changed. Recheck it before saving.",
                ));
            }
            s.enroll(
                Enrollment {
                    name,
                    permission,
                    exact_transcript,
                    grant: Grant {
                        project,
                        purpose,
                        agent: allow_agent,
                    },
                },
                data,
                rate,
                frames,
            )
        }
        Operator::Approve {
            pin,
            purpose,
            allow_agent,
            confirm_private_local_use,
        } => {
            consent(confirm_private_local_use)?;
            s.approve(
                &pin,
                Grant {
                    project,
                    purpose,
                    agent: allow_agent,
                },
            )
        }
    }
}
fn read_source(root: &Root, home: &Path, path: &Path) -> Result<Vec<u8>> {
    if !plain_file(path)
        || path.canonicalize().map_or(true, |p| {
            inside_checkout(&p)
                || p.starts_with(root.dir())
                || p.starts_with(home.canonicalize().unwrap_or_default())
                || root.duck_forge().is_some_and(|f| p.starts_with(f.dir()))
        })
    {
        return Err(err(
            "invalid_input",
            "wav",
            "Choose a regular local WAV outside the library, project and Git worktrees.",
        ));
    }
    read_limited(path, LIMIT)
}

/// Local operator example, bound to its current project. Never call from MCP.
pub fn operator(home: &Path, request: &[u8]) -> Value {
    let run = || {
        let req = parse(request)?;
        let root = Root::new(Path::new(".")).map_err(|_| bad_home())?;
        admin(&root, home, req)
    };
    run().unwrap_or_else(|e| e)
}
