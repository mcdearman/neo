//! The line to the compositor: a Unix socket, its path in `$NEO_SOCKET`,
//! with a JSON object to a line each way.
//!
//!     -> {"watch":"desktop"}
//!     <- {"event":"desktop","version":1,"mode":"floating","layout":"master-stack",
//!         "overview":false,"focused":3,"windows":[{"id":3,"app":"org.neo.Files",
//!         "title":"Files","aside":false,"output":"DP-1","urgent":false}]}
//!     -> {"run":"desktop.mode","args":["tiling"],"id":7}
//!     <- {"id":7,"ok":true}   or   {"id":7,"error":"..."}
//!
//! The state comes at once and again whenever it changes. The compositor
//! is the one that keeps the mode and layout in `neo.toml`; the bar only
//! asks for them.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use neo_desktop::tiling::{Layout, Mode};
use serde_json::{Value, json};

/// A window, as far as the bar cares for one.
#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub id: u64,
    pub app: String,
    pub title: String,
}

/// How the desktop stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// `None` is a mode this bar has not heard of.
    pub mode: Option<Mode>,
    pub layout: Option<Layout>,
    pub overview: bool,
    pub focused: Option<u64>,
    pub windows: Vec<Win>,
}

impl State {
    pub fn front(&self) -> Option<&Win> {
        self.windows.iter().find(|w| Some(w.id) == self.focused)
    }
}

/// Word from the compositor.
#[cfg_attr(not(unix), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    State(State),
    /// It would not do what was asked, and why.
    Refused(String),
    /// The line has dropped. It is taken up again when the compositor is back.
    Gone,
}

/// Reads a line. Answers that say all went well, and events this bar does
/// not know, are nothing to hear of.
#[cfg_attr(not(unix), allow(dead_code))]
pub fn parse(line: &str) -> Option<Heard> {
    let v: Value = serde_json::from_str(line).ok()?;
    if let Some(error) = v["error"].as_str() {
        return Some(Heard::Refused(error.to_owned()));
    }
    if v["event"] != "desktop" {
        return None;
    }
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    Some(Heard::State(State {
        mode: v["mode"].as_str().and_then(Mode::from_id),
        layout: v["layout"].as_str().and_then(|id| Layout::ALL.into_iter().find(|l| l.id() == id)),
        overview: v["overview"].as_bool().unwrap_or(false),
        focused: v["focused"].as_u64(),
        windows: v["windows"].as_array().into_iter().flatten().filter_map(|w| Some(Win { id: w["id"].as_u64()?, app: text(&w["app"]), title: text(&w["title"]) })).collect(),
    }))
}

/// A command as it goes to the compositor, without the end of the line.
pub fn request(command: &str, args: &[Value], id: u64) -> String {
    json!({ "run": command, "args": args, "id": id }).to_string()
}

#[cfg(unix)]
type Line = std::os::unix::net::UnixStream;

/// The bar's end of the line. Clones speak on the same one.
#[derive(Clone, Default)]
pub struct Desk {
    #[cfg(unix)]
    line: Arc<std::sync::Mutex<Option<Line>>>,
    asked: Arc<AtomicU64>,
    /// What has been asked, for tests, which have no compositor.
    #[cfg(test)]
    pub sent: Arc<std::sync::Mutex<Vec<(String, Vec<Value>)>>>,
}

impl Desk {
    /// Asks the compositor to do something. Whether it would is heard later.
    pub fn run(&self, command: &str, args: &[Value]) {
        let line = request(command, args, self.asked.fetch_add(1, Ordering::Relaxed) + 1);
        #[cfg(test)]
        self.sent.lock().unwrap().push((command.to_owned(), args.to_vec()));
        self.write(&line);
    }

    #[cfg(unix)]
    fn write(&self, text: &str) {
        use std::io::Write;
        if let Ok(mut line) = self.line.lock()
            && let Some(to) = line.as_mut()
        {
            // A line that has dropped is found out by the thread that reads it.
            let _ = to.write_all(format!("{text}\n").as_bytes());
        }
    }

    #[cfg(not(unix))]
    fn write(&self, _text: &str) {}

    /// Follows the compositor listening at `path`, for as long as `heard`
    /// wants to hear: true to go on. Comes back to one that went away.
    #[cfg(unix)]
    pub fn follow(&self, path: &std::path::Path, heard: impl Fn(Heard) -> bool) {
        use std::io::{BufRead, BufReader};
        loop {
            if let Ok(stream) = Line::connect(path)
                && let Ok(reading) = stream.try_clone()
            {
                // A compositor that does not read must not hold the bar up.
                let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(1)));
                *self.line.lock().expect("no one panics with it") = Some(stream);
                self.write(&json!({ "watch": "desktop" }).to_string());
                for line in BufReader::new(reading).lines().map_while(Result::ok) {
                    if let Some(word) = parse(&line)
                        && !heard(word)
                    {
                        return;
                    }
                }
                *self.line.lock().expect("no one panics with it") = None;
                if !heard(Heard::Gone) {
                    return;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = r#"{"event":"desktop","version":1,"mode":"scratchpad","layout":"grid","overview":true,"focused":3,"windows":[{"id":3,"app":"org.neo.Files","title":"Files","aside":false,"output":"DP-1","urgent":false},{"title":"no id"}]}"#;

    #[test]
    fn the_desktop_is_read_and_what_is_not_known_is_let_be() {
        let Some(Heard::State(s)) = parse(STATE) else { panic!("a state") };
        assert_eq!((s.mode, s.layout, s.overview), (Some(Mode::Scratchpad), Some(Layout::Grid), true));
        assert_eq!(s.windows.len(), 1);
        assert_eq!(s.front().map(|w| (w.app.as_str(), w.title.as_str())), Some(("org.neo.Files", "Files")));
        assert_eq!(parse(r#"{"event":"desktop","mode":"sideways","focused":null}"#), Some(Heard::State(State::default())));
        assert_eq!(parse(r#"{"id":7,"error":"no such window"}"#), Some(Heard::Refused("no such window".into())));
        for quiet in [r#"{"id":7,"ok":true}"#, r#"{"event":"weather"}"#, "not json", ""] {
            assert_eq!(parse(quiet), None, "{quiet}");
        }
        assert_eq!(serde_json::from_str::<Value>(&request("desktop.mode", &[json!("tiling")], 7)).unwrap(), json!({"run": "desktop.mode", "args": ["tiling"], "id": 7}));
    }

    #[cfg(unix)]
    #[test]
    fn the_line_is_taken_up_again_when_the_compositor_comes_back() {
        use std::io::{BufRead, BufReader, Write};
        let path = std::env::temp_dir().join(format!("neo-bar-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let desk = Desk::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let (ours, at) = (desk.clone(), path.clone());
        std::thread::spawn(move || ours.follow(&at, |h| tx.send(h).is_ok()));
        for _ in 0..2 {
            let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
            let (mut to, _) = listener.accept().unwrap();
            let mut from = BufReader::new(to.try_clone().unwrap()).lines();
            assert_eq!(from.next().unwrap().unwrap(), r#"{"watch":"desktop"}"#);
            writeln!(to, "{STATE}").unwrap();
            assert!(matches!(rx.recv().unwrap(), Heard::State(_)));
            desk.run("desktop.overview", &[json!("toggle")]);
            assert!(from.next().unwrap().unwrap().contains(r#""run":"desktop.overview""#));
            drop((to, from, listener));
            std::fs::remove_file(&path).unwrap();
            assert_eq!(rx.recv().unwrap(), Heard::Gone);
        }
    }
}
