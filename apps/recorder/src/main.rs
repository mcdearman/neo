//! NeoCap: record the screen, one window, or an area you frame.
//!
//!     cargo run -p neo-recorder
//!     cargo run -p neo-recorder -- --mode area --record --for 10
//!     cargo run -p neo-recorder -- --mode window --window Firefox --record
//!     cargo run -p neo-recorder -- --snapshot target/snapshots
//!
//! `--mode screen|window|area` picks what to record. A window is chosen
//! with `--window-id N` (its number), `--pid N` (a process's largest
//! window), `--app NAME` (the app of exactly that name) or `--window TEXT`
//! (the app called TEXT, else the first whose app or title has TEXT in
//! it); `--list-windows` prints the windows there are, a line to each:
//! number, process, app and title, with tabs between. `--record` starts
//! straight away, `--screenshot` takes a screenshot instead, `--for SECONDS` stops by itself, `--mic` records the
//! microphone, `--gif` saves a GIF instead of a movie, and `--include-bar`
//! lets the recording bar appear in the recording. `--hidden` starts in the
//! tray without showing anything, which is how it starts at login.
//!
//! For scripts: `--screenshot` with `--hidden`, or with `--out FILE`, takes
//! the picture and ends, showing nothing. The file's name is printed; it
//! ends with 0 if the picture was taken, 2 if there was no such window,
//! and 1 if it could not be taken. A window is taken whole even when
//! other windows are over it. The clipboard is left alone.
//!
//! The Recorder keeps an icon in the menu bar or system tray, and by default
//! the installed app starts at login so the shortcut is always ready. A
//! build run from Cargo's `target` folder does not add itself to startup
//! unless you turn that on. `--dir FOLDER` saves
//! somewhere other than the Movies or Videos folder.
//!
//! Command+Shift+S (Ctrl+Shift+S elsewhere) brings up the same frame to take
//! a screenshot instead: a PNG of the screen, a window or the framed area,
//! saved and also copied to the clipboard, ready to paste.
//!
//! NeoCap shows itself as a pane that slides in from the left of the screen
//! the pointer is on, over everything else, which is dimmed: what records at
//! the top, the recordings below, and a player beside it for watching one
//! (see `pane`). It goes when clicked away from. Command+Shift+R on macOS,
//! Ctrl+Shift+R elsewhere, brings it out from anywhere, set to record the
//! whole screen, puts it away again, and stops a recording.
//!
//! With background recording on, Command+Option+S (Ctrl+Alt+S) saves the
//! last few minutes from anywhere, without showing anything but a
//! notification. All three shortcuts can be changed in the pane's Settings.
//!
//! While recording, the window shrinks to a small bar with the time, Pause
//! and Stop, kept out of the recording where the system allows. In Area mode
//! the window becomes a hollow frame: drag and resize it over what you want,
//! then press Record.

// Release builds on Windows open no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod capture;
mod hotkeys;
mod identify;
mod library;
mod pane;
mod sound;
mod media;
mod tray;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use global_hotkey::hotkey::{Code, HotKey};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use neo::prelude::*;
use neo::{Color, Cx, CursorIcon, DrawCx, Event, EventCx, Key, KeyEvent, Limits, Point, PointerButton, Proxy, Rect, ResizeEdge, Size, Status, TextLayout, TextStyle, Widget, WindowGeometry, WindowRequest, WindowState};
use neo_desktop::capture_keys::{self, Action, Combo};
use neo_desktop::fs::user_dir;
use neo_desktop::Desktop;

use capture::{Options, Saved, Session, Target, WindowInfo};
use pane::Watching;
use tray::{Tray, TrayAction, TrayState};

/// Where the NeoCap that is running notes the port it hears on, and what
/// asks it to show its window.
fn inbox_file() -> PathBuf {
    neo_desktop::config_dir().join("neo-cap.port")
}
const SHOW: &str = "\u{1}show";

/// The window's size before it knows the screen's.
const POPUP: Size = Size { w: 460.0, h: 700.0 };
/// How long the pane takes to slide in or out.
const SLIDE: Duration = Duration::from_millis(200);
/// How long the pane is held off the screen first, while its window is put
/// up: on Windows a window is some 150 ms from being asked for to being
/// seen, and without this the slide is half over by then.
const HOLD: Duration = Duration::from_millis(if cfg!(windows) { 120 } else { 0 });
/// The bar shown while recording.
const BAR: Size = Size { w: 300.0, h: 60.0 };
const FRAME: Size = Size { w: 760.0, h: 520.0 };
/// Thickness of the frame's outline, which is left out of the recording.
const BORDER: f32 = 3.0;
/// Size of the drag handles on the outline, and how close counts as a grab.
const HANDLE: f32 = 10.0;
const GRAB: f32 = 16.0;
/// Below this width the frame's controls shrink to icons.
const NARROW: f32 = 640.0;
/// What the pane is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Main,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Screen,
    Window,
    Area,
}

const MODES: [Mode; 3] = [Mode::Screen, Mode::Window, Mode::Area];

/// What Enter and the main button do: the last thing the user reached for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Intent {
    Record,
    Screenshot,
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Idle,
    /// The window has been told to hide; capture starts once it is gone.
    Starting(Target),
    /// The window has been told to hide; the screenshot is taken once it is gone.
    Shooting(Target),
    /// The user is dragging out an area: on NeoCap's own dimmed overlay,
    /// or with the system's crosshair where that is used instead.
    Picking,
    /// A screenshot was just taken: the screen flashes, so it feels taken.
    Flash(Saved),
    Recording,
    Saving,
    Done(Saved),
    Failed(String),
}

struct Recorder {
    desktop: Desktop,
    mode: Mode,
    intent: Intent,
    phase: Phase,
    /// Whether the window is wanted on screen when nothing is being recorded.
    shown: bool,
    windows: Vec<WindowInfo>,
    /// The icons of the apps whose windows are listed, by process, each
    /// read the first time it is shown. None for one that has none.
    window_icons: std::cell::RefCell<std::collections::HashMap<u32, Option<neo::Image>>>,
    selected: Option<u64>,
    show_clicks: bool,
    microphone: bool,
    /// Save a GIF instead of a movie.
    gif: bool,
    /// The window's content area on the screen, for Area mode.
    frame: Rect,
    screen: Rect,
    scale: f32,
    /// Where the window was when recording began, to put it back afterwards.
    home: Option<Point>,
    /// What is being recorded, to keep the recording bar clear of it.
    subject: Option<Rect>,
    session: Option<Session>,
    permitted: bool,
    proxy: Option<Proxy<Msg>>,
    /// Kept alive so the shortcut stays registered.
    hotkeys: Option<GlobalHotKeyManager>,
    hotkey_error: Option<String>,
    /// The shortcuts, in the order of [`Action::ALL`]; `None` if turned off.
    keys: [Option<Combo>; 3],
    /// Those the system has bound.
    bound: Vec<(Action, HotKey)>,
    /// Those another program has.
    taken: Vec<Action>,
    /// Whether the pane was up when last looked: see [`Recorder::settle`].
    up: bool,
    /// When the pane began to slide in, and to slide out, while it is.
    opened: Option<Instant>,
    leaving: Option<Instant>,
    /// The display the pane comes out on, in physical pixels.
    place: Option<Rect>,
    /// The window has the keyboard.
    has_focus: bool,
    /// Until when losing the keyboard does not put the pane away: other
    /// copies of NeoCap are showing the displays their numbers.
    quiet_until: Option<Instant>,
    /// Where the area frame was put when it last came up.
    framed_at: Option<Point>,
    page: Page,
    /// The shortcut being chosen, and why what was pressed would not do.
    rebinding: Option<Action>,
    key_note: Option<String>,
    /// The recordings listed in the pane, and what has been seen inside
    /// them, each with the size it then was.
    clips: Vec<library::Clip>,
    looks: HashMap<PathBuf, (u64, Option<(neo::Image, f64)>)>,
    /// Those being looked into.
    looking: HashSet<PathBuf>,
    /// The recording in the pane's player.
    watching: Option<Watching>,
    volume: f32,
    muted: bool,
    tray: Option<Tray>,
    tray_state: TrayState,
    /// Start at login. Saved in `recorder.conf`.
    autostart: bool,
    autostart_error: Option<String>,
    /// The screen recorded in the background, its last minutes kept; how
    /// many minutes are asked for (none if 0); and why it is not going,
    /// or what became of the last saving, to say under the option.
    replay: Option<capture::Replay>,
    replay_minutes: u32,
    replay_note: Option<String>,
    /// Which display the background recording is of: one of them by its
    /// number counted from 1, every one of them if -1, and if 0, never
    /// chosen, the one NeoCap is on. And the displays there are.
    replay_on: i32,
    displays: Vec<(u32, (i32, i32, i32, i32))>,
    /// Record what the computer is playing.
    system_sound: bool,
    /// The sounds the background recording keeps, chosen apart from a
    /// recording's: a game's sound, say, always, and the microphone never.
    replay_system_sound: bool,
    replay_microphone: bool,
    /// A problem to report once the recording made so far has been saved.
    status_after_stop: Option<String>,
    /// Off for screenshots and tests, which must not grab a system-wide shortcut.
    register_hotkey: bool,
    /// Start recording as soon as the window is up (`--record`).
    auto_record: bool,
    /// Take a screenshot as soon as the window is up (`--screenshot`).
    auto_shot: bool,
    /// A screenshot has been asked for and has not come back yet.
    shot_in_flight: bool,
    /// The drag-to-select in progress, to take down if the user asks for
    /// NeoCap's window instead.
    picker: Option<capture::Picker>,
    /// Whether NeoCap draws the selection itself: the screen dimmed, and
    /// the area dragged out left clear. Otherwise the system's does.
    own_overlay: bool,
    /// NeoCap's own selection is up.
    overlay: bool,
    /// Where on the screen the overlay really is, once the system has
    /// said. It is asked to cover the screen from its corner, but the
    /// system may put it lower, under the menu bar.
    overlay_at: Option<Point>,
    /// The screen as it stood when a screenshot was asked for, shown in
    /// its place while an area is dragged out, and what the picture is
    /// then cut from: nothing that moves afterwards is in it.
    still: Option<(capture::Still, neo::Image)>,
    /// That picture has been asked for and has not come back yet.
    stilling: bool,
    /// The drag so far, from where it began to where the mouse is, within
    /// the overlay.
    drag: Option<(Point, Point)>,
    /// When the flash after a screenshot began.
    flash_from: Option<Instant>,
    /// When the flash was asked for, and whether its window has since been
    /// put over the whole screen: the fade is not begun before that, or
    /// where a window is slow to come up it is over before it is seen.
    flash_asked: Option<Instant>,
    flash_up: bool,
    /// Kept alive after a screenshot is copied: on Linux the picture stays
    /// on the clipboard only while its owner is running.
    clipboard: Option<arboard::Clipboard>,
    /// Whether the last screenshot reached the clipboard, or why not.
    copied: Option<Result<(), String>>,
    /// Off for screenshots of the app and for tests, which must not replace
    /// what the user has copied.
    copy_shots: bool,
    /// Where recordings are saved (`--dir`); the Movies or Videos folder by default.
    dir: PathBuf,
    /// Where screenshots are saved; the Pictures folder by default.
    shots_dir: PathBuf,
    /// Leave the recording bar visible in recordings and screenshots (`--include-bar`).
    include_bar: bool,
    /// Stop by itself after this long (`--for`).
    stop_after: Option<Duration>,
    quit: bool,
}

#[derive(Clone, Debug)]
enum Msg {
    Mode(Mode),
    Select(u64),
    Refresh,
    ShowClicks(bool),
    Microphone(bool),
    Gif(bool),
    Record,
    Screenshot,
    /// The window is out of the way: take the screenshot.
    Shoot,
    Begin,
    Pause,
    Resume,
    Stop,
    Finished(Result<Saved, String>),
    Hotkey,
    ScreenshotHotkey,
    /// `S` pressed while dragging out a screenshot: show NeoCap's window
    /// for its other choices instead.
    PickMore,
    /// The mouse went down, or moved while down, on NeoCap's own overlay.
    PickDrag(Point, Point),
    /// It was let go.
    PickDrop,
    PickCancel,
    /// The picture of the screen as it stood, taken to choose an area of.
    Still(Result<capture::Still, String>),
    /// The drag-to-select ended: with a picture, an error, or neither.
    Picked(Option<Result<Saved, String>>),
    /// The flash after a screenshot moves on, or is over.
    FlashTick,
    Tray(TrayAction),
    Autostart(bool),
    /// How many minutes to keep ready in the background; none stops it.
    ReplayMinutes(u32),
    /// Which display to keep: its number from 1, or -1 for all of them.
    ReplayOn(i32),
    SystemSound(bool),
    /// Whether the background recording keeps what the computer plays, and the microphone.
    ReplaySystemSound(bool),
    ReplayMicrophone(bool),
    /// Save what the background recording holds.
    SaveReplay,
    ReplaySaved(Result<Saved, String>),
    /// See that the background recording is still going.
    ReplayCheck,
    /// A shortcut was pressed: the system's number for it.
    Pressed(u32),
    /// The pane's page.
    Show(Page),
    /// Begin choosing a shortcut, or leave off.
    Rebind(Option<Action>),
    /// A key pressed while choosing one.
    Captured(KeyEvent),
    ResetKeys,
    /// The pane moves on as it slides.
    PaneTick,
    /// The window gained or lost the keyboard.
    Focus(bool),
    /// The dimmed screen beside the pane was clicked.
    Outside,
    /// Look again at what has been recorded.
    Library,
    /// What was seen inside a recording that was this size.
    Looked(PathBuf, u64, Option<library::Look>),
    /// Play a recording in the pane, and put the player away.
    Watch(PathBuf),
    Unwatch,
    Toggle,
    Seek(f32),
    Skip(f64),
    Volume(f32),
    Mute,
    PlayerTick,
    ShowFile(PathBuf),
    OpenFolder,
    Hide,
    Quit,
    Geometry(WindowGeometry),
    Open,
    Reveal,
    Reset,
    AskPermission,
    Tick,
    Poll,
}

/// The Recorder's own settings: `launch-at-startup` in `apps/neo-recorder.toml`.
mod settings {
    use neo_desktop::config::File;

    const KEY: &[&str] = &["launch-at-startup"];

    /// Whether to start at login, if the user has ever chosen.
    pub fn load() -> Option<bool> {
        // Kept in `recorder.conf` before, which is still read if nothing newer says.
        File::app("neo-recorder").flag(KEY).or_else(|| parse(&std::fs::read_to_string(neo_desktop::config_dir().join("recorder.conf")).ok()?))
    }

    /// Reads the old `recorder.conf`.
    pub fn parse(src: &str) -> Option<bool> {
        src.lines().find_map(|l| l.trim().strip_prefix("launch-at-startup")).and_then(|v| match v.trim_start_matches([' ', '=']).trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        })
    }

    /// How many minutes the background recording keeps; none if never chosen.
    pub fn replay() -> u32 {
        File::app("neo-recorder").number(&["background-recording-minutes"]).map_or(0, |n| n.clamp(0.0, 60.0) as u32)
    }

    /// Which display the background recording is of: see `Recorder::replay_on`.
    pub fn replay_on() -> i32 {
        File::app("neo-recorder").number(&["background-recording-display"]).map_or(0, |n| n.clamp(-1.0, 16.0) as i32)
    }

    pub fn save_replay_on(display: i32) {
        let mut file = File::app("neo-recorder");
        file.set(&["background-recording-display"], display as f64);
        let _ = file.save();
    }

    /// Whether what the computer is playing is recorded.
    pub fn system_sound() -> bool {
        File::app("neo-recorder").flag(&["record-computer-sound"]).unwrap_or(false)
    }

    pub fn save_system_sound(on: bool) {
        let mut file = File::app("neo-recorder");
        file.set(&["record-computer-sound"], on);
        let _ = file.save();
    }

    /// What the background recording keeps of the computer's sound and the
    /// microphone. What the computer plays unless told otherwise, being what
    /// is wanted of a game; the microphone only if asked for.
    pub fn replay_sounds() -> (bool, bool) {
        let file = File::app("neo-recorder");
        (file.flag(&["background-recording-computer-sound"]).unwrap_or(true), file.flag(&["background-recording-microphone"]).unwrap_or(false))
    }

    pub fn save_replay_sounds(computer: bool, microphone: bool) {
        let mut file = File::app("neo-recorder");
        file.set(&["background-recording-computer-sound"], computer);
        file.set(&["background-recording-microphone"], microphone);
        let _ = file.save();
    }

    pub fn save_replay(minutes: u32) {
        let mut file = File::app("neo-recorder");
        file.set(&["background-recording-minutes"], minutes as f64);
        let _ = file.save();
    }

    pub fn save(launch_at_startup: bool) {
        let mut file = File::app("neo-recorder");
        file.set(KEY, launch_at_startup);
        let _ = file.save();
    }

    /// Whether this is an installed copy and not one run from Cargo's build
    /// folder, which should not add itself to startup uninvited.
    pub fn installed() -> bool {
        std::env::current_exe().is_ok_and(|p| !p.components().any(|c| c.as_os_str() == "target"))
    }
}

fn recordings_dir() -> PathBuf {
    if cfg!(target_os = "macos") { neo_desktop::fs::home_dir().join("Movies") } else { user_dir("VIDEOS") }
}

fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

impl Recorder {
    fn new(register_hotkey: bool) -> Self {
        Self {
            desktop: Desktop::load(),
            mode: Mode::Screen,
            intent: Intent::Record,
            phase: Phase::Idle,
            shown: true,
            windows: capture::windows(),
            window_icons: Default::default(),
            selected: None,
            show_clicks: false,
            microphone: false,
            gif: false,
            frame: Rect::ZERO,
            screen: Rect::ZERO,
            scale: 1.0,
            home: None,
            subject: None,
            session: None,
            permitted: capture::permitted(),
            proxy: None,
            hotkeys: None,
            hotkey_error: None,
            keys: Action::ALL.map(|a| Some(a.default_keys())),
            bound: vec![],
            taken: vec![],
            up: false,
            opened: None,
            leaving: None,
            place: None,
            has_focus: false,
            quiet_until: None,
            framed_at: None,
            page: Page::Main,
            rebinding: None,
            key_note: None,
            clips: vec![],
            looks: HashMap::new(),
            looking: HashSet::new(),
            watching: None,
            volume: 1.0,
            muted: false,
            tray: None,
            tray_state: TrayState::default(),
            autostart: false,
            autostart_error: None,
            replay: None,
            replay_minutes: 0,
            replay_note: None,
            replay_on: 0,
            displays: vec![],
            system_sound: false,
            replay_system_sound: false,
            replay_microphone: false,
            status_after_stop: None,
            register_hotkey,
            auto_record: false,
            auto_shot: false,
            shot_in_flight: false,
            picker: None,
            own_overlay: cfg!(any(target_os = "macos", windows)),
            overlay: false,
            overlay_at: None,
            still: None,
            stilling: false,
            drag: None,
            flash_from: None,
            flash_asked: None,
            flash_up: false,
            clipboard: None,
            copied: None,
            copy_shots: register_hotkey,
            dir: recordings_dir(),
            shots_dir: user_dir("PICTURES"),
            include_bar: false,
            stop_after: None,
            quit: false,
        }
    }

    /// The part of the screen inside the frame, in Area mode.
    fn area(&self) -> Rect {
        Rect::new(self.frame.x + BORDER, self.frame.y + BORDER, (self.frame.w - BORDER * 2.0).max(0.0), (self.frame.h - BORDER * 2.0).max(0.0))
    }

    fn target(&self) -> Result<Target, String> {
        match self.mode {
            Mode::Screen => Ok(Target::Screen),
            Mode::Window => self.selected.and_then(|id| self.windows.iter().find(|w| w.id == id)).cloned().map(Target::Window).ok_or_else(|| "Choose a window to record first.".into()),
            Mode::Area => {
                let a = self.area();
                if a.w < 32.0 || a.h < 32.0 { Err("Make the frame a little bigger.".into()) } else { Ok(Target::Area(a)) }
            }
        }
    }

    /// Puts the picture at `path` on the clipboard, ready to paste.
    fn copy_picture(&mut self, path: &std::path::Path) -> Result<(), String> {
        let (width, height, bytes) = capture::read_png(path)?;
        if self.clipboard.is_none() {
            self.clipboard = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
        }
        let clipboard = self.clipboard.as_mut().expect("set above");
        clipboard.set_image(arboard::ImageData { width, height, bytes: bytes.into() }).map_err(|e| e.to_string())
    }

    /// Whether a hidden window can be brought back: by the shortcut or the tray.
    fn can_hide(&self) -> bool {
        self.hotkeys.is_some() || self.tray.is_some()
    }

    /// Adds the tray icon. Called once the event loop is running, which
    /// macOS needs.
    fn add_tray(&mut self) {
        let Some(proxy) = self.proxy.clone() else { return };
        self.tray_state = TrayState { recording: self.busy(), autostart: self.autostart, replay: if self.replay.is_some() { self.replay_minutes } else { 0 } };
        // No tray is not fatal: the window and shortcut still work.
        match Tray::new(self.tray_state, move |action| {
            proxy.send(Msg::Tray(action));
        }) {
            Ok(tray) => self.tray = Some(tray),
            Err(e) => eprintln!("neo-recorder: no tray icon: {e}"),
        }
    }

    /// Makes startup match the setting, and points it at this copy of the app.
    fn apply_autostart(&mut self) {
        let Ok(program) = std::env::current_exe() else { return };
        let entry = neo_desktop::autostart::Entry { id: "org.neo.Recorder", name: "NeoCap", program: &program, args: &["--hidden"] };
        let result = if self.autostart {
            if neo_desktop::autostart::is_enabled(&entry) { Ok(()) } else { neo_desktop::autostart::enable(&entry) }
        } else {
            neo_desktop::autostart::disable(&entry)
        };
        self.autostart_error = result.err().map(|e| format!("Could not change the startup setting: {e}"));
    }

    /// Where the recording bar goes: just below what is being recorded, or
    /// above it, so the bar is out of the picture even where the system
    /// cannot hide it. Full-screen recordings put it at the bottom centre.
    fn bar_origin(&self) -> Point {
        let s = self.screen;
        let gap = 10.0;
        let (cx, y) = match self.subject {
            Some(r) if r.bottom() + gap + BAR.h <= s.bottom() => (r.center().x, r.bottom() + gap),
            Some(r) if r.y - gap - BAR.h >= s.y => (r.center().x, r.y - gap - BAR.h),
            Some(r) => (r.center().x, r.bottom() - gap - BAR.h),
            None => (s.center().x, s.bottom() - BAR.h - 96.0),
        };
        let x = (cx - BAR.w * 0.5).clamp(s.x + 8.0, (s.right() - BAR.w - 8.0).max(s.x + 8.0));
        Point::new(x.round(), y.round())
    }

    fn busy(&self) -> bool {
        matches!(self.phase, Phase::Starting(_) | Phase::Recording)
    }

    fn stop(&mut self) {
        let Some(session) = self.session.take() else { return };
        self.phase = Phase::Saving;
        // Nothing comes up over what was being recorded: the news of it does.
        self.shown = false;
        let gif = self.gif;
        match self.proxy.clone() {
            // Joining parts and making a GIF take a while; keep the window responsive.
            Some(proxy) => {
                std::thread::spawn(move || proxy.send(Msg::Finished(session.finish(gif))));
            }
            None => self.update(Msg::Finished(session.finish(gif))),
        }
    }
}

/// How long the screen flashes after a screenshot.
const FLASH: Duration = Duration::from_millis(260);
/// How long the flash is held at its brightest once its window is over
/// the screen, before it fades. On Windows a window is some 150 ms from
/// being put up to its first frame being seen (measured: the flash was
/// first seen at a quarter of its strength); the fade waits that out.
const FLASH_HOLD: Duration = Duration::from_millis(if cfg!(windows) { 180 } else { 0 });

impl Recorder {
    /// Whether to flash: not with motion reduced, and not before the
    /// screen's size is known.
    fn flashes(&self) -> bool {
        !self.desktop.appearance.reduce_motion && self.screen != Rect::ZERO
    }

    /// How bright the flash is now: it starts strong and fades away.
    fn flash_strength(&self) -> f32 {
        // Full strength until the fade has started.
        let t = self.flash_from.map_or(0.0, |from| from.elapsed().as_secs_f32() / FLASH.as_secs_f32()).clamp(0.0, 1.0);
        0.55 * (1.0 - t) * (1.0 - t)
    }

    /// The flash itself: white over everything, fading.
    fn flash(&self) -> Element<Msg> {
        container(Space::new(Length::Fill, Length::Fill)).width(Length::Fill).height(Length::Fill).background(Background::Color(Color::WHITE.with_alpha(self.flash_strength()))).into()
    }

    /// Says a screenshot was taken. NeoShell shows it as a notification,
    /// with the picture and a way to find the file; without NeoShell this
    /// window says so itself.
    fn announce(&mut self, saved: Saved) {
        // A recording has a length; a screenshot has none, and a picture to show.
        let recording = !saved.length.is_zero();
        let title = if recording {
            "Recording saved"
        } else if matches!(self.copied, Some(Ok(()))) {
            "Screenshot copied to clipboard"
        } else {
            "Screenshot saved"
        };
        let name = saved.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // Clicking the notification opens it, in Photos or Videos.
        let mut note = neo_desktop::notify::Notification::new(title, name).reveal(&saved.path).open(&saved.path);
        if !recording {
            note = note.image(&saved.path);
        }
        // Tests must not reach a NeoShell that happens to be running here.
        let sent = !cfg!(test) && note.send();
        // With the pane already out, the recording appears in its list.
        if sent || (self.shown && recording) {
            self.phase = Phase::Idle;
            self.refresh_library();
        } else {
            self.phase = Phase::Done(saved);
            self.shown = true;
        }
    }

    /// The key that, pressed while dragging out a screenshot, opens
    /// NeoCap's window instead. It is a plain letter, so it is claimed only
    /// for as long as the crosshair is up.
    fn more_key() -> HotKey {
        HotKey::new(None, Code::KeyS)
    }

    /// Hands over to the system's drag-to-select. Returns false if that
    /// could not be started, so the caller can fall back to the frame.
    fn start_pick(&mut self) -> bool {
        // NeoCap's own overlay needs to know how big the screen is.
        self.overlay = self.own_overlay && self.screen != Rect::ZERO;
        self.overlay_at = None;
        self.drag = None;
        // Without an event loop there is nothing to report back to, which
        // is how tests run: they stand in for the crosshair themselves.
        if let Some(proxy) = self.proxy.clone().filter(|_| !self.overlay) {
            let name = format!("Neo Screenshot {}.png", chrono::Local::now().format("%Y-%m-%d at %H.%M.%S"));
            match capture::pick(&self.shots_dir.join(name), move |result| {
                proxy.send(Msg::Picked(result));
            }) {
                Ok(picker) => self.picker = Some(picker),
                Err(_) => return false,
            }
        }
        // The screen is taken as it stands now, before anything is put over
        // it: that is what is shown to choose from, and what is cut from.
        if let Some(proxy) = self.proxy.clone().filter(|_| self.overlay) {
            self.stilling = true;
            let file = std::env::temp_dir().join(format!("neo-cap-still-{}-{}.png", std::process::id(), chrono::Local::now().format("%H%M%S%3f")));
            let (screen, scale) = (self.screen, self.scale);
            std::thread::spawn(move || {
                proxy.send(Msg::Still(capture::still(&file, screen, scale)));
            });
        }
        if let Some(keys) = &self.hotkeys {
            let _ = keys.register(Self::more_key());
        }
        self.intent = Intent::Screenshot;
        self.shown = false;
        self.phase = Phase::Picking;
        true
    }


    /// Begins the background recording, or begins it again; or ends it,
    /// with no minutes asked for. Only the app that sits in the tray
    /// keeps one, not a copy started to take one picture.
    fn keep_replay(&mut self) {
        self.replay = None;
        self.replay_note = None;
        if self.replay_minutes == 0 || !self.register_hotkey || !capture::can_replay() {
            return;
        }
        let by = self.scale.max(1.0);
        let on = (self.screen != Rect::ZERO).then(|| (((self.screen.x + self.screen.w / 2.0) * by) as i32, ((self.screen.y + self.screen.h / 2.0) * by) as i32));
        self.displays = capture::displays();
        // The one chosen, if it is still there; all of them; or the one NeoCap is on.
        let which: Vec<u32> = match self.replay_on {
            -1 => self.displays.iter().map(|d| d.0).collect(),
            n if n > 0 && self.displays.iter().any(|d| d.0 == n as u32 - 1) => vec![n as u32 - 1],
            _ => vec![],
        };
        let options = Options { microphone: self.replay_microphone, system_sound: self.replay_system_sound, scale: self.scale, ..Default::default() };
        match capture::Replay::start(self.replay_minutes, &which, on, options) {
            Ok(replay) => self.replay = Some(replay),
            Err(e) => self.replay_note = Some(e),
        }
    }

    /// Lets go of the picture of the screen as it stood, and its file.
    fn drop_still(&mut self) {
        if let Some((still, _)) = self.still.take() {
            let _ = std::fs::remove_file(&still.file);
        }
    }

    /// Takes the crosshair down if it is up, and gives `S` back to
    /// whatever the user types next.
    fn end_pick(&mut self) {
        self.overlay = false;
        self.drag = None;
        self.stilling = false;
        self.drop_still();
        if let Some(picker) = self.picker.take() {
            picker.cancel();
        }
        if let Some(keys) = &self.hotkeys {
            let _ = keys.unregister(Self::more_key());
        }
    }
}

/// How dark the screen goes while an area is dragged out.
const DIM: f32 = 0.42;

/// NeoCap's own selection: the whole screen dimmed, and the area being
/// dragged out left as it is, so what will be in the picture stands out.
struct PickArea {
    drag: Option<(Point, Point)>,
    /// The display as it stood, and where it lies against the overlay's
    /// own corner: drawn there, so that each thing in it is exactly over
    /// the thing itself.
    still: Option<(neo::Image, Rect)>,
}

impl PickArea {
    /// The area dragged out so far, within `b`.
    fn chosen(&self, b: Rect) -> Option<Rect> {
        let (from, to) = self.drag?;
        let (x0, x1) = (from.x.min(to.x).max(b.x), from.x.max(to.x).min(b.right()));
        let (y0, y1) = (from.y.min(to.y).max(b.y), from.y.max(to.y).min(b.bottom()));
        (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }
}

impl Widget<Msg> for PickArea {
    fn width(&self) -> Length {
        Length::Fill
    }

    fn height(&self) -> Length {
        Length::Fill
    }

    fn layout(&mut self, _cx: &mut Cx, limits: Limits) -> Size {
        limits.max
    }

    fn draw(&self, cx: &mut DrawCx) {
        let b = cx.bounds();
        // The screen as it was when the screenshot was asked for, under everything:
        // what moves on the real one meanwhile is neither seen nor taken.
        if let Some((still, place)) = &self.still {
            cx.scene.push_clip(b);
            cx.scene.image(still, Rect::new(b.x + place.x, b.y + place.y, place.w, place.h));
            cx.scene.pop_clip();
            // The dimming goes over the picture, which is drawn above the shapes of its own layer.
            cx.scene.push_layer();
        }
        let dim = Color::BLACK.with_alpha(DIM);
        let Some(r) = self.chosen(b) else {
            cx.scene.fill(b, 0.0, dim, None);
            return;
        };
        // Four pieces around the area, which is left untouched.
        cx.scene.fill(Rect::new(b.x, b.y, b.w, r.y - b.y), 0.0, dim, None);
        cx.scene.fill(Rect::new(b.x, r.bottom(), b.w, b.bottom() - r.bottom()), 0.0, dim, None);
        cx.scene.fill(Rect::new(b.x, r.y, r.x - b.x, r.h), 0.0, dim, None);
        cx.scene.fill(Rect::new(r.right(), r.y, b.right() - r.right(), r.h), 0.0, dim, None);
        // A thin edge, just outside it so it is not in the picture.
        cx.scene.fill(Rect::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), 0.0, Color::TRANSPARENT, Some((1.0, Color::WHITE.with_alpha(0.9))));
    }

    fn event(&mut self, cx: &mut EventCx<Msg>, event: &Event) -> Status {
        match event {
            Event::PointerPressed { pos, button: PointerButton::Primary } => {
                cx.emit(Msg::PickDrag(*pos, *pos));
                Status::Captured
            }
            Event::PointerPressed { .. } => {
                // Any other button backs out.
                cx.emit(Msg::PickCancel);
                Status::Captured
            }
            Event::PointerMoved { pos } => {
                cx.set_cursor(CursorIcon::Crosshair);
                if let Some((from, _)) = self.drag {
                    cx.emit(Msg::PickDrag(from, *pos));
                }
                Status::Captured
            }
            Event::PointerReleased { button: PointerButton::Primary, .. } if self.drag.is_some() => {
                cx.emit(Msg::PickDrop);
                Status::Captured
            }
            _ => Status::Ignored,
        }
    }
}

impl Recorder {
    /// Whether NeoCap is the frame around an area to be recorded.
    fn framing(&self) -> bool {
        self.shown && self.mode == Mode::Area && self.phase == Phase::Idle
    }

    /// Whether the pane is what NeoCap is showing.
    fn pane_up(&self) -> bool {
        self.shown && !self.busy() && !self.framing() && matches!(self.phase, Phase::Idle | Phase::Done(_) | Phase::Failed(_) | Phase::Saving)
    }

    fn slides(&self) -> bool {
        self.proxy.is_some() && !self.desktop.appearance.reduce_motion
    }

    /// How far out the pane is, from 0 to 1.
    fn out(&self) -> f32 {
        let eased = |gone: Duration| 1.0 - (1.0 - (gone.as_secs_f32() / SLIDE.as_secs_f32()).clamp(0.0, 1.0)).powi(3);
        match (self.leaving, self.opened) {
            (Some(since), _) => 1.0 - eased(since.elapsed()),
            (None, Some(since)) => eased(since.elapsed().saturating_sub(HOLD)),
            (None, None) => 1.0,
        }
    }

    /// The display the pane covers, in logical pixels.
    fn covered(&self) -> Option<Rect> {
        let by = self.scale.max(1.0);
        self.place.map(|p| Rect::new(p.x / by, p.y / by, p.w / by, p.h / by)).or((self.screen != Rect::ZERO).then_some(self.screen))
    }

    fn open_pane(&mut self) {
        self.shown = true;
        self.leaving = None;
    }

    /// Slides the pane away, or puts away whatever else is shown.
    fn close_pane(&mut self) {
        if self.pane_up() && self.slides() {
            self.watching = None;
            self.leaving.get_or_insert_with(Instant::now);
        } else {
            self.shown = false;
        }
    }

    /// Takes up what follows from the pane or the frame having come or gone.
    fn settle(&mut self) {
        if self.framing() {
            if self.framed_at.is_none() {
                // Where it was last, else in the middle of the screen.
                let s = self.screen;
                self.framed_at = self.home.or((s != Rect::ZERO).then(|| Point::new((s.x + (s.w - FRAME.w) * 0.5).round(), (s.y + (s.h - FRAME.h) * 0.5).round())));
            }
        } else if self.framed_at.take().is_some() && self.frame != Rect::ZERO {
            self.home = Some(Point::new(self.frame.x, self.frame.y));
        }
        let up = self.pane_up();
        if up == std::mem::replace(&mut self.up, up) {
            return;
        }
        self.leaving = None;
        self.opened = (up && self.slides()).then(Instant::now);
        if up {
            // Where the pointer is, as the system's own overlays come out.
            if self.proxy.is_some() {
                self.place = pane::display_under_pointer();
            }
            self.refresh_library();
        } else {
            // Nothing goes on playing out of sight.
            self.watching = None;
            self.page = Page::Main;
            self.key_note = None;
            if self.rebinding.take().is_some() {
                self.register_keys();
            }
        }
    }

    /// Lists the recordings there are, and looks into those not yet seen.
    fn refresh_library(&mut self) {
        self.clips = library::recent(&self.dir);
        let Some(proxy) = self.proxy.clone() else { return };
        let wanted: Vec<(PathBuf, u64)> = self
            .clips
            .iter()
            .filter(|c| !self.looking.contains(&c.path) && self.looks.get(&c.path).is_none_or(|(bytes, _)| *bytes != c.bytes))
            .map(|c| (c.path.clone(), c.bytes))
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.looking.extend(wanted.iter().map(|(path, _)| path.clone()));
        std::thread::spawn(move || {
            for (path, bytes) in wanted {
                let look = library::look(&path);
                proxy.send(Msg::Looked(path, bytes, look));
            }
        });
    }

    /// Binds the shortcuts as they now are. While one is being chosen none
    /// is bound, so that whatever is pressed reaches the pane.
    fn register_keys(&mut self) {
        let Some(manager) = &self.hotkeys else { return };
        for (_, key) in self.bound.drain(..) {
            let _ = manager.unregister(key);
        }
        if self.rebinding.is_some() {
            return;
        }
        self.taken.clear();
        for action in Action::ALL {
            let Some(key) = self.keys[action.index()].as_ref().and_then(hotkeys::bound) else { continue };
            // Each on its own, so that if something else has one the others are still had.
            match manager.register(key) {
                Ok(()) => self.bound.push((action, key)),
                Err(_) => self.taken.push(action),
            }
        }
    }

    /// Gives `action` the keys chosen, unless another program has them.
    fn set_keys(&mut self, action: Action, keys: Option<Combo>) {
        let old = std::mem::replace(&mut self.keys[action.index()], keys.clone());
        self.rebinding = None;
        self.key_note = None;
        self.register_keys();
        if let Some(new) = &keys
            && self.taken.contains(&action)
        {
            self.key_note = Some(format!("Another program has {}. Choose other keys.", new.shown()));
            self.keys[action.index()] = old;
            self.register_keys();
            return;
        }
        // Tests must not write over the user's settings.
        if !cfg!(test)
            && let Err(e) = capture_keys::save(action, keys.as_ref())
        {
            self.key_note = Some(format!("The keys work now, but could not be saved: {e}"));
        }
        self.replay_note = None;
    }

    /// A key pressed while a shortcut is being chosen.
    fn choose_key(&mut self, k: &KeyEvent) {
        let Some(action) = self.rebinding else { return };
        if !k.pressed || k.repeat {
            return;
        }
        let m = k.modifiers;
        let alone = !(m.ctrl || m.alt || m.shift || m.logo);
        match k.key {
            Key::Escape if alone => {
                self.rebinding = None;
                self.key_note = None;
                self.register_keys();
            }
            Key::Delete | Key::Backspace if alone => self.set_keys(action, None),
            _ => {
                // A modifier on its own is the beginning of something.
                let Some(keys) = hotkeys::pressed(k) else { return };
                if !hotkeys::fit_for_anywhere(&keys) {
                    self.key_note = Some("Hold Ctrl, Alt or Win with it, or use a function key.".into());
                } else if let Some(other) = Action::ALL.into_iter().find(|a| *a != action && self.keys[a.index()].as_ref() == Some(&keys)) {
                    self.key_note = Some(format!("Those are already the keys to: {}.", other.label().to_lowercase()));
                } else {
                    self.set_keys(action, Some(keys));
                }
            }
        }
    }

    /// The player's volume as it should now be.
    fn apply_volume(&mut self) {
        let volume = if self.muted { 0.0 } else { self.volume };
        if let Some(player) = self.watching.as_mut().and_then(|w| w.player.as_mut()) {
            player.set_volume(volume);
        }
    }
}

impl App for Recorder {
    type Message = Msg;

    fn title(&self) -> String {
        "NeoCap".into()
    }

    fn window(&self) -> WindowSettings {
        WindowSettings { size: POPUP, min_size: Some(Size::new(240.0, 150.0)), app_id: Some("org.neo.Recorder".into()), skip_taskbar: true, ..Default::default() }
    }

    fn theme(&self, system: Scheme) -> Theme {
        self.desktop.theme(system)
    }

    fn window_state(&self) -> WindowState {
        let recording = self.busy();
        // Not until the screen has been taken as it stood: the overlay is not to be in that.
        if self.phase == Phase::Picking && self.overlay && !self.stilling {
            // Over the whole screen, and out of the picture it is about to take.
            return WindowState { visible: true, always_on_top: true, bare: true, size: Some(Size::new(self.screen.w, self.screen.h)), position: Some(Point::new(self.screen.x, self.screen.y)), hidden_from_capture: true, passive: false };
        }
        if matches!(self.phase, Phase::Flash(_)) {
            // Over the whole screen for an instant, without taking the keyboard.
            return WindowState { visible: true, always_on_top: true, bare: true, size: Some(Size::new(self.screen.w, self.screen.h)), position: Some(Point::new(self.screen.x, self.screen.y)), hidden_from_capture: true, passive: true };
        }
        if recording {
            return WindowState { visible: true, always_on_top: true, bare: true, size: Some(BAR), position: Some(self.bar_origin()), hidden_from_capture: !self.include_bar, passive: false };
        }
        if self.framing() {
            // The area frame has to sit over what it frames.
            return WindowState { visible: true, always_on_top: true, bare: true, size: Some(FRAME), position: self.framed_at, hidden_from_capture: false, passive: false };
        }
        // The pane: the window is the whole display, clear but for what is
        // drawn, and is kept so while out of sight, ready to be shown.
        // Recordings do not have it in them.
        let covered = self.covered();
        WindowState {
            visible: self.pane_up(),
            always_on_top: true,
            bare: true,
            size: Some(covered.map_or(POPUP, |r| Size::new(r.w, r.h))),
            position: covered.map(|r| Point::new(r.x, r.y)),
            hidden_from_capture: !self.include_bar,
            passive: false,
        }
    }

    fn on_window_focus(&self, focused: bool) -> Option<Msg> {
        Some(Msg::Focus(focused))
    }

    fn on_exit(&mut self) {
        // The programs playing a recording would otherwise carry on.
        self.watching = None;
    }

    fn on_close(&self) -> Option<Msg> {
        // Stay running for the shortcut when there is one.
        Some(if self.can_hide() { Msg::Hide } else { Msg::Quit })
    }

    fn on_window_geometry(&self, geometry: WindowGeometry) -> Option<Msg> {
        Some(Msg::Geometry(geometry))
    }

    fn should_exit(&self) -> bool {
        self.quit
    }

    fn start(&mut self, proxy: Proxy<Msg>) {
        self.proxy = Some(proxy.clone());
        if self.auto_record {
            proxy.send(Msg::Record);
        }
        if self.auto_shot {
            proxy.send(Msg::Screenshot);
        }
        self.settle();
        if !self.register_hotkey {
            return;
        }
        // Where another copy, opened while this one runs, asks it to show itself.
        if let Ok(inbox) = neo_desktop::notify::Inbox::open_at(inbox_file()) {
            let proxy = proxy.clone();
            std::thread::spawn(move || {
                while let Ok(note) = inbox.recv() {
                    if note.title == SHOW {
                        proxy.send(Msg::Tray(TrayAction::Show));
                    }
                }
            });
        }
        // Which encoder this computer has is found out now, behind the
        // window, so that the first recording does not wait to learn it.
        capture::warm();
        match GlobalHotKeyManager::new() {
            Ok(manager) => {
                GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
                    if e.state() == HotKeyState::Pressed {
                        proxy.send(Msg::Pressed(e.id()));
                    }
                }));
                self.hotkeys = Some(manager);
                self.register_keys();
                // Said, since otherwise the key would seem to do nothing.
                if let Some(keys) = self.key_name(Action::SaveReplay)
                    && self.taken.contains(&Action::SaveReplay)
                    && self.replay_minutes > 0
                {
                    let why = format!("Another program has {keys}, so it cannot save the background recording. Choose other keys in NeoCap's settings.");
                    neo_desktop::notify::Notification::new("NeoCap's key is taken", why).send();
                }
            }
            Err(e) => self.hotkey_error = Some(e.to_string()),
        }
    }

    fn subscriptions(&self) -> Vec<Subscription<Msg>> {
        let mut subs = vec![Desktop::subscription(Msg::Poll)];
        match self.phase {
            // Long enough for the window to leave the screen.
            Phase::Starting(_) => subs.push(Subscription::every(Duration::from_millis(400), Msg::Begin)),
            Phase::Shooting(_) => subs.push(Subscription::every(Duration::from_millis(350), Msg::Shoot)),
            Phase::Flash(_) => subs.push(Subscription::every(Duration::from_millis(16), Msg::FlashTick)),
            Phase::Recording => {
                subs.push(Subscription::every(Duration::from_millis(500), Msg::Tick));
                if let Some(limit) = self.stop_after {
                    subs.push(Subscription::every(limit, Msg::Stop));
                }
            }
            _ => {}
        }
        if self.opened.is_some() || self.leaving.is_some() {
            subs.push(Subscription::every(Duration::from_millis(15), Msg::PaneTick));
        }
        // For what is recorded, or deleted, while the pane is out.
        if self.pane_up() {
            subs.push(Subscription::every(Duration::from_secs(2), Msg::Library));
        }
        if let Some(watching) = self.watching.as_ref().filter(|w| w.player.is_some()) {
            // Every frame while playing; a slower look while paused, which
            // still picks up the picture after a seek.
            subs.push(Subscription::every(Duration::from_millis(if watching.playing { 16 } else { 120 }), Msg::PlayerTick));
        }
        // The background recording is looked in on now and then.
        if self.replay_minutes > 0 && self.register_hotkey {
            subs.push(Subscription::every(Duration::from_secs(5), Msg::ReplayCheck));
        }
        subs
    }

    fn on_key(&self, k: &KeyEvent) -> Option<Msg> {
        match k.key {
            Key::Escape if self.phase == Phase::Picking && self.overlay => Some(Msg::PickCancel),
            // What is on top goes first: the player, then the settings, then the pane.
            Key::Escape if self.watching.is_some() => Some(Msg::Unwatch),
            Key::Escape if self.page == Page::Settings && self.pane_up() => Some(Msg::Show(Page::Main)),
            Key::Enter if self.phase == Phase::Idle && self.watching.is_none() && self.page == Page::Main => Some(if self.intent == Intent::Screenshot { Msg::Screenshot } else { Msg::Record }),
            Key::Enter if self.phase == Phase::Recording => Some(Msg::Stop),
            Key::Space if self.phase == Phase::Recording => Some(if self.session.as_ref().is_some_and(|s| s.paused()) { Msg::Resume } else { Msg::Pause }),
            Key::Escape if self.can_hide() && !self.busy() => Some(Msg::Hide),
            _ => None,
        }
    }

    fn update(&mut self, m: Msg) {
        self.apply(m);
        self.settle();
        // Keep the tray's icon and menu in step with what just happened.
        let state = TrayState { recording: self.busy(), autostart: self.autostart, replay: if self.replay.is_some() { self.replay_minutes } else { 0 } };
        if state != self.tray_state {
            self.tray_state = state;
            if let Some(tray) = &self.tray {
                tray.update(state);
            }
        }
    }

    fn view(&self) -> Element<Msg> {
        self.window_view()
    }
}

impl Recorder {
    fn apply(&mut self, m: Msg) {
        match m {
            Msg::Tray(action) => match action {
                TrayAction::Screenshot => {
                    if !self.busy() && self.phase != Phase::Saving {
                        self.open_pane();
                        self.phase = Phase::Idle;
                        self.mode = Mode::Area;
                        self.intent = Intent::Screenshot;
                        self.apply(Msg::Refresh);
                    }
                }
                TrayAction::Show => {
                    self.open_pane();
                    self.apply(Msg::Refresh);
                }
                TrayAction::ToggleRecording => match self.phase {
                    Phase::Recording => self.stop(),
                    Phase::Idle | Phase::Done(_) | Phase::Failed(_) => {
                        self.phase = Phase::Idle;
                        self.apply(Msg::Record);
                        // A problem, such as no window chosen, needs the window to say so.
                        if matches!(self.phase, Phase::Failed(_)) {
                            self.shown = true;
                        }
                    }
                    Phase::Starting(_) | Phase::Shooting(_) | Phase::Picking | Phase::Flash(_) | Phase::Saving => {}
                },
                TrayAction::ToggleAutostart => self.apply(Msg::Autostart(!self.autostart)),
                TrayAction::SaveReplay => self.apply(Msg::SaveReplay),
                TrayAction::Quit => self.apply(Msg::Quit),
            },
            Msg::Autostart(on) => {
                self.autostart = on;
                settings::save(on);
                self.apply_autostart();
            }
            Msg::ReplayMinutes(minutes) => {
                self.replay_minutes = minutes;
                settings::save_replay(minutes);
                self.keep_replay();
            }
            Msg::ReplayCheck => {
                // Begun once the app is up; and begun again if it has ended,
                // as it does when the screen is locked or a display is unplugged.
                if self.replay.as_mut().is_none_or(|r| !r.running() || r.minutes() != self.replay_minutes) {
                    self.keep_replay();
                }
            }
            Msg::ReplayOn(display) => {
                self.replay_on = display;
                settings::save_replay_on(display);
                self.keep_replay();
                self.quiet_until = Some(Instant::now() + Duration::from_secs(3));
                // Each display chosen says which it is: its number, on it, for a moment.
                let by = self.scale.max(1.0);
                let chosen: Vec<(u32, Rect)> = self.displays.iter().filter(|d| display == -1 || d.0 as i32 + 1 == display).map(|d| (d.0 + 1, Rect::new(d.1.0 as f32 / by, d.1.1 as f32 / by, d.1.2 as f32 / by, d.1.3 as f32 / by))).collect();
                if !cfg!(test) {
                    identify::show(&chosen);
                }
            }
            Msg::SystemSound(on) => {
                self.system_sound = on;
                settings::save_system_sound(on);
            }
            Msg::SaveReplay => {
                let Some(replay) = &self.replay else {
                    // Asked for by a key, with the window out of sight: said where it will be seen.
                    let why = "Background recording is off, so there is nothing to save. It is turned on in NeoCap's pane.";
                    self.replay_note = Some(why.into());
                    if !cfg!(test) {
                        neo_desktop::notify::Notification::new("Nothing to save", why).send();
                    }
                    return;
                };
                let kept = replay.pieces();
                let several = kept.len() > 1;
                let when = chrono::Local::now().format("%Y-%m-%d at %H.%M.%S").to_string();
                self.replay_note = Some("Saving…".into());
                // Each display's as a movie of its own.
                for (display, pieces, about, sounds) in kept {
                    let name = if several { format!("Neo Replay {when}, display {}.mp4", display + 1) } else { format!("Neo Replay {when}.mp4") };
                    let path = self.dir.join(name);
                    let save = move || capture::save_replay(&pieces, about, &sounds, &path);
                    match self.proxy.clone() {
                        Some(proxy) => drop(std::thread::spawn(move || proxy.send(Msg::ReplaySaved(save())))),
                        None => self.apply(Msg::ReplaySaved(save())),
                    }
                }
            }
            Msg::ReplaySaved(saved) => match saved {
                Ok(saved) => {
                    let name = saved.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.replay_note = Some(format!("Saved the last {} as {name}.", clock(saved.length)));
                    if self.up {
                        self.refresh_library();
                    }
                    // Said by NeoShell, as a recording is; whatever else NeoCap is doing goes on.
                    if !cfg!(test) {
                        neo_desktop::notify::Notification::new("Replay saved", name).reveal(&saved.path).open(&saved.path).send();
                    }
                }
                Err(e) => {
                    if !cfg!(test) {
                        neo_desktop::notify::Notification::new("The replay could not be saved", e.clone()).send();
                    }
                    self.replay_note = Some(e);
                }
            },
            Msg::Mode(mode) => {
                self.mode = mode;
                if mode == Mode::Window {
                    self.windows = capture::windows();
                }
            }
            Msg::Select(id) => self.selected = Some(id),
            Msg::Refresh => {
                self.windows = capture::windows();
                self.permitted = capture::permitted();
            }
            Msg::ShowClicks(on) => self.show_clicks = on,
            Msg::Microphone(on) => self.microphone = on,
            Msg::ReplaySystemSound(on) | Msg::ReplayMicrophone(on) => {
                if matches!(m, Msg::ReplaySystemSound(_)) {
                    self.replay_system_sound = on;
                } else {
                    self.replay_microphone = on;
                }
                if !cfg!(test) {
                    settings::save_replay_sounds(self.replay_system_sound, self.replay_microphone);
                }
                // Begun again, with or without it.
                if self.replay.is_some() {
                    self.keep_replay();
                }
            }
            Msg::Gif(on) => self.gif = on,
            Msg::Record => match self.target() {
                Ok(target) => {
                    self.intent = Intent::Record;
                    if self.mode == Mode::Area {
                        self.home = Some(Point::new(self.frame.x, self.frame.y));
                    }
                    self.subject = match &target {
                        Target::Screen => None,
                        Target::Window(w) => Some(w.frame),
                        Target::Area(r) => Some(*r),
                    };
                    self.phase = Phase::Starting(target);
                }
                Err(e) => self.phase = Phase::Failed(e),
            },
            Msg::Screenshot => match self.target() {
                Ok(target) => {
                    self.intent = Intent::Screenshot;
                    if self.mode == Mode::Area {
                        self.home = Some(Point::new(self.frame.x, self.frame.y));
                    }
                    self.phase = Phase::Shooting(target);
                }
                Err(e) => self.phase = Phase::Failed(e),
            },
            Msg::Shoot => {
                let Phase::Shooting(target) = &self.phase else { return };
                // The window stays hidden until the picture is taken, so the
                // phase does not change yet; this stops a second attempt.
                if std::mem::replace(&mut self.shot_in_flight, true) {
                    return;
                }
                let target = target.clone();
                let name = format!("Neo Screenshot {}.png", chrono::Local::now().format("%Y-%m-%d at %H.%M.%S"));
                let path = self.shots_dir.join(name);
                let options = Options { scale: self.scale, ..Default::default() };
                match self.proxy.clone() {
                    Some(proxy) => {
                        std::thread::spawn(move || proxy.send(Msg::Finished(capture::screenshot(&target, options, &path))));
                    }
                    None => self.apply(Msg::Finished(capture::screenshot(&target, options, &path))),
                }
            }
            Msg::Begin => {
                let Phase::Starting(target) = &self.phase else { return };
                let name = format!("Neo Recording {}.{}", chrono::Local::now().format("%Y-%m-%d at %H.%M.%S"), capture::EXTENSION);
                // A GIF has no sound, so there is no point recording any.
                // The display NeoCap is on is the one recorded, where there are several.
                let by = self.scale.max(1.0);
                let on = (self.screen != Rect::ZERO).then(|| (((self.screen.x + self.screen.w / 2.0) * by) as i32, ((self.screen.y + self.screen.h / 2.0) * by) as i32));
                let options = Options { show_clicks: self.show_clicks, microphone: self.microphone && !self.gif, system_sound: self.system_sound && !self.gif, scale: self.scale, on };
                match Session::start(target.clone(), options, self.dir.join(name)) {
                    Ok(session) => {
                        self.session = Some(session);
                        self.phase = Phase::Recording;
                    }
                    Err(e) => {
                        self.phase = Phase::Failed(e);
                        self.shown = true;
                    }
                }
            }
            Msg::Pause => {
                if let Some(s) = &mut self.session {
                    s.pause();
                }
            }
            Msg::Resume => {
                if let Some(Err(e)) = self.session.as_mut().map(|s| s.resume()) {
                    // Keep what was recorded so far.
                    self.status_after_stop = Some(e);
                    self.stop();
                }
            }
            Msg::Stop => self.stop(),
            Msg::Finished(result) => {
                self.shot_in_flight = false;
                // A screenshot, which has no length, also goes on the clipboard.
                self.copied = match &result {
                    Ok(saved) if saved.length.is_zero() && self.copy_shots => Some(self.copy_picture(&saved.path)),
                    _ => None,
                };
                self.phase = match result {
                    // A screenshot flashes, then says where it went.
                    Ok(saved) if saved.length.is_zero() => {
                        if self.flashes() {
                            // The fade is timed from the first frame, below.
                            self.flash_from = None;
                            (self.flash_asked, self.flash_up) = (Some(Instant::now()), false);
                            self.shown = false;
                            self.phase = Phase::Flash(saved);
                        } else {
                            self.announce(saved);
                        }
                        return;
                    }
                    Ok(saved) => Phase::Done(saved),
                    Err(e) => Phase::Failed(e),
                };
                if let (Phase::Done(_), Some(e)) = (&self.phase, self.status_after_stop.take()) {
                    self.phase = Phase::Failed(format!("Recording could not resume, so it stopped early: {e}"));
                }
                // A recording that went well is announced the same way a
                // screenshot is, where NeoShell is there to show it; one
                // that did not is shown in the pane.
                match self.phase.clone() {
                    Phase::Done(saved) => self.announce(saved),
                    _ => self.shown = true,
                }
            }
            Msg::Hotkey => match self.phase {
                Phase::Recording => self.stop(),
                Phase::Starting(_) => {
                    self.phase = Phase::Idle;
                    self.open_pane();
                }
                _ if self.shown && self.leaving.is_none() => self.close_pane(),
                // The pane can be had while a recording is still being saved.
                Phase::Saving => self.open_pane(),
                _ => {
                    // The shortcut comes up ready to record the whole
                    // screen, the usual thing to want from a video. A
                    // window or an area is one click away.
                    self.open_pane();
                    self.phase = Phase::Idle;
                    self.mode = Mode::Screen;
                    self.intent = Intent::Record;
                    self.apply(Msg::Refresh);
                }
            },
            // Pressed again while dragging: the same as `S`.
            Msg::ScreenshotHotkey if self.phase == Phase::Picking => self.apply(Msg::PickMore),
            // The shortcut goes straight to the mouse: drag out an area and
            // let go. Where the system has no drag-to-select of its own, or
            // its tool is missing, the frame below stands in.
            Msg::ScreenshotHotkey if capture::can_pick() && matches!(self.phase, Phase::Idle | Phase::Done(_) | Phase::Failed(_)) && self.start_pick() => {}
            Msg::PickMore => {
                if self.phase == Phase::Picking {
                    // The crosshair goes, and the picture it never took is not waited for.
                    self.end_pick();
                    self.phase = Phase::Idle;
                    self.mode = Mode::Screen;
                    self.intent = Intent::Screenshot;
                    self.shown = true;
                    self.apply(Msg::Refresh);
                }
            }
            Msg::PickDrag(from, to) => {
                if self.phase == Phase::Picking && self.overlay {
                    self.drag = Some((from, to));
                }
            }
            Msg::PickDrop => {
                if self.phase == Phase::Picking && self.overlay {
                    // The drag is measured within the overlay, so the area on
                    // the screen is counted from where the overlay really is.
                    let origin = self.overlay_at.unwrap_or(Point::new(self.screen.x, self.screen.y));
                    let area = self.drag.map(|(a, b)| Rect::new(a.x.min(b.x) + origin.x, a.y.min(b.y) + origin.y, (a.x - b.x).abs(), (a.y - b.y).abs()));
                    // Cut from the screen as it stood, if it was taken: nothing is taken again.
                    if let (Some((still, _)), Some((a, b)), true) = (self.still.take(), self.drag, self.screen.w > 0.0) {
                        self.end_pick();
                        if (a.x - b.x).abs() < 4.0 || (a.y - b.y).abs() < 4.0 {
                            let _ = std::fs::remove_file(&still.file);
                            self.phase = Phase::Idle;
                            return;
                        }
                        // From the overlay's own measure to the display's, which the still
                        // is of from its very corner, and then to the still's pixels.
                        let by = self.scale.max(1.0);
                        // (Which is not always where the desktop begins: see `Still::corner`.)
                        let origin = Point::new(origin.x - still.corner.0, origin.y - still.corner.1);
                        let part = (((a.x.min(b.x) + origin.x).max(0.0) * by).round() as u32, ((a.y.min(b.y) + origin.y).max(0.0) * by).round() as u32, ((a.x - b.x).abs() * by).round() as u32, ((a.y - b.y).abs() * by).round() as u32);
                        let path = self.shots_dir.join(format!("Neo Screenshot {}.png", chrono::Local::now().format("%Y-%m-%d at %H.%M.%S")));
                        self.phase = Phase::Saving;
                        let cut = move || {
                            let saved = capture::save_part(&still, part, &path);
                            let _ = std::fs::remove_file(&still.file);
                            saved
                        };
                        match self.proxy.clone() {
                            Some(proxy) => drop(std::thread::spawn(move || proxy.send(Msg::Finished(cut())))),
                            None => self.apply(Msg::Finished(cut())),
                        }
                        return;
                    }
                    self.end_pick();
                    match area {
                        // The overlay goes, and then the picture is taken.
                        Some(area) if area.w >= 4.0 && area.h >= 4.0 => self.phase = Phase::Shooting(Target::Area(area)),
                        // A click without a drag picks nothing.
                        _ => self.phase = Phase::Idle,
                    }
                }
            }
            Msg::Still(result) => {
                self.stilling = false;
                match result {
                    // Still choosing: shown in the screen's place from now on.
                    Ok(still) if self.phase == Phase::Picking && self.overlay => {
                        let image = neo::Image::frame(still.width, still.height, still.rgba.clone());
                        self.drop_still();
                        self.still = Some((still, image));
                    }
                    // Too late to be of use: the choosing is over.
                    Ok(still) => drop(std::fs::remove_file(&still.file)),
                    // It could not be taken: the area is chosen over the screen as it moves, as before.
                    Err(_) => {}
                }
            }
            Msg::PickCancel => {
                if self.phase == Phase::Picking {
                    self.end_pick();
                    self.phase = Phase::Idle;
                }
            }
            Msg::Picked(result) => {
                // Word from a crosshair that was since taken down is stale.
                if self.phase == Phase::Picking {
                    self.end_pick();
                    match result {
                        Some(result) => self.apply(Msg::Finished(result)),
                        // Backed out with Escape: nothing happened.
                        None => self.phase = Phase::Idle,
                    }
                }
            }
            Msg::ScreenshotHotkey => {
                // Not while something is being recorded or saved.
                if matches!(self.phase, Phase::Idle | Phase::Done(_) | Phase::Failed(_)) {
                    let showing_it = self.shown && self.intent == Intent::Screenshot && self.phase == Phase::Idle;
                    self.shown = !showing_it;
                    self.leaving = None;
                    if self.shown {
                        self.phase = Phase::Idle;
                        self.mode = Mode::Area;
                        self.intent = Intent::Screenshot;
                        self.apply(Msg::Refresh);
                    }
                }
            }
            Msg::FlashTick => {
                match self.flash_from {
                    // The window is up and drawing: the fade starts now, so
                    // the time it took to appear is not taken out of it: from
                    // when it was put over the screen, and held a moment where
                    // the first frame is slow to be seen (see `FLASH_HOLD`).
                    // Not waited for for ever, in case it is never told of.
                    None => {
                        let waited = self.flash_asked.map_or(Duration::MAX, |since| since.elapsed());
                        if self.proxy.is_none() || waited >= if self.flash_up { FLASH_HOLD } else { Duration::from_millis(600) } {
                            self.flash_from = Some(Instant::now());
                        }
                    }
                    Some(from) if from.elapsed() >= FLASH => {
                        if let Phase::Flash(saved) = std::mem::replace(&mut self.phase, Phase::Idle) {
                            self.flash_from = None;
                            self.announce(saved);
                        }
                    }
                    Some(_) => {}
                }
            }
            Msg::Hide => self.close_pane(),
            Msg::Pressed(id) => {
                if id == Self::more_key().id() {
                    self.apply(Msg::PickMore);
                } else if let Some(action) = self.bound.iter().find(|(_, key)| key.id() == id).map(|(action, _)| *action) {
                    self.apply(match action {
                        Action::Open => Msg::Hotkey,
                        Action::Screenshot => Msg::ScreenshotHotkey,
                        Action::SaveReplay => Msg::SaveReplay,
                    });
                }
            }
            Msg::Show(page) => {
                self.page = page;
                self.key_note = None;
                if self.rebinding.take().is_some() {
                    self.register_keys();
                }
            }
            Msg::Rebind(action) => {
                self.rebinding = action;
                self.key_note = None;
                self.register_keys();
            }
            Msg::Captured(k) => self.choose_key(&k),
            Msg::ResetKeys => {
                self.rebinding = None;
                // Each cleared first, so none is refused for what another still has.
                self.keys = [None, None, None];
                self.register_keys();
                for action in Action::ALL {
                    self.set_keys(action, Some(action.default_keys()));
                }
            }
            Msg::PaneTick => {
                if self.opened.is_some_and(|since| since.elapsed() >= HOLD + SLIDE) {
                    self.opened = None;
                }
                if self.leaving.is_some_and(|since| since.elapsed() >= SLIDE) {
                    self.leaving = None;
                    self.shown = false;
                }
            }
            Msg::Focus(focused) => {
                let had = std::mem::replace(&mut self.has_focus, focused);
                // Gone to something else: the pane gets out of its way.
                if had && !focused && self.up && self.quiet_until.is_none_or(|until| Instant::now() >= until) {
                    self.shown = false;
                }
            }
            // A click on the dimmed screen puts away what is on top.
            Msg::Outside => {
                if self.watching.take().is_none() {
                    self.close_pane();
                }
            }
            Msg::Library => self.refresh_library(),
            Msg::Looked(path, bytes, look) => {
                self.looking.remove(&path);
                let seen = look.map(|l| (neo::Image::new(library::THUMB.0, library::THUMB.1, l.picture), l.seconds));
                self.looks.insert(path, (bytes, seen));
            }
            Msg::Watch(path) => {
                if !pane::is_watching(&self.watching, &path) {
                    // One at a time: the last stops before the next begins.
                    self.watching = None;
                    self.watching = Some(Watching::open(path, if self.muted { 0.0 } else { self.volume }));
                }
            }
            Msg::Unwatch => self.watching = None,
            Msg::Toggle => {
                if let Some(w) = &mut self.watching {
                    w.toggle();
                    w.sync();
                }
            }
            Msg::Seek(to) => {
                if let Some(w) = &mut self.watching {
                    w.seek(to as f64);
                    w.sync();
                }
            }
            Msg::Skip(by) => {
                if let Some(w) = &mut self.watching {
                    w.seek((w.position + by).min(w.duration));
                    w.sync();
                }
            }
            Msg::Volume(v) => {
                self.volume = v.clamp(0.0, 1.0);
                self.muted = false;
                self.apply_volume();
            }
            Msg::Mute => {
                self.muted = !self.muted;
                self.apply_volume();
            }
            Msg::PlayerTick => {
                if let Some(w) = &mut self.watching {
                    w.sync();
                }
            }
            Msg::ShowFile(path) => {
                if !cfg!(test) {
                    let _ = neo_desktop::fs::reveal(&path);
                }
            }
            Msg::OpenFolder => {
                if !cfg!(test) {
                    let _ = neo_desktop::fs::reveal(&self.dir);
                }
            }
            Msg::Quit => {
                self.end_pick();
                // Finish the file rather than leave a broken one behind.
                if let Some(session) = self.session.take() {
                    let _ = session.finish(self.gif);
                }
                self.quit = true;
            }
            Msg::Geometry(g) => {
                // The first report means the event loop is up, so the tray can go in.
                if self.tray.is_none() && self.register_hotkey && self.screen == Rect::ZERO {
                    self.add_tray();
                }
                self.screen = g.screen;
                self.scale = g.scale;
                // The flash's window has been put over the screen.
                if matches!(self.phase, Phase::Flash(_)) && !self.flash_up && g.frame.w >= g.screen.w - 2.0 && g.frame.h >= g.screen.h - 2.0 {
                    // Counted from now.
                    (self.flash_up, self.flash_asked) = (true, Some(Instant::now()));
                }
                // Where the selection overlay has been put, which is not
                // always where it was asked to go.
                if self.overlay && self.phase == Phase::Picking {
                    self.overlay_at = Some(Point::new(g.frame.x, g.frame.y));
                }
                // Only the frame's own place is the area to record: not the
                // recording bar's, the pane's or an overlay's.
                if self.framing() && !self.overlay {
                    self.frame = g.frame;
                }
            }
            Msg::Open => {
                if let Phase::Done(saved) = &self.phase {
                    // Screenshots open in Photos and recordings in Videos, when installed.
                    let _ = neo_desktop::fs::open_file(&saved.path);
                }
            }
            Msg::Reveal => {
                if let Phase::Done(saved) = &self.phase {
                    let _ = neo_desktop::fs::reveal(&saved.path);
                }
            }
            Msg::Reset => self.phase = Phase::Idle,
            Msg::AskPermission => {
                capture::request_permission();
                self.permitted = capture::permitted();
            }
            Msg::Tick => {}
            Msg::Poll => {
                self.desktop.poll();
            }
        }
    }

    fn window_view(&self) -> Element<Msg> {
        if self.busy() {
            return self.recording_bar();
        }
        // Before the frame below: the flash's window is bare too, and must
        // not be mistaken for the area frame.
        if matches!(self.phase, Phase::Flash(_)) {
            return self.flash();
        }
        if self.phase == Phase::Picking && self.overlay {
            // The still is of the whole display, menu bar and all; the overlay is
            // only the part of it below the menu bar, so the still is drawn from
            // where the display begins, not from where the overlay does.
            let origin = self.overlay_at.unwrap_or(Point::new(self.screen.x, self.screen.y));
            let scale = self.scale.max(1.0);
            let still = self.still.as_ref().map(|(still, image)| (image.clone(), Rect::new(still.corner.0 - origin.x, still.corner.1 - origin.y, still.width as f32 / scale, still.height as f32 / scale)));
            return Element::new(PickArea { drag: self.drag, still });
        }
        if self.framing() {
            return self.frame_view();
        }
        self.overlay_view()
    }
}

fn mode_switch(mode: Mode) -> Element<Msg> {
    segmented(["Full screen", "Window", "Area"], MODES.iter().position(|m| *m == mode), |i| Msg::Mode(MODES[i])).into()
}

impl Recorder {
    /// Area mode: the whole window is the frame, with its controls floating
    /// inside. The window hides while recording, so they are never captured.
    fn frame_view(&self) -> Element<Msg> {
        let a = self.area();
        let ready = a.w >= 32.0 && a.h >= 32.0;
        let close = icon_button(icons::X, 34.0).kind(ButtonKind::Ghost).on_press(if self.can_hide() { Msg::Hide } else { Msg::Quit });
        let controls = if self.frame.w >= NARROW {
            let mut r = row().spacing(8.0).align(Align::Center).push(mode_switch(self.mode));
            if capture::MICROPHONE {
                let on = self.microphone && !self.gif;
                r = r.push(icon_button(if on { icons::MIC } else { icons::MIC_OFF }, 34.0).kind(ButtonKind::Ghost).selected(on).on_press_maybe((!self.gif).then_some(Msg::Microphone(!self.microphone))));
            }
            r.push(Button::new(text("GIF").role(TextRole::Strong)).kind(ButtonKind::Ghost).selected(self.gif).padding([10.0, 7.0]).on_press(Msg::Gif(!self.gif))).push(self.secondary_button(ready)).push(self.primary_button(ready)).push(close)
        } else {
            // Too narrow for the mode switch: a way back, record, and close.
            row()
                .spacing(6.0)
                .align(Align::Center)
                .push(icon_button(icons::ARROW_LEFT, 34.0).kind(ButtonKind::Ghost).on_press(Msg::Mode(Mode::Screen)))
                .push(self.secondary_button(ready))
                .push(icon_button(if self.intent == Intent::Screenshot { icons::CAMERA } else { icons::VIDEO }, 34.0).kind(ButtonKind::Accent).on_press_maybe(ready.then_some(if self.intent == Intent::Screenshot { Msg::Screenshot } else { Msg::Record })))
                .push(close)
        };
        let bar = container(container(controls).surface(Surface::Card).padding([10.0, 8.0])).padding([0.0, 0.0, 14.0, 0.0]);
        stack().width(Length::Fill).height(Length::Fill).align_x(Align::Center).align_y(Align::End).push(Element::new(Viewfinder { label: format!("{} × {}", a.w.round(), a.h.round()), layout: None })).push(bar).into()
    }
}

impl Recorder {
    /// The bar shown while recording: time, Pause or Resume, and Stop.
    fn recording_bar(&self) -> Element<Msg> {
        let paused = self.session.as_ref().is_some_and(|s| s.paused());
        let starting = self.session.is_none();
        let elapsed = self.session.as_ref().map_or(Duration::ZERO, |s| s.elapsed());
        let (dot, label) = if starting { (Tone::Muted, "Starting…".to_string()) } else if paused { (Tone::Warn, format!("Paused {}", clock(elapsed))) } else { (Tone::Bad, clock(elapsed)) };
        let pause = if paused { icon_button(icons::PLAY, 36.0).on_press_maybe((!starting).then_some(Msg::Resume)) } else { icon_button(icons::PAUSE, 36.0).on_press_maybe((!starting).then_some(Msg::Pause)) };
        let controls = row()
            .spacing(10.0)
            .align(Align::Center)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([16.0, 0.0])
            .push(icon(icons::CIRCLE).size(12.0).tone(dot))
            .push(text(label).mono().role(TextRole::Strong).no_wrap().width(Length::Fill))
            .push(pause)
            .push(Button::new(row().spacing(6.0).align(Align::Center).push(icon(icons::SQUARE).size(13.0)).push(text("Stop").role(TextRole::Strong))).kind(ButtonKind::Accent).padding([14.0, 8.0]).on_press_maybe((!starting).then_some(Msg::Stop)));
        stack().width(Length::Fill).height(Length::Fill).push(Element::new(Grip)).push(controls).into()
    }
}

/// The recording bar's background, which also drags the window.
struct Grip;

impl<M> Widget<M> for Grip {
    fn width(&self) -> Length {
        Length::Fill
    }

    fn height(&self) -> Length {
        Length::Fill
    }

    fn layout(&mut self, _cx: &mut Cx, limits: Limits) -> Size {
        limits.max
    }

    fn draw(&self, cx: &mut DrawCx) {
        let b = cx.bounds();
        let p = cx.theme().palette();
        // Opaque, whatever the glass setting: it sits over anything.
        cx.scene.fill(b.inset(1.0), (b.h * 0.5).min(18.0), p.surface, Some((1.0, p.line)));
    }

    fn event(&mut self, cx: &mut EventCx<M>, event: &Event) -> Status {
        match event {
            Event::PointerPressed { pos, button: PointerButton::Primary } if cx.bounds().contains(*pos) => {
                cx.window_request(WindowRequest::Drag);
                Status::Captured
            }
            _ => Status::Ignored,
        }
    }
}

impl Recorder {
    /// The main button: Record or Screenshot, whichever the user last reached for.
    fn primary_button(&self, enabled: bool) -> Element<Msg> {
        let (glyph, label, msg) = match self.intent {
            Intent::Record => (icons::VIDEO, "Record", Msg::Record),
            Intent::Screenshot => (icons::CAMERA, "Screenshot", Msg::Screenshot),
        };
        Button::new(row().spacing(8.0).align(Align::Center).push(icon(glyph).size(16.0)).push(text(label).role(TextRole::Strong))).kind(ButtonKind::Accent).on_press_maybe(enabled.then_some(msg)).into()
    }

    /// The other action, as a small button beside the main one.
    fn secondary_button(&self, enabled: bool) -> Element<Msg> {
        let (glyph, msg) = match self.intent {
            Intent::Record => (icons::CAMERA, Msg::Screenshot),
            Intent::Screenshot => (icons::VIDEO, Msg::Record),
        };
        icon_button(glyph, 34.0).on_press_maybe(enabled.then_some(msg)).into()
    }
}

/// The frame around what will be recorded: an outline with drag handles.
/// Dragging a handle or an edge resizes the window; dragging inside moves it.
struct Viewfinder {
    label: String,
    layout: Option<TextLayout>,
}

impl Viewfinder {
    /// The eight handles: corners and the middle of each side.
    fn handles(b: Rect) -> [(ResizeEdge, Point); 8] {
        let (l, r, t, m) = (b.x, b.right(), b.y, b.bottom());
        let c = b.center();
        [
            (ResizeEdge::NorthWest, Point::new(l, t)),
            (ResizeEdge::North, Point::new(c.x, t)),
            (ResizeEdge::NorthEast, Point::new(r, t)),
            (ResizeEdge::East, Point::new(r, c.y)),
            (ResizeEdge::SouthEast, Point::new(r, m)),
            (ResizeEdge::South, Point::new(c.x, m)),
            (ResizeEdge::SouthWest, Point::new(l, m)),
            (ResizeEdge::West, Point::new(l, c.y)),
        ]
    }

    /// The edge or corner a pointer position would resize, if it is on the outline.
    fn edge_at(b: Rect, p: Point) -> Option<ResizeEdge> {
        // Corners reach further than sides, so they are easy to catch.
        if let Some((edge, _)) = Self::handles(b).iter().step_by(2).find(|(_, h)| (p.x - h.x).abs() <= GRAB && (p.y - h.y).abs() <= GRAB) {
            return Some(*edge);
        }
        let near = GRAB * 0.5;
        if p.y - b.y <= near {
            Some(ResizeEdge::North)
        } else if b.bottom() - p.y <= near {
            Some(ResizeEdge::South)
        } else if p.x - b.x <= near {
            Some(ResizeEdge::West)
        } else if b.right() - p.x <= near {
            Some(ResizeEdge::East)
        } else {
            None
        }
    }
}

impl<M> Widget<M> for Viewfinder {
    fn width(&self) -> Length {
        Length::Fill
    }

    fn height(&self) -> Length {
        Length::Fill
    }

    fn layout(&mut self, cx: &mut Cx, limits: Limits) -> Size {
        self.layout = Some(cx.text().layout(&self.label, &TextStyle { size: 13.0, weight: 700, family: neo::FontFamily::Mono, ..Default::default() }, None));
        limits.max
    }

    fn draw(&self, cx: &mut DrawCx) {
        let b = cx.bounds();
        let p = cx.theme().palette();
        // A faint wash shows the frame is there without hiding what is under
        // it. A thin dark line inside the accent outline keeps the outline
        // visible over backgrounds of the same colour.
        cx.scene.fill(b, 0.0, p.accent.with_alpha(0.06), Some((BORDER, p.accent)));
        cx.scene.fill(b.inset(BORDER), 0.0, Color::TRANSPARENT, Some((1.0, Color::BLACK.with_alpha(0.35))));
        for (_, at) in Self::handles(b) {
            // Keep handles inside the window, where they can be drawn.
            let x = (at.x - HANDLE * 0.5).clamp(b.x, b.right() - HANDLE);
            let y = (at.y - HANDLE * 0.5).clamp(b.y, b.bottom() - HANDLE);
            cx.scene.fill(Rect::new(x, y, HANDLE, HANDLE), 2.0, Color::WHITE, Some((2.0, p.accent)));
        }
        if let Some(l) = &self.layout {
            let s = l.size();
            let pill = Rect::new((b.x + BORDER + 10.0).round(), (b.y + BORDER + 10.0).round(), s.w + 20.0, s.h + 10.0);
            if pill.right() < b.right() - 16.0 && pill.bottom() < b.bottom() - 16.0 {
                cx.scene.fill(pill, pill.h * 0.5, p.surface, Some((1.0, p.line)));
                cx.scene.text(l, Point::new(pill.x + 10.0, pill.y + 5.0), p.text);
            }
        }
    }

    fn event(&mut self, cx: &mut EventCx<M>, event: &Event) -> Status {
        let b = cx.bounds();
        match event {
            Event::PointerMoved { pos } if b.contains(*pos) => {
                cx.set_cursor(Self::edge_at(b, *pos).map_or(CursorIcon::Grab, CursorIcon::Resize));
                Status::Ignored
            }
            Event::PointerPressed { pos, button: PointerButton::Primary } if b.contains(*pos) => {
                cx.window_request(Self::edge_at(b, *pos).map_or(WindowRequest::Drag, WindowRequest::Resize));
                Status::Captured
            }
            _ => Status::Ignored,
        }
    }
}

/// How a window is asked for on the command line.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Choice<'a> {
    /// The system's own number for it, as `--list-windows` prints.
    Id(u64),
    /// The process it belongs to.
    Pid(u32),
    /// Its app's name, exactly, whatever the case.
    App(&'a str),
    /// Some of its app's name or of its title.
    Named(&'a str),
}

/// The window asked for, or why there is none. A process or an app with
/// several windows gives its largest, which is its main one. Something
/// only named gives the app that is called exactly that before one whose
/// name or title merely has it in it: `mira` is the app mira, not an
/// editor with a file of mira's open.
fn choose<'w>(windows: &'w [WindowInfo], choice: Choice) -> Result<&'w WindowInfo, String> {
    let largest = |of: &dyn Fn(&&WindowInfo) -> bool| windows.iter().filter(of).max_by(|a, b| (a.frame.w * a.frame.h).total_cmp(&(b.frame.w * b.frame.h)));
    let is = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let has = |a: &str, b: &str| a.to_lowercase().contains(&b.to_lowercase());
    match choice {
        Choice::Id(id) => windows.iter().find(|w| w.id == id).ok_or_else(|| format!("no window has the number {id}; --list-windows says which there are")),
        Choice::Pid(pid) => largest(&|w| w.pid == pid).ok_or_else(|| format!("process {pid} has no window on the screen")),
        Choice::App(name) => largest(&|w| is(&w.app, name)).ok_or_else(|| format!("no app called {name} has a window on the screen")),
        Choice::Named(text) => largest(&|w| is(&w.app, text)).or_else(|| largest(&|w| is(&w.title, text))).or_else(|| windows.iter().find(|w| has(&w.app, text))).or_else(|| windows.iter().find(|w| has(&w.title, text))).ok_or_else(|| format!("no window matches {text}")),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--snapshot") {
        snapshots(PathBuf::from(args.get(i + 1).cloned().unwrap_or_else(|| "target/snapshots".into())), args.get(i + 2).map(PathBuf::from));
        return;
    }
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1));
    // A copy started only to show a display its number: see `identify`.
    if let (Some(number), Some(place)) = (value("--identify").and_then(|n| n.parse().ok()), value("--place").and_then(|p| identify::place(p))) {
        if let Err(e) = neo::run(identify::Identify::new(number, place)) {
            eprintln!("neo-recorder: {e}");
        }
        return;
    }
    // One NeoCap keeps the tray, the keys and the background recording.
    // Opened again, that one shows its window; asked for something by a
    // script, a copy does it beside that one, without them.
    let running = neo_desktop::notify::answers(&inbox_file());
    let scripted = args.iter().any(|a| a.starts_with("--") && a != "--hidden");
    if running && !scripted && (args.iter().any(|a| a == "--hidden") || neo_desktop::notify::send_to(&inbox_file(), &neo_desktop::notify::Notification::new(SHOW, ""))) {
        return;
    }
    let mut app = Recorder::new(true);
    app.register_hotkey = !running;
    match value("--mode").map(String::as_str) {
        None => {}
        Some("screen") => app.mode = Mode::Screen,
        Some("window") => app.mode = Mode::Window,
        Some("area") => app.mode = Mode::Area,
        Some(other) => {
            eprintln!("neo-recorder: unknown mode {other}; use screen, window or area");
            std::process::exit(2);
        }
    }
    // `--list-windows` says what windows there are to choose from, a line
    // to each: its number, its process, its app and its title, with tabs between.
    if args.iter().any(|a| a == "--list-windows") {
        for w in &app.windows {
            println!("{}\t{}\t{}\t{}", w.id, w.pid, w.app, w.title);
        }
        return;
    }
    // A window chosen exactly, by its number, its process or its app's name, or loosely by some of its name.
    let wanted = [("--window-id", 0), ("--pid", 1), ("--app", 2), ("--window", 3)].into_iter().find_map(|(flag, how)| value(flag).map(|v| (how, v.as_str())));
    let mut chosen = None;
    if let Some((how, want)) = wanted {
        let choice = match (how, want.parse::<u64>()) {
            (0, Ok(id)) => Choice::Id(id),
            (1, Ok(pid)) => Choice::Pid(pid as u32),
            (0 | 1, Err(_)) => {
                eprintln!("neo-recorder: {want} is not a number");
                std::process::exit(2);
            }
            (2, _) => Choice::App(want),
            _ => Choice::Named(want),
        };
        match choose(&app.windows, choice) {
            Ok(window) => {
                app.mode = Mode::Window;
                app.selected = Some(window.id);
                chosen = Some(window.clone());
            }
            Err(why) => {
                eprintln!("neo-recorder: {why}");
                std::process::exit(2);
            }
        }
    }
    // A screenshot asked for with nothing to be shown, or with a file named for it,
    // is taken and that is all: no window, no waiting about afterwards. The file's
    // name is printed, and whether it worked is said by how it ends.
    let out = value("--out").map(PathBuf::from);
    if args.iter().any(|a| a == "--screenshot") && (out.is_some() || args.iter().any(|a| a == "--hidden")) {
        let dir = value("--dir").map(PathBuf::from).unwrap_or_else(|| app.shots_dir.clone());
        let path = out.unwrap_or_else(|| dir.join(format!("Neo Screenshot {}.png", chrono::Local::now().format("%Y-%m-%d at %H.%M.%S"))));
        let target = chosen.map_or(Target::Screen, Target::Window);
        match capture::screenshot(&target, Options::default(), &path) {
            Ok(saved) => {
                println!("{}", saved.path.display());
                return;
            }
            Err(why) => {
                eprintln!("neo-recorder: {why}");
                std::process::exit(1);
            }
        }
    }
    app.auto_record = args.iter().any(|a| a == "--record");
    app.auto_shot = args.iter().any(|a| a == "--screenshot");
    app.shown = !args.iter().any(|a| a == "--hidden");
    // On unless it has been turned off. Only an installed copy sets startup
    // up by itself; a development build changes it only when asked, so it
    // never replaces the installed app's startup item with its own path.
    app.autostart = settings::load().unwrap_or_else(settings::installed);
    app.replay_minutes = settings::replay();
    app.replay_on = settings::replay_on();
    app.system_sound = settings::system_sound();
    (app.replay_system_sound, app.replay_microphone) = settings::replay_sounds();
    app.displays = capture::displays();
    app.keys = capture_keys::load();
    if settings::installed() {
        app.apply_autostart();
    }
    if let Some(dir) = value("--dir") {
        app.dir = PathBuf::from(dir);
        app.shots_dir = PathBuf::from(dir);
    }
    app.include_bar = args.iter().any(|a| a == "--include-bar");
    // Leave the clipboard alone, for scripts that only want the file.
    if args.iter().any(|a| a == "--no-copy") {
        app.copy_shots = false;
    }
    app.gif = args.iter().any(|a| a == "--gif");
    app.microphone = args.iter().any(|a| a == "--mic");
    app.stop_after = value("--for").and_then(|s| s.parse::<f32>().ok()).filter(|s| *s > 0.0).map(Duration::from_secs_f32);
    if let Err(e) = neo::run(app) {
        eprintln!("neo-recorder: {e}");
        std::process::exit(1);
    }
}

fn snapshots(dir: PathBuf, recordings: Option<PathBuf>) {
    use neo::testing::Harness;
    std::fs::create_dir_all(&dir).expect("create snapshot dir");
    let screen = Size::new(1920.0, 1080.0);
    let shots: [(&str, Size, neo_desktop::SchemePref); 6] = [
        ("recorder-pane", screen, neo_desktop::SchemePref::Dark),
        ("recorder-window", screen, neo_desktop::SchemePref::Light),
        ("recorder-settings", screen, neo_desktop::SchemePref::Dark),
        ("recorder-player", screen, neo_desktop::SchemePref::Dark),
        ("recorder-area", FRAME, neo_desktop::SchemePref::Dark),
        ("recorder-done", screen, neo_desktop::SchemePref::Light),
    ];
    for (name, size, scheme) in shots {
        let mut app = Recorder::new(false);
        app.desktop.appearance.scheme = scheme;
        app.desktop.appearance.reduce_motion = true;
        app.frame = Rect::new(200.0, 160.0, size.w, size.h);
        app.selected = app.windows.first().map(|w| w.id);
        // With the background recording on, and two displays to choose between.
        (app.replay_minutes, app.replay_system_sound) = (5, true);
        app.displays = vec![(0, (0, 0, 2560, 1440)), (1, (2560, 0, 2560, 1440))];
        // The recordings in the folder given, looked into here and now.
        if let Some(recordings) = &recordings {
            app.dir = recordings.clone();
        }
        app.refresh_library();
        for clip in app.clips.clone() {
            let look = library::look(&clip.path);
            app.update(Msg::Looked(clip.path, clip.bytes, look));
        }
        match name {
            "recorder-window" => app.mode = Mode::Window,
            "recorder-area" => app.mode = Mode::Area,
            "recorder-settings" => app.page = Page::Settings,
            "recorder-player" => {
                if let Some(clip) = app.clips.first().cloned() {
                    app.muted = true;
                    app.update(Msg::Watch(clip.path));
                }
            }
            "recorder-done" => app.phase = Phase::Done(Saved { path: recordings_dir().join(format!("Neo Recording 2026-10-04 at 14.32.05.{}", capture::EXTENSION)), bytes: 4_812_000, length: Duration::from_secs(83) }),
            _ => {}
        }
        let mut h = Harness::new(app, size).expect("GPU");
        if name == "recorder-player" {
            // Play for a moment, and say how it went.
            for _ in 0..60 {
                std::thread::sleep(Duration::from_millis(25));
                h.app_mut().update(Msg::PlayerTick);
            }
            if let Some(w) = &h.app().watching {
                println!("played to {:.2} of {:.2}, playing {}, frame {:?}, error {:?}", w.position, w.duration, w.playing, w.frame.as_ref().map(|f| (f.width(), f.height())), w.error);
            }
        }
        let path = dir.join(format!("{name}.png"));
        h.save_png(&path, 1.0).expect("write png");
        println!("wrote {}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recorder() -> Recorder {
        let mut r = Recorder::new(false);
        r.windows = vec![WindowInfo { id: 7, pid: 0, app: "Files".into(), title: "Home".into(), frame: Rect::new(10.0, 20.0, 800.0, 600.0) }];
        r
    }

    fn geometry(frame: Rect) -> WindowGeometry {
        WindowGeometry { frame, screen: Rect::new(0.0, 0.0, 1512.0, 982.0), scale: 2.0 }
    }

    #[test]
    fn the_background_recording_has_sounds_of_its_own() {
        let mut r = recorder();
        r.replay_system_sound = true;
        r.update(Msg::Microphone(true));
        assert!(r.microphone && !r.replay_microphone, "a recording's microphone is not the background recording's");
        r.update(Msg::ReplayMicrophone(true));
        r.update(Msg::ReplaySystemSound(false));
        assert!(r.replay_microphone && !r.replay_system_sound);
        r.update(Msg::Microphone(false));
        assert!(!r.microphone && r.replay_microphone && !r.system_sound, "and the other way about");
    }

    #[test]
    fn targets_follow_the_mode() {
        let mut r = recorder();
        assert_eq!(r.target(), Ok(Target::Screen));
        r.update(Msg::Mode(Mode::Window));
        r.windows = recorder().windows;
        assert!(r.target().is_err(), "a window must be chosen first");
        r.update(Msg::Select(7));
        assert!(matches!(r.target(), Ok(Target::Window(w)) if w.id == 7));
        r.update(Msg::Mode(Mode::Area));
        r.update(Msg::Geometry(geometry(Rect::new(100.0, 50.0, 600.0, 400.0))));
        // The outline is left out.
        assert_eq!(r.target(), Ok(Target::Area(Rect::new(103.0, 53.0, 594.0, 394.0))));
        r.update(Msg::Geometry(geometry(Rect::new(0.0, 0.0, 36.0, 80.0))));
        assert!(r.target().is_err(), "a sliver is refused");
    }

    #[test]
    fn the_window_changes_shape_with_the_state() {
        let mut r = recorder();
        r.update(Msg::Geometry(geometry(Rect::new(100.0, 50.0, 600.0, 400.0))));
        let pane = r.window_state();
        assert!(pane.visible && pane.bare && pane.always_on_top && pane.hidden_from_capture, "the pane is over everything and in no recording");
        assert_eq!((pane.position, pane.size), (Some(Point::new(0.0, 0.0)), Some(Size::new(1512.0, 982.0))), "a window over the whole display");
        assert_eq!(r.frame, Rect::ZERO, "the pane's window is not the area to record");
        r.update(Msg::Mode(Mode::Area));
        let frame = r.window_state();
        assert!(frame.bare && frame.always_on_top && !frame.hidden_from_capture, "the area frame floats over what it frames");
        assert_eq!(frame.size, Some(FRAME));
        assert_eq!(frame.position, Some(Point::new(376.0, 231.0)), "in the middle of the screen");
        // Dragged elsewhere, it is not pulled back; and it comes up there again.
        r.update(Msg::Geometry(geometry(Rect::new(40.0, 30.0, 760.0, 520.0))));
        assert_eq!(r.window_state().position, frame.position, "the window is not moved while it is being dragged");
        r.update(Msg::Mode(Mode::Screen));
        assert_eq!(r.window_state().size, Some(Size::new(1512.0, 982.0)), "and back to the pane");
        r.update(Msg::Mode(Mode::Area));
        assert_eq!(r.window_state().position, Some(Point::new(40.0, 30.0)));
    }

    #[test]
    fn recording_shows_a_bar_clear_of_the_picture() {
        let mut r = recorder();
        r.update(Msg::Mode(Mode::Area));
        r.update(Msg::Geometry(geometry(Rect::new(300.0, 200.0, 600.0, 400.0))));
        r.update(Msg::Record);
        let s = r.window_state();
        assert!(s.visible && s.bare && s.hidden_from_capture && s.always_on_top);
        assert_eq!(s.size, Some(BAR));
        // Centred under the area, just below its bottom edge.
        assert_eq!(s.position, Some(Point::new(450.0, 607.0)));
        // An area at the bottom of the screen pushes the bar above it.
        r.subject = Some(Rect::new(300.0, 500.0, 600.0, 470.0));
        assert_eq!(r.bar_origin(), Point::new(450.0, 430.0));
        // Full screen: bottom centre.
        r.subject = None;
        assert_eq!(r.bar_origin(), Point::new(606.0, 826.0));
        // The bar's own geometry must not replace the framed area.
        r.update(Msg::Geometry(geometry(Rect::new(450.0, 607.0, 300.0, 60.0))));
        assert_eq!(r.frame, Rect::new(300.0, 200.0, 600.0, 400.0));
        assert_eq!(r.home, Some(Point::new(300.0, 200.0)), "the window returns here afterwards");
    }

    #[test]
    fn the_shortcut_shows_hides_and_cancels() {
        let mut r = recorder();
        r.update(Msg::Hotkey);
        assert!(!r.window_state().visible, "pressed while showing: hide");
        r.update(Msg::Hotkey);
        assert!(r.window_state().visible && r.pane_up() && r.mode == Mode::Screen, "pressed while hidden: the pane comes out, set to the whole screen");
        // Whatever was chosen last time, the shortcut starts from the screen.
        r.update(Msg::Mode(Mode::Area));
        r.update(Msg::Hotkey);
        r.update(Msg::Hotkey);
        assert_eq!((r.mode, r.intent), (Mode::Screen, Intent::Record));
        r.update(Msg::Record);
        assert!(matches!(r.phase, Phase::Starting(Target::Screen)));
        r.update(Msg::Hotkey);
        assert_eq!(r.phase, Phase::Idle, "pressed before capture began: cancel");
        assert!(r.on_close().is_some_and(|m| matches!(m, Msg::Quit)), "with no shortcut, closing quits");
    }

    #[test]
    fn the_outline_resizes_and_the_inside_moves() {
        let b = Rect::new(0.0, 0.0, 400.0, 300.0);
        assert_eq!(Viewfinder::edge_at(b, Point::new(3.0, 4.0)), Some(ResizeEdge::NorthWest));
        assert_eq!(Viewfinder::edge_at(b, Point::new(390.0, 292.0)), Some(ResizeEdge::SouthEast));
        assert_eq!(Viewfinder::edge_at(b, Point::new(200.0, 2.0)), Some(ResizeEdge::North));
        assert_eq!(Viewfinder::edge_at(b, Point::new(397.0, 150.0)), Some(ResizeEdge::East));
        assert_eq!(Viewfinder::edge_at(b, Point::new(200.0, 150.0)), None, "the middle drags the window");
    }

    #[test]
    fn the_tray_menu_drives_the_recorder() {
        let mut r = recorder();
        r.shown = false;
        r.update(Msg::Tray(TrayAction::Show));
        assert!(r.window_state().visible);
        r.update(Msg::Tray(TrayAction::ToggleRecording));
        assert!(matches!(r.phase, Phase::Starting(Target::Screen)), "Start Recording begins with the current mode");
        assert!(r.tray_state.recording, "the tray shows the recording state");
        // With no window chosen, starting from the tray brings the window up to explain.
        let mut r = recorder();
        r.mode = Mode::Window;
        r.shown = false;
        r.update(Msg::Tray(TrayAction::ToggleRecording));
        assert!(matches!(r.phase, Phase::Failed(_)) && r.window_state().visible);
        r.update(Msg::Tray(TrayAction::Quit));
        assert!(r.should_exit());
    }

    #[test]
    fn reads_the_startup_setting() {
        assert_eq!(settings::parse("# NeoCap settings.\nlaunch-at-startup = false\n"), Some(false));
        assert_eq!(settings::parse("launch-at-startup = true"), Some(true));
        assert_eq!(settings::parse(""), None, "never chosen: the default applies");
        assert!(!settings::installed(), "a test binary lives in Cargo's target folder");
    }

    #[test]
    fn the_screenshot_shortcut_goes_straight_to_dragging_out_an_area() {
        if !capture::can_pick() {
            return;
        }
        let mut r = recorder();
        r.shown = false;
        r.update(Msg::ScreenshotHotkey);
        assert_eq!(r.phase, Phase::Picking);
        assert!(!r.window_state().visible, "no window: just the mouse");
        // Letting go with an area dragged out gives a picture, like any screenshot.
        let saved = Saved { path: "/tmp/shot.png".into(), bytes: 10, length: Duration::ZERO };
        r.update(Msg::Picked(Some(Ok(saved.clone()))));
        assert_eq!(r.phase, Phase::Done(saved));
        assert!(r.window_state().visible);
        // Escape backs out, and nothing appears.
        let mut r = recorder();
        r.shown = false;
        r.update(Msg::ScreenshotHotkey);
        r.update(Msg::Picked(None));
        assert_eq!(r.phase, Phase::Idle);
        assert!(!r.window_state().visible);
        // The system refusing is an error to show.
        let mut r = recorder();
        r.update(Msg::ScreenshotHotkey);
        r.update(Msg::Picked(Some(Err("no permission".into()))));
        assert_eq!(r.phase, Phase::Failed("no permission".into()));
    }

    #[test]
    fn s_while_dragging_opens_the_window_for_other_choices() {
        if !capture::can_pick() {
            return;
        }
        for again in [Msg::PickMore, Msg::ScreenshotHotkey] {
            let mut r = recorder();
            r.shown = false;
            r.update(Msg::ScreenshotHotkey);
            r.update(again);
            assert!(r.window_state().visible && r.pane_up(), "the pane, not the frame");
            assert_eq!((r.phase.clone(), r.mode, r.intent), (Phase::Idle, Mode::Screen, Intent::Screenshot));
            // Enter there takes a screenshot, not a recording.
            let enter = KeyEvent { key: Key::Enter, pressed: true, repeat: false, modifiers: Default::default(), text: None };
            assert!(matches!(r.on_key(&enter), Some(Msg::Screenshot)));
            // The crosshair that was taken down reports back later: ignored.
            r.update(Msg::Picked(None));
            assert!(r.window_state().visible && r.phase == Phase::Idle);
            // And pressing the shortcut from the window starts over with the mouse.
            r.update(Msg::ScreenshotHotkey);
            assert_eq!(r.phase, Phase::Picking);
        }
        // `S` at any other time does nothing.
        let mut r = recorder();
        r.update(Msg::PickMore);
        assert_eq!(r.phase, Phase::Idle);
    }

    #[test]
    fn a_screenshot_flashes_the_screen_then_says_where_it_went() {
        let mut r = recorder();
        r.desktop.appearance.reduce_motion = false;
        r.shown = false;
        r.update(Msg::Geometry(geometry(Rect::new(100.0, 50.0, 600.0, 400.0))));
        let screen = r.screen;
        assert!(screen != Rect::ZERO);
        let saved = Saved { path: "/tmp/shot.png".into(), bytes: 10, length: Duration::ZERO };
        r.update(Msg::Finished(Ok(saved.clone())));
        assert_eq!(r.phase, Phase::Flash(saved.clone()));
        let w = r.window_state();
        assert!(w.visible && w.bare && w.always_on_top && w.passive, "over everything, without taking the keyboard");
        assert_eq!((w.position, w.size), (Some(Point::new(screen.x, screen.y)), Some(Size::new(screen.w, screen.h))), "the whole screen");
        assert!(w.hidden_from_capture, "and it must not show up in the next picture");
        let bright = r.flash_strength();
        assert!(bright > 0.3, "starts strong: {bright}");
        // The fade is timed from the first tick after the window is up.
        assert_eq!(r.flash_from, None);
        r.update(Msg::FlashTick);
        assert!(r.flash_from.is_some() && matches!(r.phase, Phase::Flash(_)));
        // Part-way through it has faded, and it is still a flash.
        r.flash_from = Some(Instant::now() - FLASH / 2);
        r.update(Msg::FlashTick);
        assert!(matches!(r.phase, Phase::Flash(_)) && r.flash_strength() < bright / 2.0);
        // When it is over, the news is given. With no NeoShell to show it,
        // NeoCap's own window does.
        r.flash_from = Some(Instant::now() - FLASH);
        r.update(Msg::FlashTick);
        assert_eq!(r.phase, Phase::Done(saved));
        assert!(r.window_state().visible && !r.window_state().passive);
    }

    #[test]
    fn the_flash_draws_plain_white_and_nothing_else() {
        use neo::testing::Harness;
        let mut r = recorder();
        r.desktop.appearance.reduce_motion = false;
        // Coming from an area screenshot, which is when the frame could be drawn by mistake.
        r.mode = Mode::Area;
        r.update(Msg::Geometry(geometry(Rect::new(100.0, 50.0, 600.0, 400.0))));
        r.update(Msg::Finished(Ok(Saved { path: "/tmp/shot.png".into(), bytes: 10, length: Duration::ZERO })));
        assert!(matches!(r.phase, Phase::Flash(_)));
        // Hold the flash at its start, however long the first frame takes to draw.
        r.flash_from = Some(Instant::now() + Duration::from_secs(60));
        let size = Size::new(400.0, 300.0);
        let mut h = Harness::new(r, size).unwrap();
        let px = h.render(1.0);
        let at = |x: usize, y: usize| {
            let i = (y * 400 + x) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        let middle = at(200, 150);
        assert_eq!(&middle[..3], [255, 255, 255], "white");
        assert!(middle[3] > 20 && middle[3] < 160, "see-through, so the screen shows under it: alpha {}", middle[3]);
        // The same everywhere: no frame around the edge, no handles, no controls.
        for (x, y) in [(0, 0), (399, 0), (0, 299), (399, 299), (200, 2), (2, 150), (200, 280)] {
            assert_eq!(at(x, y), middle, "at {x},{y}");
        }
    }

    #[test]
    fn with_motion_reduced_there_is_no_flash_and_recordings_never_flash() {
        let saved = Saved { path: "/tmp/shot.png".into(), bytes: 10, length: Duration::ZERO };
        let mut r = recorder();
        r.desktop.appearance.reduce_motion = true;
        r.update(Msg::Geometry(geometry(Rect::new(100.0, 50.0, 600.0, 400.0))));
        r.update(Msg::Finished(Ok(saved.clone())));
        assert_eq!(r.phase, Phase::Done(saved));
        // A recording has a length, and goes straight to its window.
        let mut r = recorder();
        r.shown = false;
        r.desktop.appearance.reduce_motion = false;
        r.update(Msg::Geometry(geometry(Rect::new(100.0, 50.0, 600.0, 400.0))));
        let film = Saved { path: "/tmp/film.mov".into(), bytes: 10, length: Duration::from_secs(3) };
        r.update(Msg::Finished(Ok(film.clone())));
        assert_eq!(r.phase, Phase::Done(film));
    }

    /// A recorder that draws its own selection, on a screen of known size.
    fn overlaying() -> Recorder {
        let mut r = recorder();
        r.own_overlay = true;
        r.shown = false;
        r.update(Msg::Geometry(WindowGeometry { frame: Rect::new(100.0, 100.0, 400.0, 300.0), screen: Rect::new(0.0, 25.0, 800.0, 500.0), scale: 2.0 }));
        r
    }

    #[test]
    fn a_window_is_chosen_exactly_from_the_command_line() {
        let window = |id, pid, app: &str, title: &str, w| WindowInfo { id, pid, app: app.into(), title: title.into(), frame: Rect::new(0.0, 0.0, w, 400.0) };
        let windows = [window(11, 500, "Code", "main.rs — mira", 900.0), window(12, 620, "mira", "mira", 800.0), window(13, 620, "mira", "Signals", 300.0), window(14, 700, "Safari", "Mira (given name) - Wikipedia", 1000.0)];
        let id = |c| choose(&windows, c).map(|w| w.id);
        assert_eq!(id(Choice::Id(13)), Ok(13));
        assert_eq!(id(Choice::Pid(620)), Ok(12), "a process's largest window");
        assert_eq!(id(Choice::App("MIRA")), Ok(12), "the app called that, not one with it in a title");
        // Only named: the app of exactly that name comes before anything that merely mentions it.
        assert_eq!(id(Choice::Named("mira")), Ok(12));
        assert_eq!((id(Choice::Named("signals")), id(Choice::Named("wikipedia")), id(Choice::Named("cod"))), (Ok(13), Ok(14), Ok(11)));
        for (none, why) in [(Choice::Id(99), "no window has the number 99"), (Choice::Pid(1), "process 1 has no window"), (Choice::App("mir"), "no app called mir"), (Choice::Named("zzz"), "no window matches zzz")] {
            assert!(choose(&windows, none).unwrap_err().contains(why), "{none:?}");
        }
    }

    #[test]
    fn the_screen_is_taken_as_it_stood_and_the_picture_is_cut_from_that() {
        let dir = std::env::temp_dir().join(format!("neo-cap-frozen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The display as it stood: 800 by 525 points with its menu bar, two pixels to a point,
        // each pixel saying where it is.
        let (w, h) = (1600u32, 1050u32);
        let rgba: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [(x / 8) as u8, (y / 8) as u8, 9, 255])).collect();
        let file = dir.join("still.png");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(&file).unwrap()), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(&rgba).unwrap();
        let still = capture::Still { file: file.clone(), width: w, height: h, rgba, corner: (0.0, 0.0) };
        std::fs::copy(&file, dir.join("still-again.png")).unwrap();

        let mut r = overlaying();
        r.shots_dir = dir.join("shots");
        r.copy_shots = false;
        r.update(Msg::ScreenshotHotkey);
        // While the screen is being taken, nothing of NeoCap's is over it to be taken too.
        r.stilling = true;
        assert!(!r.window_state().visible);
        r.update(Msg::Still(Ok(still.clone())));
        assert!(r.window_state().visible && r.still.is_some() && !r.stilling, "then it is shown in the screen's place");
        // Each thing in the still is drawn exactly over the thing itself: the overlay begins under
        // the menu bar, so its top row is the still's 25th point down, not its first.
        r.update(Msg::PickDrag(Point::new(40.0, 10.0), Point::new(300.0, 200.0)));
        let mut h = neo::testing::Harness::new(r, Size::new(800.0, 500.0)).expect("a GPU adapter is required for these tests");
        let px = h.render(1.0);
        let at = |x: usize, y: usize| [px[(y * 800 + x) * 4], px[(y * 800 + x) * 4 + 1], px[(y * 800 + x) * 4 + 2]];
        let near = |got: [u8; 3], want: [u8; 3]| got.iter().zip(want).all(|(g, w)| (*g as i32 - w as i32).abs() <= 2);
        assert!(near(at(100, 20), [25, 11, 9]), "inside the area, undimmed: the still at 100, 45 points: {:?}", at(100, 20));
        assert!(near(at(200, 100), [50, 31, 9]), "{:?}", at(200, 100));
        let mut r = std::mem::replace(h.app_mut(), recorder());
        drop(h);
        // (Off the harness again, with nothing to report back to: what follows happens in place.)
        r.proxy = None;
        r.update(Msg::PickCancel);
        assert!(!file.exists());
        std::fs::copy(dir.join("still-again.png"), &file).unwrap();
        r.update(Msg::ScreenshotHotkey);
        r.update(Msg::Still(Ok(still.clone())));
        // An area dragged out is cut from that picture: nothing is taken again.
        r.update(Msg::PickDrag(Point::new(100.0, 50.0), Point::new(300.0, 200.0)));
        r.update(Msg::PickDrop);
        let (Phase::Flash(_) | Phase::Done(_)) = r.phase.clone() else { panic!("saved at once, not waiting to shoot: {:?}", r.phase) };
        let saved: Vec<_> = std::fs::read_dir(dir.join("shots")).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(saved.len(), 1);
        let (pw, ph, pixels) = capture::read_png(&saved[0]).unwrap();
        assert_eq!((pw, ph), (400, 300), "200 by 150 points, at two pixels to a point");
        // The overlay begins 25 points down, under the menu bar, and the still does not:
        // what was dragged over is 25 points further down the still than down the overlay.
        assert_eq!((&pixels[..3], &pixels[pixels.len() - 4..pixels.len() - 1]), (&[25u8, 18, 9][..], &[74u8, 56, 9][..]), "from 200, 150 in the picture to 599, 449");
        assert!(!file.exists() && r.still.is_none(), "and the picture of the whole screen is let go");

        // Backed out of, it is let go too; and one that arrives after the choosing is over is not kept.
        for late in [false, true] {
            let again = dir.join(format!("again-{late}.png"));
            std::fs::copy(&saved[0], &again).unwrap();
            let still = capture::Still { file: again.clone(), ..still.clone() };
            let mut r = overlaying();
            r.update(Msg::ScreenshotHotkey);
            if late {
                r.update(Msg::PickCancel);
                r.update(Msg::Still(Ok(still)));
            } else {
                r.update(Msg::Still(Ok(still)));
                r.update(Msg::PickCancel);
            }
            assert!(!again.exists() && r.still.is_none() && r.phase == Phase::Idle, "late: {late}");
        }
        // If the screen could not be taken, the area is chosen over it as it moves, as it used to be.
        let mut r = overlaying();
        r.update(Msg::ScreenshotHotkey);
        r.stilling = true;
        r.update(Msg::Still(Err("no permission".into())));
        assert!(r.window_state().visible && r.still.is_none());
        r.update(Msg::PickDrag(Point::new(100.0, 50.0), Point::new(300.0, 200.0)));
        r.update(Msg::PickDrop);
        assert!(matches!(r.phase, Phase::Shooting(_)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dragging_on_the_dimmed_screen_takes_a_picture_of_that_area() {
        let mut r = overlaying();
        r.update(Msg::ScreenshotHotkey);
        assert_eq!(r.phase, Phase::Picking);
        let s = r.window_state();
        assert!(s.visible && s.bare && s.always_on_top && s.hidden_from_capture && !s.passive, "over everything, and taking the mouse");
        assert_eq!((s.position, s.size), (Some(Point::new(0.0, 25.0)), Some(Size::new(800.0, 500.0))), "the whole screen");
        // Dragged up and to the left: the area is the same either way, and
        // is in the screen's coordinates, not the overlay's.
        r.update(Msg::PickDrag(Point::new(300.0, 200.0), Point::new(300.0, 200.0)));
        r.update(Msg::PickDrag(Point::new(300.0, 200.0), Point::new(100.0, 50.0)));
        r.update(Msg::PickDrop);
        assert_eq!(r.phase, Phase::Shooting(Target::Area(Rect::new(100.0, 75.0, 200.0, 150.0))));
        assert!(!r.window_state().visible, "the overlay is gone before the picture is taken");
        assert_eq!(r.frame, Rect::ZERO, "the overlay's size is not taken for the frame's");
        // The picture arrives like any other screenshot.
        let saved = Saved { path: "/tmp/shot.png".into(), bytes: 10, length: Duration::ZERO };
        r.update(Msg::Finished(Ok(saved.clone())));
        assert!(matches!(r.phase, Phase::Flash(_) | Phase::Done(_)));
    }

    #[test]
    fn the_area_is_counted_from_where_the_overlay_really_is() {
        // The system puts the overlay under the menu bar, 38 points down
        // from where it was asked to be, and says so.
        let mut r = overlaying();
        r.update(Msg::ScreenshotHotkey);
        r.update(Msg::Geometry(WindowGeometry { frame: Rect::new(0.0, 63.0, 800.0, 462.0), screen: Rect::new(0.0, 25.0, 800.0, 500.0), scale: 2.0 }));
        r.update(Msg::PickDrag(Point::new(100.0, 50.0), Point::new(300.0, 200.0)));
        r.update(Msg::PickDrop);
        assert_eq!(r.phase, Phase::Shooting(Target::Area(Rect::new(100.0, 113.0, 200.0, 150.0))), "what was dragged over, not a strip above it");
        assert_eq!(r.frame, Rect::ZERO, "and the overlay's frame is still not taken for the window's");
        // The next time starts afresh, in case the screen has changed.
        r.update(Msg::Finished(Err("no picture".into())));
        r.shown = false;
        r.update(Msg::ScreenshotHotkey);
        assert_eq!(r.overlay_at, None);
    }

    #[test]
    fn the_dimmed_screen_can_be_backed_out_of() {
        // A click with no drag, Escape, and S for the window instead.
        let mut r = overlaying();
        r.update(Msg::ScreenshotHotkey);
        r.update(Msg::PickDrag(Point::new(50.0, 50.0), Point::new(51.0, 50.0)));
        r.update(Msg::PickDrop);
        assert_eq!(r.phase, Phase::Idle);
        assert!(!r.window_state().visible && !r.overlay);

        r.update(Msg::ScreenshotHotkey);
        let escape = KeyEvent { key: Key::Escape, pressed: true, repeat: false, modifiers: Default::default(), text: None };
        assert!(matches!(r.on_key(&escape), Some(Msg::PickCancel)));
        r.update(Msg::PickCancel);
        assert_eq!(r.phase, Phase::Idle);
        assert!(!r.window_state().visible);

        r.update(Msg::ScreenshotHotkey);
        r.update(Msg::PickDrag(Point::new(50.0, 50.0), Point::new(200.0, 200.0)));
        r.update(Msg::PickMore);
        assert_eq!((r.phase.clone(), r.mode, r.intent), (Phase::Idle, Mode::Screen, Intent::Screenshot));
        assert!(r.window_state().visible && r.pane_up() && r.drag.is_none(), "the pane, not the overlay");
        // A drop that arrives late does nothing.
        r.update(Msg::PickDrop);
        assert_eq!(r.phase, Phase::Idle);
        // Without a screen size to cover, the system's crosshair is used.
        let mut r = recorder();
        r.own_overlay = true;
        r.shown = false;
        r.update(Msg::ScreenshotHotkey);
        assert!(!r.overlay);
    }

    #[test]
    fn the_screen_is_dimmed_except_for_the_area_dragged_out() {
        use neo::testing::Harness;
        let mut r = overlaying();
        r.update(Msg::ScreenshotHotkey);
        let size = Size::new(800.0, 500.0);
        let mut h = Harness::new(r, size).unwrap();
        let at = |px: &[u8], x: usize, y: usize| px[(y * 800 + x) * 4 + 3];
        let px = h.render(1.0);
        let dim = at(&px, 400, 250);
        assert!(dim > 60 && dim < 160, "dimmed, and still seen through: {dim}");
        assert_eq!(at(&px, 10, 10), dim, "all of it");
        // Press, drag and let go, as the mouse would.
        h.event(Event::PointerPressed { pos: Point::new(200.0, 100.0), button: PointerButton::Primary });
        h.move_to(Point::new(500.0, 300.0));
        assert_eq!(h.cursor(), CursorIcon::Crosshair);
        let px = h.render(1.0);
        assert_eq!(at(&px, 350, 200), 0, "nothing is drawn over the area chosen");
        for (x, y) in [(100, 200), (600, 200), (350, 50), (350, 400), (10, 10), (790, 490)] {
            assert_eq!(at(&px, x, y), dim, "({x}, {y}) is outside it, and stays dim");
        }
        h.event(Event::PointerReleased { pos: Point::new(500.0, 300.0), button: PointerButton::Primary });
        assert_eq!(h.app().phase, Phase::Shooting(Target::Area(Rect::new(200.0, 125.0, 300.0, 200.0))));
    }

    #[test]
    fn the_shortcuts_leave_a_recording_alone() {
        let mut r = recorder();
        r.phase = Phase::Recording;
        r.update(Msg::ScreenshotHotkey);
        assert_eq!(r.phase, Phase::Recording, "not while something is being recorded");
        // The recording shortcut still comes up ready to record the screen.
        let mut r = recorder();
        r.shown = false;
        r.update(Msg::Hotkey);
        assert!(r.window_state().visible && r.pane_up() && r.mode == Mode::Screen && r.intent == Intent::Record);
    }

    fn press(key: Key, ctrl: bool, alt: bool) -> KeyEvent {
        KeyEvent { key, pressed: true, repeat: false, modifiers: neo::Modifiers { ctrl, alt, shift: false, logo: false }, text: None }
    }

    #[test]
    fn shortcuts_are_chosen_by_pressing_them() {
        let mut r = recorder();
        r.update(Msg::Show(Page::Settings));
        r.update(Msg::Rebind(Some(Action::SaveReplay)));
        // Ctrl on its own is only the beginning; a letter alone is typing.
        r.update(Msg::Captured(press(Key::Other, true, false)));
        assert!(r.rebinding.is_some() && r.key_note.is_none());
        r.update(Msg::Captured(press(Key::Character("k".into()), false, false)));
        assert!(r.rebinding.is_some() && r.key_note.as_deref().is_some_and(|n| n.contains("Hold")), "{:?}", r.key_note);
        // The keys of another action are not given to two.
        let taken = Action::Open.default_keys();
        r.update(Msg::Captured(KeyEvent { modifiers: neo::Modifiers { ctrl: taken.ctrl, alt: taken.alt, shift: taken.shift, logo: taken.logo }, ..press(Key::Character("r".into()), false, false) }));
        assert!(r.rebinding.is_some() && r.key_note.as_deref().is_some_and(|n| n.contains("already")), "{:?}", r.key_note);
        r.update(Msg::Captured(press(Key::F(10), false, true)));
        assert_eq!(r.keys[Action::SaveReplay.index()].as_ref().map(Combo::written), Some("Alt+F10".into()));
        assert!(r.rebinding.is_none() && r.key_note.is_none());
        // Esc keeps what there was, and the page stays; Delete turns it off.
        r.update(Msg::Rebind(Some(Action::SaveReplay)));
        r.update(Msg::Captured(press(Key::Escape, false, false)));
        assert!(r.rebinding.is_none() && r.keys[Action::SaveReplay.index()].is_some() && r.page == Page::Settings);
        r.update(Msg::Rebind(Some(Action::SaveReplay)));
        r.update(Msg::Captured(press(Key::Delete, false, false)));
        assert!(r.keys[Action::SaveReplay.index()].is_none() && r.key_name(Action::SaveReplay).is_none());
        r.update(Msg::ResetKeys);
        assert_eq!(r.keys, Action::ALL.map(|a| Some(a.default_keys())));
        // Put away part way through choosing, nothing is left waiting for keys.
        r.update(Msg::Rebind(Some(Action::Open)));
        r.update(Msg::Hide);
        assert!(r.rebinding.is_none() && r.page == Page::Main);
    }

    #[test]
    fn while_choosing_the_keys_go_to_the_choice_and_not_to_the_pane() {
        let mut r = recorder();
        r.desktop.appearance.reduce_motion = true;
        r.update(Msg::Show(Page::Settings));
        r.update(Msg::Rebind(Some(Action::Screenshot)));
        let mut h = neo::testing::Harness::new(r, Size::new(1280.0, 800.0)).expect("a GPU adapter is required for these tests");
        let _ = h.render(1.0);
        // Esc would close the settings, and here only leaves off choosing.
        h.key(Key::Escape, Default::default());
        assert!(h.app().rebinding.is_none() && h.app().page == Page::Settings && h.app().shown);
        h.key(Key::Escape, Default::default());
        assert_eq!(h.app().page, Page::Main, "and then it does");
        h.app_mut().update(Msg::Show(Page::Settings));
        h.app_mut().update(Msg::Rebind(Some(Action::Screenshot)));
        let _ = h.render(1.0);
        h.key(Key::F(8), Default::default());
        assert_eq!(h.app().keys[Action::Screenshot.index()].as_ref().map(Combo::written), Some("F8".into()));
    }

    #[test]
    fn the_pane_goes_when_something_else_is_turned_to() {
        let mut r = recorder();
        r.update(Msg::Focus(true));
        r.update(Msg::Focus(false));
        assert!(!r.window_state().visible);
        // Never having had the keyboard, it is not lost.
        let mut r = recorder();
        r.update(Msg::Focus(false));
        assert!(r.window_state().visible);
        // The frame and the recording bar stay whatever is turned to.
        let mut r = recorder();
        r.update(Msg::Mode(Mode::Area));
        r.update(Msg::Focus(true));
        r.update(Msg::Focus(false));
        assert!(r.window_state().visible);
        // While the displays are being numbered, the pane stays.
        let mut r = recorder();
        r.update(Msg::Focus(true));
        r.quiet_until = Some(Instant::now() + Duration::from_secs(30));
        r.update(Msg::Focus(false));
        assert!(r.window_state().visible);
    }

    #[test]
    fn a_shortcut_pressed_does_what_it_is_bound_to() {
        let mut r = recorder();
        r.shown = false;
        r.bound = Action::ALL.into_iter().map(|a| (a, hotkeys::bound(&a.default_keys()).unwrap())).collect();
        let id = |a: Action| hotkeys::bound(&a.default_keys()).unwrap().id();
        // Saving the last minutes shows nothing, whatever there is to save.
        r.update(Msg::Pressed(id(Action::SaveReplay)));
        assert!(r.replay_note.as_deref().is_some_and(|n| n.contains("nothing to save")) && !r.window_state().visible, "{:?}", r.replay_note);
        r.update(Msg::Pressed(id(Action::Open)));
        assert!(r.pane_up());
        r.update(Msg::Pressed(id(Action::Open)));
        assert!(!r.shown);
        // A number that is nobody's does nothing.
        r.update(Msg::Pressed(1));
        assert!(!r.shown && r.phase == Phase::Idle);
    }

    #[test]
    fn the_pane_slides_out_and_away_again() {
        let mut r = recorder();
        // Out already, as far as it knows.
        r.update(Msg::Refresh);
        r.opened = Some(Instant::now());
        assert_eq!(r.out(), 0.0, "held off the screen while the window is put up");
        r.opened = Some(Instant::now() - HOLD - SLIDE / 2);
        let half = r.out();
        assert!(half > 0.5 && half < 1.0, "eased, so most of the way by half time: {half}");
        r.update(Msg::PaneTick);
        assert!(r.opened.is_some(), "still on its way");
        r.opened = Some(Instant::now() - HOLD - SLIDE);
        r.update(Msg::PaneTick);
        assert!(r.opened.is_none() && r.out() == 1.0);
        r.leaving = Some(Instant::now() - SLIDE / 2);
        assert!(r.out() > 0.0 && r.out() < 0.5);
        r.update(Msg::PaneTick);
        assert!(r.shown && r.window_state().visible, "the window stays until the pane is gone");
        r.leaving = Some(Instant::now() - SLIDE);
        r.update(Msg::PaneTick);
        assert!(!r.shown && !r.window_state().visible);
        // The shortcut, pressed while it is going, brings it back.
        let mut r = recorder();
        r.update(Msg::Refresh);
        r.leaving = Some(Instant::now());
        r.update(Msg::Hotkey);
        assert!(r.shown && r.leaving.is_none());
    }

    #[test]
    fn clicking_the_dimmed_screen_closes_what_is_on_top() {
        let mut r = recorder();
        // Where the pane comes to rest, not part way out.
        r.desktop.appearance.reduce_motion = true;
        let mut h = neo::testing::Harness::new(r, Size::new(1280.0, 800.0)).expect("a GPU adapter is required for these tests");
        let px = h.render(1.0);
        let at = |x: usize, y: usize| [px[(y * 1280 + x) * 4], px[(y * 1280 + x) * 4 + 1], px[(y * 1280 + x) * 4 + 2], px[(y * 1280 + x) * 4 + 3]];
        assert_eq!(at(10, 400)[3], 255, "the pane is solid: {:?}", at(10, 400));
        assert!(at(900, 400)[3] > 60 && at(900, 400)[3] < 180, "and the rest is dimmed: {:?}", at(900, 400));
        // A click inside the pane, on nothing in particular, is not one beside it.
        h.click(Point::new(410.0, 5.0));
        assert!(h.app().shown);
        h.click(Point::new(900.0, 400.0));
        assert!(!h.app().shown);
    }

    #[test]
    fn a_recording_is_watched_in_the_pane_and_put_away_with_it() {
        let dir = std::env::temp_dir().join(format!("neo-cap-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Neo Replay 2026-11-28 at 19.17.47.mp4");
        // No sound in it: a test makes no noise.
        let made = neo_desktop::command(neo_desktop::fs::tool("ffmpeg")).args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=8:size=320x180:rate=24", "-pix_fmt", "yuv420p"]).arg(&path).status().is_ok_and(|s| s.success());
        if !made {
            return;
        }
        let mut r = recorder();
        r.dir = dir.clone();
        r.shown = false;
        r.update(Msg::Hotkey);
        assert_eq!(r.clips.iter().map(|c| c.path.clone()).collect::<Vec<_>>(), [path.clone()], "listed as the pane comes out");
        r.update(Msg::Watch(path.clone()));
        let w = r.watching.as_ref().expect("a player");
        assert!(w.playing && w.error.is_none() && (w.duration - 8.0).abs() < 0.5, "{} {:?}", w.duration, w.error);
        r.update(Msg::Skip(SKIP_BY));
        assert!(r.watching.as_ref().unwrap().position >= SKIP_BY);
        r.update(Msg::Toggle);
        assert!(!r.watching.as_ref().unwrap().playing);
        // Esc puts the player away first, then the pane.
        let escape = press(Key::Escape, false, false);
        assert!(matches!(r.on_key(&escape), Some(Msg::Unwatch)));
        r.update(Msg::Outside);
        assert!(r.watching.is_none() && r.shown, "a click beside it does the same");
        r.update(Msg::Watch(path.clone()));
        r.update(Msg::Hotkey);
        assert!(r.watching.is_none() && !r.shown, "nothing plays on out of sight");
        let _ = std::fs::remove_dir_all(dir);
    }

    const SKIP_BY: f64 = pane::SKIP;

    #[test]
    fn stopping_a_recording_brings_nothing_up_over_the_screen_unless_it_failed() {
        let mut r = recorder();
        r.shown = false;
        r.phase = Phase::Saving;
        r.update(Msg::Finished(Err("the disk is full".into())));
        assert!(r.window_state().visible && matches!(r.phase, Phase::Failed(_)), "a failure is shown");
        // With the pane already out, a recording saved joins its list and it stays.
        let mut r = recorder();
        r.phase = Phase::Saving;
        r.update(Msg::Finished(Ok(Saved { path: "/tmp/film.mp4".into(), bytes: 10, length: Duration::from_secs(3) })));
        assert!(r.window_state().visible && r.phase == Phase::Idle);
    }

    #[test]
    fn formats_elapsed_time() {
        assert_eq!(clock(Duration::from_secs(83)), "1:23");
        assert_eq!(clock(Duration::from_secs(3725)), "1:02:05");
    }
}

#[cfg(test)]
mod listing {
    use super::*;

    /// Once the app is up it has windows of its own that belong to other
    /// threads, and asking those for their titles used to wait for ever:
    /// choosing Window froze the app on Windows.
    #[test]
    fn the_windows_are_listed_again_once_the_app_is_up() {
        let mut h = neo::testing::Harness::new(Recorder::new(false), Size::new(460.0, 700.0)).unwrap();
        let _ = h.render(1.0);
        h.app_mut().update(Msg::Mode(Mode::Window));
        assert_eq!(h.app().mode, Mode::Window);
        let _ = h.render(1.0);
        h.app_mut().update(Msg::Refresh);
        // This app's own windows are never among them.
        assert!(h.app().windows.iter().all(|w| w.pid != std::process::id()));
    }
}
