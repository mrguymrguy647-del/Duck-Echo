//! One shared draft per project. The library is never a target of Undo.
use super::{invalid, library::Library, speech, Design, Line, Pin, Result, LIMITS};
use crate::asset::sha256_hex;
use crate::history::Who;
use crate::project::{Plan, Project};
use crate::root::Root;
use crate::{transaction, ToolError};
use duck_echo_core::{Code, Issue};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const FILE: &str = "dialogue.echo";
const MAX: u64 = 16384;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
/// Private dialogue document stored with shared project history.
pub struct Scene {
    /// Schema version, currently one.
    pub version: u8,
    /// Editable design for auditions. Independent of the pinned performer.
    pub design: Design,
    /// Short, synthetic recognition line.
    pub audition: String,
    #[serde(deserialize_with = "Option::deserialize")]
    /// Speaker used for performances, if selected.
    pub pin: Option<Pin>,
    /// One to six directed lines.
    pub lines: Vec<Line>,
}
impl Default for Scene {
    fn default() -> Self {
        Self {
            version: 1,
            design: Design::propose("A warm, energetic adventurer.".into()),
            audition: "I know a shortcut, if you're willing to get a little wet.".into(),
            pin: None,
            lines: vec![Line {
                text: "The path leads down to the river.".into(),
                ..Default::default()
            }],
        }
    }
}

impl Scene {
    pub(super) fn validate(&self) -> Result<()> {
        if self.version != 1 {
            return Err(invalid("scene.version", "Use voice scene version 1."));
        }
        self.design.validate()?;
        if let Some(pin) = &self.pin {
            pin.check()?;
        }
        if self.audition.len() > 59 || speech::validate("kokoro-v1", &self.audition).is_err() {
            return Err(invalid(
                "scene.audition",
                "Use up to 59 English characters for the three-way audition. Spell out numbers.",
            ));
        }
        if self.lines.is_empty() || self.lines.len() > 6 {
            return Err(invalid("scene.lines", "Use one to six lines."));
        }
        self.plan(None)?;
        Ok(())
    }

    // The scene validator also enforces the total text, speed and silence limits.
    pub(super) fn plan(&self, speakers: Option<&[Design]>) -> Result<speech::Plan> {
        let (lines, blends): (Vec<Value>, Vec<Value>) = match speakers {
            Some(designs) => designs
                .iter()
                .map(|d| (json!({"text":self.audition}), d.blend()))
                .unzip(),
            None => self
                .lines
                .iter()
                .map(|l| {
                    (
                        json!({"text":l.text,"pause_after_ms":l.pause_after_ms,
                "speed":f64::from(l.pace())/100.}),
                        self.design.blend(),
                    )
                })
                .unzip(),
        };
        let scene = serde_json::from_value(json!({"lines":lines}))
            .map_err(|_| invalid("scene", "Check the direction fields."))?;
        speech::Plan::designed(scene, blends)
    }
}

fn error(root: &Root, e: ToolError) -> Value {
    let mut report = json!(e.into_report());
    for issue in report["errors"].as_array_mut().into_iter().flatten() {
        if let Some(msg) = issue["message"].as_str() {
            issue["message"] = root.scrub(msg).into();
        }
    }
    report
}
fn token(text: Option<&str>) -> String {
    text.map(|s| sha256_hex(s.as_bytes()))
        .unwrap_or_else(|| "new".to_owned())
}
fn mismatch() -> ToolError {
    ToolError::issue(
        Issue::error(Code::Conflict, "expected", "The shared scene changed.")
            .suggest("Read the scene again and reconcile the changes before saving."),
    )
}
fn bounded(root: &Root) -> Result<()> {
    let path = transaction::document(root, FILE).map_err(|e| error(root, e))?;
    if transaction::no_link(&path).map_err(|e| error(root, e))? {
        super::registry::regular(&path, "scene", false)?;
        if path.metadata().map_or(true, |m| m.len() > MAX) {
            return Err(invalid(
                "scene",
                "Keep dialogue.echo under 16 KiB. Preserve the existing file.",
            ));
        }
    }
    Ok(())
}
pub(super) fn load(root: &Root, expected: Option<&str>) -> Result<(Scene, String)> {
    let project = Project::new(root);
    let _guard = project.read_lock().map_err(|e| error(root, e))?;
    bounded(root)?;
    let text = transaction::read_text(&root.dir().join(FILE)).map_err(|e| error(root, e))?;
    let current = token(text.as_deref());
    if expected.is_some_and(|v| v != current) {
        return Err(error(root, mismatch()));
    }
    let scene = match text {
        Some(t) => serde_json::from_str::<Scene>(&t).map_err(|_| {
            invalid(
                "scene",
                "Invalid dialogue.echo. Preserve it and check the version and fields.",
            )
        })?,
        None => Scene::default(),
    };
    scene.validate()?;
    Ok((scene, current))
}
pub(super) fn view(scene: &Scene, token: String) -> Value {
    json!({"scene":scene,"token":token,"file":FILE,"limits":LIMITS,
        "direction":scene.lines.iter().map(Line::applied).collect::<Vec<_>>()})
}
pub(super) fn write(
    root: &Root,
    lib: &Library,
    who: Who,
    expected: &str,
    scene: Scene,
) -> Result<Value> {
    let (old, _) = load(root, Some(expected))?;
    scene.validate()?;
    if let Some(pin) = &scene.pin {
        if old.pin != scene.pin {
            lib.get(pin)?;
        }
    }
    let text = serde_json::to_string_pretty(&scene).unwrap() + "\n";
    let change = Project::new(root)
        .apply(&[FILE.to_owned()], who, None, |docs| {
            if token(docs[0].as_deref()) != expected {
                return Err(mismatch());
            }
            Ok(Plan {
                title: "Edit voice scene".into(),
                writes: vec![(FILE.into(), Some(text.clone()))],
            })
        })
        .map_err(|e| error(root, e))?;
    let mut reply = view(&scene, token(Some(&text)));
    reply
        .as_object_mut()
        .unwrap()
        .extend(json!(change).as_object().unwrap().clone());
    Ok(reply)
}
