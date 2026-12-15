//! Notifications from apps that are not Neo's: the freedesktop.org
//! notification service, `org.freedesktop.Notifications` on the session
//! bus, which browsers, chat apps and `notify-send` send to.
//!
//! NeoShell takes the name only if no one has it: on GNOME or KDE their
//! own shell shows notifications, and NeoShell leaves them to it. On Neo's
//! desktop no one else is there to.
//!
//! What is understood: the summary and body (its markup taken out), a
//! picture from `image-data`, `image-path`, or the app's icon (a file, or
//! a name in the icon theme), actions (the default one by clicking the card, two others as
//! buttons), how long to stay (`expire_timeout`, and `urgency` 2 to stay
//! until put away), replacing one shown before, and closing one. Back go
//! `NotificationClosed` and `ActionInvoked`.

use std::path::PathBuf;
use std::time::Duration;

use neo_desktop::notify::Notification;

use crate::Pixels;

/// Why a notification went, in the numbers the specification gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closed {
    Expired = 1,
    Dismissed = 2,
    /// The app asked for it to go.
    Asked = 3,
}

/// What NeoShell tells the app that sent a notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Back {
    Closed(u32, Closed),
    /// An action was chosen: its key, `default` for the card itself.
    Action(u32, String),
}

/// A notification from the bus.
#[derive(Clone, Debug)]
pub struct Incoming {
    /// The number it goes by on the bus, which a later one may replace.
    pub id: u32,
    pub note: Notification,
    pub pixels: Option<Pixels>,
    /// Its actions besides the default one: each a key and what to show.
    pub actions: Vec<(String, String)>,
    /// Whether clicking the card is an action.
    pub default_action: bool,
    /// How long it stays: `None` for as long as Settings says, `Some(None)`
    /// until it is put away.
    pub lasts: Option<Option<Duration>>,
}

/// Word from the bus for NeoShell.
#[derive(Clone, Debug)]
pub enum Heard {
    Notify(Incoming),
    /// The app asks for this one to go.
    Close(u32),
}

/// Takes the markup out of a body: the tags `<b>`, `<i>`, `<u>`, `<a>` and
/// `<img>` that the specification allows, and the entities for `<`, `>`,
/// `&`, `"` and `'`. An `<img>`'s words stay, from its `alt`.
pub fn plain(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find(['<', '&']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with('<') {
            let Some(end) = rest.find('>') else { break };
            let tag = &rest[1..end];
            if tag.starts_with("img")
                && let Some(alt) = tag.split("alt=\"").nth(1).and_then(|a| a.split('"').next())
            {
                out.push_str(alt);
            }
            rest = &rest[end + 1..];
        } else {
            let entity = rest.find(';').filter(|e| *e <= 6).map(|e| &rest[..=e]);
            let said = match entity {
                Some("&lt;") => "<",
                Some("&gt;") => ">",
                Some("&amp;") => "&",
                Some("&quot;") => "\"",
                Some("&apos;") => "'",
                _ => {
                    out.push('&');
                    rest = &rest[1..];
                    continue;
                }
            };
            out.push_str(said);
            rest = &rest[entity.map_or(1, str::len)..];
        }
    }
    out.push_str(rest);
    out
}

/// A picture sent in a notification's hints: width, height, the bytes
/// from one row to the next, whether there is alpha, bits to a sample,
/// samples to a pixel, and the bytes. As RGBA.
pub fn pixels(width: i32, height: i32, stride: i32, alpha: bool, bits: i32, channels: i32, data: &[u8]) -> Option<Pixels> {
    let (w, h, stride) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?, usize::try_from(stride).ok()?);
    let channels = usize::try_from(channels).ok()?;
    if bits != 8 || w == 0 || h == 0 || channels != if alpha { 4 } else { 3 } || stride < w * channels || data.len() < stride * (h - 1) + w * channels {
        return None;
    }
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for px in data[y * stride..y * stride + w * channels].chunks_exact(channels) {
            out.extend_from_slice(&[px[0], px[1], px[2], if alpha { px[3] } else { 255 }]);
        }
    }
    Some((width as u32, height as u32, out))
}

/// A file named by an app as its icon or picture: a path, or a `file://`
/// address. An icon's name is not one.
pub fn file(named: &str) -> Option<PathBuf> {
    let path = named.strip_prefix("file://").map(percent_decoded).unwrap_or_else(|| named.to_owned());
    path.starts_with('/').then(|| PathBuf::from(path))
}

fn percent_decoded(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(hi), Some(lo)) = (bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex))
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The actions, given as key and label one after another, without the default one.
pub fn actions(flat: &[String]) -> (Vec<(String, String)>, bool) {
    let mut default = false;
    let mut out = vec![];
    for pair in flat.chunks_exact(2) {
        if pair[0] == "default" {
            default = true;
        } else if !pair[1].is_empty() {
            out.push((pair[0].clone(), pair[1].clone()));
        }
    }
    (out, default)
}

/// How long one stays, from `expire_timeout` in milliseconds and its urgency.
pub fn lasts(expire_timeout: i32, critical: bool) -> Option<Option<Duration>> {
    match expire_timeout {
        _ if critical => Some(None),
        0 => Some(None),
        t if t > 0 => Some(Some(Duration::from_millis(t as u64))),
        _ => None,
    }
}

/// The name on the bus, and where the service is.
const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

#[cfg(all(unix, not(target_os = "macos")))]
pub use bus::serve;

#[cfg(all(unix, not(target_os = "macos")))]
mod bus {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::mpsc::Receiver;

    use zbus::blocking::Connection;
    use zbus::fdo::{RequestNameFlags, RequestNameReply};
    use zbus::zvariant::{OwnedValue, Value};

    use super::*;

    struct Server {
        next: Mutex<u32>,
        heard: Box<dyn Fn(Heard) -> bool + Send + Sync>,
    }

    /// A picture in the hints, read whatever it was sent as.
    fn hinted_pixels(hints: &HashMap<String, OwnedValue>) -> Option<Pixels> {
        let v = ["image-data", "image_data", "icon_data"].iter().find_map(|k| hints.get(*k))?;
        let Value::Structure(s) = &**v else { return None };
        let f = s.fields();
        let int = |i: usize| match f.get(i) {
            Some(Value::I32(n)) => Some(*n),
            _ => None,
        };
        let alpha = matches!(f.get(3), Some(Value::Bool(true)));
        let Some(Value::Array(data)) = f.get(6) else { return None };
        let data: Vec<u8> = data.iter().filter_map(|b| if let Value::U8(b) = b { Some(*b) } else { None }).collect();
        pixels(int(0)?, int(1)?, int(2)?, alpha, int(4)?, int(5)?, &data)
    }

    /// An icon named from the icon theme, as it is drawn on a card.
    fn themed(name: &str) -> Option<Pixels> {
        use neo_desktop::icons::theme::{Themes, pixels};
        const SIDE: u32 = 104;
        static THEMES: std::sync::OnceLock<Themes> = std::sync::OnceLock::new();
        let found = THEMES.get_or_init(Themes::current).find(name, SIDE)?;
        pixels(&found, SIDE).map(|rgba| (SIDE, SIDE, rgba))
    }

    fn hinted_text(hints: &HashMap<String, OwnedValue>, keys: &[&str]) -> Option<String> {
        keys.iter().find_map(|k| match hints.get(*k).map(|v| &**v) {
            Some(Value::Str(s)) => Some(s.to_string()),
            _ => None,
        })
    }

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Server {
        #[allow(clippy::too_many_arguments)]
        fn notify(&self, app_name: String, replaces_id: u32, app_icon: String, summary: String, body: String, actions: Vec<String>, hints: HashMap<String, OwnedValue>, expire_timeout: i32) -> u32 {
            let id = if replaces_id != 0 {
                replaces_id
            } else {
                let mut next = self.next.lock().expect("no one panics with it");
                *next = next.checked_add(1).unwrap_or(1);
                *next
            };
            let critical = matches!(hints.get("urgency").map(|v| &**v), Some(Value::U8(2)));
            let named = hinted_text(&hints, &["image-path", "image_path"]).or_else(|| Some(app_icon).filter(|i| !i.is_empty()));
            // Its pixels come with it, or are read from the file it names, or are its icon in the theme.
            let pixels = hinted_pixels(&hints).map(crate::shrunk).or_else(|| match named.as_deref().map(|n| (n, file(n))) {
                Some((_, Some(path))) => crate::thumbnail(&path),
                Some((name, None)) => themed(name),
                None => None,
            });
            let (actions, default_action) = super::actions(&actions);
            // With no summary, the app's name says who it is from.
            let title = if summary.trim().is_empty() { app_name } else { summary };
            let note = Notification::new(title, plain(&body));
            (self.heard)(Heard::Notify(Incoming { id, note, pixels, actions, default_action, lasts: lasts(expire_timeout, critical) }));
            id
        }

        fn close_notification(&self, id: u32) {
            (self.heard)(Heard::Close(id));
        }

        fn get_capabilities(&self) -> Vec<&'static str> {
            vec!["actions", "body", "body-markup", "persistence"]
        }

        fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
            ("NeoShell", "Neo", env!("CARGO_PKG_VERSION"), "1.2")
        }
    }

    /// Serves notifications for as long as `heard` wants to hear of them,
    /// and tells the apps what became of them, as `back` says. Returns at
    /// once if there is no session bus, or someone else serves them.
    pub fn serve(heard: impl Fn(Heard) -> bool + Send + Sync + 'static, back: Receiver<Back>) -> Result<(), String> {
        serve_on(Connection::session().map_err(|e| e.to_string())?, heard, back)
    }

    pub(super) fn serve_on(bus: Connection, heard: impl Fn(Heard) -> bool + Send + Sync + 'static, back: Receiver<Back>) -> Result<(), String> {
        let server = Server { next: Mutex::new(0), heard: Box::new(heard) };
        bus.object_server().at(PATH, server).map_err(|e| e.to_string())?;
        // Never taking the name from a desktop that has it, nor waiting for it.
        match bus.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into()).map_err(|e| e.to_string())? {
            RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner => {}
            _ => return Err("another program is showing them".into()),
        }
        for word in back {
            let _ = match word {
                Back::Closed(id, why) => bus.emit_signal(None::<&str>, PATH, NAME, "NotificationClosed", &(id, why as u32)),
                Back::Action(id, key) => bus.emit_signal(None::<&str>, PATH, NAME, "ActionInvoked", &(id, key.as_str())),
            };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_taken_out() {
        assert_eq!(plain("<b>Ann</b> said: 1 &lt; 2 &amp;&amp; <a href=\"x\">this</a>"), "Ann said: 1 < 2 && this");
        assert_eq!(plain("a <img src=\"x.png\" alt=\"smile\"/> b"), "a smile b");
        assert_eq!(plain("Tom & Jerry; fish &chips"), "Tom & Jerry; fish &chips");
        assert_eq!(plain("2 <3 unclosed"), "2 <3 unclosed", "a < that opens no tag is kept");
    }

    #[test]
    fn pictures_are_read_with_and_without_alpha() {
        // Two pixels a row, padded to 8 bytes a row; RGB.
        let rgb = [1, 2, 3, 4, 5, 6, 0, 0, 7, 8, 9, 10, 11, 12];
        assert_eq!(pixels(2, 2, 8, false, 8, 3, &rgb), Some((2, 2, vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255])));
        assert_eq!(pixels(1, 1, 4, true, 8, 4, &[9, 8, 7, 6]), Some((1, 1, vec![9, 8, 7, 6])));
        assert_eq!(pixels(2, 2, 8, false, 8, 3, &rgb[..10]), None, "too few bytes");
        assert_eq!(pixels(1, 1, 4, true, 16, 4, &[0; 8]), None, "16 bits a sample");
    }

    #[test]
    fn files_actions_and_how_long_are_read() {
        assert_eq!(file("file:///home/a/My%20Pic.png"), Some(PathBuf::from("/home/a/My Pic.png")));
        assert_eq!(file("/tmp/x.png"), Some(PathBuf::from("/tmp/x.png")));
        assert_eq!(file("mail-unread"), None);
        let flat: Vec<String> = ["default", "Open", "reply", "Reply", "mute", "Mute", "odd"].map(String::from).into();
        assert_eq!(actions(&flat), (vec![("reply".into(), "Reply".into()), ("mute".into(), "Mute".into())], true));
        assert_eq!(lasts(-1, false), None);
        assert_eq!(lasts(0, false), Some(None));
        assert_eq!(lasts(2500, false), Some(Some(Duration::from_millis(2500))));
        assert_eq!(lasts(2500, true), Some(None));
    }

    /// Against a bus of its own, as `notify-send` and a browser would send.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn an_app_on_the_bus_is_heard_and_told_what_became_of_its_notification() {
        use std::collections::HashMap;
        use std::io::BufRead;
        use std::sync::mpsc::channel;
        use zbus::blocking::{Connection, Proxy, connection::Builder};
        use zbus::zvariant::Value;

        let Ok(mut daemon) = std::process::Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1"]).stdout(std::process::Stdio::piped()).spawn() else {
            eprintln!("no dbus-daemon here to try it with");
            return;
        };
        let mut address = String::new();
        std::io::BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
        let connect = || -> Connection { Builder::address(address.trim()).unwrap().build().unwrap() };

        let (heard_tx, heard) = channel();
        let (back, back_rx) = channel();
        let ours = connect();
        std::thread::spawn(move || bus::serve_on(ours, move |h| heard_tx.send(h).is_ok(), back_rx));

        let app = connect();
        let proxy = (0..100)
            .find_map(|_| {
                let owned = zbus::blocking::fdo::DBusProxy::new(&app).unwrap().name_has_owner(NAME.try_into().unwrap()).unwrap();
                if !owned {
                    std::thread::sleep(Duration::from_millis(20));
                }
                owned.then(|| Proxy::new(&app, NAME, PATH, NAME).unwrap())
            })
            .expect("NeoShell took the name");
        let mut closed = proxy.receive_signal("NotificationClosed").unwrap();

        let picture = Value::from((1i32, 1i32, 4i32, true, 8i32, 4i32, vec![1u8, 2, 3, 4]));
        let hints: HashMap<&str, Value> = HashMap::from([("image-data", picture), ("urgency", Value::U8(2))]);
        let actions = vec!["default", "Open", "reply", "Reply"];
        let id: u32 = proxy.call("Notify", &("Chat", 0u32, "", "Ann", "<b>Lunch?</b>", actions, hints, -1i32)).unwrap();
        let Heard::Notify(got) = heard.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!("a notification") };
        assert_eq!((got.id, got.note.title.as_str(), got.note.body.as_str()), (id, "Ann", "Lunch?"));
        assert_eq!((got.actions, got.default_action, got.lasts), (vec![("reply".to_owned(), "Reply".to_owned())], true, Some(None)));
        assert_eq!(got.pixels.map(|(w, h, _)| (w, h)), Some((1, 1)));

        // Replacing it keeps its number; closing it is passed on.
        let again: u32 = proxy.call("Notify", &("Chat", id, "", "", "", Vec::<&str>::new(), HashMap::<&str, Value>::new(), 0i32)).unwrap();
        let Heard::Notify(got) = heard.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!("a notification") };
        assert_eq!((again, got.note.title.as_str()), (id, "Chat"), "with no summary, the app's name");
        let () = proxy.call("CloseNotification", &(id,)).unwrap();
        assert!(matches!(heard.recv_timeout(Duration::from_secs(5)).unwrap(), Heard::Close(i) if i == id));

        back.send(Back::Closed(id, Closed::Asked)).unwrap();
        let signal = closed.next().unwrap();
        assert_eq!(signal.body().deserialize::<(u32, u32)>().unwrap(), (id, 3));

        // A second one stands aside for the one that has the name.
        let (other_tx, _other) = channel();
        assert!(bus::serve_on(connect(), move |h| other_tx.send(h).is_ok(), channel().1).is_err());
        let _ = daemon.kill();
    }
}
