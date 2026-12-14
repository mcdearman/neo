//! NeoBar: the bar along the top of the Neo desktop on Linux.
//!
//! On the left, the overview of every window and the search, and the name
//! of the window in front; in the middle the clock, with a calendar under
//! it; on the right how windows are kept (floating, tiled or on a
//! scratchpad), the connection, the sound, the battery, and the way out.
//!
//!     cargo run -p neo-bar
//!     cargo run -p neo-bar -- --snapshot target/snapshots
//!
//! It is an ordinary window, which Neo's compositor knows by its app ID
//! and keeps at the top of the screen, [`BAR`] tall. To open a panel the
//! bar asks to be taller; the panel hangs from the bar in the room that
//! gives, and what is round it is see-through. See [`desk`] for what the
//! two say to each other.

mod desk;
mod system;

use std::path::PathBuf;
use std::time::Duration;

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime};
use neo::prelude::*;
use neo::{Key, KeyEvent, Proxy, Size};
use neo_desktop::tiling::{Layout, Mode};
use neo_desktop::ui::sheet;
use neo_desktop::Desktop;
use serde_json::json;

use desk::{Desk, Heard, State};
use system::{Link, Reading, Volume};

/// How tall the bar is, which the compositor keeps clear of windows.
const BAR: u32 = 32;
/// How tall it asks to be while a panel is open: room for the tallest, and its shadow.
const OPEN: u32 = 460;
/// The longest title shown, in characters.
const TITLE: usize = 70;

/// What can hang from the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
    Calendar,
    Network,
    Sound,
    Battery,
    Power,
}

/// The ways out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    LogOut,
    Restart,
    ShutDown,
}

impl Leave {
    const ALL: [Leave; 3] = [Leave::LogOut, Leave::Restart, Leave::ShutDown];

    fn words(self) -> (&'static str, &'static str, neo::theme::Icon) {
        match self {
            Leave::LogOut => ("Log Out", "Log out? Apps that are open will close.", icons::LOG_OUT),
            Leave::Restart => ("Restart", "Restart the computer? Apps that are open will close.", icons::ROTATE_CW),
            Leave::ShutDown => ("Shut Down", "Shut the computer down? Apps that are open will close.", icons::POWER),
        }
    }
}

#[derive(Clone, Debug)]
enum Msg {
    /// Word from the compositor, which only Linux has.
    #[cfg_attr(not(unix), allow(dead_code))]
    Desk(Heard),
    Read(Reading),
    Clock(NaiveDateTime),
    Overview,
    Search,
    Mode(Mode),
    NextLayout,
    /// Open this panel, or put it away if it is open.
    Toggle(Panel),
    Close,
    Focus(bool),
    /// Show the month this many after the one showing.
    Month(i32),
    Level(f32),
    /// The slider was let go.
    LevelSet,
    Mute,
    Ask(Leave),
    Leave(Leave),
    /// The system would not restart or shut down.
    Stayed(String),
    OpenSettings,
    Poll,
}

struct Bar {
    desktop: Desktop,
    desk: Desk,
    /// Where the compositor is listening. `None` outside Neo's session.
    socket: Option<PathBuf>,
    /// How the desktop stands, while there is a compositor to say.
    state: Option<State>,
    reading: Reading,
    now: NaiveDateTime,
    open: Option<Panel>,
    /// The bar has had the keyboard since the panel was opened. Losing it
    /// means the user went elsewhere only after that.
    focused: bool,
    /// The first day of the month the calendar shows.
    month: NaiveDate,
    /// The way out being asked about.
    asking: Option<Leave>,
    /// The slider is held: what the system says of the sound waits.
    holding: bool,
    /// What went wrong last, shown until something else is done.
    error: Option<String>,
    proxy: Option<Proxy<Msg>>,
}

fn first_of_month(d: NaiveDate) -> NaiveDate {
    d.with_day(1).expect("every month has a first day")
}

/// Cut to fit, with a sign that it was.
fn shortened(s: &str, most: usize) -> String {
    if s.chars().count() <= most { s.to_owned() } else { s.chars().take(most - 1).chain(['…']).collect() }
}

impl Bar {
    fn new() -> Self {
        let now = Local::now().naive_local();
        Self {
            desktop: Desktop::load(),
            desk: Desk::default(),
            socket: None,
            state: None,
            reading: Reading::default(),
            now,
            open: None,
            focused: false,
            month: first_of_month(now.date()),
            asking: None,
            holding: false,
            error: None,
            proxy: None,
        }
    }

    fn show(&mut self, panel: Panel) {
        if self.open.is_none() {
            self.focused = false;
            self.desk.run("bar.height", &[json!(OPEN)]);
        }
        self.open = Some(panel);
        self.asking = None;
        self.error = None;
        self.month = first_of_month(self.now.date());
    }

    fn close(&mut self) {
        if self.open.take().is_some() {
            self.desk.run("bar.height", &[json!(BAR)]);
        }
        (self.asking, self.focused, self.holding) = (None, false, false);
    }

    /// Does `work` off the window's thread. Tests do none of it.
    fn apart(&self, work: impl FnOnce() + Send + 'static) {
        if !cfg!(test) {
            std::thread::spawn(work);
        }
    }

    fn sound(&mut self, v: Volume) {
        self.reading.volume = Some(v);
        self.apart(move || {
            // If it would not, the next reading puts the slider back.
            let _ = system::set_volume(v);
        });
    }

    /// A button on the bar.
    fn item(&self, content: impl Into<Element<Msg>>, on: bool, m: Msg) -> Element<Msg> {
        Button::new(content).kind(ButtonKind::Ghost).selected(on).padding([8.0, 4.0]).radius(6.0).on_press(m).into()
    }

    fn left(&self) -> Element<Msg> {
        let mut r = row().spacing(2.0).align(Align::Center);
        if let Some(s) = &self.state {
            r = r.push(self.item(icon(icons::LAYOUT_DASHBOARD).size(16.0), s.overview, Msg::Overview)).push(self.item(icon(icons::SEARCH).size(16.0), false, Msg::Search));
            // What went wrong takes the title's place, when no panel is open to say it in.
            if let (Some(e), None) = (&self.error, self.open) {
                r = r.push(Space::new(8.0, 0.0)).push(text(shortened(e, TITLE)).role(TextRole::Caption).tone(Tone::Bad).no_wrap());
            } else if let Some(w) = s.front() {
                r = r.push(Space::new(8.0, 0.0)).push(text(shortened(if w.title.is_empty() { &w.app } else { &w.title }, TITLE)).role(TextRole::Caption).no_wrap());
            }
        }
        r.into()
    }

    fn right(&self) -> Element<Msg> {
        let mut r = row().spacing(2.0).align(Align::Center);
        if let Some(s) = &self.state {
            for (mode, glyph) in [(Mode::Floating, icons::APP_WINDOW), (Mode::Tiling, icons::LAYOUT_PANEL_LEFT), (Mode::Scratchpad, icons::LAYERS)] {
                r = r.push(self.item(icon(glyph).size(16.0), s.mode == Some(mode), Msg::Mode(mode)));
            }
            if let (Some(Mode::Tiling), Some(layout)) = (s.mode, s.layout) {
                // Named, since one tiled layout's picture is much like another's.
                let name = if layout == Layout::MasterStack { "Main + stack" } else { layout.name() };
                r = r.push(self.item(text(name).role(TextRole::Caption), false, Msg::NextLayout));
            }
            r = r.push(Space::new(10.0, 0.0));
        }
        let glyph = match &self.reading.net {
            None => icons::WIFI_OFF,
            Some(n) if n.link == Link::Wired => icons::ETHERNET_PORT,
            Some(n) => match n.signal {
                Some(s) if s < 0.34 => icons::WIFI_LOW,
                Some(s) if s < 0.67 => icons::WIFI_HIGH,
                _ => icons::WIFI,
            },
        };
        r = r.push(self.item(icon(glyph).size(16.0).tone(if self.reading.net.is_some() { Tone::Inherit } else { Tone::Muted }), self.open == Some(Panel::Network), Msg::Toggle(Panel::Network)));
        if let Some(v) = self.reading.volume {
            r = r.push(self.item(icon(Self::speaker(v)).size(16.0), self.open == Some(Panel::Sound), Msg::Toggle(Panel::Sound)));
        }
        if let Some(b) = self.reading.battery {
            let low = b.percent <= 15 && !b.charging;
            let glyph = match b.percent {
                _ if b.charging => icons::BATTERY_CHARGING,
                0..=15 => icons::BATTERY_WARNING,
                16..=40 => icons::BATTERY_LOW,
                41..=80 => icons::BATTERY_MEDIUM,
                _ => icons::BATTERY_FULL,
            };
            let tone = if low { Tone::Bad } else { Tone::Inherit };
            let shown = row().spacing(5.0).align(Align::Center).push(icon(glyph).size(16.0).tone(tone)).push(text(format!("{}%", b.percent)).role(TextRole::Caption).tone(tone));
            r = r.push(self.item(shown, self.open == Some(Panel::Battery), Msg::Toggle(Panel::Battery)));
        }
        r.push(self.item(icon(icons::POWER).size(16.0), self.open == Some(Panel::Power), Msg::Toggle(Panel::Power))).into()
    }

    fn speaker(v: Volume) -> neo::theme::Icon {
        match v.level {
            _ if v.muted => icons::VOLUME_X,
            l if l <= 0.0 => icons::VOLUME,
            l if l < 0.5 => icons::VOLUME_1,
            _ => icons::VOLUME_2,
        }
    }

    fn panel(&self, panel: Panel) -> Element<Msg> {
        let heading = |s: &str| text(s).role(TextRole::Strong);
        let quiet = |s: String| text(s).role(TextRole::Caption).tone(Tone::Muted);
        let settings = || button("Open Settings").on_press(Msg::OpenSettings);
        let mut col = column().spacing(12.0).width(Length::Fill);
        let width = match panel {
            Panel::Calendar => {
                col = col.push(self.calendar());
                300.0
            }
            Panel::Network => {
                let (name, about) = match &self.reading.net {
                    None => ("Not connected".to_owned(), "There is no wired or Wi-Fi connection.".to_owned()),
                    Some(n) => {
                        let kind = if n.link == Link::Wired { "Wired" } else { "Wi-Fi" };
                        (n.name.clone().unwrap_or_else(|| kind.into()), n.signal.map_or_else(|| format!("{kind}, connected"), |s| format!("{kind}, connected, signal {:.0}%", s * 100.0)))
                    }
                };
                col = col.push(heading(&shortened(&name, 40))).push(quiet(about)).push(settings());
                280.0
            }
            Panel::Sound => {
                let v = self.reading.volume.unwrap_or(Volume { level: 0.0, muted: false });
                let said = if v.muted { "Muted".to_owned() } else { format!("{:.0}%", v.level * 100.0) };
                col = col
                    .push(row().align(Align::Center).width(Length::Fill).push(heading("Sound")).push(Space::fill_x()).push(quiet(said)))
                    .push(row().spacing(10.0).align(Align::Center).width(Length::Fill).push(icon_button(Self::speaker(v), 30.0).kind(ButtonKind::Ghost).selected(v.muted).on_press(Msg::Mute)).push(slider(0.0..=1.0, v.level, Msg::Level).step(0.01).on_release(Msg::LevelSet).width(Length::Fill)))
                    .push(settings());
                300.0
            }
            Panel::Battery => {
                let (percent, charging) = self.reading.battery.map_or((0, false), |b| (b.percent, b.charging));
                col = col.push(heading("Battery")).push(quiet(format!("{percent}%, {}", if charging { "charging" } else { "not charging" })));
                220.0
            }
            Panel::Power => {
                col = col.spacing(4.0);
                match self.asking {
                    None => {
                        for way in Leave::ALL {
                            let (name, _, glyph) = way.words();
                            // Only the compositor can end its own session.
                            if way == Leave::LogOut && self.state.is_none() {
                                continue;
                            }
                            col = col.push(Button::new(row().spacing(12.0).align(Align::Center).width(Length::Fill).push(icon(glyph).size(16.0).tone(Tone::Muted)).push(text(name))).kind(ButtonKind::Ghost).width(Length::Fill).align_x(Align::Start).on_press(Msg::Ask(way)));
                        }
                    }
                    Some(way) => {
                        let (name, question, _) = way.words();
                        col = col.spacing(14.0).push(text(question).width(Length::Fill)).push(row().spacing(8.0).width(Length::Fill).push(Space::fill_x()).push(button("Cancel").on_press(Msg::Toggle(Panel::Power))).push(button(name).kind(ButtonKind::Accent).on_press(Msg::Leave(way))));
                    }
                }
                if self.asking.is_some() { 300.0 } else { 220.0 }
            }
        };
        if let Some(e) = &self.error {
            col = col.push(text(e.clone()).role(TextRole::Caption).tone(Tone::Bad).width(Length::Fill));
        }
        sheet(col, width)
    }

    /// A month, its weeks beginning on Monday.
    fn calendar(&self) -> Element<Msg> {
        const CELL: f32 = 260.0 / 7.0;
        let today = self.now.date();
        let turn = |glyph, by| icon_button(glyph, 28.0).kind(ButtonKind::Ghost).on_press(Msg::Month(by));
        let head = row().align(Align::Center).width(Length::Fill).push(text(self.month.format("%B %Y").to_string()).role(TextRole::Strong)).push(Space::fill_x()).push(turn(icons::CHEVRON_LEFT, -1)).push(turn(icons::CHEVRON_RIGHT, 1));
        let cell = |inside: Text| container(inside).width(CELL).height(28.0).center();
        let mut col = column().spacing(2.0).push(head).push(Space::new(0.0, 6.0));
        col = col.push(["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].into_iter().fold(row(), |r, d| r.push(cell(text(d).role(TextRole::Caption).tone(Tone::Faint)))));
        let before = i64::from(self.month.weekday().num_days_from_monday());
        for week in 0..6 {
            let days: Vec<NaiveDate> = (0..7).map(|d| self.month + chrono::Duration::days(week * 7 + d - before)).collect();
            // The last rows may be all of the next month.
            if days[0] > self.month && days[0].month() != self.month.month() {
                break;
            }
            col = col.push(days.into_iter().fold(row(), |r, d| {
                let day = text(d.day().to_string()).role(if d == today { TextRole::Strong } else { TextRole::Caption }).tone(if d.month() != self.month.month() { Tone::Faint } else { Tone::Inherit });
                r.push(if d == today { cell(day).surface(Surface::Pressed).radius(8.0) } else { cell(day) })
            }));
        }
        col.into()
    }
}

impl App for Bar {
    type Message = Msg;

    fn title(&self) -> String {
        "NeoBar".into()
    }

    fn window(&self) -> WindowSettings {
        // The compositor says how wide it is; this is only until it has.
        WindowSettings { size: Size::new(1280.0, BAR as f32), min_size: None, app_id: Some("org.neo.Bar".into()), skip_taskbar: true, ..Default::default() }
    }

    fn window_state(&self) -> WindowState {
        WindowState { visible: true, always_on_top: true, bare: true, size: None, position: None, hidden_from_capture: false, passive: true }
    }

    fn theme(&self, system: Scheme) -> Theme {
        let mut theme = self.desktop.theme(system);
        // Nothing blurs what is behind the bar, so it is solid and can be read.
        theme.glass.enabled = false;
        theme
    }

    fn start(&mut self, proxy: Proxy<Msg>) {
        self.proxy = Some(proxy.clone());
        #[cfg(unix)]
        if let Some(path) = self.socket.clone() {
            let (desk, proxy) = (self.desk.clone(), proxy.clone());
            std::thread::spawn(move || desk.follow(&path, |h| proxy.send(Msg::Desk(h))));
        }
        if cfg!(test) {
            return;
        }
        let clock = proxy.clone();
        std::thread::spawn(move || {
            let mut shown = String::new();
            loop {
                let now = Local::now().naive_local();
                let minute = now.format("%F %H:%M").to_string();
                if minute != shown && !clock.send(Msg::Clock(now)) {
                    return;
                }
                shown = minute;
                // To the turn of the minute, but never long: the clock may
                // be set, or the computer have slept.
                let left = 60 - u64::from(chrono::Timelike::second(&now)).min(59);
                std::thread::sleep(Duration::from_secs(left.min(10)));
            }
        });
        std::thread::spawn(move || {
            let (mut named, mut last) = (None, None);
            loop {
                let reading = system::read(&mut named);
                // Only what is new is worth drawing the bar again for.
                if last.as_ref() != Some(&reading) {
                    if !proxy.send(Msg::Read(reading.clone())) {
                        return;
                    }
                    last = Some(reading);
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }

    fn subscriptions(&self) -> Vec<Subscription<Msg>> {
        vec![Desktop::subscription(Msg::Poll)]
    }

    fn on_window_focus(&self, focused: bool) -> Option<Msg> {
        Some(Msg::Focus(focused))
    }

    fn on_key(&self, k: &KeyEvent) -> Option<Msg> {
        (k.key == Key::Escape && self.open.is_some()).then_some(Msg::Close)
    }

    fn update(&mut self, m: Msg) {
        match m {
            Msg::Desk(Heard::State(s)) => {
                // What went wrong has been seen by the time the user is elsewhere.
                if self.state.as_ref().is_some_and(|was| was.focused != s.focused) {
                    self.error = None;
                }
                self.state = Some(s);
            }
            Msg::Desk(Heard::Refused(e)) => self.error = Some(e),
            Msg::Desk(Heard::Gone) => {
                self.state = None;
                // Whoever comes back keeps the bar at its own height.
                (self.open, self.asking, self.focused, self.holding) = (None, None, false, false);
            }
            Msg::Read(mut r) => {
                if self.holding {
                    r.volume = self.reading.volume;
                }
                self.reading = r;
            }
            Msg::Clock(now) => self.now = now,
            Msg::Overview => {
                self.error = None;
                self.close();
                self.desk.run("desktop.overview", &[json!("toggle")]);
            }
            Msg::Search => {
                self.error = None;
                self.close();
                self.desk.run("desktop.launcher", &[]);
            }
            Msg::Mode(mode) => {
                self.error = None;
                self.desk.run("desktop.mode", &[json!(mode.id())]);
            }
            Msg::NextLayout => self.desk.run("desktop.layout", &[json!("next")]),
            Msg::Toggle(panel) if self.open == Some(panel) && self.asking.is_none() => self.close(),
            Msg::Toggle(panel) => self.show(panel),
            Msg::Close => self.close(),
            Msg::Focus(true) => self.focused = true,
            Msg::Focus(false) => {
                if std::mem::take(&mut self.focused) {
                    self.close();
                }
            }
            Msg::Month(by) => {
                let months = chrono::Months::new(by.unsigned_abs());
                self.month = if by < 0 { self.month.checked_sub_months(months) } else { self.month.checked_add_months(months) }.unwrap_or(self.month);
            }
            Msg::Level(level) => {
                // Moved off nothing, it is meant to be heard.
                self.holding = true;
                self.reading.volume = Some(Volume { level, muted: false });
            }
            Msg::LevelSet => {
                self.holding = false;
                if let Some(v) = self.reading.volume {
                    self.sound(v);
                }
            }
            Msg::Mute => {
                if let Some(v) = self.reading.volume {
                    self.sound(Volume { muted: !v.muted, ..v });
                }
            }
            Msg::Ask(way) => (self.asking, self.error) = (Some(way), None),
            Msg::Leave(Leave::LogOut) => self.desk.run("desktop.logout", &[]),
            Msg::Leave(way) => {
                if let Some(proxy) = self.proxy.clone() {
                    self.apart(move || {
                        if let Err(e) = system::leave(if way == Leave::Restart { "reboot" } else { "poweroff" }) {
                            proxy.send(Msg::Stayed(e));
                        }
                    });
                }
            }
            Msg::Stayed(why) => {
                self.asking = None;
                self.error = Some(why);
            }
            Msg::OpenSettings => {
                self.close();
                if !cfg!(test) && !neo_desktop::fs::open_with("neo-settings", "Settings", &[]) {
                    self.error = Some("Settings is not installed.".into());
                }
            }
            Msg::Poll => {
                self.desktop.poll();
            }
        }
    }

    fn view(&self) -> Element<Msg> {
        let clock = self.item(text(self.now.format("%a %-d %b   %H:%M").to_string()).role(TextRole::Caption).weight(Weight::SEMIBOLD), self.open == Some(Panel::Calendar), Msg::Toggle(Panel::Calendar));
        // The two sides share what the clock leaves equally, so it stays in the middle.
        let bar = row()
            .align(Align::Center)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([6.0, 0.0])
            .push(container(self.left()).width(Length::Fill).align_x(Align::Start))
            .push(clock)
            .push(container(self.right()).width(Length::Fill).align_x(Align::End));
        let bar = container(bar).width(Length::Fill).height(BAR as f32).surface(Surface::Window).radius(0.0);
        let Some(open) = self.open else { return column().width(Length::Fill).height(Length::Fill).push(bar).into() };
        let side = if open == Panel::Calendar { Align::Center } else { Align::End };
        // A press on the see-through part is a press on what is behind: the panel goes.
        let under = mouse_area(container(self.panel(open)).width(Length::Fill).height(Length::Fill).padding([8.0, 6.0]).align_x(side).align_y(Align::Start)).on_press(|| Msg::Close);
        column().width(Length::Fill).height(Length::Fill).push(bar).push(under).into()
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--snapshot") {
        snapshots(PathBuf::from(args.get(i + 1).cloned().unwrap_or_else(|| "target/snapshots".into())));
        return;
    }
    let mut bar = Bar::new();
    bar.socket = std::env::var_os("NEO_SOCKET").filter(|p| !p.is_empty()).map(PathBuf::from);
    if bar.socket.is_none() {
        eprintln!("neo-bar: NEO_SOCKET is not set, so there is no Neo desktop to work; showing the clock and the computer alone");
    }
    if let Err(e) = neo::run(bar) {
        eprintln!("neo-bar: {e}");
        std::process::exit(1);
    }
}

/// A bar with something in all of it, for pictures and tests.
fn sample(scheme: neo_desktop::SchemePref) -> Bar {
    let mut bar = Bar::new();
    bar.desktop.appearance.scheme = scheme;
    bar.now = NaiveDate::from_ymd_opt(2026, 12, 13).and_then(|d| d.and_hms_opt(9, 41, 0)).expect("a real time");
    bar.month = first_of_month(bar.now.date());
    let win = |id, app: &str, title: &str| desk::Win { id, app: app.into(), title: title.into() };
    bar.state = Some(State { mode: Some(Mode::Tiling), layout: Some(Layout::MasterStack), overview: false, focused: Some(2), windows: vec![win(1, "org.neo.Files", "Downloads — Files"), win(2, "org.neo.Code", "main.rs — NeoCode")] });
    bar.reading = Reading {
        net: Some(system::Net { link: Link::Wireless, name: Some("Home".into()), signal: Some(0.8) }),
        battery: Some(system::Battery { percent: 72, charging: false }),
        volume: Some(Volume { level: 0.4, muted: false }),
    };
    bar
}

fn snapshots(dir: PathBuf) {
    use neo::testing::Harness;
    use neo_desktop::SchemePref::{Dark, Light};
    std::fs::create_dir_all(&dir).expect("create snapshot dir");
    for (name, open, scheme) in [("bar", None, Light), ("bar-dark", None, Dark), ("bar-calendar", Some(Panel::Calendar), Light), ("bar-network", Some(Panel::Network), Light), ("bar-sound", Some(Panel::Sound), Dark), ("bar-power", Some(Panel::Power), Dark)] {
        let mut app = sample(scheme);
        app.open = open;
        let mut h = Harness::new(app, Size::new(1280.0, (if open.is_some() { OPEN } else { BAR }) as f32)).expect("GPU");
        let path = dir.join(format!("{name}.png"));
        h.save_png(&path, 1.0).expect("write png");
        println!("wrote {}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neo::testing::Harness;
    use neo::{Modifiers, Point};
    use serde_json::Value;

    fn asked(h: &Harness<Bar>) -> Vec<(String, Vec<Value>)> {
        std::mem::take(&mut h.app().desk.sent.lock().unwrap())
    }

    fn harness(size: u32) -> Harness<Bar> {
        Harness::new(sample(neo_desktop::SchemePref::Light), Size::new(1280.0, size as f32)).expect("a GPU adapter is required for these tests")
    }

    #[test]
    fn the_buttons_ask_the_compositor() {
        let mut h = harness(BAR);
        // The first two from the left, where they are drawn.
        h.click(Point::new(20.0, 16.0));
        h.click(Point::new(54.0, 16.0));
        assert_eq!(asked(&h), [("desktop.overview".to_owned(), vec![json!("toggle")]), ("desktop.launcher".to_owned(), vec![])]);
        h.app_mut().update(Msg::Mode(Mode::Scratchpad));
        h.app_mut().update(Msg::NextLayout);
        assert_eq!(asked(&h), [("desktop.mode".to_owned(), vec![json!("scratchpad")]), ("desktop.layout".to_owned(), vec![json!("next")])]);
        assert_eq!(h.app().state.as_ref().unwrap().mode, Some(Mode::Tiling), "it is as the compositor says, not as was asked");
    }

    #[test]
    fn a_panel_makes_the_bar_taller_and_goes_when_the_user_does() {
        let (tall, short) = (("bar.height".to_owned(), vec![json!(OPEN)]), ("bar.height".to_owned(), vec![json!(BAR)]));
        let mut h = harness(BAR);
        // The clock is in the middle.
        h.click(Point::new(640.0, 16.0));
        assert_eq!((h.app().open, asked(&h)), (Some(Panel::Calendar), vec![tall.clone()]));
        h.resize(Size::new(1280.0, OPEN as f32));
        // From one panel to another it stays as tall as it is.
        h.app_mut().update(Msg::Toggle(Panel::Sound));
        assert_eq!((h.app().open, asked(&h)), (Some(Panel::Sound), vec![]));
        // A press inside stays there; one beside it puts it away.
        h.click(Point::new(1250.0, 60.0));
        assert_eq!(h.app().open, Some(Panel::Sound));
        h.click(Point::new(300.0, 300.0));
        assert_eq!((h.app().open, asked(&h)), (None, vec![short.clone()]));
        // Losing the keyboard puts it away, but not before it has come.
        h.app_mut().update(Msg::Toggle(Panel::Power));
        h.set_window_focused(false);
        assert_eq!(h.app().open, Some(Panel::Power));
        h.set_window_focused(true);
        h.set_window_focused(false);
        assert_eq!((h.app().open, asked(&h)), (None, vec![tall.clone(), short.clone()]));
        // So does Escape.
        h.app_mut().update(Msg::Toggle(Panel::Power));
        h.key(Key::Escape, Modifiers::default());
        assert_eq!((h.app().open, asked(&h)), (None, vec![tall, short]));
    }

    #[test]
    fn leaving_is_asked_about_first() {
        let mut h = harness(OPEN);
        h.app_mut().update(Msg::Toggle(Panel::Power));
        h.app_mut().update(Msg::Ask(Leave::LogOut));
        assert!(!asked(&h).iter().any(|(c, _)| c == "desktop.logout"));
        h.render(1.0);
        // Cancel goes back to the list, which is still open.
        h.app_mut().update(Msg::Toggle(Panel::Power));
        assert_eq!((h.app().open, h.app().asking), (Some(Panel::Power), None));
        h.app_mut().update(Msg::Ask(Leave::LogOut));
        h.app_mut().update(Msg::Leave(Leave::LogOut));
        assert_eq!(asked(&h), [("desktop.logout".to_owned(), vec![])]);
    }

    #[test]
    fn the_sound_held_by_the_user_is_not_pulled_away() {
        let mut bar = sample(neo_desktop::SchemePref::Light);
        bar.update(Msg::Level(0.9));
        bar.update(Msg::Read(Reading { volume: Some(Volume { level: 0.4, muted: true }), ..Reading::default() }));
        assert_eq!(bar.reading.volume, Some(Volume { level: 0.9, muted: false }));
        bar.update(Msg::LevelSet);
        bar.update(Msg::Mute);
        assert_eq!(bar.reading.volume, Some(Volume { level: 0.9, muted: true }));
    }

    #[test]
    fn with_no_compositor_there_is_still_a_clock() {
        let mut h = harness(OPEN);
        h.app_mut().update(Msg::Toggle(Panel::Calendar));
        h.app_mut().update(Msg::Desk(Heard::Gone));
        assert_eq!((h.app().open, h.app().state.is_none()), (None, true));
        h.render(1.0);
        // Every month can be turned to, there and back.
        for by in [1; 14].into_iter().chain([-1; 14]) {
            h.app_mut().update(Msg::Toggle(Panel::Calendar));
            h.app_mut().update(Msg::Month(by));
            h.render(1.0);
            h.app_mut().update(Msg::Close);
        }
        assert_eq!(shortened("ab", 2), "ab");
        assert_eq!(shortened("abc", 2), "a…");
    }
}
