//! The agent tools: definitions for `tools/list` and dispatch for
//! `tools/call`. All the work happens in `duck-echo-tools`; this file only
//! parses arguments, resolves paths against the root and shapes results.
//!
//! Every result is a JSON object, returned both as `structuredContent` and
//! as text; `picture: true` adds a PNG image block after the text. A failed
//! call sets `isError` and returns the validation report shape
//! (`{"ok": false, "errors": [...], "warnings": [...]}`), so an agent reads
//! a bad recipe and a bad argument the same way. Every error has a specific
//! code and a path: a recipe field (`layers[0].volume`) or the argument at
//! fault (`arguments.output`). Messages show paths relative to the root.

use duck_echo_audio::WavFormat;
use duck_echo_core::{load::did_you_mean, Code, Issue, Report};
use duck_echo_tools::commands;
use duck_echo_tools::edit::{self, EditOp};
use duck_echo_tools::history::Who;
use duck_echo_tools::project::{Plan, Project};
use duck_echo_tools::root::Root;
use duck_echo_tools::{instruments, measure, presets, Document, Options, RecipeRef, ToolError};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

/// What a tool call produced.
pub struct Outcome {
    value: Value,
    images: Vec<Vec<u8>>,
    is_error: bool,
}

impl Outcome {
    /// The MCP `CallToolResult`.
    pub fn into_result(self) -> Value {
        let mut content = vec![json!({ "type": "text", "text": self.value.to_string() })];
        for png in &self.images {
            content.push(json!({
                "type": "image",
                "data": base64(png),
                "mimeType": "image/png"
            }));
        }
        json!({
            "content": content,
            "structuredContent": self.value,
            "isError": self.is_error
        })
    }
}

/// Standard base64 with padding, for image content.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The report for a failure: paths relative to the root in every message,
/// and no issue without a path.
fn report_value(root: &Root, e: ToolError) -> Value {
    let mut report = e.at("arguments").into_report();
    for issue in report.errors.iter_mut().chain(report.warnings.iter_mut()) {
        issue.message = root.scrub(&issue.message);
        if let Some(Value::String(s)) = &mut issue.got {
            *s = root.scrub(s);
        }
    }
    to_value(&report)
}

fn arg_error(name: &str, code: Code, msg: impl Into<String>) -> ToolError {
    ToolError::issue(Issue::error(code, format!("arguments.{name}"), msg))
}

const RECIPE_SOURCE: &str = "Give the recipe (or song) either inline as `recipe` (a JSON object) or as `path` (a .toml/.json file relative to the server root, preset:NAME or instrument:NAME).";

const SONG_NOTE: &str = "A song works the same way as a recipe here: a document with `tracks` is a song (get_schema with kind \"song\" documents it), one with `layers` is a recipe.";

const NOTE_CHECK_NOTE: &str = "For a song, `note_check` compares the notes written with the notes heard: each track is rendered alone and every written note is listened for at its place. `notes_heard` of `notes_written` is in the summary; `tracks[].problems` lists each note that is `missing`, `quiet`, at a `wrong_pitch` (with the written and heard pitch and `cents_off`) or `uncertain` (too short to read), with its `path`, `bar` and `beat`.";

const LOUDNESS_NOTE: &str = "Loudness (`loudness_lufs`) is BS.1770 gated for sounds of 400 ms or more and an ungated K-weighted approximation for shorter ones (`loudness_method`, and `~` in the summary); compare short sounds with short sounds.";

const EXTRAS_NOTE: &str = "Options: `picture: true` adds a PNG (level over time above a spectrogram) as an image block; `per_layer: true` (recipes) adds `layers`, each layer analyzed alone as heard in the mix; `per_track: true` (songs) adds `tracks`, each track analyzed alone the same way; `solo`/`mute` hear only some layers (by number) or tracks (by name).";

fn recipe_props() -> Value {
    json!({
        "recipe": {
            "type": "object",
            "description": "A recipe as a JSON object, for example {\"version\": 0, \"layers\": [{\"source\": \"square\"}]}, or a song (an object with `tracks`). get_schema documents every field."
        },
        "path": {
            "type": "string",
            "description": "A recipe or song file (.toml or .json) relative to the server root, or preset:NAME. list_files shows the files."
        }
    })
}

fn extras_props() -> Value {
    json!({
        "brief": { "type": "boolean", "description": "Omit mix series with counts and keep up to five note problems. notes:true keeps every note. Omit brief for full output." },
        "picture": { "type": "boolean", "description": "Add a PNG picture of the sound as an image block: level over time (peak and RMS, onset ticks) above a log-frequency spectrogram. `picture` in the result describes its axes. Default false." },
        "per_layer": { "type": "boolean", "description": "Also analyze each heard layer on its own, at the gain, timing and length it has in the mix, in `layers`. Recipes only. Default false." },
        "per_track": { "type": "boolean", "description": "Also analyze each heard track on its own, at the gain, timing and length it has in the mix, in `tracks`. Songs only. Default false." },
        "notes": { "type": "boolean", "description": "List every written note of a song with what was heard for it, in `note_check.tracks[].notes`, not only the problems. Songs only. Default false." },
        "solo": { "type": "array", "items": { "type": ["integer", "string"] }, "description": "Hear only these, at their level in the full mix: layer numbers (indices into `layers`) for a recipe, track names for a song." },
        "mute": { "type": "array", "items": { "type": ["integer", "string"] }, "description": "Silence these: layer numbers for a recipe, track names for a song." }
    })
}

fn with(mut base: Value, extra: Value) -> Value {
    if let (Some(b), Some(e)) = (base.as_object_mut(), extra.as_object()) {
        for (k, v) in e {
            b.insert(k.clone(), v.clone());
        }
    }
    base
}

fn tool(
    name: &str,
    title: &str,
    description: &str,
    props: Value,
    required: &[&str],
    read_only: bool,
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": props,
            "required": required,
            "additionalProperties": false
        },
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

/// The `tools/list` entries: the original tools, then one tool per
/// command (see `duck_echo_tools::commands`), with the command's name and
/// arguments.
pub fn definitions(models: bool) -> Vec<Value> {
    let mut list = original_definitions();
    list.extend(commands::TABLE.iter().map(command_definition));
    if duck_echo_tools::models::reference::configured() {
        let mut reference=tool("reference","Reference voice",
            "List voices approved locally for this project. Get by exact pin. Speak with pin, purpose and one to six English lines, 480 characters total. Neutral has no cue. Use transcript_assisted only if available. Poll status or cancel by job number. The opaque take identifies private generated audio for local playback. Existing takes survive revocation.",
            json!({
                "action":{"type":"string","enum":["list","get","speak","status","cancel"]},
                "pin":{"type":"object","additionalProperties":false,"required":["id","revision"],"properties":{
                    "id":{"type":"string","pattern":"^[0-9a-f]{32}$"},"revision":{"type":"integer","minimum":1}}},
                "purpose":{"type":"string","enum":["audition","game_preview","video_preview"]},
                "lines":{"type":"array","minItems":1,"maxItems":6,"items":{
                    "type":"object","additionalProperties":false,"required":["text","direction"],"properties":{
                        "text":{"type":"string","minLength":1,"maxLength":240},
                        "direction":{"type":"string","enum":["neutral","restrained","triumphant","calm","urgent","amused"]}}}},
                "transcript_assisted":{"type":"boolean"},"job":{"type":"integer","minimum":1}
            }),&["action"],false);
        reference["annotations"]["idempotentHint"] = false.into();
        list.push(reference);
    }
    if duck_echo_tools::models::voice::configured() {
        let pin = json!({"type":"object","description":"Exact id, revision and sha256 returned together by list or save."});
        let mut voice=tool("voice","Voice Designer",
            "Private synthetic characters. Read returns scene and token. Propose suggests a blend from description. Write the complete version 1 scene with expected=token, including design, audition, pin (null until selected), and lines with text, delivery, pace_percent and pause_after_ms. Audition the saved draft with expected, then poll status. Save a returned take with name, optionally parent for a new revision. List by query. Get or export by pin. Inspect a package before import. Explicitly write a pin into the scene and perform with expected. Moods set pace only. Use edit_undo with the exact write revision. Library publication persists across Undo.",
            json!({
                "action":{"type":"string","enum":["propose","read","write","audition","perform","save","duplicate","rename","list","get","compare","export","inspect","import","status","cancel"]},
                "description":{"type":"string","maxLength":240},"scene":{"type":"object"},
                "expected":{"type":"string","maxLength":64},"name":{"type":"string","maxLength":60},
                "query":{"type":"string","maxLength":240},"offset":{"type":"integer","minimum":0,"maximum":512},
                "take":{"type":"string","pattern":"^[a-f0-9]{64}$"},"pin":pin,"other":pin,"parent":pin,
                "package":{"type":"object"},"as_new":{"type":"boolean"},"job":{"type":"integer","minimum":1}
            }),&["action"],false);
        voice["annotations"]["idempotentHint"] = false.into();
        voice["annotations"]["destructiveHint"] = true.into();
        list.push(voice);
    }
    if models {
        let mut model=tool("model","Offline models, speech and song previews",
            "After completion pass the returned review object to action review, then poll status. Checks PCM and any bound plan. Optional asr and ear require separate host opt-in. Opt-in song_preview uses night-pop-v1. Use plan_only to inspect the score without synthesis. Copy score into song.score to edit notes and render a set with lead and backing. Vocal mode uses Alemon 3.5 for noncommercial previews only. Instrumental uses a synth lead. Opt-in speech_preview takes id kokoro-v1 and English text. speech_scene takes id kokoro-v1 and scene with 1-6 lines, 180 characters including separators. Control speed, inserted pauses and synthetic voice preset only. No trained emotions. Returns a disposable WAV name under the model home, no project edits. Test provider actions: register staged model-ID by id. Inspect, verify, load or switch by id. Probe hashes loaded data by id. Poll status while pending or cancel by job. Unload only this session.",
            json!({
                "action":{"enum":["list","register","inspect","verify","load","switch","probe","speech_preview","speech_scene","song_preview","review","status","cancel","unload"],"type":"string"},
                "id":{"type":"string","pattern":"^[a-z0-9-]{1,48}$"},
                "text":{"type":"string","minLength":1,"maxLength":180,"description":"Speech preview only. English letters, spaces and basic punctuation. Spell out numbers."},
                "review":{"type":"object","additionalProperties":false,"required":["file","sha256"],
                    "description":"Copy the terminal review object. Use the original marker for song sets. Omit optional evidence to measure audio alone.",
                    "properties":{"file":{"type":"string","maxLength":64},"sha256":{"type":"string","pattern":"^[a-f0-9]{64}$"},
                        "speech":{"type":"object","description":"Unchanged speech receipt from the terminal reply."},
                        "legacy_plan":{"type":"object","description":"Explicit external timing for 5.4 sets only."},
                        "comparison":{"type":"object","description":"Alternative score v1 pitches on the same note grid."},
                        "asr":{"type":"boolean"},"ear":{"type":"boolean"}}},
                "plan_only":{"type":"boolean","description":"song_preview only. Resolve score and line timing without inference or WAVs."},
                "song":{"type":"object","required":["description","mode","duration_ms"],"additionalProperties":false,
                    "properties":{
                        "description":{"type":"string","enum":["nocturnal synth pop with glass keys","nocturnal synth pop with soft keys"]},
                        "mode":{"type":"string","enum":["vocal","instrumental"]},
                        "duration_ms":{"type":"integer","minimum":30000,"maximum":35000,"multipleOf":10},
                        "score":{"type":"object","additionalProperties":false,"required":["version","ticks_per_beat","notes"],
                            "properties":{"version":{"const":1},"ticks_per_beat":{"enum":[100,84000]},
                                "notes":{"type":"array","minItems":30,"maxItems":54,"description":"Ordered one-based line and syllable. Absolute vowel start and length in ticks. Synth lead plays MIDI + 12.",
                                "items":{"type":"object","required":["line","syllable","start","length","midi"],"additionalProperties":false,
                                    "properties":{"line":{"type":"integer","minimum":1,"maximum":6},"syllable":{"type":"integer","minimum":1,"maximum":9},
                                    "start":{"type":"integer","minimum":0},"length":{"type":"integer","minimum":1},
                                    "midi":{"type":"integer","minimum":48,"maximum":76}}}}
                            }},
                        "lyrics":{"type":"string","maxLength":360,"description":"Vocal only. Six lines of five to nine dictionary syllables."}
                    },
                    "oneOf":[{"properties":{"mode":{"const":"vocal"}},"required":["lyrics"]},
                             {"properties":{"mode":{"const":"instrumental"}},"not":{"required":["lyrics"]}}]},
                "scene":{"type":"object","required":["lines"],"additionalProperties":false,"properties":{
                    "style":{"enum":["original","alternate"],"default":"original"},
                    "lines":{"type":"array","minItems":1,"maxItems":6,"items":{
                        "type":"object","required":["text"],"additionalProperties":false,"properties":{
                            "text":{"type":"string","minLength":1,"maxLength":180},
                            "style":{"enum":["original","alternate"]},
                            "speed":{"type":"number","minimum":0.7,"maximum":1.3,"default":0.96},
                            "pause_after_ms":{"type":"integer","minimum":0,"maximum":2000,"default":0,"description":"Added silence in milliseconds. Zero on last line."}
                        }
                    }}
                }},
                "job":{"type":"integer","minimum":1},
                "timeout_ms":{"type":"integer","minimum":1,"maximum":180000,"description":"Milliseconds. Up to 180000 for song_preview only, 30000 for other actions."},
                "fault":{"type":"string","enum":["stall","crash"],"description":"Probe only, deliberately fail the test worker."}
            }), &["action"],false);
        model["annotations"]["idempotentHint"] = false.into();
        model["annotations"]["destructiveHint"] = true.into();
        list.push(model);
    }
    list
}

/// A command as an MCP tool.
fn command_definition(entry: &commands::Entry) -> Value {
    let read_only = !entry.changes_files && entry.name == "edit_history";
    json!({
        "name": entry.name,
        "title": entry.name.replace('_', " "),
        "description": commands::description(entry),
        "inputSchema": (entry.schema)(),
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": false,
            "idempotentHint": read_only,
            "openWorldHint": false
        }
    })
}

/// The tools from before commands existed.
fn original_definitions() -> Vec<Value> {
    let topics: Vec<&str> = duck_echo_tools::guide::TOPICS
        .iter()
        .map(|t| t.name)
        .collect();
    let topic_list: Vec<String> = duck_echo_tools::guide::TOPICS
        .iter()
        .map(|t| format!("`{}` ({})", t.name, t.about))
        .collect();
    vec![
        tool(
            "get_guide",
            "Read the guide",
            &format!("Read Duck Echo's guide or one of its reference pages, as Markdown. Call it with no arguments first: the guide shows the whole workflow for sound effects and music in one page. Topics: {}.", topic_list.join("; ")),
            json!({
                "topic": { "type": "string", "enum": topics, "description": "Which page. Default `guide`." }
            }),
            &[],
            true,
        ),
        tool(
            "get_schema",
            "Recipe or song schema",
            "The JSON Schema of a Duck Echo recipe (a sound) or song (music): every field with its description, default and allowed range. Read it before writing one by hand.",
            json!({ "kind": { "type": "string", "enum": ["recipe", "song"], "description": "Which schema. Default `recipe`." } }),
            &[],
            true,
        ),
        tool(
            "list_presets",
            "List presets",
            "List built-in presets: name, category (ui, pickup, weapon, impact, movement, alert, ambient), description and tags. Presets are good starting points, each levelled to its category's loudness target (`target_lufs`: impact -16, weapon -17, alert -18, pickup -19, movement -20, ui -22, ambient -24 LUFS). To keep a target through edits, set `master.normalize_lufs` to it.",
            json!({ "tag": { "type": "string", "description": "Only presets with this tag, for example `ui` or `explosion`. A tag no preset has is a `not_found` error that suggests the closest real tag and lists them all in `allowed`." } }),
            &[],
            true,
        ),
        tool(
            "get_preset",
            "Get a preset",
            "A preset's recipe as a JSON object (ready to pass to create, edit or render) and as its TOML source with comments.",
            json!({ "name": { "type": "string", "description": "Preset name from list_presets." } }),
            &["name"],
            true,
        ),
        tool(
            "list_instruments",
            "List instruments",
            "List the built-in instruments a song's track can name as `instrument`: piano, pad, bass, chip_lead, and the drum kit `drums` (whose notes are `kick`, `snare`, `hat`, `clap`; each piece is also an instrument of its own). Each entry has its description, `home` (the note its recipe is written at), `range` (the lowest and highest notes it sounds right at) and `target_lufs` (how loud it is alone). Anywhere a recipe path is accepted, `instrument:NAME` names one, so analyze or render can hear it alone.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "get_instrument",
            "Get an instrument",
            "A built-in instrument's recipe as a JSON object (ready to copy into a song's `instruments` table and change) and as its TOML source with comments, plus its home note, range and loudness target.",
            json!({ "name": { "type": "string", "description": "Instrument name from list_instruments. A kit is not one recipe; ask for its pieces." } }),
            &["name"],
            true,
        ),
        tool(
            "list_files",
            "List files",
            "List files and folders under the server root, or under one folder in it: each entry's path (relative to the root, ready to pass to other tools), kind (folder, recipe, audio, image, link, other), size in bytes and, for WAV files, length in seconds. Hidden files are skipped; at most 500 entries (`truncated` says when more exist).",
            json!({
                "path": { "type": "string", "description": "Folder to list, relative to the server root. Default: the root." },
                "recursive": { "type": "boolean", "description": "Include subfolders. Default true." }
            }),
            &[],
            true,
        ),
        tool(
            "validate",
            "Validate a recipe or song",
            &format!("Check a recipe or a song and report every problem in one call: unknown fields, bad values, wrong types and out-of-range numbers, each with its exact path (such as layers[0].pitch.start or tracks[1].notes[3].note), the allowed range or options, and a suggestion. The report is the answer, so an invalid document returns isError false with `ok: false`; isError is true only when the call itself fails (a missing file, a bad argument). {RECIPE_SOURCE} {SONG_NOTE}"),
            recipe_props(),
            &[],
            true,
        ),
        tool(
            "create",
            "Create a recipe file",
            "Validate a recipe or a song and save it as a file (.toml or .json by extension) relative to the server root, creating folders as needed. Give the document as `recipe`, or give `from` (preset:NAME, instrument:NAME, example:NAME or a file) to save a copy of it: the copy is named after its new file and its description says what it was copied from, and a TOML copy keeps its comments. Refuses an invalid document (returning its report) and refuses to replace an existing file unless `overwrite` is true. When a save changes a file, keep its `revision` and pass it as `expected_revision` to `edit_undo` to undo that save.",
            json!({
                "path": { "type": "string", "description": "File to write, ending in .toml or .json." },
                "recipe": { "type": "object", "description": "The recipe or song as a JSON object. Give this or `from`." },
                "from": { "type": "string", "description": "Copy this instead: preset:NAME, instrument:NAME, example:NAME (an example song: duck_craft_day, duck_craft_night or four_bars), or a recipe or song file relative to the server root. Give this or `recipe`." },
                "overwrite": { "type": "boolean", "description": "Replace an existing file. Default false." }
            }),
            &["path"],
            false,
        ),
        tool(
            "edit",
            "Edit a recipe",
            &format!("Change a recipe by path and validate the result. Each op is {{\"path\": \"layers[0].pitch.start\", \"value\": \"C5\"}} to set (an index equal to the array length appends; missing tables are created) or {{\"path\": \"effects[1]\", \"remove\": true}} to remove. Returns the edited recipe. When the file changes, keep the returned `revision` and pass it as `expected_revision` to `edit_undo` to undo that edit. A file is rewritten only if the result is valid (its comments and layout stay); an invalid result returns the report and changes nothing. Songs are edited the same way, with paths such as tracks[1].notes[3].note. {RECIPE_SOURCE}"),
            with(recipe_props(), json!({
                "ops": {
                    "type": "array",
                    "description": "Edits, applied in order.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "path": { "type": "string" },
                            "value": {},
                            "remove": { "type": "boolean" }
                        },
                        "required": ["path"],
                        "additionalProperties": false
                    }
                },
                "write": { "type": "boolean", "description": "Save the result back to `path`. Default true for files, false for inline recipes and presets." }
            })),
            &["ops"],
            false,
        ),
        tool(
            "render",
            "Render to WAV or OGG",
            &format!("Render a recipe or song to a WAV file (sound effects) or an OGG Vorbis file (music: smaller, for a game to stream; it is decoded again and checked, and a loop that would click after encoding is an error), and return the analysis of the result (including a one-line `summary`, `energy_over_time` and note `onsets`) and any render warnings. {LOUDNESS_NOTE} To hit a loudness target in one render, set `master.normalize_lufs`; it measures the same way. {EXTRAS_NOTE} With solo or mute the WAV holds only the heard layers or tracks. A song's result also has `song` (tempo, bars, and `song_frames`, the exact length of its bars in samples); a song with `loop: true` renders to exactly that length with its tail folded onto its start, and `loop_seam.clean` says the end joins the start without a click. With `per_track` or `notes`, render also returns `note_check` as analyze does. {RECIPE_SOURCE} {SONG_NOTE}"),
            with(with(recipe_props(), json!({
                "output": { "type": "string", "description": "File to write, relative to the server root: `.wav`, or `.ogg` for music." },
                "seed": { "type": "integer", "minimum": 0, "description": "Override the recipe seed." },
                "format": { "type": "string", "enum": ["pcm16", "pcm24", "float32"], "description": "WAV sample format. Default pcm16." },
                "quality": { "type": "number", "minimum": 0, "maximum": 10, "description": "OGG quality, 0 (smallest) to 10 (best), as oggenc -q. Default 4 (about 105 kbit/s for music). Only for an .ogg output." }
            })), extras_props()),
            &["output"],
            false,
        ),
        tool(
            "analyze",
            "Analyze a sound",
            &format!("Measure a sound without listening: a one-line `summary`, duration, peak, loudness, clipping, silence, attack, decay, crest factor, spectral centroid (brightness), tonality, a pitch track, `energy_over_time` (RMS in 20 slices) and note `onsets` (time and pitch of each new note or burst). {LOUDNESS_NOTE} Give `path` (a WAV file, recipe or song file, or preset:NAME) or an inline `recipe`, which is rendered in memory. {EXTRAS_NOTE} {SONG_NOTE} {NOTE_CHECK_NOTE}"),
            with(with(recipe_props(), json!({
                "path": { "type": "string", "description": "A WAV file, recipe or song file, or preset:NAME, relative to the server root. list_files shows the files." },
                "ear": { "type": "boolean", "description": "Also ask the Duck Ear (an optional listening program on this PC) what it hears: an `ear` section with a description and, for `expect.sounds_like`, a verdict (yes, no or unsure) that the expect line then uses. The Ear's answers are advice and can be wrong; the numbers stay as they are. Without the Ear, `ear.available` is false with the reason. Default false: analyze never waits for the Ear unless asked." }
            })), extras_props()),
            &[],
            true,
        ),
        tool(
            "compare",
            "Compare two sounds",
            &format!("What changed from `a` to `b`: a one-line summary (for example \"b is 3.0 LU louder, 20% brighter\"), b-minus-a deltas, waveform correlation, and both analyses. Each side is a path (WAV, recipe or song file, or preset:NAME) or an inline recipe or song object. The loudness delta is given only when both sides use the same loudness method. {LOUDNESS_NOTE}"),
            json!({
                "brief": { "type": "boolean", "description": "Omit both sounds' sample arrays with counts. Default false." },
                "a": { "description": "First sound: a path string, or a recipe or song object." },
                "b": { "description": "Second sound: a path string, or a recipe or song object." }
            }),
            &["a", "b"],
            true,
        ),
        tool(
            "variations",
            "Render variations",
            &format!("Render seeds 1..count of a recipe and analyze each, to pick a variant by its numbers. Seeds change noise and, when `variation` is above 0, jitter pitch and timing; `seeds_matter: false` means they would all sound the same. {RECIPE_SOURCE}"),
            with(recipe_props(), json!({
                "count": { "type": "integer", "minimum": 1, "maximum": duck_echo_tools::MAX_VARIATIONS, "description": "How many seeds. Default 8." },
                "variation": { "type": "number", "minimum": 0, "maximum": 1, "description": "Override the recipe's variation amount." },
                "output_dir": { "type": "string", "description": "Write <name>_seed<N>.wav files here. Without it nothing is written." }
            })),
            &[],
            false,
        ),
    ]
}

/// Check argument names against the tool's input schema.
fn check_args(name: &str, args: &Map<String, Value>) -> Result<(), ToolError> {
    let defs = original_definitions();
    let def = defs.iter().find(|d| d["name"] == name).expect("known tool");
    let props = def["inputSchema"]["properties"].as_object().expect("props");
    let known: Vec<String> = props.keys().cloned().collect();
    let mut report = Report::new();
    for k in args.keys() {
        if !props.contains_key(k) {
            let mut issue = Issue::error(
                Code::UnknownField,
                format!("arguments.{k}"),
                format!("`{name}` has no argument `{k}`"),
            )
            .got(k.clone())
            .one_of(known.clone());
            if let Some(s) = did_you_mean(k, &known) {
                issue = issue.suggest(s);
            }
            report.push(issue);
        }
    }
    for r in def["inputSchema"]["required"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let r = r.as_str().unwrap_or_default();
        if !args.contains_key(r) {
            report.push(Issue::error(
                Code::MissingField,
                format!("arguments.{r}"),
                format!("`{name}` needs the argument `{r}`"),
            ));
        }
    }
    if report.is_ok() {
        Ok(())
    } else {
        Err(ToolError::Invalid(report))
    }
}

fn opt_str<'a>(args: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(arg_error(
            key,
            Code::TypeMismatch,
            format!("`{key}` must be a string"),
        )),
    }
}

fn req_str<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, ToolError> {
    opt_str(args, key)?
        .ok_or_else(|| arg_error(key, Code::MissingField, format!("`{key}` is required")))
}

fn opt_bool(args: &Map<String, Value>, key: &str) -> Result<Option<bool>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(arg_error(
            key,
            Code::TypeMismatch,
            format!("`{key}` must be true or false"),
        )),
    }
}

/// A `solo` or `mute` list: layer numbers or track names, kept as text
/// until the document's kind is known.
fn opt_selectors(args: &Map<String, Value>, key: &str) -> Result<Vec<String>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(i, v)| match v {
                Value::String(name) => Ok(name.clone()),
                Value::Number(n) if n.is_u64() => Ok(n.to_string()),
                _ => Err(ToolError::issue(
                    Issue::error(
                        Code::TypeMismatch,
                        format!("arguments.{key}[{i}]"),
                        "give a layer number from 0 (for a recipe) or a track name (for a song)",
                    )
                    .got(v.clone()),
                )),
            })
            .collect(),
        Some(v) => Err(ToolError::issue(
            Issue::error(
                Code::TypeMismatch,
                format!("arguments.{key}"),
                format!("`{key}` must be a list of layer numbers, such as [0, 2], or of track names, such as [\"bass\"]"),
            )
            .got(v.clone()),
        )),
    }
}

/// The measuring options of a call. `always_check` is true for `analyze`,
/// which listens for every written note of a song; `render` does so only
/// with `per_track`, because the check renders every track once more.
fn options_of(args: &Map<String, Value>, always_check: bool) -> Result<Options, ToolError> {
    let per_track = opt_bool(args, "per_track")?.unwrap_or(false);
    Ok(Options {
        per_layer: opt_bool(args, "per_layer")?.unwrap_or(false),
        per_track,
        solo: opt_selectors(args, "solo")?,
        mute: opt_selectors(args, "mute")?,
        picture: opt_bool(args, "picture")?.unwrap_or(false),
        check_notes: always_check || per_track,
        list_notes: opt_bool(args, "notes")?.unwrap_or(false),
    })
}

/// Where a recipe comes from.
enum Source {
    Inline(Value),
    Path(PathBuf),
}

impl Source {
    /// The argument the recipe came from, for error paths.
    fn arg(&self) -> &'static str {
        match self {
            Source::Inline(_) => "arguments.recipe",
            Source::Path(_) => "arguments.path",
        }
    }
}

fn source(root: &Root, args: &Map<String, Value>) -> Result<Source, ToolError> {
    match (args.get("recipe"), opt_str(args, "path")?) {
        (Some(Value::Object(_)), Some(_)) => Err(arg_error(
            "recipe",
            Code::InvalidArgument,
            "give either `recipe` or `path`, not both",
        )),
        (Some(v @ Value::Object(_)), None) => Ok(Source::Inline(v.clone())),
        (Some(_), _) => Err(arg_error(
            "recipe",
            Code::TypeMismatch,
            "`recipe` must be a JSON object (the recipe itself); for a file, give its path as `path`",
        )),
        (None, Some(p)) => Ok(Source::Path(root.read("arguments.path", p)?)),
        (None, None) => Err(arg_error("recipe", Code::MissingField, RECIPE_SOURCE)),
    }
}

/// How a song in `folder` reads its instrument files: see
/// [`Root::song_files`].
fn song_files(root: &Root, folder: String) -> impl Fn(&str) -> Result<PathBuf, ToolError> + '_ {
    root.song_files(folder)
}

/// The folder of a file inside the root, as a path relative to it.
fn folder_in_root(root: &Root, file: &std::path::Path) -> String {
    root.folder_of(file)
}

/// Load the recipe or song a tool call names.
fn load_doc(root: &Root, src: &Source) -> Result<Document, ToolError> {
    match src {
        Source::Inline(v) => {
            duck_echo_tools::load_document_value(v, &song_files(root, String::new()))
        }
        Source::Path(p) => {
            duck_echo_tools::load_document(p, &song_files(root, folder_in_root(root, p)))
        }
    }
    .map_err(|e| e.at(src.arg()))
}

/// Load a document that must be a recipe (for tools that make no sense on
/// a song).
fn load_source(root: &Root, src: &Source, tool: &str) -> Result<RecipeRef, ToolError> {
    match load_doc(root, src)? {
        Document::Recipe(r) => Ok(r),
        Document::Song(_) => Err(ToolError::issue(Issue::error(
            Code::InvalidArgument,
            src.arg(),
            format!("`{tool}` works on a recipe (one sound), and this is a song; to hear a song with another seed, use render with `seed`"),
        ))),
    }
}

fn audio_of(root: &Root, v: &Value, key: &str) -> Result<duck_echo_audio::AudioBuffer, ToolError> {
    let at = format!("arguments.{key}");
    match v {
        Value::String(p) => {
            let path = root.read(&at, p)?;
            let files = song_files(root, folder_in_root(root, &path));
            duck_echo_tools::load_audio_with(&path, &files).map_err(|e| e.at(&at))
        }
        Value::Object(_) => {
            let doc = duck_echo_tools::load_document_value(v, &song_files(root, String::new()))
                .map_err(|e| e.at(&at))?;
            measure::measure_document(&doc, None, &Options::default(), "arguments.")
                .map(|m| m.buffer)
                .map_err(|e| e.at(&at))
        }
        _ => Err(arg_error(
            key,
            Code::TypeMismatch,
            format!("`{key}` must be a path string, or a recipe or song object"),
        )),
    }
}

/// The TOML source of `preset:NAME` or `instrument:NAME`. `None` for
/// anything else (a real file).
fn built_in_source(path: &std::path::Path) -> Option<Result<&'static str, ToolError>> {
    let text = path.to_string_lossy();
    if let Some(name) = text.strip_prefix(duck_echo_tools::PRESET_PREFIX) {
        return Some(presets::get(name).map(|p| p.source));
    }
    if let Some(name) = text.strip_prefix(instruments::INSTRUMENT_PREFIX) {
        return Some(instruments::get(name).map(|i| i.source));
    }
    None
}

/// Serialize through text so `f32` fields keep their short form (`0.99`,
/// not `0.9900000095367432`), exactly as the CLI prints them.
fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::from_str(&serde_json::to_string(v).expect("serializes")).expect("valid json")
}

/// Expose the revision of this write on the original create and edit tools.
/// A preview or a no-op has no revision. Looking up the newest step here
/// could give the caller another writer's revision instead.
fn with_revision(mut result: Value, revision: Option<&str>) -> Value {
    if let Some(revision) = revision {
        result["revision"] = revision.into();
    }
    result
}

/// `create` with `from`: the `file_copy_from` command, answered in
/// `create`'s own shape, with `to` reported as `arguments.path`.
fn create_from(
    root: &Root,
    path_arg: &str,
    path: &std::path::Path,
    from: &Value,
    args: &Map<String, Value>,
) -> Result<(Value, Vec<Vec<u8>>), ToolError> {
    if args.contains_key("recipe") {
        return Err(arg_error(
            "from",
            Code::InvalidArgument,
            "give `recipe` or `from`, not both",
        ));
    }
    let Value::String(from) = from else {
        return Err(arg_error(
            "from",
            Code::TypeMismatch,
            "`from` must be a string: preset:NAME, instrument:NAME or a file",
        ));
    };
    let command = commands::Command::FileCopyFrom(commands::CopyFromArgs {
        from: from.clone(),
        to: path_arg.to_string(),
        overwrite: opt_bool(args, "overwrite")?,
    });
    let done = commands::run(&Project::new(root), command, Who::Agent, None, "arguments.")
        .map_err(|mut e| {
            for issue in e.issues_mut() {
                if issue.path == "arguments.to" {
                    issue.path = "arguments.path".into();
                }
            }
            e
        })?;
    let revision = done["revision"].as_str();
    let mut result = json!({"ok": true, "path": root.show(path), "from": from});
    // The copy was validated before saving. A concurrent delete can make
    // the read-back fail, but must not hide a successful write's revision.
    match load_doc(root, &Source::Path(path.to_path_buf())) {
        Ok(loaded) => {
            result["kind"] = loaded.kind().into();
            result["warnings"] = json!(loaded.report().warnings);
        }
        Err(e) if revision.is_none() => return Err(e),
        Err(_) => {
            result["warnings"] = json!([Issue::warning(
                Code::Io,
                "arguments.path",
                "The copy was saved, but could not be read back. Check the file and edit_history.",
            )]);
        }
    }
    Ok((with_revision(result, revision), Vec::new()))
}

/// Run a tool. `None` for an unknown tool name.
pub fn call(
    root: &Root,
    models: Option<&mut duck_echo_tools::models::Session>,
    name: &str,
    args: &Value,
) -> Option<Outcome> {
    if name == "reference" && duck_echo_tools::models::reference::configured() {
        let value = models?.reference(root, args);
        return Some(Outcome {
            is_error: value["ok"] != true,
            value,
            images: Vec::new(),
        });
    }
    if name == "voice" && duck_echo_tools::models::voice::configured() {
        let value = models?.voice(root, Who::Agent, args);
        return Some(Outcome {
            is_error: value["ok"] != true,
            value,
            images: Vec::new(),
        });
    }
    if name == "model" && duck_echo_tools::models::Session::configured() {
        let value = models?.call(args);
        return Some(Outcome {
            is_error: value["ok"] != true,
            value,
            images: Vec::new(),
        });
    }
    let empty = Map::new();
    let args = args.as_object().unwrap_or(&empty);
    let result = if commands::entry(name).is_some() {
        // A command: the same arguments, checks and Undo step as the
        // Studio's buttons and the CLI's `duck-echo do`.
        commands::parse(name, &Value::Object(args.clone()), "arguments.")
            .and_then(|c| commands::run(&Project::new(root), c, Who::Agent, None, "arguments."))
            .map(|v| (v, Vec::new()))
    } else if original_definitions().iter().any(|d| d["name"] == name) {
        check_args(name, args).and_then(|()| run(root, name, args))
    } else {
        return None;
    };
    Some(match result {
        Ok((value, images)) => Outcome {
            value,
            images,
            is_error: false,
        },
        Err(e) => Outcome {
            value: report_value(root, e),
            images: Vec::new(),
            is_error: true,
        },
    })
}

fn run(
    root: &Root,
    name: &str,
    args: &Map<String, Value>,
) -> Result<(Value, Vec<Vec<u8>>), ToolError> {
    // Another writer can stop between requests. These original tools read
    // project files directly, outside the shared command dispatcher.
    if !matches!(
        name,
        "get_guide"
            | "get_schema"
            | "list_presets"
            | "get_preset"
            | "list_instruments"
            | "get_instrument"
    ) {
        Project::new(root).recover()?;
    }
    let plain = |v: Value| Ok((v, Vec::new()));
    match name {
        "get_guide" => {
            let topic = opt_str(args, "topic")?.unwrap_or("guide");
            let text = duck_echo_tools::guide::page(topic, "arguments.topic")?;
            plain(json!({ "topic": topic, "text": text }))
        }
        "get_schema" => match opt_str(args, "kind")? {
            None | Some("recipe") => plain(duck_echo_core::schema::recipe_schema()),
            Some("song") => plain(duck_echo_core::schema::song_schema()),
            Some(other) => Err(ToolError::issue(
                Issue::error(
                    Code::UnknownVariant,
                    "arguments.kind",
                    format!("unknown kind `{other}`"),
                )
                .got(other)
                .one_of(["recipe", "song"]),
            )),
        },
        "list_presets" => {
            let list = presets::list(opt_str(args, "tag")?).map_err(|e| e.at("arguments.tag"))?;
            plain(json!({ "presets": list }))
        }
        "get_preset" => {
            let p = presets::get(req_str(args, "name")?).map_err(|e| e.at("arguments.name"))?;
            let info = presets::info(p)?;
            let doc = duck_echo_core::tree::parse_toml(p.source)
                .ok()
                .and_then(|t| t.to_json())
                .unwrap_or(Value::Null);
            plain(json!({
                "name": info.name,
                "category": info.category,
                "description": info.description,
                "tags": info.tags,
                "recipe": doc,
                "toml": p.source
            }))
        }
        "list_instruments" => plain(json!({ "instruments": instruments::list()? })),
        "get_instrument" => {
            let i = instruments::get(req_str(args, "name")?).map_err(|e| e.at("arguments.name"))?;
            let info = instruments::info(i)?;
            let doc = duck_echo_core::tree::parse_toml(i.source)
                .ok()
                .and_then(|t| t.to_json())
                .unwrap_or(Value::Null);
            let mut out = to_value(&info);
            out["recipe"] = doc;
            out["toml"] = json!(i.source);
            plain(out)
        }
        "list_files" => {
            let dir = root.folder("arguments.path", opt_str(args, "path")?)?;
            let recursive = opt_bool(args, "recursive")?.unwrap_or(true);
            let listing = duck_echo_tools::files::list(&dir, root.dir(), recursive)
                .map_err(|e| e.at("arguments.path"))?;
            plain(to_value(&listing))
        }
        "validate" => {
            let src = source(root, args)?;
            match load_doc(root, &src) {
                Ok(doc) => plain(to_value(doc.report())),
                // An invalid recipe is the answer here, not a failed call.
                Err(ToolError::Invalid(report)) => plain(to_value(&report)),
                Err(e) => Err(e),
            }
        }
        "create" => {
            let path_arg = req_str(args, "path")?;
            let path = root.write("arguments.path", path_arg)?;
            if !duck_echo_tools::is_recipe_path(&path) {
                return Err(arg_error(
                    "path",
                    Code::PathRefused,
                    "`path` must end in .toml or .json",
                ));
            }
            if let Some(from) = args.get("from") {
                return create_from(root, path_arg, &path, from, args);
            }
            let Some(doc @ Value::Object(_)) = args.get("recipe") else {
                if args.get("recipe").is_none() {
                    return Err(ToolError::issue(
                        Issue::error(
                            Code::MissingField,
                            "arguments.recipe",
                            "`create` needs `recipe` (the document as a JSON object) or `from` (preset:NAME, instrument:NAME or a file to copy)",
                        )
                        .one_of(["recipe", "from"]),
                    ));
                }
                return Err(arg_error(
                    "recipe",
                    Code::TypeMismatch,
                    "`recipe` must be a JSON object (the document itself); to copy a file, give its path as `from`",
                ));
            };
            let overwrite = opt_bool(args, "overwrite")?.unwrap_or(false);
            let files = song_files(root, folder_in_root(root, &path));
            let loaded = duck_echo_tools::load_document_value(doc, &files)
                .map_err(|e| e.at("arguments.recipe"))?;
            let text = edit::document_text(&path, doc).map_err(|e| e.at("arguments.path"))?;
            // Saved through the project, so the change is a step of the
            // shared Undo history and can never overwrite another
            // program's change unseen.
            let project = Project::new(root);
            let rel = project.name_of(&path);
            let done = project.apply(std::slice::from_ref(&rel), Who::Agent, None, |texts| {
                if texts[0].is_some() && !overwrite {
                    return Err(ToolError::issue(
                        Issue::error(
                            Code::AlreadyExists,
                            "arguments.overwrite",
                            format!(
                                "{path_arg} already exists; pass \"overwrite\": true to replace it"
                            ),
                        )
                        .suggest("true"),
                    ));
                }
                Ok(Plan {
                    title: format!("Create {rel}"),
                    writes: vec![(rel.clone(), Some(text.clone()))],
                })
            })?;
            let result = json!({
                "ok": true,
                "path": root.show(&path),
                "kind": loaded.kind(),
                "warnings": loaded.report().warnings
            });
            plain(with_revision(result, done.revision.as_deref()))
        }
        "edit" => {
            let src = source(root, args)?;
            let ops: Vec<EditOp> = serde_json::from_value(
                args.get("ops").cloned().unwrap_or(Value::Null),
            )
            .map_err(|e| {
                arg_error(
                    "ops",
                    Code::TypeMismatch,
                    format!(
                        "`ops` must be a list of {{path, value}} or {{path, remove: true}}: {e}"
                    ),
                )
            })?;
            let (mut doc, file) = match &src {
                Source::Inline(v) => (v.clone(), None),
                // A preset or built-in instrument: edit a copy of its
                // source. It is never written back.
                Source::Path(p) if built_in_source(p).is_some() => {
                    let source = built_in_source(p)
                        .expect("checked")
                        .map_err(|e| e.at("arguments.path"))?;
                    let doc = duck_echo_core::tree::parse_toml(source)
                        .map_err(|i| ToolError::Invalid(Report::from_error(*i)))?
                        .to_json()
                        .unwrap_or(Value::Null);
                    (doc, None)
                }
                Source::Path(p) => (
                    edit::read_document(p).map_err(|e| e.at("arguments.path"))?,
                    Some(p.clone()),
                ),
            };
            let write = opt_bool(args, "write")?.unwrap_or(file.is_some());
            if write && file.is_none() {
                return Err(arg_error(
                    "write",
                    Code::InvalidArgument,
                    "only a recipe file can be written; use create to save an inline recipe or preset",
                ));
            }
            if let (true, Some(p)) = (write, &file) {
                if !duck_echo_tools::is_recipe_path(p) {
                    return Err(arg_error(
                        "path",
                        Code::PathRefused,
                        "only a .toml or .json recipe file can be rewritten; pass \"write\": false to edit without saving",
                    ));
                }
            }
            edit::apply_edits(&mut doc, &ops).map_err(|e| e.at("arguments.ops"))?;
            let folder = file
                .as_ref()
                .map(|p| folder_in_root(root, p))
                .unwrap_or_default();
            let mut loaded = duck_echo_tools::load_document_value(&doc, &song_files(root, folder))
                .map_err(|e| e.at(src.arg()))?;
            let revision = if let (true, Some(p)) = (write, &file) {
                // Saved through the project: one Undo step. The edits are
                // made again on the file's text as it is under the lock, so
                // a change another program made meanwhile is kept.
                let project = Project::new(root);
                let rel = project.name_of(p);
                let format = duck_echo_core::Format::from_path(p);
                let folder = folder_in_root(root, p);
                let mut edited = doc.clone();
                let reads = std::slice::from_ref(&rel);
                let done = project.apply(reads, Who::Agent, None, |texts| {
                    let Some(text) = &texts[0] else {
                        return Err(arg_error(
                            "path",
                            Code::NotFound,
                            format!("{rel} no longer exists"),
                        ));
                    };
                    edited =
                        edit::parse_document(text, format).map_err(|e| e.at("arguments.path"))?;
                    edit::apply_edits(&mut edited, &ops).map_err(|e| e.at("arguments.ops"))?;
                    loaded = duck_echo_tools::load_document_value(
                        &edited,
                        &song_files(root, folder.clone()),
                    )
                    .map_err(|e| e.at("arguments.path"))?;
                    Ok(Plan {
                        title: format!(
                            "Edit {rel} ({} change{})",
                            ops.len(),
                            if ops.len() == 1 { "" } else { "s" }
                        ),
                        writes: vec![(
                            rel.clone(),
                            Some(edit::document_text_from(p, text, &edited)?),
                        )],
                    })
                })?;
                doc = edited;
                done.revision
            } else {
                None
            };
            let result = json!({
                "ok": true,
                "recipe": doc,
                "warnings": loaded.report().warnings,
                "written": write,
                "path": file.as_ref().map(|p| root.show(p))
            });
            plain(with_revision(result, revision.as_deref()))
        }
        "render" => {
            let brief = opt_bool(args, "brief")?.unwrap_or(false);
            let src = source(root, args)?;
            let doc = load_doc(root, &src)?;
            let out_arg = req_str(args, "output")?;
            let out = root.write("arguments.output", out_arg)?;
            if duck_echo_tools::ogg::output_kind(&out).is_err() {
                return Err(arg_error(
                    "output",
                    Code::PathRefused,
                    format!("`{out_arg}` must end in .wav or .ogg; render never writes audio over another kind of file"),
                ));
            }
            let seed = match args.get("seed") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_u64().ok_or_else(|| {
                    arg_error(
                        "seed",
                        Code::TypeMismatch,
                        "`seed` must be a whole number 0 or more",
                    )
                })?),
            };
            let format = match opt_str(args, "format")? {
                None | Some("pcm16") => WavFormat::Pcm16,
                Some("pcm24") => WavFormat::Pcm24,
                Some("float32") => WavFormat::Float32,
                Some(other) => {
                    return Err(ToolError::issue(
                        Issue::error(
                            Code::UnknownVariant,
                            "arguments.format",
                            format!("unknown format `{other}`"),
                        )
                        .got(other)
                        .one_of(["pcm16", "pcm24", "float32"]),
                    ))
                }
            };
            let quality = match args.get("quality") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_f64().ok_or_else(|| {
                    arg_error(
                        "quality",
                        Code::TypeMismatch,
                        "`quality` must be a number, 0 to 10",
                    )
                })? as f32),
            };
            let options = options_of(args, false)?;
            let done = duck_echo_tools::render_document_to_file(
                &doc,
                &out,
                seed,
                duck_echo_tools::ogg::RenderFormat {
                    wav: format,
                    quality,
                },
                &options,
                "arguments.",
            )
            .map_err(|e| e.at("arguments.output"))?;
            let images = done.png.clone().into_iter().collect();
            let mut v = if brief {
                duck_echo_tools::brief::render(done)
            } else {
                to_value(&done)
            };
            v["output"] = json!(root.show(&out));
            v["asset_file"] = json!(root.show(&duck_echo_tools::asset::sidecar_path(&out)));
            Ok((v, images))
        }
        "analyze" => {
            let brief = opt_bool(args, "brief")?.unwrap_or(false);
            let options = options_of(args, true)?;
            let ear = opt_bool(args, "ear")?.unwrap_or(false);
            let measure_doc = |src: Source| -> Result<measure::RecipeMeasurement, ToolError> {
                let doc = load_doc(root, &src)?;
                measure::measure_document(&doc, None, &options, "arguments.")
                    .map_err(|e| e.at(src.arg()))
            };
            let measurement = match (args.get("recipe"), opt_str(args, "path")?) {
                (Some(_), Some(_)) => {
                    return Err(arg_error(
                        "recipe",
                        Code::InvalidArgument,
                        "give either `recipe` or `path`, not both",
                    ))
                }
                (Some(v @ Value::Object(_)), None) => measure_doc(Source::Inline(v.clone()))?,
                (Some(_), None) => {
                    return Err(arg_error(
                        "recipe",
                        Code::TypeMismatch,
                        "`recipe` must be a JSON object (the recipe itself); for a file, give its path as `path`",
                    ))
                }
                (None, Some(p)) => {
                    let path = root.read("arguments.path", p)?;
                    if duck_echo_tools::is_recipe_ref(&path) {
                        measure_doc(Source::Path(path))?
                    } else {
                        let extras = options.for_wav("arguments.")?;
                        let buffer = duck_echo_tools::load_audio(&path)
                            .map_err(|e| e.at("arguments.path"))?;
                        let measured = measure::measure_audio(&buffer, &extras)?;
                        measure::RecipeMeasurement { buffer, measured }
                    }
                }
                (None, None) => {
                    return Err(arg_error(
                        "path",
                        Code::MissingField,
                        "give `path` (WAV, recipe or song file, or preset:NAME) or `recipe`",
                    ))
                }
            };
            let measure::RecipeMeasurement {
                buffer,
                mut measured,
            } = measurement;
            if ear {
                let keeper = duck_echo_tools::ear::keeper_of(root)?;
                duck_echo_tools::ear::add_to_analysis(&keeper, &buffer, &mut measured)?;
            }
            let images = measured.png.clone().into_iter().collect();
            let result = if brief {
                duck_echo_tools::brief::analyze(measured)
            } else {
                to_value(&measured)
            };
            Ok((result, images))
        }
        "compare" => {
            let brief = opt_bool(args, "brief")?.unwrap_or(false);
            let a = audio_of(root, &args["a"], "a")?;
            let b = audio_of(root, &args["b"], "b")?;
            let result = duck_echo_tools::compare_buffers(&a, &b);
            plain(if brief {
                duck_echo_tools::brief::compare(result)
            } else {
                to_value(&result)
            })
        }
        "variations" => {
            let src = source(root, args)?;
            let r = load_source(root, &src, "variations")?;
            let count = match args.get("count") {
                None | Some(Value::Null) => 8,
                Some(v) => v
                    .as_u64()
                    .and_then(|c| u32::try_from(c).ok())
                    .ok_or_else(|| {
                        arg_error(
                            "count",
                            Code::TypeMismatch,
                            "`count` must be a whole number",
                        )
                    })?,
            };
            if !(1..=duck_echo_tools::MAX_VARIATIONS).contains(&count) {
                return Err(ToolError::issue(
                    Issue::error(
                        Code::OutOfRange,
                        "arguments.count",
                        format!(
                            "count must be 1..={}, got {count}",
                            duck_echo_tools::MAX_VARIATIONS
                        ),
                    )
                    .got(count)
                    .range(1.0, duck_echo_tools::MAX_VARIATIONS as f64),
                ));
            }
            let variation = match args.get("variation") {
                None | Some(Value::Null) => None,
                Some(v) => {
                    let x = v.as_f64().ok_or_else(|| {
                        arg_error(
                            "variation",
                            Code::TypeMismatch,
                            "`variation` must be a number",
                        )
                    })?;
                    if !(0.0..=1.0).contains(&x) {
                        return Err(ToolError::issue(
                            Issue::error(
                                Code::OutOfRange,
                                "arguments.variation",
                                format!("variation must be 0..=1, got {x}"),
                            )
                            .got(x)
                            .range(0.0, 1.0),
                        ));
                    }
                    Some(x as f32)
                }
            };
            let dir = opt_str(args, "output_dir")?
                .map(|d| root.write("arguments.output_dir", d))
                .transpose()?;
            let v = duck_echo_tools::variations(&r, count, variation, dir.as_deref())
                .map_err(|e| e.at("arguments.output_dir"))?;
            let mut value = to_value(&v);
            if let Some(renders) = value["renders"].as_array_mut() {
                for item in renders {
                    if let Some(p) = item["output"].as_str() {
                        item["output"] = json!(root.show(std::path::Path::new(p)));
                    }
                }
            }
            plain(value)
        }
        _ => unreachable!("checked by call"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        for (raw, enc) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(raw.as_bytes()), enc);
        }
    }
}
