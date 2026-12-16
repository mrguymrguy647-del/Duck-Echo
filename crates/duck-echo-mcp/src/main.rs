//! `duck-echo-mcp`: the Duck Echo agent tools as a Model Context Protocol
//! server over stdio.
//!
//! Usage: `duck-echo-mcp [--root DIR]`. Every file path a tool receives is
//! resolved against DIR (default: the current directory) and must stay
//! inside it. Messages are newline-delimited JSON-RPC 2.0 on stdin and
//! stdout; logs go to stderr.

mod protocol;
mod tools;

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    if let Some(code) = duck_echo_tools::models::worker_entry() {
        return code;
    }
    let mut args = std::env::args().skip(1);
    let mut root = PathBuf::from(".");
    let mut duck_forge: Option<PathBuf> = None;
    let mut ear: Option<PathBuf> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            // `--ear PROGRAM` is the old spelling, still accepted.
            "--ear-program" | "--ear" => match args.next() {
                Some(program) => {
                    if a == "--ear" {
                        eprintln!(
                            "duck-echo-mcp: note: --ear PROGRAM is now spelled --ear-program PROGRAM; the old spelling still works"
                        );
                    }
                    ear = Some(PathBuf::from(program))
                }
                None => {
                    eprintln!("duck-echo-mcp: {a} needs the Duck Ear program");
                    return ExitCode::from(2);
                }
            },
            "--duck-forge" => match args.next() {
                Some(dir) => duck_forge = Some(PathBuf::from(dir)),
                None => {
                    eprintln!("duck-echo-mcp: --duck-forge needs the Duck Forge folder");
                    return ExitCode::from(2);
                }
            },
            "--root" => match args.next() {
                Some(dir) => root = PathBuf::from(dir),
                None => {
                    eprintln!("duck-echo-mcp: --root needs a directory");
                    return ExitCode::from(2);
                }
            },
            "--version" | "-V" => {
                println!("duck-echo-mcp {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                println!(
                    "duck-echo-mcp [--root DIR] [--duck-forge DIR] [--ear-program PROGRAM]\n\nDuck Echo tools as an MCP server over stdio. File paths given to tools\nare resolved against DIR (default: the current directory) and must stay\ninside it. With --duck-forge, game_send and game_list work with the games\nof that Duck Forge folder, writing only into their assets and art folders.\nWith --ear-program (or DUCK_ECHO_EAR), listen and analyze with ear: true use that\nDuck Ear program; otherwise the installed Ear, if there is one. The server\nkeeps one Ear, and stops it after 10 minutes with no question.\nSet DUCK_ECHO_MODEL_HOME to a separate local directory to enable the model test tool."
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("duck-echo-mcp: unknown argument `{other}` (try --help)");
                return ExitCode::from(2);
            }
        }
    }
    let mut root = match duck_echo_tools::root::Root::new(&root) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("duck-echo-mcp: {e}");
            return ExitCode::from(2);
        }
    };
    if let Some(dir) = duck_forge {
        match duck_echo_tools::forge::DuckForge::open(&dir) {
            Ok(forge) => {
                eprintln!("duck-echo-mcp: games of {}", forge.dir().display());
                root = root.with_duck_forge(forge);
            }
            Err(e) => {
                eprintln!("duck-echo-mcp: --duck-forge: {e}");
                return ExitCode::from(2);
            }
        }
    }
    // One Duck Ear for the whole session, started only when a tool asks.
    match duck_echo_tools::ear::EarConfig::from_environment(ear) {
        Ok(config) => root = root.with_ear(duck_echo_tools::ear::EarKeeper::new(config)),
        Err(e) => {
            eprintln!("duck-echo-mcp: {e}");
            return ExitCode::from(2);
        }
    }
    // Leave the protocol and built-in reference tools available on failure.
    // Project tools retry recovery and report any remaining error as JSON.
    if let Err(e) = duck_echo_tools::project::Project::new(&root).recover() {
        eprint!("duck-echo-mcp: {e}");
    }
    eprintln!("duck-echo-mcp: serving tools for {}", root.dir().display());
    let mut server = protocol::Server::new(root);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = server.handle_line(&line) {
            if writeln!(stdout, "{reply}")
                .and_then(|_| stdout.flush())
                .is_err()
            {
                break;
            }
        }
    }
    ExitCode::SUCCESS
}
