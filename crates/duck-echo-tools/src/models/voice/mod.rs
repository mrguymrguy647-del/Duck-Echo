//! Shared Voice Designer operations for Studio, CLI and MCP.
//! Library publication and project edits are separate, explicit commands.
mod design;
mod library;
mod render;
mod scene;

pub use design::{Delivery, Design, Line, Palette, LIMITS};
pub use library::{Pin, HOME};
pub use render::playback;
pub use scene::Scene;

use super::{failure, registry, speech, Result, Session};
use crate::history::Who;
use crate::root::Root;
use library::{Library, Package};
use serde::Deserialize;
use serde_json::{json, Value};

fn invalid(path: &str, why: &str) -> Value {
    failure(
        "invalid_argument",
        path,
        "Invalid Voice Designer request.",
        why,
    )
}

/// Bound the transport before JSON parsing, then check the serialized object
/// for calls arriving through an existing MCP session or the Studio.
pub const MAX_REQUEST_BYTES: usize = 32 * 1024;

fn oversized() -> Value {
    invalid("arguments", "Keep the encoded request within 32 KiB.")
}

/// Availability of the library is an independent host opt-in.
pub fn configured() -> bool {
    std::env::var_os(HOME).is_some()
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Propose {
        description: String,
    },
    Read {},
    Write {
        scene: Scene,
        expected: String,
    },
    Audition {
        expected: String,
    },
    Perform {
        expected: String,
    },
    Save {
        name: String,
        take: String,
        parent: Option<Pin>,
    },
    Duplicate {
        pin: Pin,
        name: String,
    },
    Rename {
        pin: Pin,
        name: String,
    },
    List {
        #[serde(default)]
        query: String,
        #[serde(default)]
        offset: usize,
    },
    Get {
        pin: Pin,
    },
    Compare {
        pin: Pin,
        other: Pin,
    },
    Export {
        pin: Pin,
    },
    Inspect {
        package: Package,
    },
    Import {
        package: Package,
        #[serde(default)]
        as_new: bool,
    },
}

fn dispatch(session: &mut Session, root: &Root, who: Who, args: &Value) -> Result<Value> {
    if args
        .pointer("/scene/lines")
        .and_then(Value::as_array)
        .is_some_and(|lines| lines.iter().any(|l| l.get("emphasis").is_some()))
    {
        return Err(design::unsupported());
    }
    let cmd: Request = serde_json::from_value(args.clone()).map_err(|e| {
        invalid(
            "arguments",
            &format!("Check the fields for one voice operation. {e}"),
        )
    })?;
    let lib = Library::open(root)?;
    let resources = || render::resources(session.home.as_ref().ok());
    match cmd {
        Request::Propose { description } => {
            let design = Design::propose(description);
            design.validate()?;
            Ok(
                json!({"design":design,"state_hint":"approximate_recreation","limits":LIMITS,
                "candidates":design.candidates()}),
            )
        }
        Request::Read {} => {
            let (scene, token) = scene::load(root, None)?;
            let mut view = scene::view(&scene, token);
            view["resources"] = resources();
            Ok(view)
        }
        Request::Write { scene, expected } => scene::write(root, &lib, who, &expected, scene),
        Request::Audition { ref expected } | Request::Perform { ref expected } => {
            let (scene, token) = scene::load(root, Some(expected))?;
            render::start(
                session,
                lib,
                scene,
                token,
                matches!(cmd, Request::Audition { .. }),
            )
        }
        Request::Save { name, take, parent } => lib.save(name, take, parent.as_ref()),
        Request::Duplicate { pin, name } => lib.copy(&pin, name, false),
        Request::Rename { pin, name } => lib.copy(&pin, name, true),
        Request::List { query, offset } => {
            if query.len() > 240 || offset > 512 {
                return Err(invalid(
                    "query",
                    "Search with up to 240 bytes and an offset of 0 to 512.",
                ));
            }
            let q = query.to_ascii_lowercase();
            let entries: Vec<_> = lib
                .entries()?
                .into_iter()
                .filter(|e| {
                    let p = e.profile();
                    [&p.name, &p.id, &p.design.description]
                        .iter()
                        .any(|s| s.to_ascii_lowercase().contains(&q))
                })
                .collect();
            let profiles: Vec<_> = entries
                .iter()
                .skip(offset)
                .take(20)
                .map(|e| e.info())
                .collect();
            Ok(
                json!({"total":entries.len(),"profiles":profiles,"offset":offset,"resources":resources()}),
            )
        }
        Request::Get { pin } => {
            let entry = lib.get(&pin)?;
            let mut out = entry.info();
            let status = resources();
            let available = status["missing"] == json!([]);
            let preview = if let Some(t) = &entry.take {
                let (design, _) = lib.take(t)?;
                if design != entry.profile().design {
                    return Err(invalid(
                        "take",
                        "The saved preview does not belong to this profile.",
                    ));
                }
                Some(format!("auditions/take-{t}.wav"))
            } else {
                None
            };
            out["preview_file"] = json!(preview);
            out["resources"] = status;
            out["speaker_state"] = if available {
                "saved_speaker"
            } else if preview.is_some() {
                "preview_only"
            } else {
                "unavailable"
            }
            .into();
            out["verification"]="Exact speaker recipe. Asset integrity and runtime checked on generation. Perceived continuity needs listening.".into();
            Ok(out)
        }
        Request::Compare { pin, other } => {
            let a = lib.get(&pin)?;
            let b = lib.get(&other)?;
            Ok(
                json!({"left":a.info(),"right":b.info(),"same_speaker_settings":
                a.profile().provider==b.profile().provider&&a.profile().weights_bp==b.profile().weights_bp}),
            )
        }
        Request::Export { pin } => Ok(
            json!({"package":lib.get(&pin)?.package,"resources":resources(),
            "excluded":["private audio","scene dialogue","model files","runtime","local paths"]}),
        ),
        Request::Inspect { package } => {
            package.check()?;
            Ok(json!({"package":package,"resources":resources(),"preview_included":false}))
        }
        Request::Import { package, as_new } => {
            let mut out = lib.import(package, as_new)?;
            out["resources"] = resources();
            Ok(out)
        }
    }
}

impl Session {
    /// Submit a bounded library/project action or a supervised speech job.
    /// Poll status on this same session until pending becomes false.
    pub fn voice(&mut self, root: &Root, who: Who, args: &Value) -> Value {
        if library::bytes(args).len() > MAX_REQUEST_BYTES {
            return self.response(&Value::Null, Err(oversized()));
        }
        if matches!(args["action"].as_str(), Some("status" | "cancel")) {
            return self.call(args);
        }
        let result = if self.pending.is_some() {
            Err(failure(
                "busy",
                "job",
                "A model result is outstanding.",
                "Call status or cancel this job by number.",
            ))
        } else {
            dispatch(self, root, who, args)
        };
        self.response(args, result)
    }
}

/// One-shot use on a CLI or a Studio storage thread. The host supplies
/// both trusted roots. No file or model operations belong on a UI frame.
pub fn execute(root: &Root, who: Who, args: &Value) -> Value {
    let mut session = Session::new(root.dir(), root.duck_forge().map(|f| f.dir()));
    let reply = session.voice(root, who, args);
    if reply["pending"] == true && reply["ok"] == true {
        session.blocking(&json!({"action":"status"}))
    } else {
        reply
    }
}

/// A one-shot command from a UTF-8 transport, with the same refusal as MCP.
pub fn execute_json(root: &Root, who: Who, input: &str) -> Value {
    let error = if input.len() > MAX_REQUEST_BYTES {
        oversized()
    } else {
        match serde_json::from_str(input) {
            Ok(args) => return execute(root, who, &args),
            Err(_) => invalid("arguments", "Pass one voice operation as JSON."),
        }
    };
    let session = Session::new(root.dir(), root.duck_forge().map(|f| f.dir()));
    session.response(&Value::Null, Err(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_requests_fail_before_library_or_job_access() {
        let dir = tempfile::tempdir().unwrap();
        let root = Root::new(dir.path()).unwrap();
        let mut session = Session::new(root.dir(), None);
        for action in ["list", "status", "cancel"] {
            let args = json!({"action":action,"query":"a".repeat(MAX_REQUEST_BYTES)});
            let cli = execute_json(&root, Who::Agent, &args.to_string());
            assert_eq!(cli, session.voice(&root, Who::Agent, &args));
            assert_eq!(cli["errors"][0]["code"], "invalid_argument");
            assert_eq!(cli["errors"][0]["path"], "arguments");
            assert_eq!(cli["pending"], false);
        }
        let invalid = execute_json(&root, Who::Person, "{");
        assert_eq!(invalid["ok"], false);
    }
}
