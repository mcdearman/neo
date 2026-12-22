//! Commands, events, key bindings, rules and hooks: what every Neo app
//! offers so that its settings file, a script or the `neo` command line can
//! drive it. See `docs/design/plugins-and-config.md`, §1 to §4.4.
//!
//! An app names what it can do as [`Commands`], each made into one of its
//! own messages, and says what happens to it as events. A [`Control`] made
//! from them reads the keys, rules and hooks in the settings files
//! ([`shape`]), turns key presses into commands, runs hooks when events
//! happen, and listens on a socket of its own for the `neo` command line
//! ([`ipc`]).
//!
//! ```no_run
//! # use neo_desktop::control::{Commands, Control};
//! #[derive(Clone)]
//! enum Msg { Clear, Insert(String) }
//!
//! fn commands() -> Commands<Msg> {
//!     Commands::new("neo-calculator", "calculator")
//!         .add("clear", "Empties the input.", || Msg::Clear)
//!         .with("insert", "TEXT", "Types TEXT into the input.", |a| Ok(Msg::Insert(a.text(0)?)))
//!         .event("result", "expression, value", "An expression was worked out with Enter.")
//! }
//! let control = Control::new(commands());
//! ```
//!
//! The app then hands its proxy to [`Control::start`] in `App::start`, asks
//! [`Control::on_key`] first in `App::on_key`, calls [`Control::poll`]
//! with its settings poll, and [`Control::emit`] when something happens.

pub mod glob;
pub mod ipc;
pub mod keys;
pub mod shape;

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use neo::{KeyEvent, Proxy};
use serde_json::{Map, Value, json};

pub use keys::Chord;
pub use shape::{Binding, Hook, Invocation, Rule, Shape};

use crate::DesktopMsg;

/// What a command is, for `neo list commands` and the Settings panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandInfo {
    /// Its full name: `code.open`.
    pub name: String,
    /// What it takes, as `neo` shows it: `PATH [LINE]`. Empty for nothing.
    pub args: String,
    pub help: String,
}

/// What an event is and what it carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventInfo {
    /// Its full name: `code.saved`.
    pub name: String,
    /// The fields it carries, by name: `path, language`.
    pub fields: String,
    pub help: String,
}

type Handler<M> = Arc<dyn Fn(&Args) -> Result<M, String> + Send + Sync>;

/// What an app can be asked to do, by name, and what it says happened.
pub struct Commands<M> {
    /// The app's file name, `neo-code`: its settings are
    /// `apps/neo-code.toml`.
    pub app: String,
    /// What its commands and events begin with: `code`.
    pub prefix: String,
    list: Vec<(CommandInfo, Handler<M>)>,
    events: Vec<EventInfo>,
}

impl<M> Commands<M> {
    pub fn new(app: &str, prefix: &str) -> Self {
        Self { app: app.to_owned(), prefix: prefix.to_owned(), list: vec![], events: vec![] }
    }

    fn full(&self, name: &str) -> String {
        format!("{}.{name}", self.prefix)
    }

    /// A command that takes nothing.
    pub fn add(self, name: &str, help: &str, make: impl Fn() -> M + Send + Sync + 'static) -> Self {
        self.with(name, "", help, move |_| Ok(make()))
    }

    /// A command that takes arguments, `args` saying which for people.
    pub fn with(mut self, name: &str, args: &str, help: &str, make: impl Fn(&Args) -> Result<M, String> + Send + Sync + 'static) -> Self {
        let info = CommandInfo { name: self.full(name), args: args.to_owned(), help: help.to_owned() };
        self.list.retain(|(i, _)| i.name != info.name);
        self.list.push((info, Arc::new(make)));
        self
    }

    /// An event the app emits, with the fields it carries.
    pub fn event(mut self, name: &str, fields: &str, help: &str) -> Self {
        self.events.push(EventInfo { name: self.full(name), fields: fields.to_owned(), help: help.to_owned() });
        self
    }

    /// The commands every app has: its settings panel, opened and closed.
    pub fn desktop(self, wrap: impl Fn(DesktopMsg) -> M + Send + Sync + Clone + 'static) -> Self {
        let close = wrap.clone();
        self.add("settings", "Opens this app's settings.", move || wrap(DesktopMsg::OpenSettings))
            .add("settings.close", "Closes this app's settings.", move || close(DesktopMsg::CloseSettings))
            .event("settings-changed", "", "The keys, rules or hooks in a settings file changed and were read again.")
    }

    pub fn commands(&self) -> impl Iterator<Item = &CommandInfo> {
        self.list.iter().map(|(i, _)| i)
    }

    pub fn events(&self) -> &[EventInfo] {
        &self.events
    }

    /// The message a command is, or why it cannot be run.
    pub fn resolve(&self, run: &Invocation) -> Result<M, String> {
        if let Some(script) = run.name.strip_prefix("script:") {
            return Err(format!("“script:{script}” is a script, and Neo can't run scripts yet: they are to be written in Idyll, which can't be hosted by an app so far"));
        }
        let Some((info, make)) = self.list.iter().find(|(i, _)| i.name == run.name) else {
            return Err(match run.name.split_once('.') {
                Some((app, _)) if app != self.prefix => format!("{} is another app's command; this is {}", run.name, self.prefix),
                _ => format!("{} has no command {}; `neo list commands {}` shows what it has", self.prefix, run.name, self.prefix),
            });
        };
        make(&Args { name: &info.name, usage: &info.args, values: &run.args })
    }
}

/// A command's arguments, read with what went wrong said for people.
pub struct Args<'a> {
    name: &'a str,
    usage: &'a str,
    values: &'a [Value],
}

impl Args<'_> {
    fn missing(&self, i: usize, what: &str) -> String {
        let usage = if self.usage.is_empty() { String::new() } else { format!(" ({} {})", self.name, self.usage) };
        format!("{} needs {what} as its argument {}{usage}", self.name, i + 1)
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn get(&self, i: usize) -> Option<&Value> {
        self.values.get(i)
    }

    /// Text; a number or a yes or no is taken as its text.
    pub fn text(&self, i: usize) -> Result<String, String> {
        match self.values.get(i) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(v @ (Value::Number(_) | Value::Bool(_))) => Ok(v.to_string()),
            _ => Err(self.missing(i, "text")),
        }
    }

    /// A number; text that is one is taken as it.
    pub fn number(&self, i: usize) -> Result<f64, String> {
        match self.values.get(i) {
            Some(Value::Number(n)) => n.as_f64().ok_or_else(|| self.missing(i, "a number")),
            Some(Value::String(s)) => s.trim().parse().map_err(|_| self.missing(i, "a number")),
            _ => Err(self.missing(i, "a number")),
        }
    }

    /// Yes or no: `true`, `on`, `yes` and `1` are yes.
    pub fn flag(&self, i: usize) -> Result<bool, String> {
        match self.values.get(i) {
            Some(Value::Bool(b)) => Ok(*b),
            Some(Value::String(s)) => match s.to_ascii_lowercase().as_str() {
                "true" | "on" | "yes" | "1" => Ok(true),
                "false" | "off" | "no" | "0" => Ok(false),
                _ => Err(self.missing(i, "true or false")),
            },
            Some(Value::Number(n)) => Ok(n.as_f64() != Some(0.0)),
            _ => Err(self.missing(i, "true or false")),
        }
    }

    /// A path, with a leading `~` made the home folder.
    pub fn path(&self, i: usize) -> Result<PathBuf, String> {
        let t = self.text(i).map_err(|_| self.missing(i, "a path"))?;
        Ok(match t.strip_prefix("~/") {
            Some(rest) => std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map_or_else(|| PathBuf::from(&t), |h| PathBuf::from(h).join(rest)),
            None => PathBuf::from(t),
        })
    }

    /// The argument at `i` if there is one.
    pub fn optional<T>(&self, i: usize, read: impl Fn(&Self, usize) -> Result<T, String>) -> Result<Option<T>, String> {
        if self.values.get(i).is_none_or(Value::is_null) { Ok(None) } else { read(self, i).map(Some) }
    }
}

/// Someone watching events: `neo watch`.
pub(crate) struct Watcher {
    /// Events whose names end with one of these, or every event.
    pub wants: Vec<String>,
    pub send: std::sync::mpsc::Sender<String>,
}

impl Watcher {
    fn wants(&self, name: &str) -> bool {
        self.wants.is_empty() || self.wants.iter().any(|w| name == w || name.ends_with(&format!(".{w}")))
    }
}

/// What the socket's listener shares with the app.
pub(crate) struct Shared<M> {
    pub commands: Arc<Commands<M>>,
    pub shape: Mutex<Shape>,
    pub watchers: Mutex<Vec<Watcher>>,
    /// Hands a message to the app, from any thread: its proxy.
    pub send: Sender<M>,
}

/// How a message reaches the app from another thread.
pub type Sender<M> = Arc<dyn Fn(M) -> bool + Send + Sync>;

/// How long a key sequence waits for its next key.
const SEQUENCE_WAIT: Duration = Duration::from_millis(1500);

/// An app's commands, with its keys, rules and hooks from the settings
/// files, and its socket for the `neo` command line.
pub struct Control<M> {
    commands: Arc<Commands<M>>,
    shape: Shape,
    stamps: Vec<Option<SystemTime>>,
    shared: Option<Arc<Shared<M>>>,
    /// The keys of a sequence pressed so far, and when the last was.
    pending: RefCell<(Vec<KeyEvent>, Instant)>,
    /// Why the last command from a key or a hook could not run.
    failed: RefCell<Option<String>>,
}

impl<M: Clone + Send + 'static> Control<M> {
    /// Reads the app's keys, rules and hooks from the settings folder.
    pub fn new(commands: Commands<M>) -> Self {
        let shape = Shape::load(&commands.app);
        Self::with_shape(commands, shape)
    }

    /// As [`new`](Self::new), with settings read already, for tests.
    pub fn with_shape(commands: Commands<M>, shape: Shape) -> Self {
        let stamps = shape.files.iter().map(|f| crate::config::modified(f)).collect();
        Self { commands: Arc::new(commands), shape, stamps, shared: None, pending: RefCell::new((vec![], Instant::now())), failed: RefCell::new(None) }
    }

    pub fn commands(&self) -> &Commands<M> {
        &self.commands
    }

    pub fn shape(&self) -> &Shape {
        &self.shape
    }

    /// Mistakes in the keys, rules and hooks of the files, each naming its
    /// file, for the app to show as it shows other settings mistakes.
    pub fn problems(&self) -> &[String] {
        &self.shape.problems
    }

    /// Why the last command a key or a hook ran could not be, once.
    pub fn take_failure(&self) -> Option<String> {
        self.failed.borrow_mut().take()
    }

    /// Starts listening for the `neo` command line, and keeps the proxy
    /// to run hooks with. Call from `App::start`. Another copy of the app
    /// already listening keeps the socket, and this one goes without.
    pub fn start(&mut self, proxy: Proxy<M>) {
        self.start_with(Arc::new(move |m| proxy.send(m)), true);
    }

    /// As [`start`](Self::start), handing messages to `send`, and listening
    /// on the socket only if `listen`.
    pub fn start_with(&mut self, send: Sender<M>, listen: bool) {
        let shared = Arc::new(Shared { commands: self.commands.clone(), shape: Mutex::new(self.shape.clone()), watchers: Mutex::new(vec![]), send });
        if listen && let Err(e) = ipc::serve(shared.clone()) {
            eprintln!("{}: not listening for `neo`: {e}", self.commands.prefix);
        }
        self.shared = Some(shared);
    }

    /// The message a command is, or why it cannot be.
    pub fn resolve(&self, run: &Invocation) -> Result<M, String> {
        self.commands.resolve(run)
    }

    /// The command a key press runs, for `App::on_key`, before the app's own
    /// keys so that the user's win. `mode` is the app's mode, for an app
    /// that has them (`normal`), so that `[keys.normal]` counts.
    ///
    /// A press that begins a sequence (`space` of `space f`) is left to the
    /// app, since it is not a command yet.
    pub fn on_key(&self, k: &KeyEvent, mode: Option<&str>) -> Option<M> {
        if !k.pressed || self.shape.bindings.is_empty() {
            return None;
        }
        let in_mode = |b: &&Binding| b.mode.is_none() || b.mode.as_deref() == mode;
        let matches = |seq: &[KeyEvent], b: &Binding, whole: bool| (if whole { b.keys.len() == seq.len() } else { b.keys.len() > seq.len() }) && b.keys.iter().zip(seq).all(|(c, k)| c.is(k));
        let mut pending = self.pending.borrow_mut();
        let mut seq = if pending.1.elapsed() < SEQUENCE_WAIT { std::mem::take(&mut pending.0) } else { vec![] };
        seq.push(k.clone());
        loop {
            // The latest binding of the keys wins, a mode's over the app's.
            let found = self.shape.bindings.iter().filter(in_mode).filter(|b| matches(&seq, b, true)).max_by_key(|b| b.mode.is_some());
            if let Some(b) = found {
                *pending = (vec![], Instant::now());
                return match self.commands.resolve(&b.run) {
                    Ok(m) => Some(m),
                    Err(e) => {
                        *self.failed.borrow_mut() = Some(format!("{}: {e}", b.written));
                        None
                    }
                };
            }
            if self.shape.bindings.iter().filter(in_mode).any(|b| matches(&seq, b, false)) {
                *pending = (seq, Instant::now());
                return None;
            }
            // Not a sequence after all: this key on its own, if it was not.
            if seq.len() == 1 {
                *pending = (vec![], Instant::now());
                return None;
            }
            seq = vec![k.clone()];
        }
    }

    /// Tells whoever is watching that something happened, and runs the
    /// hooks waiting for it. `name` is the event's short name, `saved`;
    /// `fields` an object of what happened.
    pub fn emit(&self, name: &str, fields: Value) {
        let full = format!("{}.{name}", self.commands.prefix);
        let fields = match fields {
            Value::Object(m) => m,
            Value::Null => Map::new(),
            other => Map::from_iter([("value".to_owned(), other)]),
        };
        let Some(shared) = &self.shared else { return };
        let line = json!({ "event": full, "fields": fields }).to_string();
        if let Ok(mut watchers) = shared.watchers.lock() {
            watchers.retain(|w| !w.wants(&full) || w.send.send(line.clone()).is_ok());
        }
        for run in self.shape.hooks_for(&full, &fields) {
            match self.commands.resolve(run) {
                // Through the proxy, so that it is handled after what is
                // being handled now, as its own message.
                Ok(m) => {
                    (shared.send)(m);
                }
                Err(e) => *self.failed.borrow_mut() = Some(format!("A hook on {full}: {e}")),
            }
        }
    }

    /// A setting as it stands, by dotted name, after `[when.*]` blocks and
    /// the rules that hold of what is `known` (the open file, the project).
    pub fn setting(&self, name: &str, known: &Value) -> Option<Value> {
        let empty = Map::new();
        self.shape.setting(name, known.as_object().unwrap_or(&empty))
    }

    /// Reads the files again if any has changed. Call with the app's poll
    /// of its settings. Returns true if they had.
    pub fn poll(&mut self) -> bool {
        // Files not there are watched too, so that one appearing counts.
        let stamps: Vec<_> = self.shape.files.iter().map(|f| crate::config::modified(f)).collect();
        if stamps == self.stamps {
            return false;
        }
        let now = Shape::load(&self.commands.app);
        self.stamps = now.files.iter().map(|f| crate::config::modified(f)).collect();
        let changed = now != self.shape;
        self.shape = now;
        if let Some(shared) = &self.shared
            && let Ok(mut s) = shared.shape.lock()
        {
            *s = self.shape.clone();
        }
        if changed {
            self.emit("settings-changed", json!({}));
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::keys::press;
    use neo::{Key, Modifiers};

    #[derive(Clone, Debug, PartialEq)]
    enum Msg {
        Save,
        Open(PathBuf, Option<f64>),
        Picker,
        Desktop(DesktopMsg),
    }

    fn commands() -> Commands<Msg> {
        Commands::new("neo-test", "test")
            .add("save", "Saves.", || Msg::Save)
            .with("open", "PATH [LINE]", "Opens PATH.", |a| Ok(Msg::Open(a.path(0)?, a.optional(1, Args::number)?)))
            .add("picker", "Picks a file.", || Msg::Picker)
            .event("saved", "path", "A file was saved.")
            .desktop(Msg::Desktop)
    }

    fn shape(toml: &str) -> Shape {
        let d = std::env::temp_dir().join(format!("neo-control-{}-{}", std::process::id(), toml.len()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("t.toml"), toml).unwrap();
        let s = Shape::read(&[d.join("t.toml")], &shape::Machine { os: "linux".into(), host: "h".into() });
        std::fs::remove_dir_all(d).unwrap();
        s
    }

    const CTRL: Modifiers = Modifiers { ctrl: true, shift: false, alt: false, logo: false };
    const NONE: Modifiers = Modifiers { ctrl: false, shift: false, alt: false, logo: false };

    #[test]
    fn commands_are_made_into_messages_with_their_arguments() {
        let c = commands();
        assert_eq!(c.resolve(&Invocation::new("test.save")), Ok(Msg::Save));
        assert_eq!(c.resolve(&Invocation { name: "test.open".into(), args: vec![json!("a.rs"), json!(12)] }), Ok(Msg::Open("a.rs".into(), Some(12.0))));
        assert_eq!(c.resolve(&Invocation { name: "test.open".into(), args: vec![json!("a.rs"), json!("7")] }), Ok(Msg::Open("a.rs".into(), Some(7.0))));
        assert_eq!(c.resolve(&Invocation::new("test.open")), Err("test.open needs a path as its argument 1 (test.open PATH [LINE])".into()));
        assert_eq!(c.resolve(&Invocation::new("test.settings")), Ok(Msg::Desktop(DesktopMsg::OpenSettings)));
        assert!(c.resolve(&Invocation::new("test.nothing")).unwrap_err().contains("has no command test.nothing"));
        assert!(c.resolve(&Invocation::new("code.save")).unwrap_err().contains("another app's command"));
        assert!(c.resolve(&Invocation::new("script:runTests")).unwrap_err().contains("can't run scripts yet"));
        assert_eq!(c.commands().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["test.save", "test.open", "test.picker", "test.settings", "test.settings.close"]);
        assert_eq!(c.events().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["test.saved", "test.settings-changed"]);
    }

    #[test]
    fn keys_run_commands_and_a_sequence_waits_for_its_end() {
        let c = Control::with_shape(commands(), shape("[keys]\n\"ctrl+s\" = \"test.save\"\n\"ctrl+o\" = [\"test.open\", \"~/x.rs\", 3]\n\"ctrl+b\" = \"test.broken\"\n[keys.normal]\n\"space f\" = \"test.picker\"\n"));
        assert_eq!(c.on_key(&press(Key::Character("s".into()), CTRL, None), None), Some(Msg::Save));
        assert!(matches!(c.on_key(&press(Key::Character("o".into()), CTRL, None), None), Some(Msg::Open(_, Some(3.0)))));
        assert_eq!(c.on_key(&press(Key::Character("s".into()), NONE, None), None), None);
        // The mode's keys only in that mode.
        assert_eq!(c.on_key(&press(Key::Space, NONE, Some(" ")), None), None);
        assert_eq!(c.on_key(&press(Key::Character("f".into()), NONE, Some("f")), None), None);
        assert_eq!(c.on_key(&press(Key::Space, NONE, Some(" ")), Some("normal")), None, "the first key of a sequence");
        assert_eq!(c.on_key(&press(Key::Character("f".into()), NONE, Some("f")), Some("normal")), Some(Msg::Picker));
        // A sequence broken off: the key on its own counts.
        assert_eq!(c.on_key(&press(Key::Space, NONE, Some(" ")), Some("normal")), None);
        assert_eq!(c.on_key(&press(Key::Character("s".into()), CTRL, None), Some("normal")), Some(Msg::Save));
        // A key bound to a command there is none of: nothing, and why.
        assert_eq!(c.on_key(&press(Key::Character("b".into()), CTRL, None), None), None);
        assert!(c.take_failure().unwrap().contains("has no command test.broken"));
        assert_eq!(c.take_failure(), None);
    }

    #[test]
    fn hooks_and_watchers_hear_of_events() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (to_app, messages) = std::sync::mpsc::channel();
        let to_app = Mutex::new(to_app);
        let mut c = Control::with_shape(commands(), shape("[[hook]]\non = \"test.saved\"\nwhen = { path = \"*.rs\" }\nrun = \"test.picker\"\n"));
        c.start_with(Arc::new(move |m| to_app.lock().unwrap().send(m).is_ok()), false);
        c.shared.as_ref().unwrap().watchers.lock().unwrap().push(Watcher { wants: vec!["saved".into()], send: tx });
        c.emit("saved", json!({ "path": "/p/lib.rs" }));
        c.emit("saved", json!({ "path": "/p/README.md" }));
        c.emit("opened", json!({ "path": "/p/lib.rs" }));
        let seen: Vec<String> = rx.try_iter().collect();
        assert_eq!(seen, [r#"{"event":"test.saved","fields":{"path":"/p/lib.rs"}}"#, r#"{"event":"test.saved","fields":{"path":"/p/README.md"}}"#]);
        assert_eq!(messages.try_iter().collect::<Vec<_>>(), [Msg::Picker], "the hook ran for the Rust file only");
    }
}
