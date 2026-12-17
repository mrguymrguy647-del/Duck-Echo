//! Local operator entry point. Read one request on stdin without echoing it.
#![forbid(unsafe_code)]
use duck_echo_tools::models::reference;
use std::io::Read;
use std::path::PathBuf;
fn main() {
    let input = std::io::stdin();
    let mut bytes = Vec::new();
    let result = match std::env::var_os("DUCK_ECHO_CLONE_HOME") {
        Some(dir)
            if std::env::var("DUCK_ECHO_CLONE_OPERATOR").as_deref() == Ok("1")
                && std::env::var_os("DUCK_ECHO_CLONE_AGENT").is_none()
                && input.lock().take(8193).read_to_end(&mut bytes).is_ok() =>
        {
            reference::operator(&PathBuf::from(dir), &bytes)
        }
        _ => {
            serde_json::json!({"ok":false,"errors":[{"code":"no_store","path":"private_home","suggestion":"Use the local operator environment with DUCK_ECHO_CLONE_OPERATOR=1, a private home and no agent flag."}],"warnings":[]})
        }
    };
    println!("{result}");
    if result["ok"] != true {
        std::process::exit(1);
    }
}
