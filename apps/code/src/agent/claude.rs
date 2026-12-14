//! Claude Code, run in its print mode for each question, its answer read
//! as it streams.
//!
//! `claude -p --output-format stream-json --verbose --include-partial-messages`,
//! with the question on its standard input (no quoting to get wrong, no
//! limit on its length) and `--resume <session>` to go on with the same
//! conversation. In print mode nothing can be approved, so whatever
//! the permission mode does not allow is refused, and said to be.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::{Agent, Heard, Mode, Question, Sink};

/// Variables a Claude Code session sets for the programs it runs. A
/// NeoCode started from a terminal inside one passes them on, and a
/// `claude` that sees them takes itself for part of that session.
const SESSION_VARS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_EMIT_STARTUP_TIMING",
    "CLAUDE_CODE_STARTUP_FAILURE_RESULTS",
    "CLAUDE_CODE_QUESTION_PREVIEW_FORMAT",
    "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING",
    "CLAUDE_AGENT_SDK_VERSION",
    "CLAUDE_PID",
    "MCP_CONNECTION_NONBLOCKING",
];

/// How to get Claude Code, said when it cannot be found.
pub const INSTALL: &str = "Claude Code was not found. Install it, in PowerShell with `irm https://claude.ai/install.ps1 | iex`, on macOS or Linux with `curl -fsSL https://claude.ai/install.sh | bash`, or with `npm install -g @anthropic-ai/claude-code`. Then run `claude` once in a terminal to sign in, and ask again here. NeoCode looks on the PATH, in ~/.local/bin, in npm's folder and in the VS Code extension; NEOCODE_CLAUDE can name the program instead.";

/// A copy of Claude Code on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub program: PathBuf,
    /// Where it was found, in words.
    pub from: &'static str,
}

/// The version in an extension folder's name, `anthropic.claude-code-2.1.336-win32-x64`.
fn version_of(folder: &str) -> Vec<u32> {
    let rest = folder.strip_prefix("anthropic.claude-code-").unwrap_or_default();
    rest.split('-').next().unwrap_or_default().split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

/// The copies the editors' Claude Code extensions carry, newest first.
fn in_editors(home: &Path) -> Vec<PathBuf> {
    let exe = if cfg!(windows) { "claude.exe" } else { "claude" };
    let mut found: Vec<(Vec<u32>, PathBuf)> = vec![];
    for editor in [".vscode", ".vscode-insiders", ".cursor", ".windsurf", ".vscode-oss"] {
        for entry in std::fs::read_dir(home.join(editor).join("extensions")).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let program = entry.path().join("resources").join("native-binary").join(exe);
            if name.starts_with("anthropic.claude-code-") && program.is_file() {
                found.push((version_of(&name), program));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, p)| p).collect()
}

/// Finds Claude Code: the program `chosen` names if there is one, else
/// the first in `dirs` (the PATH and the usual install folders), else
/// where its own installer and npm put it, else the copy an editor's
/// extension brings. Looks at the disk, so it is done once, not per view.
pub fn find(chosen: Option<PathBuf>, dirs: &[PathBuf], home: &Path) -> Option<Found> {
    if let Some(program) = chosen.filter(|p| p.is_file()) {
        return Some(Found { program, from: "NEOCODE_CLAUDE" });
    }
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    for dir in dirs {
        for name in names {
            let program = dir.join(name);
            if program.is_file() {
                return Some(Found { program, from: "the PATH" });
            }
        }
    }
    let mut usual = vec![];
    for dir in [home.join(".local").join("bin"), home.join(".claude").join("local")] {
        usual.extend(names.iter().map(|n| dir.join(n)));
    }
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|_| cfg!(windows)) {
        usual.push(PathBuf::from(appdata).join("npm").join("claude.cmd"));
    }
    if let Some(program) = usual.into_iter().find(|p| p.is_file()) {
        return Some(Found { program, from: "its install folder" });
    }
    in_editors(home).into_iter().next().map(|program| Found { program, from: "the VS Code extension" })
}

/// Claude Code, as a program run for each question.
pub struct ClaudeCode {
    found: Found,
    /// The PATH to give it, so that the commands it runs find the user's tools
    /// when NeoCode was started from a launcher with a bare one.
    path: Option<OsString>,
    /// The conversation so far, by the name Claude Code gave it.
    session: Arc<Mutex<Option<String>>>,
    /// The program answering now, with the number of the question it is on.
    running: Arc<Mutex<Option<(u64, Child)>>>,
    asked: u64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl ClaudeCode {
    pub fn new(found: Found, path: Option<OsString>) -> Self {
        Self { found, path, session: Arc::default(), running: Arc::default(), asked: 0 }
    }

    /// What it is run with: the question itself goes in on standard input.
    pub fn arguments(mode: Mode, session: Option<&str>) -> Vec<String> {
        let mut args: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--permission-mode", mode.name()].map(str::to_owned).into();
        if let Some(session) = session {
            args.extend(["--resume".to_owned(), session.to_owned()]);
        }
        args
    }

    /// The command for one question, not yet started.
    fn command(&self, question: &Question) -> std::process::Command {
        let session = lock(&self.session).clone();
        let mut command = neo_desktop::command(&self.found.program);
        command.args(Self::arguments(question.mode, session.as_deref())).current_dir(&question.cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        for var in SESSION_VARS {
            command.env_remove(var);
        }
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        command
    }

    #[cfg(test)]
    pub fn session(&self) -> Option<String> {
        lock(&self.session).clone()
    }
}

/// Stops a program and whatever it started: the shell running a command for it, say.
fn kill(child: &mut Child) {
    #[cfg(windows)]
    {
        let _ = neo_desktop::command("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// What has been made of one answer's lines so far.
#[derive(Default)]
pub struct Reading {
    /// Whether the answer is coming in pieces as it is written. If not,
    /// as from a version without them, the whole blocks are used.
    partial: bool,
    /// Whether any of the answer's words have been heard.
    texted: bool,
    pub ended: bool,
}

/// What a tool sent back: its words, whether as a string or as parts.
fn result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .map(|p| match p["type"].as_str() {
                Some("text") => p["text"].as_str().unwrap_or_default().to_owned(),
                Some("image") => "[a picture]".to_owned(),
                _ => String::new(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Why it could not go on, with what to do about it where that is known.
fn failure(why: &str) -> String {
    let lower = why.to_ascii_lowercase();
    let hint = if lower.contains("/login") || lower.contains("api key") || lower.contains("not logged in") || lower.contains("authenticat") { " Run `claude` once in a terminal to sign in." } else { "" };
    format!("Claude Code could not finish: {why}{hint}")
}

/// What one line of Claude Code's streamed output says, and the name of
/// the conversation if the line carries it.
pub fn read_line(line: &str, reading: &mut Reading) -> (Vec<Heard>, Option<String>) {
    let Ok(line) = serde_json::from_str::<Value>(line) else { return (vec![], None) };
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let session = text(&line["session_id"]);
    let mut heard = vec![];
    // What a helper it started says to it and hears back is its own affair.
    if line["parent_tool_use_id"].is_string() {
        return (heard, session);
    }
    match line["type"].as_str() {
        Some("stream_event") => {
            reading.partial = true;
            let event = &line["event"];
            match event["type"].as_str() {
                Some("content_block_start") => {
                    let block = &event["content_block"];
                    match block["type"].as_str() {
                        Some("tool_use") => {
                            if let (Some(id), Some(name)) = (text(&block["id"]), text(&block["name"])) {
                                heard.push(Heard::Tool { id, name });
                            }
                        }
                        // A new stretch of words after earlier ones.
                        Some("text") if reading.texted => heard.push(Heard::Text("\n\n".into())),
                        _ => {}
                    }
                }
                Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
                    if let Some(more) = text(&event["delta"]["text"]).filter(|t| !t.is_empty()) {
                        reading.texted = true;
                        heard.push(Heard::Text(more));
                    }
                }
                _ => {}
            }
        }
        // Whole blocks, after the pieces: what was given to each tool, and
        // the words only if they did not come in pieces.
        Some("assistant") => {
            for block in line["message"]["content"].as_array().into_iter().flatten() {
                match block["type"].as_str() {
                    Some("tool_use") => {
                        let Some(id) = text(&block["id"]) else { continue };
                        if !reading.partial && let Some(name) = text(&block["name"]) {
                            heard.push(Heard::Tool { id: id.clone(), name });
                        }
                        heard.push(Heard::Given { id, input: block["input"].clone() });
                    }
                    Some("text") if !reading.partial => {
                        if let Some(words) = text(&block["text"]).filter(|t| !t.is_empty()) {
                            if reading.texted {
                                heard.push(Heard::Text("\n\n".into()));
                            }
                            reading.texted = true;
                            heard.push(Heard::Text(words));
                        }
                    }
                    _ => {}
                }
            }
        }
        Some("user") => {
            for block in line["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "tool_result") {
                if let Some(id) = text(&block["tool_use_id"]) {
                    heard.push(Heard::Back { id, text: result_text(block.get("content")), failed: block["is_error"] == true });
                }
            }
        }
        Some("system") if line["subtype"] == "permission_denied" => {
            if let Some(id) = text(&line["tool_use_id"]) {
                heard.push(Heard::Denied { id, why: text(&line["message"]).unwrap_or_else(|| "Not allowed.".into()) });
            }
        }
        Some("result") => {
            reading.ended = true;
            let failed = line["is_error"] == true || line["subtype"].as_str().is_some_and(|s| s != "success");
            if failed {
                let why = line["errors"][0].as_str().or(line["result"].as_str()).or(line["subtype"].as_str()).unwrap_or("it did not say why");
                heard.push(Heard::Failed(failure(why)));
            } else {
                if let (false, Some(whole)) = (reading.texted, text(&line["result"]).filter(|t| !t.is_empty())) {
                    heard.push(Heard::Text(whole));
                }
                heard.push(Heard::Done);
            }
        }
        _ => {}
    }
    (heard, session)
}

impl Agent for ClaudeCode {
    fn describe(&self) -> String {
        format!("Claude Code, from {}", self.found.from)
    }

    fn ask(&mut self, question: &Question, heard: Sink) {
        self.stop();
        self.asked += 1;
        let asked = self.asked;
        let mut child = match self.command(question).spawn() {
            Ok(child) => child,
            Err(e) => {
                heard(Heard::Failed(format!("Couldn't start Claude Code ({}): {e}", self.found.program.display())));
                return;
            }
        };
        let (Some(mut input), Some(output), Some(errors)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            kill(&mut child);
            heard(Heard::Failed("Couldn't talk to Claude Code.".into()));
            return;
        };
        let prompt = question.prompt.clone();
        // Written from a thread of its own; closing it says that is all.
        std::thread::spawn(move || {
            let _ = input.write_all(prompt.as_bytes());
        });
        // What it says on the side, kept for when it falls over.
        let said_aside = Arc::new(Mutex::new(String::new()));
        let aside = {
            let said_aside = said_aside.clone();
            std::thread::spawn(move || {
                let mut all = String::new();
                let _ = BufReader::new(errors).read_to_string(&mut all);
                *lock(&said_aside) = all;
            })
        };
        *lock(&self.running) = Some((asked, child));
        let (session, running) = (self.session.clone(), self.running.clone());
        std::thread::spawn(move || {
            let current = |running: &Mutex<Option<(u64, Child)>>| lock(running).as_ref().is_some_and(|(n, _)| *n == asked);
            let mut reading = Reading::default();
            let mut reader = BufReader::new(output);
            let mut bytes = vec![];
            while reader.read_until(b'\n', &mut bytes).is_ok_and(|n| n > 0) {
                let (said, named) = read_line(&String::from_utf8_lossy(&bytes), &mut reading);
                bytes.clear();
                if let Some(named) = named {
                    *lock(&session) = Some(named);
                }
                // Stopped: nothing more is to be heard from this one.
                if !current(&running) {
                    return;
                }
                for said in said {
                    heard(said);
                }
            }
            // It has gone quiet: finished, stopped from here, or fallen over.
            let finished = {
                let mut running = lock(&running);
                if running.as_ref().is_some_and(|(n, _)| *n == asked) { running.take() } else { None }
            };
            let Some((_, mut child)) = finished else { return };
            let code = child.wait().ok().and_then(|s| s.code());
            let _ = aside.join();
            if !reading.ended {
                let said = lock(&said_aside).clone();
                let why = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).map(str::to_owned).unwrap_or_else(|| match code {
                    Some(code) => format!("it ended without answering, with exit code {code}"),
                    None => "it ended without answering".into(),
                });
                heard(Heard::Failed(failure(&why)));
            }
        });
    }

    fn stop(&mut self) {
        let running = lock(&self.running).take();
        if let Some((_, mut child)) = running {
            kill(&mut child);
        }
    }

    fn forget(&mut self) {
        self.stop();
        *lock(&self.session) = None;
    }
}

impl Drop for ClaudeCode {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn all(lines: &[&str]) -> (Vec<Heard>, Option<String>) {
        let mut reading = Reading::default();
        let (mut heard, mut session) = (vec![], None);
        for line in lines {
            let (said, named) = read_line(line, &mut reading);
            heard.extend(said);
            session = named.or(session);
        }
        (heard, session)
    }

    /// Lines as Claude Code 2.1.336 wrote them on this computer (trimmed of
    /// fields nothing reads): a file read, a write refused, then words.
    #[test]
    fn an_answer_is_read_from_the_lines_as_they_come() {
        let (heard, session) = all(&[
            r#"{"type":"system","subtype":"init","cwd":"C:\\work","session_id":"e0cd","tools":["Read","Write"],"permissionMode":"default"}"#,
            r#"{"type":"system","subtype":"status","status":"requesting","session_id":"e0cd"}"#,
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"model":"claude-haiku-5-5","content":[]}},"session_id":"e0cd","parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"Read","input":{},"caller":{"type":"direct"}}},"session_id":"e0cd","parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"file_path\": \"C:"}},"session_id":"e0cd","parent_tool_use_id":null}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"Read","input":{"file_path":"C:\\work\\hello.txt"}}]},"parent_tool_use_id":null,"session_id":"e0cd"}"#,
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed"},"session_id":"e0cd"}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_1","type":"tool_result","content":"1\tok\n2\t"}]},"parent_tool_use_id":null,"session_id":"e0cd"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_2","name":"Write","input":{}}},"session_id":"e0cd","parent_tool_use_id":null}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_2","name":"Write","input":{"file_path":"C:\\work\\out.txt","content":"done"}}]},"parent_tool_use_id":null,"session_id":"e0cd"}"#,
            r#"{"type":"system","subtype":"permission_denied","tool_name":"Write","tool_use_id":"toolu_2","message":"Claude requested permissions to write to C:\\work\\out.txt, but you haven't granted it yet.","session_id":"e0cd"}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"Claude requested permissions to write to C:\\work\\out.txt, but you haven't granted it yet.","is_error":true,"tool_use_id":"toolu_2"}]},"parent_tool_use_id":null,"session_id":"e0cd"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}},"session_id":"e0cd","parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hmm"}},"session_id":"e0cd","parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}},"session_id":"e0cd","parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"The Read "}},"session_id":"e0cd","parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"worked."}},"session_id":"e0cd","parent_tool_use_id":null}"#,
            // A helper's own words are not the answer.
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"helper"}},"session_id":"e0cd","parent_tool_use_id":"toolu_9"}"#,
            // The same words again, whole: already heard.
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"The Read worked."}]},"parent_tool_use_id":null,"session_id":"e0cd"}"#,
            "not a line of it at all",
            r#"{"duration_api_ms":5131,"session_id":"e0cd","total_cost_usd":0.0038,"permission_denials":[{"tool_name":"Write","tool_use_id":"toolu_2","tool_input":{"file_path":"C:\\work\\out.txt","content":"done"}}],"is_error":false,"num_turns":3,"subtype":"success","result":"The Read worked.","type":"result"}"#,
        ]);
        assert_eq!(
            heard,
            [
                Heard::Tool { id: "toolu_1".into(), name: "Read".into() },
                Heard::Given { id: "toolu_1".into(), input: json!({ "file_path": "C:\\work\\hello.txt" }) },
                Heard::Back { id: "toolu_1".into(), text: "1\tok\n2\t".into(), failed: false },
                Heard::Tool { id: "toolu_2".into(), name: "Write".into() },
                Heard::Given { id: "toolu_2".into(), input: json!({ "file_path": "C:\\work\\out.txt", "content": "done" }) },
                Heard::Denied { id: "toolu_2".into(), why: "Claude requested permissions to write to C:\\work\\out.txt, but you haven't granted it yet.".into() },
                Heard::Back { id: "toolu_2".into(), text: "Claude requested permissions to write to C:\\work\\out.txt, but you haven't granted it yet.".into(), failed: true },
                Heard::Text("The Read ".into()),
                Heard::Text("worked.".into()),
                Heard::Done,
            ]
        );
        assert_eq!(session.as_deref(), Some("e0cd"));
    }

    #[test]
    fn stretches_of_words_are_kept_apart_and_an_answer_without_pieces_is_taken_whole() {
        let (heard, _) = all(&[
            r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"One."}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Two."}}}"#,
        ]);
        assert_eq!(heard, [Heard::Text("One.".into()), Heard::Text("\n\n".into()), Heard::Text("Two.".into())]);

        // Without --include-partial-messages: the whole blocks.
        let (heard, _) = all(&[
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Looking."},{"type":"tool_use","id":"t","name":"Grep","input":{"pattern":"fn main"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t","content":[{"type":"text","text":"src/main.rs"},{"type":"image"}]}]}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"Found it."}"#,
        ]);
        assert_eq!(
            heard,
            [
                Heard::Text("Looking.".into()),
                Heard::Tool { id: "t".into(), name: "Grep".into() },
                Heard::Given { id: "t".into(), input: json!({ "pattern": "fn main" }) },
                Heard::Back { id: "t".into(), text: "src/main.rs\n[a picture]".into(), failed: false },
                Heard::Done,
            ],
            "the result's words are not added to words already heard"
        );
        let (heard, _) = all(&[r#"{"type":"result","subtype":"success","is_error":false,"result":"Done."}"#]);
        assert_eq!(heard, [Heard::Text("Done.".into()), Heard::Done]);
    }

    #[test]
    fn a_failure_says_why_and_what_to_do() {
        let (heard, _) = all(&[r#"{"type":"result","subtype":"error_max_turns","is_error":true,"errors":["too many turns"]}"#]);
        assert_eq!(heard, [Heard::Failed("Claude Code could not finish: too many turns".into())]);
        let (heard, _) = all(&[r#"{"type":"result","subtype":"success","is_error":true,"result":"Invalid API key · Please run /login"}"#]);
        assert_eq!(heard, [Heard::Failed("Claude Code could not finish: Invalid API key · Please run /login Run `claude` once in a terminal to sign in.".into())]);
    }

    #[test]
    fn it_is_run_in_the_mode_chosen_going_on_with_the_conversation_and_outside_any_other_session() {
        let first = ClaudeCode::arguments(Mode::Edit, None);
        assert_eq!(first, ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--permission-mode", "acceptEdits"]);
        assert!(!first.iter().any(|a| a.contains("Read the file")), "the question goes in on standard input");
        let next = ClaudeCode::arguments(Mode::ReadOnly, Some("abc"));
        assert_eq!(next[next.len() - 4..], ["--permission-mode", "default", "--resume", "abc"]);
        assert_eq!(ClaudeCode::arguments(Mode::Full, None).last().map(String::as_str), Some("bypassPermissions"));

        let agent = ClaudeCode::new(Found { program: PathBuf::from("claude"), from: "the PATH" }, Some("/opt/bin".into()));
        let command = agent.command(&Question { prompt: "hi".into(), cwd: std::env::temp_dir(), mode: Mode::Edit });
        let envs: Vec<(String, Option<String>)> = command.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect();
        assert!(envs.contains(&("CLAUDECODE".into(), None)), "a session NeoCode was started from is not passed on");
        assert!(envs.contains(&("PATH".into(), Some("/opt/bin".into()))));
        assert_eq!(command.get_current_dir(), Some(std::env::temp_dir().as_path()));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("neo-code-agent-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    #[test]
    fn claude_is_found_on_the_path_before_the_copy_vs_code_brings_newest_first() {
        let home = scratch("find");
        let exe = if cfg!(windows) { "claude.exe" } else { "claude" };
        assert_eq!(find(None, &[], &home), None, "nothing installed");
        let extension = |v: &str| home.join(".vscode/extensions").join(format!("anthropic.claude-code-{v}-win32-x64/resources/native-binary")).join(exe);
        touch(&extension("2.1.9"));
        touch(&extension("2.1.10"));
        std::fs::create_dir_all(home.join(".vscode/extensions/rust-lang.rust-analyzer-0.3.1")).unwrap();
        assert_eq!(find(None, &[], &home), Some(Found { program: extension("2.1.10"), from: "the VS Code extension" }), "by version, not by name");
        let installed = home.join(".local/bin").join(exe);
        touch(&installed);
        assert_eq!(find(None, &[], &home).map(|f| f.program), Some(installed.clone()));
        let on_path = home.join("tools").join(exe);
        touch(&on_path);
        assert_eq!(find(None, &[home.join("nowhere"), home.join("tools")], &home), Some(Found { program: on_path, from: "the PATH" }));
        assert_eq!(find(Some(installed.clone()), &[home.join("tools")], &home).map(|f| f.from), Some("NEOCODE_CLAUDE"));
        assert_eq!(find(Some(home.join("missing")), &[], &home).map(|f| f.program), Some(installed), "a name that is not there is passed over");
        let _ = std::fs::remove_dir_all(home);
    }

    /// A stand-in for Claude Code: a script that says what it would.
    fn stand_in(dir: &Path) -> PathBuf {
        if cfg!(windows) {
            let script = dir.join("claude.cmd");
            std::fs::write(
                &script,
                "@echo off\r\nset /p ASKED=\r\nset SAID=first\r\necho %* | findstr /C:\"--resume s-1\" >nul && set SAID=again\r\necho {\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-1\"}\r\necho {\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"%SAID% %ASKED%\"}},\"session_id\":\"s-1\"}\r\nif \"%ASKED%\"==\"wait\" ping -n 30 127.0.0.1 >nul\r\nif \"%ASKED%\"==\"fail\" goto fail\r\necho {\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"x\",\"session_id\":\"s-1\"}\r\nexit /b 0\r\n:fail\r\necho it broke 1>&2\r\nexit /b 3\r\n",
            )
            .unwrap();
            script
        } else {
            let script = dir.join("claude");
            std::fs::write(
                &script,
                "#!/bin/sh\nread -r ASKED\ncase \"$*\" in *\"--resume s-1\"*) SAID=again ;; *) SAID=first ;; esac\necho '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-1\"}'\necho '{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"'\"$SAID $ASKED\"'\"}},\"session_id\":\"s-1\"}'\ncase \"$ASKED\" in wait) sleep 30 ;; fail) echo 'it broke' >&2; exit 3 ;; esac\necho '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"x\",\"session_id\":\"s-1\"}'\n",
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            script
        }
    }

    #[test]
    fn a_program_is_run_heard_resumed_and_stopped() {
        let dir = scratch("run");
        let mut agent = ClaudeCode::new(Found { program: stand_in(&dir), from: "a test" }, None);
        let ask = |agent: &mut ClaudeCode, asked: &str, wait_for: usize| {
            let (send, heard) = std::sync::mpsc::channel();
            agent.ask(&Question { prompt: format!("{asked}\n"), cwd: dir.clone(), mode: Mode::Edit }, Box::new(move |h| drop(send.send(h))));
            let patience = std::time::Duration::from_secs(20);
            (0..wait_for).map_while(|_| heard.recv_timeout(patience).ok()).collect::<Vec<Heard>>()
        };
        assert_eq!(ask(&mut agent, "hello", 2), [Heard::Text("first hello".into()), Heard::Done]);
        assert_eq!(agent.session().as_deref(), Some("s-1"));
        // The next question goes on with the conversation the first one named.
        assert_eq!(ask(&mut agent, "more", 2), [Heard::Text("again more".into()), Heard::Done]);
        // One that falls over says what it said last.
        assert_eq!(ask(&mut agent, "fail", 2), [Heard::Text("again fail".into()), Heard::Failed("Claude Code could not finish: it broke".into())]);
        // A new conversation does not resume the old one.
        agent.forget();
        assert_eq!(ask(&mut agent, "anew", 2), [Heard::Text("first anew".into()), Heard::Done]);
        // One taking its time is stopped at once, with whatever it started, and says nothing more.
        let (send, heard) = std::sync::mpsc::channel();
        agent.ask(&Question { prompt: "wait\n".into(), cwd: dir.clone(), mode: Mode::Edit }, Box::new(move |h| drop(send.send(h))));
        assert_eq!(heard.recv_timeout(std::time::Duration::from_secs(20)).ok(), Some(Heard::Text("again wait".into())));
        let started = std::time::Instant::now();
        agent.stop();
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "stopped in {:?}", started.elapsed());
        assert!(lock(&agent.running).is_none());
        assert_eq!(heard.recv_timeout(std::time::Duration::from_secs(3)).ok(), None, "nothing after a stop");
        // A program that cannot be started says so.
        let mut missing = ClaudeCode::new(Found { program: dir.join("not-there.exe"), from: "a test" }, None);
        let (send, heard) = std::sync::mpsc::channel();
        missing.ask(&Question { prompt: "hi".into(), cwd: dir.clone(), mode: Mode::Edit }, Box::new(move |h| drop(send.send(h))));
        assert!(matches!(heard.recv_timeout(std::time::Duration::from_secs(5)), Ok(Heard::Failed(why)) if why.starts_with("Couldn't start Claude Code")));
        drop(agent);
        let _ = std::fs::remove_dir_all(dir);
    }
}
