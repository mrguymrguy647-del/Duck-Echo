//! `duck-echo`: validate, render, analyze and compare sound recipes from the
//! shell, browse presets and render variations.
//!
//! Anywhere a recipe is expected, `preset:NAME` names a built-in preset
//! and `instrument:NAME` a built-in instrument.
//! `validate`, `render`, `analyze` and `compare` also take a song (a
//! document with `tracks`); they tell the two apart by looking inside.
//!
//! `commands`, `do` and `run` reach the same named commands as Duck Echo
//! Studio's buttons and the MCP server's command tools (see
//! `duck_echo_tools::commands`). Each change they make is a step of the
//! project's shared Undo history.
//!
//! Exit codes: 0 success, 1 the recipe is invalid, 2 I/O or usage error.
//! Commands that print JSON (`analyze`, `compare`, and the others with
//! `--json`) print exactly one JSON document on stdout, failures included:
//! a failure is a validation report (`{"ok": false, "errors": [...]}`).
//! Every failure has a specific code and a path: a recipe field, or the
//! argument at fault (`input`, `--output`, `--solo[1]`). Human-readable
//! diagnostics go to stderr.

mod ear_commands;

use clap::{Parser, Subcommand, ValueEnum};
use duck_echo_audio::WavFormat;
use duck_echo_tools::commands;
use duck_echo_tools::history::Who;
use duck_echo_tools::project::Project;
use duck_echo_tools::root::Root;
use duck_echo_tools::song::files_next_to;
use duck_echo_tools::{brief, measure, Document, Options, ToolError};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "duck-echo",
    version,
    about = "Audio studio for agents and humans"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Direct a locally approved reference voice. Scoped agent JSON on stdin.
    Reference {
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Design, save, recall and direct synthetic voices. Pass JSON or - for stdin.
    Voice {
        request: String,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Manage test models and preview optional offline speech in DUCK_ECHO_MODEL_HOME. JSON, one-shot.
    Model {
        #[command(subcommand)]
        action: ModelAction,
    },
    /// Check a recipe or a song and report every problem with its field
    /// path.
    Validate {
        /// Recipe file (.toml or .json) or preset:NAME.
        recipe: PathBuf,
        /// Print a machine-readable JSON report.
        #[arg(long)]
        json: bool,
    },
    /// Render a recipe or a song to a WAV file.
    Render {
        /// Recipe file (.toml or .json) or preset:NAME.
        recipe: PathBuf,
        /// Output file: `.wav` (sound effects), or `.ogg` (music: OGG
        /// Vorbis, decoded again and checked before it is kept). Defaults to
        /// the recipe or preset name with `.wav`.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Override the recipe seed.
        #[arg(long)]
        seed: Option<u64>,
        /// WAV sample format.
        #[arg(long, value_enum, default_value_t = Bits::Pcm16)]
        format: Bits,
        /// OGG quality, 0 (smallest) to 10 (best), as `oggenc -q`. Default
        /// 4. Only for an `.ogg` output.
        #[arg(long)]
        quality: Option<f32>,
        /// Print a JSON summary with the analysis of the render.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        extras: ExtrasArgs,
    },
    /// Measure a sound: summary, duration, peak, RMS, loudness, clipping,
    /// silence, attack, decay, brightness, tonality and pitch track.
    Analyze {
        /// WAV file, or a recipe (.toml/.json or preset:NAME) to render in
        /// memory.
        input: PathBuf,
        /// Compact single-line JSON instead of pretty-printed.
        #[arg(long)]
        compact: bool,
        /// Also ask the Duck Ear (an optional listening program) what it
        /// hears: an `ear` section, and a verdict for `expect.sounds_like`.
        /// Its answers are advice; the numbers stay as they are.
        #[arg(long)]
        ear: bool,
        /// The Duck Ear program. Default: DUCK_ECHO_EAR, or the installed
        /// Ear.
        #[arg(long, value_name = "PROGRAM")]
        ear_program: Option<PathBuf>,
        #[command(flatten)]
        extras: ExtrasArgs,
    },
    /// Ask the Duck Ear (an optional program that listens with models on
    /// this PC) about a sound: the words that fit it best, a description,
    /// and for each --like a match, a yes or no and a verdict. Its answers
    /// are advice and can be wrong. The same as `duck-echo do listen`.
    Listen {
        /// The sound: a WAV or OGG file, a recipe or song file, or
        /// preset:NAME.
        path: String,
        /// A text to match, such as "a soft coin pickup". Up to 8: repeat
        /// --like.
        #[arg(long)]
        like: Vec<String>,
        /// One free question about the sound.
        #[arg(long)]
        ask: Option<String>,
        /// A second sound, scored against the same --like texts.
        #[arg(long)]
        compare_with: Option<String>,
        /// The score model only: quick, no description and no answers.
        #[arg(long)]
        quick: bool,
        /// Also list the Ear's own words that fit best (often wrong for
        /// short sounds, so off unless asked for).
        #[arg(long)]
        closest: bool,
        /// Render with this seed.
        #[arg(long)]
        seed: Option<u64>,
        /// Hear only these (comma-separated): layer numbers or track names.
        #[arg(long, value_delimiter = ',')]
        solo: Vec<String>,
        /// Hear all but these (comma-separated).
        #[arg(long, value_delimiter = ',')]
        mute: Vec<String>,
        /// The Duck Ear program. Default: DUCK_ECHO_EAR, or the installed
        /// Ear.
        #[arg(long, value_name = "PROGRAM")]
        ear_program: Option<PathBuf>,
        /// The old spelling of --ear-program, still accepted.
        #[arg(long = "ear", value_name = "PROGRAM", hide = true)]
        old_ear: Option<PathBuf>,
        /// Print the whole answer as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// The Duck Ear, the optional listening program.
    Ear {
        #[command(subcommand)]
        action: EarAction,
    },
    /// Compare two sounds: what changed from A to B, and how similar the
    /// waveforms are.
    Compare {
        /// First sound: WAV file, recipe or preset:NAME.
        a: PathBuf,
        /// Second sound: WAV file, recipe or preset:NAME.
        b: PathBuf,
        /// Compact single-line JSON instead of pretty-printed.
        #[arg(long)]
        compact: bool,
        /// Omit both sounds' sample arrays and report their counts in JSON.
        #[arg(long)]
        brief: bool,
    },
    /// Browse the built-in presets.
    Presets {
        #[command(subcommand)]
        action: PresetsAction,
    },
    /// Browse the built-in instruments a song can use.
    Instruments {
        #[command(subcommand)]
        action: InstrumentsAction,
    },
    /// Render seeds 1..N of a recipe and analyze each, to pick a variant by
    /// its numbers.
    Variations {
        /// Recipe file (.toml or .json) or preset:NAME.
        recipe: PathBuf,
        /// How many seeds to render (1..=64).
        #[arg(long, default_value_t = 8)]
        count: u32,
        /// Override the recipe's `variation` amount (0..=1).
        #[arg(long)]
        variation: Option<f32>,
        /// Directory for `<name>_seed<N>.wav` files. Without it nothing is
        /// written and only the analyses are printed.
        #[arg(short, long)]
        output_dir: Option<PathBuf>,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print the agent guide, or a reference page: recipe_spec, song_spec,
    /// analysis, instruments or presets.
    Guide {
        /// Which page. Default `guide`.
        #[arg(default_value = "guide")]
        topic: String,
    },
    /// List the named commands that change a project (the same ones the
    /// Studio's buttons and the MCP server use).
    Commands {
        /// Print JSON: each command's name, description and the JSON
        /// Schema of its arguments.
        #[arg(long)]
        json: bool,
    },
    /// Run one command, such as
    /// `duck-echo do sound_set '{"file": "coin.toml", "path": "layers[0].volume", "value": 0.6}'`.
    /// Prints the result as JSON. The change is one step of the project's
    /// Undo history. To undo that change only, pass its returned `revision`
    /// as `expected_revision` to `edit_undo`.
    Do {
        /// The command's name (`duck-echo commands` lists them).
        name: String,
        /// Its arguments as a JSON object. Default `{}`.
        #[arg(default_value = "{}")]
        arguments: String,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Run a script: a JSON file holding a list of commands, each an object
    /// whose `"do"` is the command's name. They run in order and the first
    /// failure stops the script. Each command is its own Undo step.
    Run {
        /// The script, a .json file inside the project folder.
        script: String,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Mix a cue list and check it: overs with the sounds behind them and
    /// volumes that fix them, loudness each second and per section, buried
    /// cues, and a picture with a marker for each cue. The cue list is
    /// Duck Forge's log.json, or a JSON list with times in seconds. The
    /// same as `duck-echo do mix_check`.
    Mix {
        /// The cue list, a .json file inside the project folder.
        cues: String,
        /// The mix's length in seconds. Default: the end of the last sound.
        #[arg(long)]
        length: Option<f64>,
        /// Sections as JSON, seconds: '[{"name": "intro", "start": 0, "end": 12}]'.
        /// Default: every 10 s.
        #[arg(long)]
        sections: Option<String>,
        /// The folder for the mix, the report and the picture. Default:
        /// the cue list's folder.
        #[arg(short, long)]
        out: Option<String>,
        /// The folder the cues' files are named from. Default: for Duck
        /// Forge's log.json, the Duck Forge folder it is in.
        #[arg(long)]
        base: Option<String>,
        /// Print the whole report as JSON instead of a few lines.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Send a sound (as WAV), a song (as OGG) or numbered variants into a
    /// Duck Forge game: into its assets folder with a facts file, and the
    /// recipe into its art folder. Sending again with no change writes
    /// nothing. The Duck Forge folder is --duck-forge, or
    /// DUCK_ECHO_DUCK_FORGE. The same as `duck-echo do game_send`.
    Send {
        /// The sound or song: a recipe or song file, or preset:NAME.
        file: String,
        /// The game, by name (`duck-echo do game_list` lists them).
        #[arg(long)]
        game: String,
        /// Its name in the game. Default: the file's name.
        #[arg(long)]
        name: Option<String>,
        /// Send this many numbered variants and their list instead.
        #[arg(long)]
        variants: Option<u32>,
        /// wav or ogg. Default: wav for a sound, ogg for a song.
        #[arg(long)]
        format: Option<String>,
        /// OGG quality, 0 to 10. Default 4.
        #[arg(long)]
        quality: Option<f32>,
        /// The Duck Forge folder. Default: DUCK_ECHO_DUCK_FORGE.
        #[arg(long)]
        duck_forge: Option<PathBuf>,
        /// Print the whole answer as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Render a set of sounds (a folder or a set file) and write a table,
    /// a contact sheet and a loudness report per tag. The same as
    /// `duck-echo do set_check`.
    SetCheck {
        /// The set: a set file (film.set.toml) or a folder.
        set: String,
        /// The folder for the WAVs and the reports. Default checks/<name>.
        #[arg(short, long)]
        out: Option<String>,
        /// Print the whole report as JSON instead of a few lines.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        project: ProjectArgs,
    },
    /// Print the JSON Schema for recipes, songs (`schema song`) or sound
    /// sets (`schema set`).
    Schema {
        /// Which schema: `recipe` (default), `song` or `set`.
        #[arg(value_enum, default_value_t = SchemaKind::Recipe)]
        kind: SchemaKind,
    },
}

/// What to do with the Duck Ear.
#[derive(Subcommand)]
enum EarAction {
    /// Install the Duck Ear on this PC (scores only: about 0.9 GB to
    /// download). It shows what it will download and asks first. Only a
    /// person runs this, never an AI assistant.
    Install {
        /// Do not ask: install.
        #[arg(long)]
        yes: bool,
        /// Print the result as JSON (with --yes).
        #[arg(long)]
        json: bool,
    },
    /// Bring the installed Duck Ear up to date with this Duck Echo. Files
    /// that are already there and right are kept, so the models are not
    /// downloaded again.
    Update {
        /// Do not ask: update.
        #[arg(long)]
        yes: bool,
        /// Print the result as JSON (with --yes).
        #[arg(long)]
        json: bool,
    },
    /// Try a bigger describe model on this PC: download it (after
    /// asking), measure it on Duck Echo's test set, show the results and
    /// save ear-check.json and ear-check.md. It never becomes the Ear's
    /// model by itself. `large` is offered only with a graphics card of
    /// 16 GB or more.
    Try {
        /// The model: a size (`large`, `full`) or a model's name.
        model: String,
        /// Ask about 10 sounds only: a check that everything works.
        #[arg(long)]
        quick: bool,
        /// Do not ask: download and measure.
        #[arg(long)]
        yes: bool,
        /// Where to save the results (default: ear-check-<model>).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Choose the describe model the Ear uses: a model that passed
    /// `ear try` on this PC, or `none` for scores only.
    Use {
        /// The model (a size or a name), or `none`.
        model: String,
    },
    /// Remove the Duck Ear from this PC: its programs, its models and its
    /// kept answers.
    Remove {
        /// Do not ask: remove.
        #[arg(long)]
        yes: bool,
        /// Print the result as JSON (with --yes).
        #[arg(long)]
        json: bool,
    },
    /// Let the installed Ear really listen to two sounds (a coin and the
    /// Duck Craft night song) and say what it heard and how long it took.
    /// Kept answers are not used.
    Test {
        /// Print the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Where the Ear's describe model may run: `auto` (a graphics card
    /// when there is one) or `cpu` (never a graphics card). With no word,
    /// says the choice. The command line, the MCP server and the Studio
    /// all follow it. The score model always runs on the CPU.
    Device {
        /// `auto` or `cpu`.
        #[arg(value_parser = ["auto", "cpu"])]
        choice: Option<String>,
    },
    /// Forget the answers the Ear keeps. Questions about the same sounds
    /// are then asked again, which takes longer.
    ClearAnswers {
        /// Do not ask: clear them.
        #[arg(long)]
        yes: bool,
    },
    /// Is the Duck Ear there, and what can it do: its program, its
    /// version, its models, its device and how many answers it keeps.
    /// The same as `duck-echo do ear_status`.
    Status {
        /// The Duck Ear program. Default: DUCK_ECHO_EAR, or the installed
        /// Ear.
        #[arg(long, value_name = "PROGRAM")]
        ear_program: Option<PathBuf>,
        /// The old spelling of --ear-program, still accepted.
        #[arg(long = "ear", value_name = "PROGRAM", hide = true)]
        old_ear: Option<PathBuf>,
        /// Print the whole answer as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Measure how often the Ear gets a test set right (sounds with texts
    /// that are true and wrong for them), and write ear-check.json and
    /// ear-check.md. The results of the shipped test set are in
    /// docs/ear-check.md.
    Check {
        /// The test set.
        #[arg(long, default_value = "ear/testset/testset.toml")]
        testset: PathBuf,
        /// Where to write ear-check.json and ear-check.md.
        #[arg(long, default_value = "ear-check")]
        out: PathBuf,
        /// Which models to measure: `score`, `describe` (the describe
        /// model too; an error when the Ear has none), or `all` (the
        /// describe model too when the Ear has one).
        #[arg(long, default_value = "all", value_parser = ["score", "describe", "all"])]
        part: String,
        /// Ask the Ear everything again: do not use or fill the answer
        /// cache. For measuring, so the times are this run's own.
        #[arg(long)]
        fresh: bool,
        /// The Duck Ear program. Default: DUCK_ECHO_EAR, or the installed
        /// Ear.
        #[arg(long, value_name = "PROGRAM")]
        ear_program: Option<PathBuf>,
        /// Print the whole report as JSON.
        #[arg(long)]
        json: bool,
    },
}

/// The Ear program: `--ear-program`, or the old spelling `--ear PROGRAM`
/// (with a note saying the new one).
fn ear_program_of(ear_program: Option<PathBuf>, old_ear: Option<PathBuf>) -> Option<PathBuf> {
    if old_ear.is_some() {
        eprintln!(
            "duck-echo: note: --ear PROGRAM is now spelled --ear-program PROGRAM; the old spelling still works"
        );
    }
    ear_program.or(old_ear)
}

/// The project a command works in, shared by `do` and `run`.
#[derive(clap::Args)]
struct ProjectArgs {
    /// The project folder. Every file a command names is inside it.
    /// Default: the current folder.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Who the history says made the change.
    #[arg(long, value_enum, default_value_t = By::Person)]
    by: By,
}

/// Who made a change, for the Undo history.
#[derive(Clone, Copy, ValueEnum)]
enum By {
    /// A person typing commands.
    Person,
    /// An AI agent running commands.
    Agent,
}

impl From<By> for Who {
    fn from(b: By) -> Self {
        match b {
            By::Person => Who::Person,
            By::Agent => Who::Agent,
        }
    }
}

/// Extra measurements shared by `analyze` and `render`.
#[derive(clap::Args)]
struct ExtrasArgs {
    /// Short JSON with counts instead of mix series and up to five note
    /// problems. --notes keeps every note. Implies JSON for render.
    #[arg(long)]
    brief: bool,
    /// Also analyze each heard layer on its own, as heard in the mix
    /// (`layers` in the JSON). Recipes only.
    #[arg(long)]
    per_layer: bool,
    /// Also analyze each heard track on its own, as heard in the mix
    /// (`tracks` in the JSON). Songs only.
    #[arg(long)]
    per_track: bool,
    /// Hear only these (comma-separated): layer numbers from 0 for a
    /// recipe, track names for a song. With `render`, the WAV holds only
    /// these.
    #[arg(long, value_delimiter = ',')]
    solo: Vec<String>,
    /// Silence these (comma-separated): layer numbers for a recipe, track
    /// names for a song.
    #[arg(long, value_delimiter = ',')]
    mute: Vec<String>,
    /// List every written note of a song with what was heard for it
    /// (`note_check.tracks[].notes` in the JSON), not only the problems.
    /// Songs only.
    #[arg(long)]
    notes: bool,
    /// Draw a picture of the sound (level over time and a spectrogram) to
    /// this PNG file. A song's picture has a line at each bar.
    #[arg(long, value_name = "FILE.png")]
    picture: Option<PathBuf>,
}

impl ExtrasArgs {
    /// The options as the tools take them. `check_notes` says whether a
    /// song's written notes are listened for: `analyze` always does,
    /// `render` only when asked for per-track detail, because the check
    /// renders every track once more.
    fn options(&self, check_notes: bool) -> Options {
        Options {
            per_layer: self.per_layer,
            per_track: self.per_track,
            solo: self.solo.clone(),
            mute: self.mute.clone(),
            picture: self.picture.is_some(),
            check_notes,
            list_notes: self.notes,
        }
    }
}

/// Which schema to print.
#[derive(Clone, Copy, ValueEnum)]
enum SchemaKind {
    /// The schema of a sound recipe.
    Recipe,
    /// The schema of a song.
    Song,
    /// The schema of a sound set file (`set_check`).
    Set,
}

#[derive(Subcommand)]
enum PresetsAction {
    /// List presets with their category, tags and description.
    List {
        /// Only presets with this tag, such as `ui` or `explosion`.
        #[arg(long)]
        tag: Option<String>,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print a preset's recipe (TOML with comments, or JSON).
    Show {
        /// Preset name.
        name: String,
        /// Print the recipe as JSON instead of TOML.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum InstrumentsAction {
    /// List the built-in instruments and kits with their range and
    /// description.
    List {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print an instrument's recipe (TOML with comments, or JSON).
    Show {
        /// Instrument name.
        name: String,
        /// Print the recipe as JSON instead of TOML.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Bits {
    /// 16-bit PCM.
    Pcm16,
    /// 24-bit PCM.
    Pcm24,
    /// 32-bit float.
    Float32,
}

impl From<Bits> for WavFormat {
    fn from(b: Bits) -> Self {
        match b {
            Bits::Pcm16 => WavFormat::Pcm16,
            Bits::Pcm24 => WavFormat::Pcm24,
            Bits::Float32 => WavFormat::Float32,
        }
    }
}

fn main() -> ExitCode {
    if let Some(code) = duck_echo_tools::models::worker_entry() {
        return code;
    }
    let cli = Cli::parse();
    match cli.command {
        Command::Reference { project } => {
            use std::io::Read;
            let mut input = Vec::new();
            if std::io::stdin().take(8193).read_to_end(&mut input).is_err() {
                input.clear();
            }
            let reply = match open_root(&project) {
                Ok(root) => duck_echo_tools::models::reference::execute(&root, &input, None),
                Err(_) => {
                    serde_json::json!({"ok":false,"errors":[{"code":"project_unavailable","path":"root","suggestion":"Check project access, recovery and private directory separation."}]})
                }
            };
            println!("{reply}");
            if reply["ok"] == true {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Command::Voice { request, project } => voice(request, &project),
        Command::Model { action } => model(action),
        Command::Validate { recipe, json } => validate(&recipe, json),
        Command::Render {
            recipe,
            output,
            seed,
            format,
            quality,
            json,
            extras,
        } => {
            let format = duck_echo_tools::ogg::RenderFormat {
                wav: format.into(),
                quality,
            };
            render(&recipe, output, seed, format, json, &extras)
        }
        Command::Analyze {
            input,
            compact,
            ear,
            ear_program,
            extras,
        } => analyze(&input, compact, ear.then_some(ear_program), &extras),
        Command::Listen {
            path,
            like,
            ask,
            compare_with,
            quick,
            closest,
            seed,
            solo,
            mute,
            ear_program,
            old_ear,
            json,
            project,
        } => {
            let ear_program = ear_program_of(ear_program, old_ear);
            let mut args = serde_json::json!({ "path": path });
            if !like.is_empty() {
                args["like"] = like.into();
            }
            for (key, value) in [("ask", ask), ("compare_with", compare_with)] {
                if let Some(v) = value {
                    args[key] = v.into();
                }
            }
            if quick {
                args["quick"] = true.into();
            }
            if closest {
                args["closest"] = true.into();
            }
            if let Some(seed) = seed {
                args["seed"] = seed.into();
            }
            for (key, value) in [("solo", solo), ("mute", mute)] {
                if !value.is_empty() {
                    args[key] = value.into();
                }
            }
            listen(&args, &project, ear_program, json)
        }
        Command::Ear {
            action: EarAction::Install { yes, json },
        } => ear_commands::install(yes, json, false),
        Command::Ear {
            action: EarAction::Update { yes, json },
        } => ear_commands::install(yes, json, true),
        Command::Ear {
            action: EarAction::Remove { yes, json },
        } => ear_commands::remove(yes, json),
        Command::Ear {
            action:
                EarAction::Try {
                    model,
                    quick,
                    yes,
                    out,
                },
        } => ear_commands::try_model(&model, quick, yes, out.as_deref()),
        Command::Ear {
            action: EarAction::Use { model },
        } => ear_commands::use_model(&model),
        Command::Ear {
            action: EarAction::Test { json },
        } => ear_commands::test(json),
        Command::Ear {
            action: EarAction::Device { choice },
        } => ear_commands::device(choice.as_deref()),
        Command::Ear {
            action: EarAction::ClearAnswers { yes },
        } => ear_commands::clear_answers(yes),
        Command::Ear {
            action:
                EarAction::Status {
                    ear_program,
                    old_ear,
                    json,
                },
        } => ear_status(ear_program_of(ear_program, old_ear), json),
        Command::Ear {
            action:
                EarAction::Check {
                    testset,
                    out,
                    part,
                    fresh,
                    ear_program,
                    json,
                },
        } => ear_check(&testset, &out, &part, fresh, ear_program, json),
        Command::Compare {
            a,
            b,
            compact,
            brief,
        } => {
            let a = duck_echo_tools::load_audio(&a).map_err(|e| e.at("a"));
            let b = duck_echo_tools::load_audio(&b).map_err(|e| e.at("b"));
            match a.and_then(|a| b.map(|b| duck_echo_tools::compare_buffers(&a, &b))) {
                Ok(c) if brief => print_json(&brief::compare(c), true),
                Ok(c) => print_json(&c, compact),
                Err(e) => tool_error(e, true),
            }
        }
        Command::Presets { action } => presets(action),
        Command::Instruments { action } => instruments(action),
        Command::Variations {
            recipe,
            count,
            variation,
            output_dir,
            json,
        } => variations(&recipe, count, variation, output_dir.as_deref(), json),
        Command::Guide { topic } => match duck_echo_tools::guide::page(&topic, "topic") {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(e) => tool_error(e, false),
        },
        Command::Commands { json } => list_commands(json),
        Command::Do {
            name,
            arguments,
            project,
        } => do_command(&name, &arguments, &project),
        Command::Run { script, project } => run_script(&script, &project),
        Command::Mix {
            cues,
            length,
            sections,
            out,
            base,
            json,
            project,
        } => {
            let mut args = serde_json::json!({ "cues": cues });
            if let Some(b) = base {
                args["base"] = b.into();
            }
            if let Some(l) = length {
                args["length_seconds"] = l.into();
            }
            if let Some(o) = out {
                args["out"] = o.into();
            }
            if let Some(text) = sections {
                match serde_json::from_str::<serde_json::Value>(&text) {
                    Ok(v) => args["sections"] = v,
                    Err(e) => {
                        return tool_error(
                            ToolError::issue(duck_echo_core::Issue::error(
                                duck_echo_core::Code::Syntax,
                                "--sections",
                                format!("the sections are not JSON: {e}"),
                            )),
                            json,
                        )
                    }
                }
            }
            check_command(
                "mix_check",
                &args,
                &project,
                json,
                &["mix_wav", "picture_png", "report_json"],
            )
        }
        Command::Send {
            file,
            game,
            name,
            variants,
            format,
            quality,
            duck_forge,
            json,
            project,
        } => {
            let mut args = serde_json::json!({ "file": file, "game": game });
            for (key, value) in [("name", name), ("format", format)] {
                if let Some(v) = value {
                    args[key] = v.into();
                }
            }
            if let Some(n) = variants {
                args["variants"] = n.into();
            }
            if let Some(q) = quality {
                args["quality"] = q.into();
            }
            send(&args, &project, duck_forge.as_deref(), json)
        }
        Command::SetCheck {
            set,
            out,
            json,
            project,
        } => {
            let mut args = serde_json::json!({ "set": set });
            if let Some(o) = out {
                args["out"] = o.into();
            }
            check_command(
                "set_check",
                &args,
                &project,
                json,
                &["table_csv", "sheet_png", "check_json"],
            )
        }
        Command::Schema { kind } => {
            println!(
                "{}",
                match kind {
                    SchemaKind::Recipe => duck_echo_core::schema::recipe_schema_json(),
                    SchemaKind::Song => duck_echo_core::schema::song_schema_json(),
                    SchemaKind::Set =>
                        serde_json::to_string_pretty(&duck_echo_tools::sets::set_schema())
                            .expect("schema serializes"),
                }
            );
            ExitCode::SUCCESS
        }
    }
}

fn list_commands(json: bool) -> ExitCode {
    if json {
        let list: Vec<serde_json::Value> = commands::TABLE
            .iter()
            .map(|e| {
                serde_json::json!({
                    "name": e.name,
                    "description": commands::description(e),
                    "changes_files": e.changes_files,
                    "arguments": (e.schema)(),
                })
            })
            .collect();
        return print_json(&list, false);
    }
    for e in commands::TABLE {
        println!("{:<20} {}", e.name, e.description);
    }
    ExitCode::SUCCESS
}

/// Open the project before reading any files, including the script itself.
/// Use `DUCK_ECHO_DUCK_FORGE` for game_send and game_list when set.
fn open_root(args: &ProjectArgs) -> Result<Root, ToolError> {
    let root = Root::new(&args.root).map_err(|e| {
        ToolError::issue(duck_echo_core::Issue::error(
            duck_echo_core::Code::NotFound,
            "--root",
            e,
        ))
    })?;
    Project::new(&root).recover()?;
    let Some(dir) = std::env::var_os(duck_echo_tools::forge::ENV_VARIABLE) else {
        return Ok(root);
    };
    match duck_echo_tools::forge::DuckForge::open(Path::new(&dir)) {
        Ok(forge) => Ok(root.with_duck_forge(forge)),
        Err(why) => {
            // Only the game commands need it: say so, and carry on.
            eprintln!("duck-echo: {}: {why}", duck_echo_tools::forge::ENV_VARIABLE);
            Ok(root)
        }
    }
}

fn do_command(name: &str, arguments: &str, args: &ProjectArgs) -> ExitCode {
    let result = open_root(args).and_then(|root| {
        let value: serde_json::Value = serde_json::from_str(arguments).map_err(|e| {
            ToolError::issue(duck_echo_core::Issue::error(
                duck_echo_core::Code::Syntax,
                "arguments",
                format!("the arguments are not JSON: {e}"),
            ))
        })?;
        let command = commands::parse(name, &value, "arguments.")?;
        commands::run(
            &Project::new(&root),
            command,
            args.by.into(),
            None,
            "arguments.",
        )
    });
    match result {
        Ok(v) => print_json(&v, false),
        Err(e) => tool_error(e, true),
    }
}

/// `duck-echo listen`: the `listen` command, with the Ear program named,
/// printing its summary (or, with `json`, its whole answer).
fn listen(
    arguments: &serde_json::Value,
    args: &ProjectArgs,
    ear_program: Option<PathBuf>,
    json: bool,
) -> ExitCode {
    let result = open_root(args).and_then(|root| {
        let root = root.with_ear(ear_keeper(ear_program)?);
        let command = commands::parse("listen", arguments, "--")?;
        commands::run(&Project::new(&root), command, args.by.into(), None, "--")
    });
    match result {
        Ok(v) if json => print_json(&v, false),
        Ok(v) => {
            println!("{}", v["summary"].as_str().unwrap_or_default());
            if let Some(text) = v["ear"]["description"].as_str() {
                println!("description: {text}");
            }
            let closest: Vec<String> = v["ear"]["closest"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| {
                    Some(format!(
                        "{} ({:.2})",
                        c["text"].as_str()?,
                        c["match"].as_f64()?
                    ))
                })
                .collect();
            if !closest.is_empty() {
                println!("closest words: {}", closest.join(", "));
            }
            for like in v["like"].as_array().into_iter().flatten() {
                if let Some(reason) = like["reason"].as_str() {
                    println!(
                        "\"{}\": {}",
                        like["text"].as_str().unwrap_or_default(),
                        reason
                    );
                }
            }
            if let Some(text) = v["answer"]["text"].as_str() {
                println!("answer: {text}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => tool_error(e, json),
    }
}

/// `duck-echo ear status`.
fn ear_status(ear_program: Option<PathBuf>, json: bool) -> ExitCode {
    let result = ear_keeper(ear_program).and_then(|keeper| {
        let root = Root::new(Path::new("."))
            .map_err(|e| {
                ToolError::issue(duck_echo_core::Issue::error(
                    duck_echo_core::Code::NotFound,
                    "--root",
                    e,
                ))
            })?
            .with_ear(keeper);
        duck_echo_tools::ear::status(&root)
    });
    match result {
        Ok(v) if json => print_json(&v, false),
        Ok(v) => {
            println!("{}", v["summary"].as_str().unwrap_or_default());
            println!(
                "program: {} ({})",
                v["program"].as_str().unwrap_or_default(),
                v["found_by"].as_str().unwrap_or_default()
            );
            println!("folder: {}", v["home"].as_str().unwrap_or_default());
            println!("answers kept: {}", v["answers_kept"]);
            ExitCode::SUCCESS
        }
        Err(e) => tool_error(e, json),
    }
}

/// `duck-echo ear check`.
fn ear_check(
    testset: &Path,
    out: &Path,
    part: &str,
    fresh: bool,
    ear_program: Option<PathBuf>,
    json: bool,
) -> ExitCode {
    use duck_echo_tools::ear_check::Part;
    let part = match part {
        "score" => Part::Score,
        "describe" => Part::Describe,
        _ => Part::All,
    };
    let result = ear_keeper(ear_program).and_then(|keeper| {
        let report = duck_echo_tools::ear_check::check(&keeper, testset, part, fresh)?;
        duck_echo_tools::ear_check::write(&report, out)?;
        Ok(report)
    });
    match result {
        Ok(report) if json => print_json(&report, false),
        Ok(report) => {
            println!("{}", report.summary);
            println!(
                "lines: yes from {:.3}, no below {:.3}; the best on this set: yes from {:.2}, no below {:.2}",
                report.lines.yes_from,
                report.lines.no_below,
                report.suggested_lines.yes_from,
                report.suggested_lines.no_below
            );
            println!();
            print!("{}", report.table);
            println!();
            if let Some(describe) = &report.describe {
                println!("The describe model, {}:", describe.model);
                println!();
                print!("{}", describe.table);
                println!();
            }
            println!("wrote {}", out.join("ear-check.json").display());
            println!("wrote {}", out.join("ear-check.md").display());
            ExitCode::SUCCESS
        }
        Err(e) => tool_error(e, json),
    }
}

/// `duck-echo send`: game_send with `--duck-forge` (or the environment
/// variable), printing what it did.
fn send(
    arguments: &serde_json::Value,
    args: &ProjectArgs,
    duck_forge: Option<&Path>,
    json: bool,
) -> ExitCode {
    let result = open_root(args).and_then(|root| {
        let root = match duck_forge {
            Some(dir) => {
                let forge = duck_echo_tools::forge::DuckForge::open(dir).map_err(|why| {
                    ToolError::issue(duck_echo_core::Issue::error(
                        duck_echo_core::Code::NotFound,
                        "--duck-forge",
                        why,
                    ))
                })?;
                root.with_duck_forge(forge)
            }
            None => root,
        };
        let command = commands::parse("game_send", arguments, "--")?;
        commands::run(&Project::new(&root), command, args.by.into(), None, "--")
    });
    match result {
        Ok(v) if json => print_json(&v, false),
        Ok(v) => {
            println!("{}", v["summary"].as_str().unwrap_or_default());
            for f in v["written"].as_array().into_iter().flatten() {
                println!("wrote {}", f.as_str().unwrap_or_default());
            }
            ExitCode::SUCCESS
        }
        Err(e) => tool_error(e, json),
    }
}

/// Run a check command and print its summary and the files it wrote (or,
/// with `json`, its whole answer). Arguments are named as the command's
/// (`arguments.cues`), the same as `duck-echo do`.
fn check_command(
    name: &str,
    arguments: &serde_json::Value,
    args: &ProjectArgs,
    json: bool,
    files: &[&str],
) -> ExitCode {
    let result = open_root(args).and_then(|root| {
        let command = commands::parse(name, arguments, "arguments.")?;
        commands::run(
            &Project::new(&root),
            command,
            args.by.into(),
            None,
            "arguments.",
        )
    });
    match result {
        Ok(v) if json => print_json(&v, false),
        Ok(v) => {
            println!("{}", v["summary"].as_str().unwrap_or_default());
            for key in files {
                if let Some(f) = v[*key].as_str() {
                    println!("wrote {f}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => tool_error(e, json),
    }
}

fn run_script(script: &str, args: &ProjectArgs) -> ExitCode {
    let root = match open_root(args) {
        Ok(r) => r,
        Err(e) => return tool_error(e, true),
    };
    let list = root.read("script", script).and_then(|path| {
        let text = std::fs::read_to_string(&path).map_err(|e| {
            ToolError::failed(duck_echo_core::Code::Io, format!("cannot read {script}: {e}"))
                .at("script")
        })?;
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(serde_json::Value::Array(list)) => Ok(list),
            Ok(_) => Err(ToolError::issue(duck_echo_core::Issue::error(
                duck_echo_core::Code::TypeMismatch,
                "script",
                "a script is a JSON list of commands: [{\"do\": \"file_new_sound\", \"file\": \"a.toml\"}]",
            ))),
            Err(e) => Err(ToolError::issue(duck_echo_core::Issue::error(
                duck_echo_core::Code::Syntax,
                "script",
                format!("the script is not JSON: {e}"),
            ))),
        }
    });
    let list = match list {
        Ok(l) => l,
        Err(e) => return tool_error(e, true),
    };
    let project = Project::new(&root);
    let mut results = Vec::new();
    for (i, item) in list.iter().enumerate() {
        let prefix = format!("script[{i}].");
        let name = item.get("do").and_then(|v| v.as_str()).unwrap_or_default();
        let outcome = if name.is_empty() {
            Err(ToolError::issue(
                duck_echo_core::Issue::error(
                    duck_echo_core::Code::MissingField,
                    format!("{prefix}do"),
                    "each command needs `do`, the command's name",
                )
                .one_of(commands::names()),
            ))
        } else {
            commands::parse(name, item, &prefix)
                .and_then(|c| commands::run(&project, c, args.by.into(), None, &prefix))
        };
        match outcome {
            Ok(v) => results.push(v),
            Err(e) => {
                eprintln!(
                    "duck-echo run: command {i} ({name}) failed; the ones before it were done"
                );
                return tool_error(e, true);
            }
        }
    }
    print_json(
        &serde_json::json!({ "ok": true, "results": results }),
        false,
    )
}

fn validate(reference: &Path, json: bool) -> ExitCode {
    match duck_echo_tools::load_document(reference, &files_next_to(reference)) {
        Ok(doc) => {
            if json {
                println!("{}", doc.report().to_json());
            } else {
                eprint!("{}", doc.report());
            }
            ExitCode::SUCCESS
        }
        Err(e) => tool_error(e.at("recipe"), json),
    }
}

/// The Duck Ear keeper for one command: the program named, or
/// DUCK_ECHO_EAR, or the installed Ear. It stops the Ear when dropped.
fn ear_keeper(
    program: Option<PathBuf>,
) -> Result<std::sync::Arc<duck_echo_tools::ear::EarKeeper>, ToolError> {
    duck_echo_tools::ear::keeper_from_environment(program)
}

/// `ear`: `None` when not asked; `Some(program)` when asked, with the
/// program named by `--ear-program`, if any.
fn analyze(
    input: &Path,
    compact: bool,
    ear: Option<Option<PathBuf>>,
    args: &ExtrasArgs,
) -> ExitCode {
    let options = args.options(true);
    let measured = if duck_echo_tools::is_recipe_ref(input) {
        duck_echo_tools::load_document(input, &files_next_to(input))
            .map_err(|e| e.at("input"))
            .and_then(|doc| measure::measure_document(&doc, None, &options, "--"))
    } else {
        options.for_wav("--").and_then(|extras| {
            duck_echo_tools::load_audio(input)
                .map_err(|e| e.at("input"))
                .and_then(|buffer| {
                    let measured = measure::measure_audio(&buffer, &extras)?;
                    Ok(measure::RecipeMeasurement { buffer, measured })
                })
        })
    };
    let measured = measured.and_then(|m| {
        let measure::RecipeMeasurement {
            buffer,
            mut measured,
        } = m;
        if let Some(program) = ear {
            let keeper = ear_keeper(program)?;
            duck_echo_tools::ear::add_to_analysis(&keeper, &buffer, &mut measured)?;
        }
        Ok(measured)
    });
    match measured {
        Ok(m) => {
            if let (Some(path), Some(png)) = (&args.picture, &m.png) {
                if let Err(e) = duck_echo_tools::write_png(path, png) {
                    return tool_error(e.at("--picture"), true);
                }
                eprintln!("wrote {}", path.display());
            }
            if args.brief {
                print_json(&brief::analyze(m), true)
            } else {
                print_json(&m, compact)
            }
        }
        Err(e) => tool_error(e, true),
    }
}

fn render(
    reference: &Path,
    output: Option<PathBuf>,
    seed: Option<u64>,
    format: duck_echo_tools::ogg::RenderFormat,
    json: bool,
    args: &ExtrasArgs,
) -> ExitCode {
    let json = json || args.brief;
    let doc = match duck_echo_tools::load_document(reference, &files_next_to(reference)) {
        Ok(doc) => doc,
        Err(e) => return tool_error(e.at("recipe"), json),
    };
    let output = output.unwrap_or_else(|| {
        if duck_echo_tools::is_recipe_path(reference) {
            reference.with_extension("wav")
        } else {
            PathBuf::from(format!("{}.wav", doc.stem()))
        }
    });
    let done = match duck_echo_tools::render_document_to_file(
        &doc,
        &output,
        seed,
        format,
        &args.options(args.per_track),
        "--",
    ) {
        Ok(d) => d,
        Err(e) => return tool_error(e.at("--output"), json),
    };
    if let (Some(path), Some(png)) = (&args.picture, &done.png) {
        if let Err(e) = duck_echo_tools::write_png(path, png) {
            return tool_error(e.at("--picture"), json);
        }
        eprintln!("wrote {}", path.display());
    }
    if args.brief {
        return print_json(&brief::render(done), true);
    }
    if json {
        return print_json(&done, false);
    }
    for w in &done.warnings {
        eprintln!("{w}");
    }
    eprintln!("wrote {}: {}", done.output, done.analysis.summary);
    ExitCode::SUCCESS
}

fn presets(action: PresetsAction) -> ExitCode {
    match action {
        PresetsAction::List { tag, json } => {
            match duck_echo_tools::presets::list(tag.as_deref()).map_err(|e| e.at("--tag")) {
                Ok(list) if json => print_json(&list, false),
                Ok(list) => {
                    for p in list {
                        let target = p
                            .target_lufs
                            .map(|t| format!("{t:.0} LUFS"))
                            .unwrap_or_default();
                        println!(
                            "{:<14} {:<9} {:<9} {}",
                            p.name, p.category, target, p.description
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => tool_error(e, json),
            }
        }
        PresetsAction::Show { name, json } => {
            match duck_echo_tools::presets::get(&name).map_err(|e| e.at("name")) {
                Ok(p) if json => match duck_echo_tools::presets::load(p) {
                    Ok(l) => {
                        println!("{}", duck_echo_core::to_json(&l.recipe));
                        ExitCode::SUCCESS
                    }
                    Err(e) => tool_error(e, true),
                },
                Ok(p) => {
                    print!("{}", p.source);
                    ExitCode::SUCCESS
                }
                Err(e) => tool_error(e, json),
            }
        }
    }
}

fn instruments(action: InstrumentsAction) -> ExitCode {
    use duck_echo_tools::instruments;
    match action {
        InstrumentsAction::List { json } => match instruments::list() {
            Ok(list) if json => print_json(&list, false),
            Ok(list) => {
                for i in list {
                    let range = match (&i.range, i.pieces.is_empty()) {
                        (Some([lo, hi]), _) => format!("{lo}..{hi}"),
                        (None, false) => i.pieces.join(","),
                        (None, true) => "drum".into(),
                    };
                    println!("{:<10} {:<20} {}", i.name, range, i.description);
                }
                ExitCode::SUCCESS
            }
            Err(e) => tool_error(e, json),
        },
        InstrumentsAction::Show { name, json } => {
            match instruments::get(&name).map_err(|e| e.at("name")) {
                Ok(i) if json => match instruments::load(i) {
                    Ok(l) => {
                        println!("{}", duck_echo_core::to_json(&l.recipe));
                        ExitCode::SUCCESS
                    }
                    Err(e) => tool_error(e, true),
                },
                Ok(i) => {
                    print!("{}", i.source);
                    ExitCode::SUCCESS
                }
                Err(e) => tool_error(e, json),
            }
        }
    }
}

fn variations(
    reference: &Path,
    count: u32,
    variation: Option<f32>,
    out_dir: Option<&Path>,
    json: bool,
) -> ExitCode {
    let result = duck_echo_tools::load_document(reference, &files_next_to(reference))
        .map_err(|e| e.at("recipe"))
        .and_then(|doc| match doc {
            Document::Recipe(r) => duck_echo_tools::variations(&r, count, variation, out_dir),
            Document::Song(_) => Err(ToolError::failed(
                duck_echo_core::Code::InvalidArgument,
                "variations works on a recipe (one sound); to hear a song with another seed, use `render --seed N`",
            )
            .at("recipe")),
        })
        .map_err(|e| e.at("--output-dir"));
    match result {
        Ok(v) if json => print_json(&v, false),
        Ok(v) => {
            if let Some(note) = &v.note {
                eprintln!("note: {note}");
            }
            for r in &v.renders {
                let place = r.output.as_deref().unwrap_or("(not written)");
                println!("seed {:>2}  {place}  {}", r.seed, r.summary);
            }
            ExitCode::SUCCESS
        }
        Err(e) => tool_error(e, json),
    }
}

fn print_json<T: serde::Serialize>(value: &T, compact: bool) -> ExitCode {
    let text = if compact {
        serde_json::to_string(value)
    } else {
        serde_json::to_string_pretty(value)
    }
    .expect("json");
    println!("{text}");
    ExitCode::SUCCESS
}

/// Report a failure: an invalid recipe exits 1, anything else 2. In JSON
/// mode the failure is printed on stdout as a report.
fn tool_error(e: ToolError, json: bool) -> ExitCode {
    let code = match e {
        ToolError::Invalid(_) => 1,
        ToolError::Failed(_) => 2,
    };
    let report = e.into_report();
    if json {
        println!("{}", report.to_json());
    } else {
        eprint!("{report}");
    }
    ExitCode::from(code)
}

#[derive(Subcommand)]
enum ModelAction {
    /// Show registered model IDs and declared memory.
    List,
    /// Verify and pin model-ID/manifest.json in the selected home.
    Register { id: String },
    /// Read the pinned manifest and admission decision.
    Inspect { id: String },
    /// Check local file sizes and hashes.
    Verify { id: String },
    /// Load and release on exit. Use MCP for a persistent session.
    Load { id: String },
    /// Load FROM, release it, then load ID and release on exit.
    Switch { from: String, id: String },
    /// Load ID, hash the verified test data and release on exit.
    Probe { id: String },
    /// Generate a disposable dry WAV with the opt-in kokoro-v1 CPU runtime.
    SpeechPreview {
        id: String,
        text: String,
        #[arg(long, default_value_t = 30000)]
        timeout_ms: u64,
    },
    /// Generate one WAV from a JSON object containing ordered lines and optional style.
    SpeechScene {
        id: String,
        scene: String,
        #[arg(long, default_value_t = 30000)]
        timeout_ms: u64,
    },
    /// Make a private stereo song from a bounded JSON brief with night-pop-v1.
    SongPreview {
        id: String,
        song: String,
        /// Resolve timing and lyrics without loading the singer or creating audio.
        #[arg(long)]
        plan_only: bool,
        #[arg(long, default_value_t = 180000)]
        timeout_ms: u64,
    },
    /// Check a completed preview using its review JSON (use - for private stdin).
    Review {
        review: String,
        #[arg(long, default_value_t = 30000)]
        timeout_ms: u64,
    },
    /// Show this process only. A fresh CLI starts unloaded.
    Status,
    /// Release this process only. Cannot unload another host.
    Unload,
}

fn model(action: ModelAction) -> ExitCode {
    use serde_json::json;
    use ModelAction::*;
    let (args, from) = match action {
        List => (json!({"action":"list"}), None),
        Register { id } => (json!({"action":"register","id":id}), None),
        Inspect { id } => (json!({"action":"inspect","id":id}), None),
        Verify { id } => (json!({"action":"verify","id":id}), None),
        Load { id } => (json!({"action":"load","id":id}), None),
        Switch { from, id } => (json!({"action":"switch","id":id}), Some(from)),
        Probe { id } => (json!({"action":"probe","id":id}), Some(id)),
        SpeechPreview {
            id,
            text,
            timeout_ms,
        } => (
            json!({"action":"speech_preview","id":id,"text":text,"timeout_ms":timeout_ms}),
            None,
        ),
        SpeechScene {
            id,
            scene,
            timeout_ms,
        } => {
            let Ok(scene) = serde_json::from_str::<serde_json::Value>(&scene) else {
                let error = json!({"ok":false,"pending":false,"state":"unloaded","scope":"one_shot",
                    "errors":[{"code":"invalid_argument","path":"arguments.scene",
                      "message":"Invalid scene JSON.","suggestion":"Use an object with lines and only finite JSON numbers."}],"warnings":[]});
                println!("{error}");
                return ExitCode::from(2);
            };
            (
                json!({"action":"speech_scene","id":id,"scene":scene,"timeout_ms":timeout_ms}),
                None,
            )
        }
        SongPreview {
            id,
            song,
            plan_only,
            timeout_ms,
        } => {
            let Ok(song) = serde_json::from_str::<serde_json::Value>(&song) else {
                let error = json!({"ok":false,"pending":false,"state":"unloaded","scope":"one_shot",
                    "errors":[{"code":"invalid_argument","path":"arguments.song","message":"Invalid song JSON.",
                    "suggestion":"Pass one song object with mode, description, duration_ms and lyrics for vocal mode."}],"warnings":[]});
                println!("{error}");
                return ExitCode::from(2);
            };
            (
                json!({"action":"song_preview","id":id,"song":song,"plan_only":plan_only,"timeout_ms":timeout_ms}),
                None,
            )
        }
        Review {
            mut review,
            timeout_ms,
        } => {
            use std::io::Read;
            if review == "-" {
                review.clear();
                if std::io::stdin()
                    .take(32769)
                    .read_to_string(&mut review)
                    .is_err()
                {
                    review.clear();
                }
            }
            let request = if review.len() <= 32768 {
                serde_json::from_str::<serde_json::Value>(&review).ok()
            } else {
                None
            };
            (
                json!({"action":"review","review":request,"timeout_ms":timeout_ms}),
                None,
            )
        }
        Status => (json!({"action":"status"}), None),
        Unload => (json!({"action":"unload"}), None),
    };
    let session = duck_echo_tools::models::Session::new(Path::new("."), None);
    let reply = session.one_shot(&args, from.as_deref());
    println!("{reply}");
    if reply["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

fn voice(mut request: String, project: &ProjectArgs) -> ExitCode {
    use duck_echo_tools::models::voice;
    use std::io::Read;
    if request == "-" {
        request.clear();
        if std::io::stdin()
            .take(voice::MAX_REQUEST_BYTES as u64 + 1)
            .read_to_string(&mut request)
            .is_err()
        {
            request.clear();
        }
    }
    let reply = match open_root(project) {
        Ok(root) => voice::execute_json(&root, project.by.into(), &request),
        Err(e) => serde_json::json!(e.into_report()),
    };
    println!("{reply}");
    if reply["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}
