//! Each running app's socket, and the `neo` command line's way to it.
//!
//! An app listens on a socket only its user can reach: a Unix socket in a
//! folder of the user's own (`$XDG_RUNTIME_DIR/neo`, or one in the system's
//! temporary folder made for the user alone) everywhere but Windows, and a
//! named pipe, `neo-<app>-<user>`, there. It is named by the app's prefix,
//! `code`, so `neo run code.open x` knows where to go.
//!
//! What is said is one JSON object a line, each way:
//!
//! | Asked                                   | Answered                                          |
//! | --------------------------------------- | ------------------------------------------------- |
//! | `{"run": "code.open", "args": ["x"]}`   | `{"ok": true}` or `{"error": "why"}`              |
//! | `{"get": "editor.tabSize", "known": {}}`| `{"ok": 4}`, or `null` for a setting not set      |
//! | `{"list": "commands"}`                  | `{"ok": [{"name", "args", "help"}, …]}`           |
//! | `{"list": "events"}`                    | `{"ok": [{"name", "fields", "help"}, …]}`         |
//! | `{"list": "keys"}`                      | `{"ok": [{"keys", "mode", "run"}, …]}`            |
//! | `{"list": "problems"}`                  | `{"ok": ["neo.toml: …", …]}`                      |
//! | `{"hello": true}`                       | `{"ok": {"app", "prefix", "pid"}}`                |
//! | `{"watch": ["saved"]}` (`[]` for all)   | `{"ok": true}`, then `{"event", "fields"}` a line as they happen |
//!
//! A command run this way is handed to the app as its message, as a key
//! would be, and `ok` says it was handed over, not what came of it: what
//! came of it is told by the app's events.

use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use super::{Invocation, Shared, Watcher};

/// The folder of the sockets, made for this user alone if it was not there.
#[cfg(unix)]
pub fn socket_dir() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = match std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d).join("neo"),
        None => std::env::temp_dir().join(format!("neo-{}", user())),
    };
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    dir
}

/// Where the app with this prefix listens.
#[cfg(unix)]
pub fn socket_path(prefix: &str) -> PathBuf {
    socket_dir().join(format!("{prefix}.sock"))
}

fn user() -> String {
    std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_else(|_| "user".into()).chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect()
}

type Reader = Box<dyn BufRead + Send>;
type Writer = Box<dyn Write + Send>;

/// Opens a connection to the running app with this prefix.
pub fn connect(prefix: &str) -> std::io::Result<(Reader, Writer)> {
    #[cfg(unix)]
    {
        let s = std::os::unix::net::UnixStream::connect(socket_path(prefix))?;
        let w = s.try_clone()?;
        Ok((Box::new(BufReader::new(s)), Box::new(w)))
    }
    #[cfg(windows)]
    {
        use interprocess::local_socket::{GenericNamespaced, Stream, prelude::*};
        let name = pipe_name(prefix).to_ns_name::<GenericNamespaced>()?;
        let s = Pipe(Arc::new(Stream::connect(name)?));
        Ok((Box::new(BufReader::new(s.clone())), Box::new(s)))
    }
}

/// One end of a named pipe, read on one thread and written on another.
#[cfg(windows)]
#[derive(Clone)]
struct Pipe(Arc<interprocess::local_socket::Stream>);

#[cfg(windows)]
impl std::io::Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (&*self.0).read(buf)
    }
}

#[cfg(windows)]
impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        (&*self.0).write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        (&*self.0).flush()
    }
}

#[cfg(windows)]
fn pipe_name(prefix: &str) -> String {
    format!("neo-{prefix}-{}", user())
}

/// Asks the running app with this prefix one thing and gives its answer:
/// what is under `ok`, or what is under `error` as the error.
pub fn ask(prefix: &str, request: &Value) -> Result<Value, String> {
    let (mut r, mut w) = connect(prefix).map_err(|e| not_running(prefix, &e))?;
    writeln!(w, "{request}").and_then(|()| w.flush()).map_err(|e| format!("Could not ask {prefix}: {e}"))?;
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| format!("{prefix} did not answer: {e}"))?;
    answer(prefix, &line)
}

fn answer(prefix: &str, line: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(line.trim()).map_err(|_| format!("{prefix} answered with something that is not JSON: {}", line.trim()))?;
    match (v.get("ok"), v.get("error")) {
        (Some(ok), _) => Ok(ok.clone()),
        (None, Some(Value::String(e))) => Err(e.clone()),
        _ => Err(format!("{prefix} answered with neither ok nor error: {v}")),
    }
}

fn not_running(prefix: &str, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => format!("{prefix} is not running (no app is listening for it)"),
        _ => format!("Could not reach {prefix}: {e}"),
    }
}

/// Watches the app's events, calling `each` with each as it happens, until
/// the app ends or `each` says to stop.
pub fn watch(prefix: &str, wants: &[String], mut each: impl FnMut(&Value) -> bool) -> Result<(), String> {
    let (mut r, mut w) = connect(prefix).map_err(|e| not_running(prefix, &e))?;
    writeln!(w, "{}", json!({ "watch": wants })).and_then(|()| w.flush()).map_err(|e| e.to_string())?;
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| e.to_string())?;
    answer(prefix, &line)?;
    loop {
        line.clear();
        match r.read_line(&mut line) {
            Ok(0) | Err(_) => return Ok(()),
            Ok(_) => {
                if let Ok(v) = serde_json::from_str::<Value>(line.trim())
                    && !each(&v)
                {
                    return Ok(());
                }
            }
        }
    }
}

/// The prefixes of the apps listening now.
pub fn running() -> Vec<String> {
    #[cfg(unix)]
    {
        let mut out: Vec<String> = std::fs::read_dir(socket_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".sock").map(str::to_owned))
            .filter(|p| connect(p).is_ok())
            .collect();
        out.sort();
        out
    }
    #[cfg(windows)]
    {
        KNOWN.iter().filter(|p| connect(p).is_ok()).map(|p| (*p).to_owned()).collect()
    }
}

/// Every Neo app's prefix, for finding them on Windows, where pipes are not
/// listed in a folder of Neo's.
pub const KNOWN: [&str; 13] = ["apollo", "calculator", "code", "disk", "files", "launcher", "monitor", "photos", "recorder", "settings", "shell", "terminal", "videos"];

/// Starts listening, on a thread of its own, for as long as the app runs.
pub(crate) fn serve<M: Clone + Send + 'static>(shared: Arc<Shared<M>>) -> std::io::Result<()> {
    let prefix = shared.commands.prefix.clone();
    #[cfg(unix)]
    {
        use std::os::unix::net::{UnixListener, UnixStream};
        let path = socket_path(&prefix);
        if path.exists() {
            if UnixStream::connect(&path).is_ok() {
                return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "another copy of this app is listening"));
            }
            // Left by a copy that ended without tidying up.
            std::fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        std::thread::Builder::new().name(format!("neo-{prefix}-socket")).spawn(move || {
            for conn in listener.incoming().flatten() {
                let Ok(w) = conn.try_clone() else { continue };
                let shared = shared.clone();
                let _ = std::thread::Builder::new().name("neo-socket-conn".into()).spawn(move || talk(&shared, Box::new(BufReader::new(conn)), Box::new(w)));
            }
        })?;
        Ok(())
    }
    #[cfg(windows)]
    {
        use interprocess::local_socket::{GenericNamespaced, ListenerOptions, prelude::*};
        let name = pipe_name(&prefix).to_ns_name::<GenericNamespaced>()?;
        let listener = ListenerOptions::new().name(name).create_sync()?;
        std::thread::Builder::new().name(format!("neo-{prefix}-socket")).spawn(move || {
            for conn in listener.incoming().flatten() {
                let pipe = Pipe(Arc::new(conn));
                let shared = shared.clone();
                let _ = std::thread::Builder::new().name("neo-socket-conn".into()).spawn(move || talk(&shared, Box::new(BufReader::new(pipe.clone())), Box::new(pipe)));
            }
        })?;
        Ok(())
    }
}

/// One connection: a request a line, and an answer to each.
fn talk<M: Clone + Send + 'static>(shared: &Shared<M>, mut r: Reader, mut w: Writer) {
    let mut line = String::new();
    loop {
        line.clear();
        match r.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let reply = match serde_json::from_str::<Value>(line.trim()) {
            Ok(Value::Object(req)) if req.contains_key("watch") => {
                let wants = req["watch"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                let (tx, rx) = std::sync::mpsc::channel();
                if let Ok(mut ws) = shared.watchers.lock() {
                    ws.push(Watcher { wants, send: tx });
                }
                if writeln!(w, "{}", json!({ "ok": true })).and_then(|()| w.flush()).is_err() {
                    return;
                }
                // From here on this connection only hears events, until
                // either end goes.
                for event in rx {
                    if writeln!(w, "{event}").and_then(|()| w.flush()).is_err() {
                        return;
                    }
                }
                return;
            }
            Ok(Value::Object(req)) => handle(shared, &req),
            _ => json!({ "error": "each line should be one JSON object, such as {\"run\": \"code.save\"}" }),
        };
        if writeln!(w, "{reply}").and_then(|()| w.flush()).is_err() {
            return;
        }
    }
}

fn handle<M: Clone + Send + 'static>(shared: &Shared<M>, req: &serde_json::Map<String, Value>) -> Value {
    let c = &shared.commands;
    if let Some(name) = req.get("run") {
        let mut run = match Invocation::from_value(name) {
            Ok(r) => r,
            Err(e) => return json!({ "error": e }),
        };
        if let Some(Value::Array(args)) = req.get("args") {
            run.args.extend(args.iter().cloned());
        }
        return match c.resolve(&run).map(|m| (shared.send)(m)) {
            Ok(true) => json!({ "ok": true }),
            Ok(false) => json!({ "error": format!("{} is closing", c.prefix) }),
            Err(e) => json!({ "error": e }),
        };
    }
    if let Some(name) = req.get("get").and_then(Value::as_str) {
        let empty = serde_json::Map::new();
        let known = req.get("known").and_then(Value::as_object).unwrap_or(&empty);
        let shape = shared.shape.lock().map(|s| s.setting(name, known));
        return json!({ "ok": shape.ok().flatten() });
    }
    match req.get("list").and_then(Value::as_str) {
        Some("commands") => json!({ "ok": c.commands().map(|i| json!({ "name": i.name, "args": i.args, "help": i.help })).collect::<Vec<_>>() }),
        Some("events") => json!({ "ok": c.events().iter().map(|e| json!({ "name": e.name, "fields": e.fields, "help": e.help })).collect::<Vec<_>>() }),
        Some("keys") => {
            let shape = shared.shape.lock();
            json!({ "ok": shape.map(|s| s.bindings.iter().map(|b| json!({ "keys": b.written, "mode": b.mode, "run": b.run.describe() })).collect::<Vec<_>>()).unwrap_or_default() })
        }
        Some("problems") => json!({ "ok": shared.shape.lock().map(|s| s.problems.clone()).unwrap_or_default() }),
        Some(other) => json!({ "error": format!("there is no list of {other}: commands, events, keys or problems") }),
        None if req.contains_key("hello") => json!({ "ok": { "app": c.app, "prefix": c.prefix, "pid": std::process::id() } }),
        None => json!({ "error": "ask with run, get, list, watch or hello" }),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::control::{Commands, Control};
    use std::sync::Mutex;

    #[derive(Clone, Debug, PartialEq)]
    enum Msg {
        Open(String),
    }

    #[test]
    fn the_command_line_runs_commands_lists_and_watches() {
        // A folder of its own, so that a running Neo is not disturbed.
        let dir = std::env::temp_dir().join(format!("neo-ipc-{}", std::process::id()));
        // SAFETY: the tests of this crate that read it do not run beside this one.
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", &dir) };
        let prefix = format!("ipctest{}", std::process::id());
        let commands = Commands::new("neo-ipc-test", &prefix).with("open", "PATH", "Opens PATH.", |a| Ok(Msg::Open(a.text(0)?))).event("opened", "path", "Something was opened.");
        let mut control = Control::with_shape(commands, Default::default());
        let (to_app, from_net) = std::sync::mpsc::channel();
        let to_app = Mutex::new(to_app);
        control.start_with(Arc::new(move |m| to_app.lock().unwrap().send(m).is_ok()), true);

        assert_eq!(ask(&prefix, &json!({ "run": format!("{prefix}.open"), "args": ["a.rs"] })), Ok(json!(true)));
        assert_eq!(from_net.recv().unwrap(), Msg::Open("a.rs".into()));
        assert!(ask(&prefix, &json!({ "run": format!("{prefix}.open") })).unwrap_err().contains("needs text"));
        let listed = ask(&prefix, &json!({ "list": "commands" })).unwrap();
        assert_eq!(listed[0]["name"], json!(format!("{prefix}.open")));
        assert_eq!(ask(&prefix, &json!({ "hello": true })).unwrap()["pid"], json!(std::process::id()));
        assert!(running().contains(&prefix));

        let p = prefix.clone();
        let watcher = std::thread::spawn(move || {
            let mut seen = vec![];
            watch(&p, &["opened".into()], |e| {
                seen.push(e.clone());
                seen.len() < 2
            })
            .unwrap();
            seen
        });
        // Wait for the watcher to be listening before anything happens.
        while control.shared.as_ref().unwrap().watchers.lock().unwrap().is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        control.emit("closed", json!({}));
        control.emit("opened", json!({ "path": "a.rs" }));
        control.emit("opened", json!({ "path": "b.rs" }));
        let seen = watcher.join().unwrap();
        assert_eq!(seen.iter().map(|e| e["fields"]["path"].clone()).collect::<Vec<_>>(), [json!("a.rs"), json!("b.rs")]);

        // A second copy of the app does not take the socket over.
        let mut again = Control::with_shape(Commands::<Msg>::new("neo-ipc-test", &prefix), Default::default());
        again.start_with(Arc::new(|_| true), true);
        assert_eq!(ask(&prefix, &json!({ "run": format!("{prefix}.open"), "args": ["c.rs"] })), Ok(json!(true)));
        assert_eq!(from_net.recv().unwrap(), Msg::Open("c.rs".into()));
        assert!(ask("nothing-listens-here", &json!({ "hello": true })).unwrap_err().contains("is not running"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
