//! `neo`: drives the Neo apps that are running, from a terminal or a
//! script, as `swaymsg` and `hyprctl` do a window manager.
//!
//!     neo run code.open src/main.rs      run a command in the running NeoCode
//!     neo get code editor.tabSize        a setting as it stands, after rules
//!     neo watch code saved               print events as they happen
//!     neo list commands code             what an app offers, with help
//!     neo list apps                      the apps running now
//!     neo config check                   read every settings file, and say what is wrong
//!
//! Each app listens on a socket of its own; see `neo_desktop::control::ipc`.

use std::io::Write;
use std::process::ExitCode;

use neo_desktop::control::{Invocation, Shape, ipc};
use serde_json::{Value, json};

const HELP: &str = "neo: drive the Neo apps that are running.

Usage:
  neo run COMMAND [ARGS...]        Run a command, such as code.open src/main.rs
  neo get APP SETTING [--path P] [--project P]
                                   A setting as it stands, after per-machine blocks and the
                                   rules that hold for that path or project
  neo watch APP [EVENT...]         Print APP's events as they happen, one JSON object a line
  neo list commands|events|keys|problems APP
                                   What APP offers, the keys bound in it, or mistakes in its files
  neo list apps                    The apps running now
  neo config check                 Read every settings file and say what is wrong in them
  neo config path                  Where the settings files are

APP is an app's short name: code, files, recorder, shell, settings… (neo-code works too).
An argument that reads as JSON (12, true, [1,2]) is passed as that; anything else as text.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match words.as_slice() {
        [] | ["help" | "-h" | "--help", ..] => {
            println!("{HELP}");
            Ok(())
        }
        ["run", command, rest @ ..] => run(command, rest),
        ["get", app, setting, rest @ ..] => get(app, setting, rest),
        ["watch", app, events @ ..] => watch(app, events),
        ["list", "apps"] => {
            ipc::running().iter().for_each(|p| println!("{p}"));
            Ok(())
        }
        ["list", what @ ("commands" | "events" | "keys" | "problems"), app] => list(what, app),
        ["config", "check"] => check(),
        ["config", "path"] => {
            println!("{}", neo_desktop::config_dir().display());
            Ok(())
        }
        _ => Err(format!("That is not something neo does.\n\n{HELP}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("neo: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `code` from `code`, `neo-code` or `code.open`.
fn prefix(app: &str) -> &str {
    let app = app.strip_prefix("neo-").unwrap_or(app);
    app.split('.').next().unwrap_or(app)
}

fn arg(text: &str) -> Value {
    serde_json::from_str::<Value>(text).ok().filter(|v| !v.is_string()).unwrap_or_else(|| Value::String(text.to_owned()))
}

fn run(command: &str, rest: &[&str]) -> Result<(), String> {
    let run = Invocation { name: command.to_owned(), args: rest.iter().map(|a| arg(a)).collect() };
    ipc::ask(prefix(command), &json!({ "run": run.name, "args": run.args })).map(|_| ())
}

fn get(app: &str, setting: &str, rest: &[&str]) -> Result<(), String> {
    let mut known = serde_json::Map::new();
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        let field = flag.strip_prefix("--").ok_or_else(|| format!("{flag}: give --path or --project, or another field a rule names"))?;
        let value = rest.next().ok_or_else(|| format!("{flag} needs a value"))?;
        known.insert(field.to_owned(), Value::String(absolute(value)));
    }
    match ipc::ask(prefix(app), &json!({ "get": setting, "known": known }))? {
        Value::Null => Err(format!("{setting} is not set in {}'s files", prefix(app))),
        Value::String(s) => {
            println!("{s}");
            Ok(())
        }
        v => {
            println!("{v}");
            Ok(())
        }
    }
}

fn absolute(path: &str) -> String {
    std::path::absolute(path).map_or_else(|_| path.to_owned(), |p| p.to_string_lossy().into_owned())
}

fn watch(app: &str, events: &[&str]) -> Result<(), String> {
    let wants: Vec<String> = events.iter().map(|e| (*e).to_owned()).collect();
    let mut out = std::io::stdout();
    ipc::watch(prefix(app), &wants, |e| writeln!(out, "{e}").and_then(|()| out.flush()).is_ok())
}

fn list(what: &str, app: &str) -> Result<(), String> {
    let p = prefix(app);
    let Value::Array(items) = ipc::ask(p, &json!({ "list": what }))? else { return Err(format!("{p} answered with something that is not a list")) };
    if items.is_empty() {
        println!("{}", if what == "problems" { "No mistakes.".to_owned() } else { format!("{p} has no {what}.") });
    }
    for i in &items {
        let s = |k: &str| i.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        match what {
            "commands" => println!("{:<34} {}", format!("{} {}", s("name"), s("args")).trim(), s("help")),
            "events" => println!("{:<34} {}", if s("fields").is_empty() { s("name") } else { format!("{} {{{}}}", s("name"), s("fields")) }, s("help")),
            "keys" => println!("{:<24} {}", if s("mode").is_empty() { s("keys") } else { format!("[{}] {}", s("mode"), s("keys")) }, s("run")),
            _ => println!("{}", i.as_str().unwrap_or_default()),
        }
    }
    Ok(())
}

/// Reads the desktop's file and each app's, and says what is wrong; with
/// an app running, also whether its keys and hooks name commands it has.
fn check() -> Result<(), String> {
    let desktop = neo_desktop::config::desktop_path();
    let apps_dir = desktop.parent().map(|d| d.join("apps")).unwrap_or_default();
    let mut apps: Vec<String> = std::fs::read_dir(&apps_dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".toml").map(str::to_owned)).collect();
    apps.sort();
    let mut problems = vec![];
    let machine = neo_desktop::control::shape::Machine::this();
    let own = Shape::read(std::slice::from_ref(&desktop), &machine);
    problems.extend(own.problems.iter().cloned());
    let read = 1 + apps.len();
    for app in &apps {
        let shape = Shape::read(&[desktop.clone(), neo_desktop::config::app_path(app)], &machine);
        problems.extend(shape.problems.iter().filter(|p| !own.problems.contains(p)).cloned());
        // What the app can do is known only to the app, when it is running.
        let p = prefix(app);
        if let Ok(Value::Array(commands)) = ipc::ask(p, &json!({ "list": "commands" })) {
            let has = |name: &str| commands.iter().any(|c| c.get("name").and_then(Value::as_str) == Some(name));
            for b in &shape.bindings {
                if b.run.name.starts_with(&format!("{p}.")) && !has(&b.run.name) {
                    problems.push(format!("{app}.toml: “{}” runs {}, which {p} does not have", b.written, b.run.name));
                }
            }
            for h in &shape.hooks {
                if h.run.name.starts_with(&format!("{p}.")) && !has(&h.run.name) {
                    problems.push(format!("{app}.toml: the hook on {} runs {}, which {p} does not have", h.on, h.run.name));
                }
            }
        }
    }
    problems.dedup();
    if problems.is_empty() {
        println!("{read} files read; no mistakes.");
        Ok(())
    } else {
        problems.iter().for_each(|p| println!("{p}"));
        Err(format!("{} mistake{} in {read} files", problems.len(), if problems.len() == 1 { "" } else { "s" }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_are_named_short_and_arguments_read_as_json_where_they_can() {
        assert_eq!((prefix("code"), prefix("neo-code"), prefix("code.open"), prefix("recorder.save-replay")), ("code", "code", "code", "recorder"));
        assert_eq!((arg("12"), arg("true"), arg("[1,2]"), arg("src/main.rs"), arg("\"quoted\"")), (json!(12), json!(true), json!([1, 2]), json!("src/main.rs"), json!("\"quoted\"")));
    }
}
