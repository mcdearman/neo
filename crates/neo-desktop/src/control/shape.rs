//! The parts every app's settings file has, beside the app's own settings:
//! keys bound to commands, rules, hooks, per-machine blocks, includes and
//! `[vars]`. See `docs/design/plugins-and-config.md`, §3.
//!
//! ```toml
//! include = ["~/dotfiles/neo/code-keys.toml"]   # read first; this file wins
//!
//! [vars]
//! leader = "space"
//!
//! [keys]                        # key -> command, for the whole app
//! "mod+shift+p" = "code.palette"
//! "mod+o" = ["code.open", "src/main.rs"]   # a command with arguments
//!
//! [keys.normal]                 # only in that mode, for apps with modes
//! "$leader f" = "code.picker.files"
//!
//! [[rule]]                      # settings that hold while a condition does
//! when = { path = "*.md" }
//! set = { editor.wrap = true }
//!
//! [[hook]]                      # a command run when something happens
//! on = "code.saved"
//! when = { path = "*.rs" }
//! run = "code.format"
//!
//! [when.os.windows]             # laid over everything else, on Windows only
//! keys."mod+alt+t" = ["code.terminal.shell", "pwsh"]
//!
//! [when.host."chris-mac"]
//! settings.editor.font-size = 13
//! ```
//!
//! The desktop's `neo.toml` is read first and the app's own file after it,
//! each with its includes before it; `[when.*]` blocks that hold are laid
//! over the lot, in the order they were read. Tables override, lists add
//! up: a key bound twice does what the later file says, and every file's
//! rules and hooks count.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use toml_edit::{DocumentMut, Item, Table};

use super::glob;
use super::keys::{self, Chord};

/// A command by name, with its arguments: what a key, a hook, a script or
/// the `neo` command line runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Invocation {
    pub name: String,
    pub args: Vec<Value>,
}

impl Invocation {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), args: vec![] }
    }

    /// Reads `"code.save"` or `["code.open", "src/main.rs"]`.
    pub fn from_value(v: &Value) -> Result<Self, String> {
        match v {
            Value::String(s) if !s.trim().is_empty() => Ok(Self::new(s.trim())),
            Value::Array(a) => match a.split_first() {
                Some((Value::String(name), args)) if !name.trim().is_empty() => Ok(Self { name: name.trim().to_owned(), args: args.to_vec() }),
                _ => Err("a command is written as its name, or a list of its name and then its arguments".into()),
            },
            _ => Err("a command is written as its name, or a list of its name and then its arguments".into()),
        }
    }

    /// `code.open "src/main.rs"`, for saying what a key does.
    pub fn describe(&self) -> String {
        std::iter::once(self.name.clone()).chain(self.args.iter().map(Value::to_string)).collect::<Vec<_>>().join(" ")
    }
}

/// Keys and what they run.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    /// As written, after `$vars`: what `neo` and the Settings panel show.
    pub written: String,
    pub keys: Vec<Chord>,
    /// The mode it holds in (`normal`), or every mode.
    pub mode: Option<String>,
    pub run: Invocation,
}

/// Settings that hold while every condition in `when` does.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub when: Vec<(String, String)>,
    /// Each setting by its dotted name, `editor.wrap`.
    pub set: Vec<(String, Value)>,
}

/// A command run when an event happens and its conditions hold.
#[derive(Clone, Debug, PartialEq)]
pub struct Hook {
    pub on: String,
    pub when: Vec<(String, String)>,
    pub run: Invocation,
}

/// Whether every condition holds of what is known: an event's fields, or
/// what the app is doing (the open file, the project). A condition on
/// something not known does not hold.
pub fn holds(when: &[(String, String)], known: &Map<String, Value>) -> bool {
    when.iter().all(|(field, pattern)| match known.get(field) {
        Some(Value::String(s)) => glob::matches(pattern, s),
        Some(Value::Bool(b)) => pattern == &b.to_string(),
        Some(Value::Number(n)) => pattern == &n.to_string(),
        _ => false,
    })
}

/// What one app's settings files add up to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    pub vars: Vec<(String, String)>,
    pub bindings: Vec<Binding>,
    pub rules: Vec<Rule>,
    pub hooks: Vec<Hook>,
    /// Settings as they stand after `[when.*]` blocks: every setting a
    /// file has, by dotted name.
    pub settings: Map<String, Value>,
    /// Mistakes found, each naming its file: what was wrong is left out,
    /// and the rest is read.
    pub problems: Vec<String>,
    /// Every file read, includes too, so that a change to any is noticed.
    pub files: Vec<PathBuf>,
}

/// One file's table, with where it came from.
struct Layer {
    name: String,
    table: Table,
}

/// What a machine is, for `[when.os.*]` and `[when.host.*]`.
#[derive(Clone, Debug)]
pub struct Machine {
    pub os: String,
    pub host: String,
}

impl Machine {
    pub fn this() -> Self {
        Self { os: std::env::consts::OS.to_owned(), host: gethostname::gethostname().to_string_lossy().into_owned() }
    }
}

const SECTIONS: [&str; 7] = ["include", "vars", "keys", "rule", "hook", "when", "settings"];

impl Shape {
    /// Reads the desktop's file and the app's own, as they stand in the
    /// settings folder.
    pub fn load(app: &str) -> Self {
        Self::read(&[crate::config::desktop_path(), crate::config::app_path(app)], &Machine::this())
    }

    /// Reads `files` in order, each after its includes, for `machine`.
    pub fn read(files: &[PathBuf], machine: &Machine) -> Self {
        let mut shape = Shape::default();
        let mut layers = vec![];
        for file in files {
            read_file(file, 0, &mut layers, &mut shape);
        }
        // The `[when.*]` blocks that hold, laid over everything, in order.
        let mut overlays = vec![];
        for layer in &layers {
            let Some(when) = layer.table.get("when").and_then(Item::as_table_like) else { continue };
            for (kind, blocks) in when.iter() {
                let Some(blocks) = blocks.as_table_like() else {
                    shape.problems.push(format!("{}: [when.{kind}] should hold a table for each {kind}", layer.name));
                    continue;
                };
                for (which, block) in blocks.iter() {
                    let applies = match kind {
                        "os" => which.eq_ignore_ascii_case(&machine.os) || (which == "mac" && machine.os == "macos"),
                        "host" => which.eq_ignore_ascii_case(&machine.host),
                        other => {
                            shape.problems.push(format!("{}: [when.{other}] is not something Neo can tell; use when.os or when.host", layer.name));
                            false
                        }
                    };
                    if let (true, Some(t)) = (applies, block.as_table_like()) {
                        let mut table = Table::new();
                        for (k, v) in t.iter() {
                            table.insert(k, v.clone());
                        }
                        overlays.push(Layer { name: format!("{} [when.{kind}.{which}]", layer.name), table });
                    }
                }
            }
        }
        layers.extend(overlays);
        shape.vars = vec![("mod".to_owned(), keys::default_modifier().to_owned())];
        for layer in &layers {
            if let Some(vars) = layer.table.get("vars").and_then(Item::as_table_like) {
                for (k, v) in vars.iter() {
                    match v.as_str() {
                        Some(s) => shape.vars.push((k.to_owned(), s.to_owned())),
                        None => shape.problems.push(format!("{}: [vars] {k} should be text", layer.name)),
                    }
                }
            }
        }
        for layer in &layers {
            shape.take(layer);
        }
        shape
    }

    fn take(&mut self, layer: &Layer) {
        let name = &layer.name;
        // Settings: the `[settings]` table, or anything at the top that is
        // not one of the sections every file has.
        let mut settings = Map::new();
        for (k, v) in layer.table.iter() {
            if k == "settings" {
                if let Some(t) = v.as_table_like() {
                    for (k, v) in t.iter() {
                        flatten(k, v, &mut settings);
                    }
                }
            } else if !SECTIONS.contains(&k) {
                flatten(k, v, &mut settings);
            }
        }
        self.settings.extend(settings);

        if let Some(keys) = layer.table.get("keys") {
            match keys.as_table_like() {
                Some(keys) => {
                    for (k, v) in keys.iter() {
                        // A table under [keys] is a mode's own keys.
                        match v.as_table_like() {
                            Some(mode) => {
                                for (k2, v2) in mode.iter() {
                                    self.bind(name, Some(k), k2, v2);
                                }
                            }
                            _ => self.bind(name, None, k, v),
                        }
                    }
                }
                None => self.problems.push(format!("{name}: keys should be a table, [keys]")),
            }
        }
        for (i, rule) in tables(&layer.table, "rule").into_iter().enumerate() {
            let when = conditions(&rule, &format!("{name}: rule {}", i + 1), &mut self.problems);
            let mut set = Map::new();
            match rule.get("set").and_then(Item::as_table_like) {
                Some(t) => {
                    for (k, v) in t.iter() {
                        flatten(k, v, &mut set);
                    }
                }
                None => self.problems.push(format!("{name}: rule {} has no set = {{ … }}", i + 1)),
            }
            if when.is_empty() {
                self.problems.push(format!("{name}: rule {} has no when = {{ … }}, so it would always hold; put its settings in the file itself", i + 1));
            } else if !set.is_empty() {
                self.rules.push(Rule { when, set: set.into_iter().collect() });
            }
        }
        for (i, hook) in tables(&layer.table, "hook").into_iter().enumerate() {
            let at = format!("{name}: hook {}", i + 1);
            let when = conditions(&hook, &at, &mut self.problems);
            let on = hook.get("on").and_then(Item::as_str).map(str::to_owned);
            let run = hook.get("run").map(|r| Invocation::from_value(&to_json(r)));
            match (on, run) {
                (Some(on), Some(Ok(run))) => self.hooks.push(Hook { on, when, run }),
                (None, _) => self.problems.push(format!("{at} has no on = \"…\", the event it waits for")),
                (_, None) => self.problems.push(format!("{at} has no run = \"…\", the command it runs")),
                (_, Some(Err(e))) => self.problems.push(format!("{at}: {e}")),
            }
        }
    }

    fn bind(&mut self, file: &str, mode: Option<&str>, keys: &str, value: &Item) {
        let value = to_json(value);
        let written = match keys::substitute(keys, &self.vars) {
            Ok(w) => w,
            Err(e) => return self.problems.push(format!("{file}: {e}")),
        };
        // A later file takes the same keys over, and "none" frees them.
        self.bindings.retain(|b| !(b.written == written && b.mode.as_deref() == mode));
        if value.as_str() == Some("none") {
            return;
        }
        let chords = match keys::parse_sequence(keys, &self.vars) {
            Ok(c) => c,
            Err(e) => return self.problems.push(format!("{file}: {e}")),
        };
        match Invocation::from_value(&value) {
            Ok(run) => self.bindings.push(Binding { written, keys: chords, mode: mode.map(str::to_owned), run }),
            Err(e) => self.problems.push(format!("{file}: “{keys}”: {e}")),
        }
    }

    /// A setting as it stands, by dotted name, after `[when.*]` blocks and
    /// the rules that hold of what is `known`.
    pub fn setting(&self, name: &str, known: &Map<String, Value>) -> Option<Value> {
        let ruled = self.rules.iter().rev().filter(|r| holds(&r.when, known)).find_map(|r| r.set.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.clone()));
        ruled.or_else(|| self.settings.get(name).cloned())
    }

    /// The hooks to run for an event.
    pub fn hooks_for<'a>(&'a self, event: &'a str, fields: &'a Map<String, Value>) -> impl Iterator<Item = &'a Invocation> + 'a {
        self.hooks.iter().filter(move |h| h.on == event && holds(&h.when, fields)).map(|h| &h.run)
    }
}

const MOST_INCLUDES: usize = 8;

fn read_file(path: &Path, depth: usize, layers: &mut Vec<Layer>, shape: &mut Shape) {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    if shape.files.iter().any(|f| f == path) {
        return shape.problems.push(format!("{name} is included more than once, or includes itself; it is read once"));
    }
    shape.files.push(path.to_owned());
    let Ok(text) = std::fs::read_to_string(path) else {
        if depth > 0 {
            shape.problems.push(format!("{name}, which is included, could not be read"));
        }
        return;
    };
    let doc = match text.parse::<DocumentMut>() {
        Ok(doc) => doc,
        Err(e) => {
            let said = e.to_string();
            let line = said.lines().next().unwrap_or("it is not TOML").trim().trim_start_matches("TOML parse error ").to_owned();
            return shape.problems.push(format!("{name} has a mistake {line}, so nothing in it is used"));
        }
    };
    if let Some(includes) = doc.get("include") {
        let list: Vec<String> = match includes {
            i if i.as_str().is_some() => vec![i.as_str().unwrap_or_default().to_owned()],
            i => i.as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
        };
        if depth >= MOST_INCLUDES {
            shape.problems.push(format!("{name}: includes go {MOST_INCLUDES} deep at most; the rest are left out"));
        } else {
            for inc in list {
                let p = PathBuf::from(expand_home(&inc));
                let p = if p.is_relative() { path.parent().unwrap_or(Path::new(".")).join(p) } else { p };
                read_file(&p, depth + 1, layers, shape);
            }
        }
    }
    layers.push(Layer { name, table: doc.as_table().clone() });
}

fn expand_home(p: &str) -> String {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map_or_else(|| p.to_owned(), |h| format!("{}/{rest}", h.to_string_lossy())),
        None => p.to_owned(),
    }
}

/// The tables of `[[name]]`, or of `name = [{…}, {…}]`.
fn tables(table: &Table, name: &str) -> Vec<Table> {
    match table.get(name) {
        Some(Item::ArrayOfTables(a)) => a.iter().cloned().collect(),
        Some(Item::Value(toml_edit::Value::Array(a))) => a
            .iter()
            .filter_map(|v| v.as_inline_table())
            .map(|t| {
                let mut out = Table::new();
                for (k, v) in t.iter() {
                    out.insert(k, Item::Value(v.clone()));
                }
                out
            })
            .collect(),
        _ => vec![],
    }
}

fn conditions(table: &Table, at: &str, problems: &mut Vec<String>) -> Vec<(String, String)> {
    let Some(when) = table.get("when") else { return vec![] };
    let Some(when) = when.as_table_like() else {
        problems.push(format!("{at}: when should be a table, when = {{ path = \"*.md\" }}"));
        return vec![];
    };
    when.iter()
        .filter_map(|(k, v)| match to_json(v) {
            Value::String(s) => Some((k.to_owned(), s)),
            Value::Bool(b) => Some((k.to_owned(), b.to_string())),
            Value::Number(n) => Some((k.to_owned(), n.to_string())),
            _ => {
                problems.push(format!("{at}: when.{k} should be text, a pattern such as \"*.md\""));
                None
            }
        })
        .collect()
}

/// Every setting under `item`, by dotted name: `editor.wrap`.
fn flatten(prefix: &str, item: &Item, out: &mut Map<String, Value>) {
    match item.as_table_like() {
        Some(t) if item.as_array().is_none() => {
            for (k, v) in t.iter() {
                flatten(&format!("{prefix}.{k}"), v, out);
            }
        }
        _ => {
            out.insert(prefix.to_owned(), to_json(item));
        }
    }
}

/// A TOML value as JSON, which is how commands take their arguments.
pub fn to_json(item: &Item) -> Value {
    match item {
        Item::Value(v) => value_json(v),
        Item::Table(t) => Value::Object(t.iter().map(|(k, v)| (k.to_owned(), to_json(v))).collect()),
        Item::ArrayOfTables(a) => Value::Array(a.iter().map(|t| Value::Object(t.iter().map(|(k, v)| (k.to_owned(), to_json(v))).collect())).collect()),
        Item::None => Value::Null,
    }
}

fn value_json(v: &toml_edit::Value) -> Value {
    use toml_edit::Value as T;
    match v {
        T::String(s) => Value::String(s.value().clone()),
        T::Integer(i) => Value::from(*i.value()),
        T::Float(f) => serde_json::Number::from_f64(*f.value()).map_or(Value::Null, Value::Number),
        T::Boolean(b) => Value::Bool(*b.value()),
        T::Datetime(d) => Value::String(d.value().to_string()),
        T::Array(a) => Value::Array(a.iter().map(value_json).collect()),
        T::InlineTable(t) => Value::Object(t.iter().map(|(k, v)| (k.to_owned(), value_json(v))).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neo::{Key, Modifiers};
    use serde_json::json;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("neo-shape-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("apps")).unwrap();
        d
    }

    fn linux() -> Machine {
        Machine { os: "linux".into(), host: "chris-desk".into() }
    }

    #[test]
    fn the_desktop_file_then_the_apps_with_includes_first_and_when_blocks_over_all() {
        let d = dir("layers");
        std::fs::write(d.join("neo.toml"), "[keys]\n\"mod+q\" = \"desktop.quit\"\n\"mod+s\" = \"desktop.save\"\n").unwrap();
        std::fs::write(d.join("keys.toml"), "[vars]\nleader = \"space\"\n[keys]\n\"mod+s\" = \"included.save\"\n\"mod+k\" = \"included.k\"\n").unwrap();
        std::fs::write(
            d.join("apps/neo-code.toml"),
            "include = [\"../keys.toml\"]\n\n[editor]\ntabSize = 4\n\n[keys]\n\"mod+s\" = \"code.save\"\n\"mod+k\" = \"none\"\n\"mod+o\" = [\"code.open\", \"src/main.rs\"]\n\n[keys.normal]\n\"$leader f\" = \"code.picker.files\"\n\n[[rule]]\nwhen = { file = \"*.md\" }\nset = { editor.wrap = true, editor.fontSize = 15 }\n\n[[hook]]\non = \"code.saved\"\nwhen = { file = \"*.rs\" }\nrun = [\"code.format\"]\n\n[when.os.linux]\nkeys.\"mod+alt+t\" = [\"code.terminal.shell\", \"bash\"]\n[when.os.windows]\nkeys.\"mod+alt+t\" = [\"code.terminal.shell\", \"pwsh\"]\n[when.host.chris-desk]\neditor.tabSize = 2\n",
        )
        .unwrap();
        let s = Shape::read(&[d.join("neo.toml"), d.join("apps/neo-code.toml")], &linux());
        assert_eq!(s.problems, Vec::<String>::new());
        let bound = |w: &str, mode: Option<&str>| s.bindings.iter().find(|b| b.written == w && b.mode.as_deref() == mode).map(|b| b.run.describe());
        assert_eq!(bound("ctrl+q", None).or(bound("cmd+q", None)), None, "$mod is written out; mod itself is kept as written");
        assert_eq!(bound("mod+q", None), Some("desktop.quit".into()));
        assert_eq!(bound("mod+s", None), Some("code.save".into()), "the app's file wins over its include and the desktop's");
        assert_eq!(bound("mod+k", None), None, "none frees a key");
        assert_eq!(bound("mod+o", None), Some("code.open \"src/main.rs\"".into()));
        assert_eq!(bound("space f", Some("normal")), Some("code.picker.files".into()));
        assert_eq!(bound("mod+alt+t", None), Some("code.terminal.shell \"bash\"".into()), "only this system's block");
        assert_eq!(s.settings.get("editor.tabSize"), Some(&json!(2)), "this host's block is laid over the file");
        let md = json!({"file": "/home/sam/notes/a.md"}).as_object().unwrap().clone();
        assert_eq!(s.setting("editor.wrap", &md), Some(json!(true)));
        assert_eq!(s.setting("editor.wrap", &Map::new()), None);
        assert_eq!(s.setting("editor.tabSize", &md), Some(json!(2)));
        let saved_rs = json!({"file": "/p/src/lib.rs"}).as_object().unwrap().clone();
        let saved_md = json!({"file": "/p/README.md"}).as_object().unwrap().clone();
        assert_eq!(s.hooks_for("code.saved", &saved_rs).map(Invocation::describe).collect::<Vec<_>>(), ["code.format"]);
        assert_eq!(s.hooks_for("code.saved", &saved_md).count(), 0);
        assert_eq!(s.files.len(), 3);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_binding_matches_its_presses() {
        let d = dir("press");
        std::fs::write(d.join("neo.toml"), "[vars]\nmod = \"ctrl\"\n[keys]\n\"mod+shift+p\" = \"code.palette\"\n").unwrap();
        let s = Shape::read(&[d.join("neo.toml")], &linux());
        let ctrl_shift = Modifiers { ctrl: true, shift: true, alt: false, logo: false };
        assert!(s.bindings[0].keys[0].is(&keys::press(Key::Character("p".into()), ctrl_shift, Some("P"))));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn mistakes_are_named_and_the_rest_is_read() {
        let d = dir("mistakes");
        std::fs::write(
            d.join("neo.toml"),
            "include = \"missing.toml\"\n[keys]\n\"hyper+x\" = \"a.b\"\n\"ctrl+y\" = 3\n\"ctrl+z\" = \"a.undo\"\n[[rule]]\nset = { a = 1 }\n[[hook]]\nrun = \"a.b\"\n[when.weather.rain]\nx = 1\n",
        )
        .unwrap();
        std::fs::write(d.join("apps/broken.toml"), "[keys\n").unwrap();
        let s = Shape::read(&[d.join("neo.toml"), d.join("apps/broken.toml")], &linux());
        let said = s.problems.join("\n");
        for part in ["missing.toml, which is included, could not be read", "not a modifier", "“ctrl+y”: a command is written", "rule 1 has no when", "hook 1 has no on", "[when.weather]", "broken.toml has a mistake at line 1"] {
            assert!(said.contains(part), "{part} in:\n{said}");
        }
        assert_eq!(s.bindings.iter().map(|b| b.written.as_str()).collect::<Vec<_>>(), ["ctrl+z"]);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn an_include_that_comes_round_again_is_read_once() {
        let d = dir("circle");
        std::fs::write(d.join("a.toml"), "include = [\"b.toml\"]\n[keys]\n\"ctrl+a\" = \"x.a\"\n").unwrap();
        std::fs::write(d.join("b.toml"), "include = [\"a.toml\"]\n[keys]\n\"ctrl+b\" = \"x.b\"\n").unwrap();
        let s = Shape::read(&[d.join("a.toml")], &linux());
        assert_eq!(s.bindings.len(), 2);
        assert!(s.problems.iter().any(|p| p.contains("more than once")));
        std::fs::remove_dir_all(d).unwrap();
    }
}
