//! The Agent panel: the conversation with an agent, the place to write
//! to it, and the agent itself.
//!
//! It knows nothing of NeoCode. The editor tells it what is open when
//! something is sent ([`Context`]), and it tells the editor what it needs
//! done ([`Effect`]): to find an agent, to watch the open files and look
//! at them again after the agent has worked, to open a file it named.
//! [`Panel::view`] draws from memory only, never the disk.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use neo::prelude::*;

use super::{Agent, Heard, Mode, Question};

/// Something done in the panel, or heard from the agent.
#[derive(Clone, Debug)]
pub enum PanelMsg {
    /// Show the panel with the keyboard in it, or put it away.
    Toggle,
    Close,
    /// A change to what is being written.
    Edit(Action),
    Send,
    Stop,
    /// Start a new conversation.
    New,
    /// How far the agent may go: an index into [`Mode::ALL`].
    Mode(usize),
    /// Whether the open file and the selection go with what is sent.
    Attach(bool),
    /// A tool's row opened or shut.
    Tool(String, bool),
    /// A link in an answer was clicked.
    Link(String),
    /// Word from the agent about the question with this number.
    Heard(u64, Heard),
}

/// The file in front, as it is when something is sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileContext {
    /// Its path, from the folder if it is in it.
    pub path: String,
    /// The caret's line, from zero, and how many lines there are.
    pub line: usize,
    pub lines: usize,
    /// The lines selected, from zero, and the text.
    pub selection: Option<(usize, usize, String)>,
    /// Whether what is shown differs from what is on disk.
    pub unsaved: bool,
    /// The language's name, for the code fence.
    pub language: String,
}

/// Where what an agent says is sent, with the question's number.
pub type Sink = Arc<dyn Fn(u64, Heard) + Send + Sync>;

/// What the editor says about itself when the panel is asked to do something.
#[derive(Clone)]
pub struct Context {
    /// The folder to work in.
    pub cwd: PathBuf,
    pub file: Option<FileContext>,
    /// Where to send what the agent says. `None` with no event loop, as in tests.
    pub sink: Option<Sink>,
}

/// What the panel needs the editor to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Give the keyboard back to the editor.
    FocusEditor,
    /// Note how the open files are on disk: the agent is about to work.
    Watch,
    /// The agent may have changed files: look at the open ones again.
    CheckFiles,
    /// Keep the mode chosen for next time.
    KeepMode(Mode),
    /// Open what a link in an answer points at.
    Open(String),
}

/// Tools that only look, after which there is nothing on disk to check.
const LOOKING: &[&str] = &["Read", "Grep", "Glob", "LS", "WebFetch", "WebSearch", "TodoWrite", "ToolSearch", "Skill"];

/// How much of what a tool was given or sent back is kept to show.
const MOST_SHOWN: usize = 4000;

fn clipped(text: &str) -> String {
    match text.char_indices().nth(MOST_SHOWN) {
        Some((at, _)) => format!("{}\n…", &text[..at]),
        None => text.to_owned(),
    }
}

/// A path as short as it can be put: from the folder, if it is in it.
fn shown_path(path: &str, root: &Path) -> String {
    let p = Path::new(path);
    p.strip_prefix(root).map(|rest| rest.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| path.to_owned())
}

/// What a use of a tool is about, in a few words: the file, the command, the pattern.
pub fn summarize(input: &serde_json::Value, root: &Path) -> String {
    let field = |name: &str| input[name].as_str().map(str::to_owned);
    if let Some(path) = field("file_path").or_else(|| field("notebook_path")) {
        return shown_path(&path, root);
    }
    if let Some(command) = field("command") {
        let first = command.lines().next().unwrap_or_default().to_owned();
        return if command.lines().nth(1).is_some() { format!("{first} …") } else { first };
    }
    if let Some(pattern) = field("pattern") {
        return match field("path") {
            Some(path) => format!("{pattern} in {}", shown_path(&path, root)),
            None => pattern,
        };
    }
    ["url", "query", "description", "prompt", "skill"].iter().find_map(|f| field(f)).or_else(|| input.as_object().and_then(|o| o.values().find_map(|v| v.as_str().map(str::to_owned)))).map(|s| s.lines().next().unwrap_or_default().to_owned()).unwrap_or_default()
}

/// What is sent: the question, after a word about what is open in the editor.
pub fn compose(asked: &str, file: Option<&FileContext>) -> String {
    let Some(f) = file else { return asked.to_owned() };
    let mut out = format!("<editor>\nAsked from NeoCode, the code editor, with {} open, the caret on line {} of {}.", f.path, f.line + 1, f.lines);
    if f.unsaved {
        out.push_str(" It has changes not yet saved, so the file on disk is older than what is on screen.");
    }
    if let Some((from, to, text)) = &f.selection {
        let text = clipped(text);
        let lines = if from == to { format!("line {}", from + 1) } else { format!("lines {}-{}", from + 1, to + 1) };
        out.push_str(&format!("\nSelected, {lines}:\n```{}\n{}\n```", f.language.to_ascii_lowercase(), text.trim_end_matches('\n')));
    }
    out.push_str("\n</editor>\n\n");
    out.push_str(asked);
    out
}

/// What goes with a question, in a few words: "src/main.rs, lines 3–5 selected".
pub fn attachment(file: &FileContext) -> String {
    match &file.selection {
        Some((from, to, _)) if from == to => format!("{}, line {} selected", file.path, from + 1),
        Some((from, to, _)) => format!("{}, lines {}–{} selected", file.path, from + 1, to + 1),
        None => file.path.clone(),
    }
}

/// The panel's state.
pub struct Panel {
    agent: Option<Box<dyn Agent>>,
    /// Whether the agent there is can answer, or only says how to get one.
    real: bool,
    pub shown: bool,
    entries: Vec<Entry<String, PanelMsg>>,
    writing: Document,
    working: bool,
    /// The number of the question being answered; word about others is dropped.
    turn: u64,
    pub mode: Mode,
    attach: bool,
    /// Raised to put the keyboard in the prompt.
    focus: u64,
    /// The folder the conversation is in, once it has begun.
    cwd: Option<PathBuf>,
    /// Tools refused while answering this question, in words.
    refused: Vec<String>,
}

impl Default for Panel {
    fn default() -> Self {
        Self { agent: None, real: false, shown: false, entries: vec![], writing: Document::new(""), working: false, turn: 0, mode: Mode::default(), attach: true, focus: 0, cwd: None, refused: vec![] }
    }
}

impl Panel {
    /// Puts an agent behind the panel; `real` if it can answer.
    pub fn set_agent(&mut self, agent: Box<dyn Agent>, real: bool) {
        if let Some(old) = &mut self.agent {
            old.stop();
        }
        self.agent = Some(agent);
        self.real = real;
        self.working = false;
    }

    /// Whether an agent still has to be found.
    pub fn needs_agent(&self) -> bool {
        !self.real
    }

    // What tests look at.
    #[cfg(test)]
    pub fn working(&self) -> bool {
        self.working
    }

    /// The number of the question being answered, as word about it is tagged.
    #[cfg(test)]
    pub fn turn(&self) -> u64 {
        self.turn
    }

    #[cfg(test)]
    pub fn entries(&self) -> &[Entry<String, PanelMsg>] {
        &self.entries
    }

    #[cfg(test)]
    pub fn writing(&self) -> &Document {
        &self.writing
    }

    /// A remark in the conversation, from the editor.
    pub fn note(&mut self, text: impl Into<String>) {
        self.entries.push(Entry::Said(Said::new(Speaker::Note, text)));
    }

    fn tool(&mut self, id: &str) -> Option<&mut ToolRow<String>> {
        self.entries.iter_mut().rev().find_map(|e| match e {
            Entry::Tool(t) if t.id == id => Some(t),
            _ => None,
        })
    }

    /// The question is over: tools still running will not finish.
    fn finish(&mut self) {
        self.working = false;
        for e in &mut self.entries {
            if let Entry::Tool(t) = e
                && t.state == ToolState::Running
            {
                t.state = ToolState::Failed;
            }
        }
    }

    pub fn update(&mut self, m: PanelMsg, cx: &Context) -> Vec<Effect> {
        match m {
            PanelMsg::Toggle if self.shown => return self.update(PanelMsg::Close, cx),
            PanelMsg::Toggle => {
                self.shown = true;
                self.focus += 1;
            }
            PanelMsg::Close => {
                self.shown = false;
                return vec![Effect::FocusEditor];
            }
            PanelMsg::Edit(action) => {
                self.writing.apply(action);
            }
            PanelMsg::Attach(on) => self.attach = on,
            PanelMsg::Mode(i) => {
                let mode = Mode::ALL.get(i).copied().unwrap_or_default();
                if mode != self.mode {
                    self.mode = mode;
                    return vec![Effect::KeepMode(mode)];
                }
            }
            PanelMsg::Tool(id, open) => {
                if let Some(t) = self.tool(&id) {
                    t.open = open;
                }
            }
            PanelMsg::Link(to) => return vec![Effect::Open(to)],
            PanelMsg::New => {
                if let Some(agent) = &mut self.agent {
                    agent.forget();
                }
                self.turn += 1;
                self.working = false;
                self.entries.clear();
                self.cwd = None;
                self.focus += 1;
            }
            PanelMsg::Stop => {
                if !self.working {
                    return vec![];
                }
                if let Some(agent) = &mut self.agent {
                    agent.stop();
                }
                self.turn += 1;
                self.finish();
                self.note("Stopped.");
                return vec![Effect::CheckFiles];
            }
            PanelMsg::Send => return self.send(cx),
            PanelMsg::Heard(turn, heard) => {
                if turn != self.turn || !self.working {
                    return vec![];
                }
                return self.heard(heard);
            }
        }
        vec![]
    }

    fn send(&mut self, cx: &Context) -> Vec<Effect> {
        let asked = self.writing.text().trim().to_owned();
        if asked.is_empty() || self.working {
            return vec![];
        }
        let Some(agent) = &self.agent else { return vec![] };
        if let Some(why) = agent.unavailable() {
            self.entries.push(Entry::Said(Said::new(Speaker::You, asked)));
            self.writing = Document::new("");
            self.note(why);
            return vec![];
        }
        // A conversation stays in the folder it began in.
        if self.cwd.as_ref().is_some_and(|c| *c != cx.cwd) {
            if let Some(agent) = &mut self.agent {
                agent.forget();
            }
            self.note("A new conversation, in the folder now open.");
        }
        self.cwd = Some(cx.cwd.clone());
        let file = cx.file.as_ref().filter(|_| self.attach);
        self.entries.push(Entry::Said(Said::new(Speaker::You, asked.clone())));
        if let Some(f) = file {
            self.note(format!("With {}", attachment(f)));
        }
        self.turn += 1;
        self.working = true;
        self.refused.clear();
        self.writing = Document::new("");
        let question = Question { prompt: compose(&asked, file), cwd: cx.cwd.clone(), mode: self.mode };
        let turn = self.turn;
        let sink = cx.sink.clone();
        let Some(agent) = &mut self.agent else { return vec![] };
        agent.ask(
            &question,
            Box::new(move |h| {
                if let Some(sink) = &sink {
                    sink(turn, h);
                }
            }),
        );
        vec![Effect::Watch]
    }

    fn heard(&mut self, heard: Heard) -> Vec<Effect> {
        let root = self.cwd.clone().unwrap_or_default();
        match heard {
            Heard::Text(more) => match self.entries.last_mut() {
                Some(Entry::Said(s)) if s.who == Speaker::Them => s.text.push_str(&more),
                _ => {
                    let more = more.trim_start();
                    if !more.is_empty() {
                        self.entries.push(Entry::Said(Said::new(Speaker::Them, more)));
                    }
                }
            },
            Heard::Tool { id, name } => self.entries.push(Entry::Tool(ToolRow::new(id, name, ""))),
            Heard::Given { id, input } => {
                if let Some(t) = self.tool(&id) {
                    t.summary = summarize(&input, &root);
                    t.input = clipped(&serde_json::to_string_pretty(&input).unwrap_or_default());
                }
            }
            Heard::Back { id, text, failed } => {
                let mut looked = true;
                if let Some(t) = self.tool(&id) {
                    t.result = clipped(&text);
                    t.state = if failed { ToolState::Failed } else { ToolState::Done };
                    looked = LOOKING.contains(&t.name.as_str());
                }
                if !looked && !failed {
                    return vec![Effect::CheckFiles];
                }
            }
            Heard::Denied { id, why } => {
                let what = self.tool(&id).map(|t| if t.summary.is_empty() { t.name.clone() } else { format!("{} {}", t.name, t.summary) }).unwrap_or(why);
                self.refused.push(what);
            }
            Heard::Done => {
                self.finish();
                if !self.refused.is_empty() {
                    let next = match self.mode {
                        Mode::ReadOnly => "Choose Edit files or Full access above to allow this.",
                        _ => "Choose Full access above to allow this.",
                    };
                    let refused = std::mem::take(&mut self.refused).join("; ");
                    self.note(format!("Not allowed in {} mode: {refused}. {next}", self.mode.label()));
                }
                return vec![Effect::CheckFiles];
            }
            Heard::Failed(why) => {
                self.finish();
                self.note(why);
                return vec![Effect::CheckFiles];
            }
        }
        vec![]
    }

    /// The panel, drawn from what it holds. `attached` says what would go
    /// with a question sent now, if anything; `project` names the folder.
    pub fn view(&self, attached: Option<String>, project: &str) -> Element<PanelMsg> {
        let about = match &self.agent {
            Some(agent) => agent.describe(),
            None => "Claude Code".into(),
        };
        let head = row()
            .spacing(8.0)
            .align(Align::Center)
            .width(Length::Fill)
            .push(icon(icons::SPARKLES).size(14.0).tone(Tone::Accent))
            .push(text("Agent").role(TextRole::Strong).no_wrap())
            .push(container(text(about).role(TextRole::Caption).tone(Tone::Muted).no_wrap()).width(Length::Fill))
            .push(icon_button(icons::MESSAGE_SQUARE_PLUS, 22.0).kind(ButtonKind::Ghost).on_press(PanelMsg::New))
            .push(icon_button(icons::X, 22.0).kind(ButtonKind::Ghost).on_press(PanelMsg::Close));
        let mode = Mode::ALL.iter().position(|m| *m == self.mode);
        let modes = column()
            .spacing(6.0)
            .width(Length::Fill)
            .push(segmented(Mode::ALL.map(Mode::label), mode, PanelMsg::Mode).width(Length::Fill))
            .push(text(self.mode.about()).role(TextRole::Caption).tone(if self.mode == Mode::Full { Tone::Warn } else { Tone::Muted }).width(Length::Fill));
        let talk: Element<PanelMsg> = if self.entries.is_empty() {
            container(
                column()
                    .spacing(8.0)
                    .align(Align::Center)
                    .width(Length::Fill)
                    .push(icon(icons::BOT_MESSAGE_SQUARE).size(32.0).tone(Tone::Faint))
                    .push(text(format!("Ask Claude about {project}")).role(TextRole::Strong).tone(Tone::Muted))
                    .push(text("It works in the open folder. The file in front, and what is selected in it, go with what you ask. Enter sends; Shift+Enter starts a new line.").role(TextRole::Caption).tone(Tone::Faint).width(Length::Fill)),
            )
            .padding([18.0, 18.0])
            .center()
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        } else {
            container(conversation_linked(&self.entries, PanelMsg::Tool, PanelMsg::Link)).width(Length::Fill).height(Length::Fill).into()
        };
        let placeholder = if self.working { "Claude is working… Stop to ask something else" } else { "Ask Claude…" };
        let attach: Element<PanelMsg> = match attached {
            Some(what) => checkbox(what, self.attach, PanelMsg::Attach).into(),
            None => text("No file open").role(TextRole::Caption).tone(Tone::Faint).no_wrap().into(),
        };
        let mut foot = row().spacing(8.0).align(Align::Center).width(Length::Fill).push(container(attach).width(Length::Fill));
        foot = if self.working {
            foot.push(icon(icons::LOADER).size(14.0).tone(Tone::Accent)).push(Button::new(row().spacing(6.0).align(Align::Center).push(icon(icons::CIRCLE_STOP).size(13.0)).push(text("Stop").role(TextRole::Caption))).padding([10.0, 4.0]).radius(6.0).on_press(PanelMsg::Stop))
        } else {
            let empty = self.writing.text().trim().is_empty();
            foot.push(Button::new(row().spacing(6.0).align(Align::Center).push(icon(icons::SEND_HORIZONTAL).size(13.0)).push(text("Send").role(TextRole::Caption))).kind(ButtonKind::Accent).padding([10.0, 4.0]).radius(6.0).on_press_maybe((!empty).then_some(PanelMsg::Send)))
        };
        let writing = column().spacing(8.0).width(Length::Fill).push(prompt(&self.writing, PanelMsg::Edit).on_submit(PanelMsg::Send).placeholder(placeholder).max_lines(10).focus(self.focus)).push(foot);
        column()
            .width(380.0)
            .height(Length::Fill)
            .push(container(column().spacing(10.0).width(Length::Fill).push(head).push(modes)).padding([12.0, 10.0]).width(Length::Fill))
            .push(Divider::horizontal())
            .push(talk)
            .push(Divider::horizontal())
            .push(container(writing).padding([10.0, 10.0]).width(Length::Fill))
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_tool_use_is_summed_up_by_what_it_works_on() {
        let root = if cfg!(windows) { Path::new("C:\\work") } else { Path::new("/work") };
        let inside = root.join("src").join("main.rs").to_string_lossy().into_owned();
        assert_eq!(summarize(&json!({ "file_path": inside, "old_string": "a" }), root), "src/main.rs");
        assert_eq!(summarize(&json!({ "file_path": "/elsewhere/x.rs" }), root), "/elsewhere/x.rs");
        assert_eq!(summarize(&json!({ "command": "cargo test\necho done", "description": "Run tests" }), root), "cargo test …");
        assert_eq!(summarize(&json!({ "pattern": "fn main", "path": root.join("src").to_string_lossy() }), root), "fn main in src");
        assert_eq!(summarize(&json!({ "url": "https://example.com", "prompt": "x" }), root), "https://example.com");
        assert_eq!(summarize(&json!({}), root), "");
    }

    #[test]
    fn the_file_in_front_and_the_selection_go_before_the_question() {
        assert_eq!(compose("Why?", None), "Why?");
        let mut f = FileContext { path: "src/lib.rs".into(), line: 4, lines: 20, selection: None, unsaved: false, language: "Rust".into() };
        assert_eq!(compose("Why?", Some(&f)), "<editor>\nAsked from NeoCode, the code editor, with src/lib.rs open, the caret on line 5 of 20.\n</editor>\n\nWhy?");
        assert_eq!(attachment(&f), "src/lib.rs");
        f.selection = Some((2, 3, "let a = 1;\nlet b = 2;\n".into()));
        f.unsaved = true;
        let sent = compose("Why?", Some(&f));
        assert!(sent.contains("not yet saved"), "{sent}");
        assert!(sent.contains("Selected, lines 3-4:\n```rust\nlet a = 1;\nlet b = 2;\n```\n</editor>\n\nWhy?"), "{sent}");
        assert_eq!(attachment(&f), "src/lib.rs, lines 3–4 selected");
    }
}
