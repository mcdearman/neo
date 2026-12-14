//! Where the Agent panel meets NeoCode: everything it needs of the editor.
//!
//! When NeoCode has plugins, this is what their interface has to offer:
//! the open folder, the file in front with its caret and selection, a way
//! to send messages back from other threads, somewhere to keep a setting,
//! opening a file at a line, the keyboard handed back to the editor, and
//! open files read again when something else changes them on disk.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use super::claude::{self, ClaudeCode};
use super::panel::{Context, Effect, FileContext, Panel};
use super::{Mode, NoAgent, PanelMsg};
use crate::*;

/// The panel, and what the editor keeps for it.
#[derive(Default)]
pub struct Pane {
    pub panel: Panel,
    /// When each open file was last written, as last seen: noted before the
    /// agent works, to tell what it changed from what was already so.
    watched: HashMap<PathBuf, Option<SystemTime>>,
    /// Whether the mode kept in the settings has been read.
    mode_read: bool,
}

impl Pane {
    pub fn shown(&self) -> bool {
        self.panel.shown
    }
}

/// The setting the mode is kept under, in NeoCode's settings file.
const MODE_KEY: &str = "agent.permissionMode";

/// Text as it is compared: the same whatever the line endings, or a last one.
fn same_text(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.replace("\r\n", "\n").trim_end_matches('\n').to_owned();
    plain(a) == plain(b)
}

impl NeoCode {
    pub(crate) fn agent_update(&mut self, m: PanelMsg) {
        if matches!(m, PanelMsg::Toggle | PanelMsg::Send) {
            if !self.agent.mode_read {
                self.agent.mode_read = true;
                self.read_mode();
            }
            if self.agent.panel.needs_agent() {
                self.find_agent();
            }
        }
        let cx = self.agent_context();
        for effect in self.agent.panel.update(m, &cx) {
            match effect {
                Effect::FocusEditor => self.editor_focus += 1,
                Effect::Watch => self.watch_files(),
                Effect::CheckFiles => self.check_files(),
                Effect::KeepMode(mode) => self.keep(MODE_KEY, mode.name().into()),
                Effect::Open(to) => self.open_link(&to),
            }
        }
    }

    /// The mode chosen before, from the settings file.
    fn read_mode(&mut self) {
        let Some(dir) = &self.config else { return };
        let chosen = settings::read(&settings::user_file(dir)).ok().and_then(|values| values.get(MODE_KEY).and_then(|v| v.as_str()).and_then(Mode::from_name));
        if let Some(mode) = chosen {
            self.agent.panel.mode = mode;
        }
    }

    /// Looks for Claude Code. Done when the panel is opened or something
    /// is sent, until it is found, and never while drawing: it looks at the disk.
    fn find_agent(&mut self) {
        // Tests bring their own, and must not run whatever this computer has.
        if cfg!(test) {
            return;
        }
        let dirs = self.servers.dirs.clone().unwrap_or_else(|| std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default());
        match claude::find(std::env::var_os("NEOCODE_CLAUDE").map(PathBuf::from), &dirs, &neo_desktop::fs::home_dir()) {
            Some(found) => {
                let path = std::env::join_paths(&dirs).ok().filter(|p| !p.is_empty());
                self.agent.panel.set_agent(Box::new(ClaudeCode::new(found, path)), true);
            }
            None => self.agent.panel.set_agent(Box::new(NoAgent { why: claude::INSTALL.into() }), false),
        }
    }

    /// What the panel is told about the editor.
    fn agent_context(&self) -> Context {
        let cwd = self.root.clone().unwrap_or_else(neo_desktop::fs::home_dir);
        let sink = self.servers.proxy.clone().map(|proxy| {
            let proxy = Mutex::new(proxy);
            Arc::new(move |turn, heard| {
                let _ = lock(&proxy).send(Msg::Agent(PanelMsg::Heard(turn, heard)));
            }) as super::panel::Sink
        });
        Context { cwd, file: self.file_context(), sink }
    }

    /// The file in front, if it is on disk where the agent can read it.
    fn file_context(&self) -> Option<FileContext> {
        let t = self.active_tab()?;
        let disk = t.disk.as_ref()?;
        let path = match &self.root {
            Some(root) => disk.strip_prefix(root).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| disk.display().to_string()),
            None => disk.display().to_string(),
        };
        let selected = t.doc.selected_text();
        let selection = t.doc.selection().filter(|_| !selected.is_empty()).map(|(a, b)| (a.line.min(b.line), a.line.max(b.line), selected));
        Some(FileContext { path, line: t.doc.cursor().line, lines: t.doc.line_count(), selection, unsaved: t.dirty(), language: t.language.name().to_owned() })
    }

    /// Notes when each open file was last written.
    fn watch_files(&mut self) {
        self.agent.watched = self.tabs.iter().filter_map(|t| t.disk.clone()).map(|d| (d.clone(), std::fs::metadata(&d).and_then(|m| m.modified()).ok())).collect();
    }

    /// Reads again the open files the agent has changed. One with changes
    /// not yet saved is left as it is, and said to be.
    pub(crate) fn check_files(&mut self) {
        let (mut reloaded, mut kept) = (vec![], vec![]);
        for i in 0..self.tabs.len() {
            let Some(disk) = self.tabs[i].disk.clone() else { continue };
            let written = std::fs::metadata(&disk).and_then(|m| m.modified()).ok();
            let seen = self.agent.watched.insert(disk.clone(), written);
            if seen == Some(written) || written.is_none() {
                continue;
            }
            let Ok(Ok(text)) = std::fs::read(&disk).map(String::from_utf8) else { continue };
            let t = &self.tabs[i];
            if same_text(&text, &t.doc.text()) {
                continue;
            }
            if t.dirty() {
                // Only if it is known to have changed; else the difference is the edits.
                if seen.is_some() {
                    kept.push(t.name.clone());
                }
                continue;
            }
            let t = &mut self.tabs[i];
            let cursor = t.doc.cursor();
            let mut doc = Document::new(&text);
            doc.set_keymap(self.keymap);
            let line = cursor.line.min(doc.line_count().saturating_sub(1));
            let col = cursor.col.min(doc.lines()[line].len());
            if doc.lines()[line].is_char_boundary(col) {
                doc.apply(Action::Click { pos: Pos::new(line, col), select: false });
            }
            t.doc = doc;
            t.saved = t.doc.revision();
            t.tokens = std::rc::Rc::from([]);
            t.popup = None;
            reloaded.push(t.name.clone());
            // The server hears the new text as a change, whatever the revision.
            let served = t.server.is_some_and(|s| self.servers.clients.contains_key(s));
            let revision = t.doc.revision();
            t.synced = revision.wrapping_add(1);
            if served {
                self.lsp_sync(i);
            } else {
                self.tabs[i].synced = revision;
            }
        }
        if !reloaded.is_empty() {
            self.toast = Some(format!("Reloaded {}, changed by the agent.", reloaded.join(", ")));
        }
        if !kept.is_empty() {
            let said = format!("{} changed on disk, but has changes here not yet saved, so yours are showing. Saving will write over the agent's.", kept.join(", "));
            self.agent.panel.note(said.clone());
            self.toast = Some(said);
        }
        if (!reloaded.is_empty() || !kept.is_empty()) && self.source.status.is_some() {
            self.git_refresh();
        }
    }

    /// Opens a file an answer linked to: `src/main.rs`, `src/main.rs:42`,
    /// or a `file://` address.
    fn open_link(&mut self, to: &str) {
        let to = to.strip_prefix("file:///").or_else(|| to.strip_prefix("file://")).unwrap_or(to);
        let to = to.split('#').next().unwrap_or(to);
        // A line after the path, `:42` or `#L42`.
        let (path, line) = match to.rsplit_once(':') {
            Some((path, n)) if n.parse::<usize>().is_ok() && !path.is_empty() => (path, n.parse::<usize>().ok()),
            _ => (to, None),
        };
        let file = PathBuf::from(path);
        let file = if file.is_absolute() { file } else { self.root.clone().unwrap_or_default().join(file) };
        if !file.is_file() {
            self.toast = Some(format!("{to} is not a file NeoCode can open."));
            return;
        }
        if self.show_file(&file)
            && let (Some(line), Some(t)) = (line, self.active.and_then(|i| self.tabs.get_mut(i)))
        {
            let line = line.saturating_sub(1).min(t.doc.line_count().saturating_sub(1));
            t.doc.apply(Action::Click { pos: Pos::new(line, 0), select: false });
        }
    }

    /// The panel beside the editor, with what would go with a question now.
    pub(crate) fn agent_view(&self) -> Element<Msg> {
        let attached = self.file_context().map(|f| super::panel::attachment(&f));
        self.agent.panel.view(attached, &self.project).map(Msg::Agent)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use neo::testing::Harness;
    use neo::{Modifiers, Point};

    use super::super::{Agent, Heard, Question, Sink};
    use super::*;

    /// An agent that writes down what it is asked, and answers only when
    /// the test says, as the real one's thread would.
    #[derive(Clone, Default)]
    struct Fake {
        asked: Arc<Mutex<Vec<Question>>>,
        stops: Arc<Mutex<usize>>,
        forgets: Arc<Mutex<usize>>,
    }

    impl Agent for Fake {
        fn describe(&self) -> String {
            "a stand-in".into()
        }
        fn ask(&mut self, question: &Question, _heard: Sink) {
            lock(&self.asked).push(question.clone());
        }
        fn stop(&mut self) {
            *lock(&self.stops) += 1;
        }
        fn forget(&mut self) {
            *lock(&self.forgets) += 1;
        }
    }

    fn project(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("neo-code-agent-host-{}-{name}", std::process::id())).join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/lib.rs"), "pub fn one() {}\npub fn two() {}\n").unwrap();
        std::fs::write(dir.join("notes.md"), "# Notes\n").unwrap();
        dir
    }

    /// A folder with `src/lib.rs` open, the panel's agent a stand-in.
    fn opened(name: &str, keys: usize) -> (Harness<NeoCode>, Fake, PathBuf) {
        let dir = project(name);
        let mut app = NeoCode::folder(&dir);
        app.update(Msg::Keys(keys));
        let lib = app.nodes.iter().position(|n| n.name == "lib.rs").unwrap();
        app.update(Msg::Open(lib));
        let fake = Fake::default();
        app.agent.panel.set_agent(Box::new(fake.clone()), true);
        let root = app.root.clone().unwrap();
        let mut h = Harness::new(app, Size::new(1280.0, 820.0)).unwrap();
        h.click(Point::new(700.0, 300.0));
        (h, fake, root)
    }

    fn said(h: &Harness<NeoCode>) -> Vec<String> {
        h.app()
            .agent
            .panel
            .entries()
            .iter()
            .map(|e| match e {
                Entry::Said(s) => format!("{:?}: {}", s.who, s.text),
                Entry::Tool(t) => format!("Tool {} {} {:?}", t.name, t.summary, t.state),
                Entry::Ask(a) => format!("Ask {}", a.what),
            })
            .collect()
    }

    fn write(h: &mut Harness<NeoCode>, words: &str) {
        for c in words.chars() {
            h.app_mut().update(Msg::Agent(PanelMsg::Edit(Action::Insert(c.to_string()))));
        }
    }

    #[test]
    fn the_panel_opens_from_its_shortcut_in_any_keys_and_sends_with_the_file_in_front() {
        let cmd = Modifiers { logo: cfg!(target_os = "macos"), ctrl: !cfg!(target_os = "macos"), ..Default::default() };
        for keys in 0..3 {
            let (mut h, fake, root) = opened(&format!("panel-keys-{keys}"), keys);
            let before = h.app().active_tab().unwrap().doc.text();
            let plain = h.render(1.0);
            h.key(Key::Character("l".into()), cmd);
            assert!(h.app().agent.shown(), "Ctrl/Cmd+L opens it with {} keys", KEYMAPS[keys].1);
            assert_ne!(h.render(1.0), plain, "and it shows");
            // The keyboard is in the prompt: typing goes there, not into the file.
            h.type_text("Why two?");
            assert_eq!(h.app().active_tab().unwrap().doc.text(), before, "the file is untouched");
            assert_eq!(h.app().agent.panel.writing().text(), "Why two?");
            h.key(Key::Enter, Modifiers::default());
            let asked = lock(&fake.asked).clone();
            assert_eq!(asked.len(), 1, "Enter sent it");
            assert_eq!(asked[0].cwd, root, "in the open folder");
            assert_eq!(asked[0].mode, Mode::Edit, "able to edit files, by default");
            let line = h.app().active_tab().unwrap().doc.cursor().line + 1;
            assert!(asked[0].prompt.starts_with(&format!("<editor>\nAsked from NeoCode, the code editor, with src/lib.rs open, the caret on line {line} of 3.")), "{}", asked[0].prompt);
            assert!(asked[0].prompt.ends_with("</editor>\n\nWhy two?"));
            assert_eq!(said(&h), ["You: Why two?", "Note: With src/lib.rs"]);
            assert!(h.app().agent.panel.working());
            // Ctrl/Cmd+L again puts it away and hands the keyboard back.
            h.key(Key::Character("l".into()), cmd);
            assert!(!h.app().agent.shown());
        }
    }

    #[test]
    fn the_answer_streams_in_with_its_tools_and_files_it_changes_are_reloaded() {
        let (mut h, fake, root) = opened("panel-stream", 0);
        h.app_mut().update(Msg::Agent(PanelMsg::Toggle));
        // A selection goes with the question.
        h.app_mut().update(Msg::Edit(Action::Click { pos: Pos::new(1, 0), select: false }));
        h.app_mut().update(Msg::Edit(Action::Move { motion: Motion::LineEnd, select: true }));
        write(&mut h, "Rename two to three");
        h.app_mut().update(Msg::Agent(PanelMsg::Send));
        let prompt = lock(&fake.asked)[0].prompt.clone();
        assert!(prompt.contains("Selected, line 2:\n```rust\npub fn two() {}\n```"), "{prompt}");
        assert_eq!(said(&h)[1], "Note: With src/lib.rs, line 2 selected");
        let turn = h.app().agent.panel.turn();
        let hear = |h: &mut Harness<NeoCode>, heard: Heard| h.app_mut().update(Msg::Agent(PanelMsg::Heard(turn, heard)));
        hear(&mut h, Heard::Text("Renaming ".into()));
        hear(&mut h, Heard::Text("it.".into()));
        let lib = root.join("src").join("lib.rs");
        hear(&mut h, Heard::Tool { id: "t1".into(), name: "Edit".into() });
        hear(&mut h, Heard::Given { id: "t1".into(), input: serde_json::json!({ "file_path": lib.to_string_lossy(), "old_string": "two", "new_string": "three" }) });
        // The agent writes the file, a moment later than NeoCode last saw it.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&lib, "pub fn one() {}\npub fn three() {}\n").unwrap();
        hear(&mut h, Heard::Back { id: "t1".into(), text: "The file has been updated.".into(), failed: false });
        assert_eq!(h.app().active_tab().unwrap().doc.text(), "pub fn one() {}\npub fn three() {}\n", "the open file follows");
        assert!(!h.app().active_tab().unwrap().dirty());
        assert!(h.app().toast.as_deref().is_some_and(|t| t.contains("Reloaded lib.rs")), "{:?}", h.app().toast);
        hear(&mut h, Heard::Text("Done.".into()));
        hear(&mut h, Heard::Done);
        assert_eq!(said(&h), ["You: Rename two to three", "Note: With src/lib.rs, line 2 selected", "Them: Renaming it.", "Tool Edit src/lib.rs Done", "Them: Done."]);
        assert!(!h.app().agent.panel.working());
        // Word about a question that is over is dropped.
        hear(&mut h, Heard::Text("late".into()));
        assert_eq!(said(&h).len(), 5);

        // A file with unsaved changes here is not written over.
        h.app_mut().update(Msg::Edit(Action::Click { pos: Pos::new(0, 0), select: false }));
        h.app_mut().update(Msg::Edit(Action::Insert("// mine\n".into())));
        write(&mut h, "Again");
        h.app_mut().update(Msg::Agent(PanelMsg::Send));
        let turn = h.app().agent.panel.turn();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&lib, "pub fn four() {}\n").unwrap();
        h.app_mut().update(Msg::Agent(PanelMsg::Heard(turn, Heard::Done)));
        assert!(h.app().active_tab().unwrap().doc.text().starts_with("// mine\n"), "yours stay");
        assert!(said(&h).last().unwrap().contains("lib.rs changed on disk, but has changes here not yet saved"), "{:?}", said(&h));
    }

    #[test]
    fn refused_tools_are_named_with_the_way_to_allow_them_and_the_mode_is_kept() {
        let (mut h, fake, _root) = opened("panel-refused", 0);
        let dir = std::env::temp_dir().join(format!("neo-code-agent-host-{}-settings", std::process::id())).join("neo-code");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
        h.app_mut().config = Some(dir.clone());
        h.app_mut().update(Msg::Agent(PanelMsg::Toggle));
        h.app_mut().update(Msg::Agent(PanelMsg::Mode(0)));
        assert_eq!(h.app().agent.panel.mode, Mode::ReadOnly);
        assert_eq!(settings::read(&settings::user_file(&dir)).unwrap().get(MODE_KEY).and_then(|v| v.as_str()), Some("default"), "kept in the settings file");
        write(&mut h, "Write a test");
        h.app_mut().update(Msg::Agent(PanelMsg::Send));
        assert_eq!(lock(&fake.asked)[0].mode, Mode::ReadOnly);
        let turn = h.app().agent.panel.turn();
        let hear = |h: &mut Harness<NeoCode>, heard: Heard| h.app_mut().update(Msg::Agent(PanelMsg::Heard(turn, heard)));
        hear(&mut h, Heard::Tool { id: "w".into(), name: "Write".into() });
        hear(&mut h, Heard::Given { id: "w".into(), input: serde_json::json!({ "file_path": "tests/a.rs", "content": "x" }) });
        hear(&mut h, Heard::Denied { id: "w".into(), why: "Claude requested permissions to write to tests/a.rs, but you haven't granted it yet.".into() });
        hear(&mut h, Heard::Back { id: "w".into(), text: "Claude requested permissions…".into(), failed: true });
        hear(&mut h, Heard::Done);
        assert_eq!(said(&h).last().unwrap(), "Note: Not allowed in Read only mode: Write tests/a.rs. Choose Edit files or Full access above to allow this.");

        // The next time NeoCode starts, the mode chosen is back.
        let mut again = NeoCode::sample();
        again.config = Some(dir.clone());
        again.agent.panel.set_agent(Box::new(Fake::default()), true);
        again.update(Msg::Agent(PanelMsg::Toggle));
        assert_eq!(again.agent.panel.mode, Mode::ReadOnly);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn stop_and_a_new_conversation() {
        let (mut h, fake, _root) = opened("panel-stop", 0);
        h.app_mut().update(Msg::Agent(PanelMsg::Toggle));
        write(&mut h, "Go");
        h.app_mut().update(Msg::Agent(PanelMsg::Send));
        let turn = h.app().agent.panel.turn();
        h.app_mut().update(Msg::Agent(PanelMsg::Heard(turn, Heard::Tool { id: "b".into(), name: "Bash".into() })));
        // Sending again while it works does nothing.
        write(&mut h, "More");
        h.app_mut().update(Msg::Agent(PanelMsg::Send));
        assert_eq!(lock(&fake.asked).len(), 1);
        h.app_mut().update(Msg::Agent(PanelMsg::Stop));
        assert_eq!(*lock(&fake.stops), 1, "the agent is stopped");
        assert!(!h.app().agent.panel.working());
        assert_eq!(said(&h)[2..], ["Tool Bash  Failed", "Note: Stopped."]);
        h.app_mut().update(Msg::Agent(PanelMsg::Heard(turn, Heard::Text("too late".into()))));
        assert_eq!(said(&h).len(), 4, "nothing more is heard from it");
        // Now it can be asked again, and then start over.
        h.app_mut().update(Msg::Agent(PanelMsg::Send));
        assert_eq!(lock(&fake.asked).len(), 2);
        h.app_mut().update(Msg::Agent(PanelMsg::New));
        assert_eq!(*lock(&fake.forgets), 1, "the conversation is forgotten");
        assert!(h.app().agent.panel.entries().is_empty() && !h.app().agent.panel.working());
    }

    #[test]
    fn with_no_claude_the_panel_says_how_to_install_it() {
        let mut app = NeoCode::sample();
        app.agent.panel.set_agent(Box::new(NoAgent { why: claude::INSTALL.into() }), false);
        app.update(Msg::Agent(PanelMsg::Toggle));
        write_app(&mut app, "Hello");
        app.update(Msg::Agent(PanelMsg::Send));
        let last = match app.agent.panel.entries().last() {
            Some(Entry::Said(s)) => s.text.clone(),
            _ => String::new(),
        };
        assert!(last.starts_with("Claude Code was not found. Install it, in PowerShell with `irm https://claude.ai/install.ps1 | iex`"), "{last}");
        assert!(!app.agent.panel.working(), "nothing is waited for");
        assert!(app.agent.panel.writing().text().is_empty());
    }

    fn write_app(app: &mut NeoCode, words: &str) {
        app.update(Msg::Agent(PanelMsg::Edit(Action::Insert(words.into()))));
    }

    #[test]
    fn a_link_in_an_answer_opens_the_file_at_its_line() {
        let (mut h, _fake, _root) = opened("panel-link", 0);
        h.app_mut().update(Msg::Agent(PanelMsg::Link("notes.md".into())));
        assert_eq!(h.app().active_tab().unwrap().name, "notes.md");
        h.app_mut().update(Msg::Agent(PanelMsg::Link("src/lib.rs:2".into())));
        assert_eq!((h.app().active_tab().unwrap().name.as_str(), h.app().active_tab().unwrap().doc.cursor().line), ("lib.rs", 1));
        h.app_mut().update(Msg::Agent(PanelMsg::Link("https://example.com".into())));
        assert!(h.app().toast.as_deref().is_some_and(|t| t.contains("not a file")));
    }

    #[test]
    fn drawing_the_panel_reads_nothing_from_disk() {
        // The view is built after every key; the panel must only use what it holds.
        let (mut h, _fake, root) = opened("panel-view", 0);
        h.app_mut().update(Msg::Agent(PanelMsg::Toggle));
        std::fs::remove_dir_all(&root).unwrap();
        let started = std::time::Instant::now();
        for _ in 0..20 {
            let _ = h.app().view();
        }
        assert!(started.elapsed() < std::time::Duration::from_millis(500), "{:?}", started.elapsed());
    }
}
