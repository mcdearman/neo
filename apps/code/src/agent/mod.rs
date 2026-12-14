//! Agents in NeoCode: a panel beside the editor where you talk to Claude
//! Code about the open folder, with its answer streamed in as it writes.
//!
//! A stopgap until NeoCode has plugins, kept apart so that it can become
//! one. What the panel needs of the editor is all in `host.rs`; the rest
//! knows nothing of NeoCode:
//!
//! - [`Agent`]: something that can be asked, answers over a while as a
//!   stream of [`Heard`], and can be stopped. [`claude::ClaudeCode`] is
//!   the one there is, running `claude -p` with its streamed JSON.
//! - [`panel::Panel`]: the conversation, the prompt and the agent behind
//!   them, updated by [`panel::PanelMsg`] and drawn without touching the
//!   disk, telling the editor what it needs done as [`panel::Effect`]s.

use std::path::PathBuf;

pub mod claude;
pub mod host;
pub mod panel;

pub use panel::PanelMsg;

/// What an agent says back while it works on what it was asked.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// More of its answer, to go on the end of what it has said so far.
    Text(String),
    /// It has begun to use a tool: its own name for this use, and the tool's.
    Tool { id: String, name: String },
    /// What it gave the tool, whole, once it has written it.
    Given { id: String, input: serde_json::Value },
    /// What came back from the tool, and whether that was a failure.
    Back { id: String, text: String, failed: bool },
    /// A tool was refused, as one needing leave always is when there is
    /// nobody to ask: which use of it, and what was said about it.
    Denied { id: String, why: String },
    /// It has finished.
    Done,
    /// It could not go on, and why.
    Failed(String),
}

/// How far an agent may go without asking. With nobody to ask in print
/// mode, whatever would need leave is refused.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// It may read and search, and nothing else.
    ReadOnly,
    /// It may also change files in the folder.
    #[default]
    Edit,
    /// It may also run commands, anything at all.
    Full,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::ReadOnly, Mode::Edit, Mode::Full];

    pub fn label(self) -> &'static str {
        match self {
            Mode::ReadOnly => "Read only",
            Mode::Edit => "Edit files",
            Mode::Full => "Full access",
        }
    }

    /// Claude Code's name for it, as `--permission-mode` and the settings file take it.
    pub fn name(self) -> &'static str {
        match self {
            Mode::ReadOnly => "default",
            Mode::Edit => "acceptEdits",
            Mode::Full => "bypassPermissions",
        }
    }

    pub fn from_name(name: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.name().eq_ignore_ascii_case(name)).or(match name.to_ascii_lowercase().as_str() {
            "readonly" | "read-only" | "plan" => Some(Mode::ReadOnly),
            "edit" => Some(Mode::Edit),
            "full" => Some(Mode::Full),
            _ => None,
        })
    }

    /// What it allows, in a line for the panel.
    pub fn about(self) -> &'static str {
        match self {
            Mode::ReadOnly => "Claude can read and search the folder. Edits and commands are refused.",
            Mode::Edit => "Claude can read and change files in the folder. Commands are refused.",
            Mode::Full => "Claude can change files and run any command without asking.",
        }
    }
}

/// One thing asked of an agent.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    /// What to send, with whatever the editor adds about what is open.
    pub prompt: String,
    /// The folder to work in.
    pub cwd: PathBuf,
    pub mode: Mode,
}

/// Where what an agent says goes: called from another thread.
pub type Sink = Box<dyn Fn(Heard) + Send + 'static>;

/// A program that can be asked things.
pub trait Agent {
    /// What it is, for the panel's header: "Claude Code", and where it was found.
    fn describe(&self) -> String;

    /// Starts it on a question, going on with the conversation so far.
    /// What it says is passed to `heard` as it says it, ending with
    /// [`Heard::Done`] or [`Heard::Failed`], unless it is stopped first.
    fn ask(&mut self, question: &Question, heard: Sink);

    /// Stops what it is doing, if anything. Nothing more is heard from it.
    fn stop(&mut self);

    /// Forgets the conversation: the next question starts a new one.
    fn forget(&mut self);

    /// Why it cannot answer at all, if it cannot: said at once instead of asking.
    fn unavailable(&self) -> Option<String> {
        None
    }
}

/// No agent: says how to get one.
pub struct NoAgent {
    pub why: String,
}

impl Agent for NoAgent {
    fn describe(&self) -> String {
        "Claude Code is not installed".into()
    }

    fn ask(&mut self, _question: &Question, heard: Sink) {
        heard(Heard::Failed(self.why.clone()));
    }

    fn stop(&mut self) {}

    fn forget(&mut self) {}

    fn unavailable(&self) -> Option<String> {
        Some(self.why.clone())
    }
}
