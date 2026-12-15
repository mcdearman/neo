//! Settings: how Neo looks and behaves, and a few things of the
//! computer's own.
//!
//! Appearance and accessibility are saved to the shared appearance file
//! straight away, and every running Neo app restyles itself to match. The
//! desktop picture and the volume are the system's, changed through it.
//! Startup says which of Neo's background apps start at login.
//!
//!     cargo run -p neo-settings
//!     cargo run -p neo-settings -- --snapshot target/snapshots

// Release builds on Windows open no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use neo::prelude::*;
use neo::{Image, Point, Proxy, Rect, Size};
use neo_desktop::capture_keys;
use neo_desktop::fs::human_bytes_binary;
use neo_desktop::pointing::{self, Scrolling};
use neo_desktop::tiling::{self, Layout, Mode, NewWindow, Scratchpad, Windowing};
use neo_desktop::ui::{nav_item, notice, section, setting, split};
use neo_desktop::{Appearance, Desktop, SchemePref};

mod bluetooth;
mod color;
mod network;
#[cfg(windows)]
mod radio;
mod sound;
mod startup;
mod wallpaper;
mod wifi;
mod windowing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Appearance,
    Windows,
    Sound,
    Network,
    Bluetooth,
    Trackpad,
    Mouse,
    Notifications,
    Startup,
    Shortcuts,
    Accessibility,
    About,
}

impl Page {
    const ALL: [Page; 12] = [Page::Appearance, Page::Windows, Page::Sound, Page::Network, Page::Bluetooth, Page::Trackpad, Page::Mouse, Page::Notifications, Page::Startup, Page::Shortcuts, Page::Accessibility, Page::About];

    fn name(self) -> &'static str {
        match self {
            Page::Appearance => "Appearance",
            Page::Windows => "Windows",
            Page::Sound => "Sound",
            Page::Network => "Network",
            Page::Bluetooth => "Bluetooth",
            Page::Trackpad => "Trackpad",
            Page::Mouse => "Mouse",
            Page::Notifications => "Notifications",
            Page::Startup => "Startup",
            Page::Shortcuts => "Shortcuts",
            Page::Accessibility => "Accessibility",
            Page::About => "About",
        }
    }

    fn icon(self) -> neo::theme::Icon {
        match self {
            Page::Appearance => icons::PALETTE,
            Page::Windows => icons::APP_WINDOW,
            Page::Sound => icons::VOLUME_2,
            Page::Network => icons::WIFI,
            Page::Bluetooth => icons::BLUETOOTH,
            Page::Trackpad => icons::TOUCHPAD,
            Page::Mouse => icons::MOUSE,
            Page::Notifications => icons::BELL,
            Page::Startup => icons::ROCKET,
            Page::Shortcuts => icons::KEYBOARD,
            Page::Accessibility => icons::ACCESSIBILITY,
            Page::About => icons::LAPTOP,
        }
    }
}

/// Facts about this computer, gathered once at startup.
struct About {
    host: String,
    os: String,
    kernel: String,
    cpu: String,
    cores: usize,
    memory: u64,
    uptime: u64,
}

impl About {
    fn gather() -> Self {
        use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
        let sys = System::new_with_specifics(RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing()).with_memory(MemoryRefreshKind::nothing().with_ram()));
        let unknown = || "Unknown".to_string();
        Self { host: System::host_name().unwrap_or_else(unknown), os: System::long_os_version().unwrap_or_else(unknown), kernel: System::kernel_version().unwrap_or_else(unknown), cpu: sys.cpus().first().map(|c| c.brand().trim().to_string()).filter(|b| !b.is_empty()).unwrap_or_else(unknown), cores: sys.cpus().len(), memory: sys.total_memory(), uptime: System::uptime() }
    }
}

/// The colour being picked for the accent.
struct Picker {
    hsv: color::Hsv,
    /// Its code as typed, which is not a colour until it is finished.
    code: String,
    /// Every shade of its hue, and every hue, to pick from.
    shades: Image,
    hues: Image,
}

impl Picker {
    fn of(c: Color) -> Self {
        let hsv = color::Hsv::of(c);
        Self { hsv, code: color::hex(c), shades: color::shades(hsv.h), hues: color::hues() }
    }
}

struct Settings {
    desktop: Desktop,
    page: Page,
    about: About,
    error: Option<String>,
    proxy: Option<Proxy<Msg>>,
    /// The picker for an accent of one's own colour, while it is open.
    picker: Option<Picker>,
    /// The pictures there are to put on the desktop, once looked for, with
    /// a small copy of each as it is made, and the one that is there now.
    wallpapers: Option<Vec<PathBuf>>,
    thumbs: HashMap<PathBuf, Image>,
    wallpaper: Option<PathBuf>,
    /// How loud things are, once asked. `None` where the system does not say.
    levels: Option<sound::Levels>,
    /// What sound can come out of and go into.
    devices: Vec<sound::Device>,
    /// When a level was last changed here: what the system says just after
    /// is of a moment before, and is not to pull the slider back.
    sound_changed: Option<std::time::Instant>,
    /// Which list of devices is open, for sound in or out, and where it hangs from.
    choosing: Option<(bool, Point)>,
    /// How this computer is connected, and Bluetooth, once each has been asked.
    network: Option<network::Network>,
    /// What the system says of Wi-Fi, once asked.
    wifi: Option<wifi::Wifi>,
    /// The network whose password is being typed, and what has been.
    joining: Option<(String, String)>,
    /// The network being joined, while that is waited on.
    busy: Option<String>,
    /// When Wi-Fi was last turned on or off here.
    wifi_changed: Option<std::time::Instant>,
    bluetooth: Option<bluetooth::Bluetooth>,
    /// Which of the background apps start at login, as last looked.
    starting: [bool; 4],
    /// What came of sending a notification to try them.
    tried: Option<(Tone, String)>,
    /// How windows are laid out, and what NeoShell says of doing it:
    /// whether it is running, and how its tiling is going.
    windowing: Windowing,
    /// How the scratchpad makes windows smaller towards the sides.
    scratchpad: Scratchpad,
    tiler: Option<(bool, Option<tiling::Status>)>,
    /// How many windows the picture of the layout shows.
    sample_windows: usize,
    /// The name being typed of an app whose windows are to float.
    float_name: String,
    /// When the layout was last changed here: what was read from the file
    /// a moment before is not to undo it.
    windows_changed: Option<std::time::Instant>,
    /// Which way the trackpad and the mouse scroll; whether there is a
    /// trackpad to have a page for; and what NeoShell says of seeing to it:
    /// whether it is running, and how it is going.
    scrolling: Scrolling,
    has_trackpad: bool,
    scroller: Option<(bool, Option<pointing::Status>)>,
    /// Whether the Windows page follows what NeoShell is doing. Not in a
    /// picture of the page, which is of what it was given to show.
    follows: bool,
    /// Whether this is Neo's own desktop session, which starts some of
    /// the background apps and draws the desktop picture itself.
    neo_session: bool,
}

#[derive(Clone, Debug)]
enum Msg {
    Page(Page),
    Scheme(SchemePref),
    Accent(Accent),
    Radius(f32),
    Glass(bool),
    GlassOpacity(f32),
    GlassBlur(f32),
    TextScale(f32),
    ReduceMotion(bool),
    NotificationSeconds(f32),
    Poll,
    /// The Settings entry and panel every Neo app has.
    Desktop(neo_desktop::DesktopMsg),
    /// The preview controls do nothing.
    Preview,
    /// Open the picker for an accent of one's own colour, or put it away.
    PickAccent,
    /// A shade was picked: how much colour, and how far down from light.
    Shade(f32, f32),
    Hue(f32),
    /// The colour's code, as it is being typed.
    Code(String),
    /// Pick a colour off the screen.
    Sample,
    Sampled(Option<Color>),
    /// Put this picture on the desktop.
    Wallpaper(PathBuf),
    /// Choose a picture of one's own for the desktop.
    ChoosePicture,
    /// Neo's desktop draws its own backdrop, with no picture.
    NoPicture,
    /// A small copy of a picture has been made.
    Thumb(PathBuf, (u32, u32, Vec<u8>)),
    Volume(f32),
    Mute(bool),
    Input(f32),
    /// Time to see whether the loudness was changed elsewhere: by the
    /// keyboard's volume keys, or the system's own settings.
    SoundTick,
    /// How loud things are, just asked, and the devices there are.
    Levels(Option<sound::Levels>, Vec<sound::Device>),
    /// Open the list of devices for sound in (true) or out, under its control.
    ChooseDevice(bool, Rect),
    CloseChoice,
    /// Make a device the one used for sound in, or out.
    PickDevice(u32, bool),
    /// What the system says of the network, and of Bluetooth.
    Network(network::Network),
    Bluetooth(bluetooth::Bluetooth),
    BluetoothPower(bool),
    /// What the system says of Wi-Fi, and the time to ask again.
    WifiFound(wifi::Wifi),
    WifiTick,
    WifiPower(bool),
    /// Join this network: at once, or after its password is typed.
    WifiPick(String),
    WifiPassword(String),
    WifiConnect,
    WifiCancel,
    WifiJoined(String, Result<(), String>),
    WifiLeave,
    WifiForget(String),
    /// Open the system's setting that lets apps know where the computer is.
    OpenLocation,
    /// Open System Monitor, where what is passing over the network is shown.
    OpenMonitor,
    /// Whether one of the background apps starts at login.
    Starting(usize, bool),
    /// Send a notification, to see how they look.
    TryNotification,
    StartShell,
    WindowMode(Mode),
    WindowLayout(Layout),
    /// The share of the screen the main windows take.
    MasterShare(f32),
    Masters(u32),
    WindowGap(f32),
    /// How small a window is at the very edge of the scratchpad.
    ScratchSmallest(f32),
    /// How far in from the sides windows on the scratchpad grow smaller.
    ScratchReach(f32),
    WindowMargin(f32),
    NewWindows(NewWindow),
    SampleWindows(f32),
    /// An app whose windows are to float: its name as typed, added, and taken off.
    FloatName(String),
    AddFloat,
    RemoveFloat(usize),
    /// Time to see how the tiling is going, and whether its keys changed anything.
    WindowTick,
    Tiler(bool, Option<tiling::Status>, Windowing),
    /// Open the system's settings where leave to move windows is given.
    OpenAccessibility,
    /// Have NeoShell ask the system for leave to move windows.
    AllowControl,
    /// Open `neo.toml`, to change settings by hand.
    OpenSettingsFile,
    /// Whether the trackpad, or the mouse, moves what is on screen the way the fingers go.
    TrackpadReversed(bool),
    MouseReversed(bool),
    /// Time to see how NeoShell is getting on with the scrolling, and what it found.
    ScrollTick,
    Scroller(bool, Option<pointing::Status>, Scrolling),
}

/// How large a picture is shown to choose it by, how many go across, and
/// the room between them.
const TILE: (f32, f32) = (146.0, 91.0);
const TILES_ACROSS: usize = 4;
const TILE_GAP: f32 = 6.0;

/// How often the Sound page asks the system how loud things are, and how
/// long after a change made here it leaves the system to catch up.
const SOUND_EVERY: std::time::Duration = std::time::Duration::from_millis(500);
const SOUND_SETTLES: std::time::Duration = std::time::Duration::from_millis(900);
/// How often the Network page looks for Wi-Fi networks again.
const WIFI_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
/// How often the Windows page asks how the tiling is going.
const WINDOWS_EVERY: std::time::Duration = std::time::Duration::from_millis(1000);

/// How large the plane of shades is in the colour picker.
const PLANE: (f32, f32) = (300.0, 150.0);

const TEXT_SCALES: [(f32, &str); 3] = [(1.0, "Default"), (1.15, "Large"), (1.3, "Larger")];

impl Settings {
    fn new() -> Self {
        Self {
            desktop: Desktop::load(),
            page: Page::Appearance,
            about: About::gather(),
            error: None,
            proxy: None,
            picker: None,
            wallpapers: None,
            thumbs: HashMap::new(),
            wallpaper: None,
            levels: None,
            devices: vec![],
            sound_changed: None,
            choosing: None,
            network: None,
            wifi: None,
            joining: None,
            busy: None,
            wifi_changed: None,
            bluetooth: None,
            starting: [false; 4],
            tried: None,
            windowing: Windowing::load(),
            scratchpad: Scratchpad::load(),
            tiler: None,
            sample_windows: 3,
            float_name: String::new(),
            windows_changed: None,
            scrolling: Scrolling::load(),
            // In tests there is one, whatever this computer has.
            has_trackpad: cfg!(test) || pointing::has_trackpad(),
            scroller: None,
            follows: !cfg!(test),
            neo_session: !cfg!(test) && neo_desktop::autostart::neo_session(),
        }
    }

    /// Looks up what a page shows, on coming to it: these are things that
    /// can have changed behind Settings' back.
    fn arrive(&mut self) {
        self.choosing = None;
        match self.page {
            Page::Appearance => {
                self.wallpaper = wallpaper::current();
                if self.wallpapers.is_none() {
                    // Where the system keeps its own, and wherever the one that is set came
                    // from: a folder of one's own pictures is then all there to choose from.
                    // One's own come first: the folder the picture now set is in.
                    let mut folders: Vec<PathBuf> = self.wallpaper.as_deref().and_then(Path::parent).map(Path::to_path_buf).into_iter().collect();
                    folders.extend(wallpaper::folders());
                    let mut all = wallpaper::pictures_in(&folders);
                    // The one that is set, if it is from somewhere else.
                    if let Some(now) = self.wallpaper.clone().filter(|now| !all.contains(now)) {
                        all.insert(0, now);
                    }
                    self.picture(all.clone());
                    self.wallpapers = Some(all);
                }
            }
            Page::Sound => {
                if !cfg!(test) {
                    (self.levels, self.devices) = (sound::read(), sound::devices());
                }
            }
            Page::Network | Page::Bluetooth => self.ask(self.page, 0),
            Page::Startup => self.starting = if cfg!(test) { self.starting } else { startup::ITEMS.map(|item| item.on()) },
            Page::Notifications => self.tried = None,
            // Whether NeoShell may move windows, which is asked for here.
            Page::Accessibility => self.update(Msg::WindowTick),
            Page::Trackpad | Page::Mouse => {
                if self.follows {
                    self.scrolling = Scrolling::load();
                }
                self.update(Msg::ScrollTick);
            }
            Page::Windows => {
                if self.follows {
                    (self.windowing, self.scratchpad) = (Windowing::load(), Scratchpad::load());
                }
                self.update(Msg::WindowTick);
            }
            _ => {}
        }
    }

    /// Asks the system about the network or Bluetooth, off the main
    /// thread as it takes a second or so, after `wait` milliseconds: a
    /// change just made takes that long to show.
    fn ask(&mut self, page: Page, wait: u64) {
        let Some(proxy) = self.proxy.clone() else { return };
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(wait));
            match page {
                // The connections first, which are the quicker to be told of.
                Page::Network => proxy.send(Msg::Network(network::read())) && proxy.send(Msg::WifiFound(wifi::read())),
                _ => proxy.send(Msg::Bluetooth(bluetooth::read())),
            };
        });
    }

    fn wifi_network(&self, name: &str) -> Option<wifi::Network> {
        self.wifi.as_ref()?.networks.iter().find(|n| n.name == name).cloned()
    }

    /// Starts joining a network, off the main thread as it takes a while.
    /// The password is not kept here once handed over.
    fn join(&mut self, network: wifi::Network, password: String) {
        (self.joining, self.error, self.busy) = (None, None, Some(network.name.clone()));
        // Tests must not change what this computer is joined to.
        if cfg!(test) {
            return;
        }
        if let Some(proxy) = self.proxy.clone() {
            std::thread::spawn(move || {
                let done = wifi::join(&network, &password);
                proxy.send(Msg::WifiJoined(network.name, done));
            });
        }
    }

    /// Has small copies made of these pictures, off the main thread, each
    /// shown as it comes.
    fn picture(&mut self, pictures: Vec<PathBuf>) {
        let Some(proxy) = self.proxy.clone() else { return };
        std::thread::spawn(move || {
            for path in pictures {
                if let Some(small) = wallpaper::thumbnail(&path)
                    && !proxy.send(Msg::Thumb(path, small))
                {
                    return;
                }
            }
        });
    }

    /// Changes how the scratchpad works, and keeps it, for the compositor to take up.
    fn scratch(&mut self, change: impl FnOnce(&mut Scratchpad)) {
        change(&mut self.scratchpad);
        self.windows_changed = Some(std::time::Instant::now());
        self.error = self.scratchpad.save().err().map(|e| format!("Could not save {}: {e}", Windowing::path().display()));
    }

    fn set_wallpaper(&self, path: &Path) -> Result<(), String> {
        // Tests must not change this computer's desktop.
        if cfg!(test) { Ok(()) } else { wallpaper::set(path) }
    }

    /// Makes a change to how loud things are, and shows it at once: the
    /// system is told on a thread, as it takes a moment to answer.
    fn change_sound(&mut self, change: sound::Change) {
        self.sound_changed = Some(std::time::Instant::now());
        if let Some(levels) = &mut self.levels {
            match change {
                sound::Change::Output(level) => (levels.output, levels.muted) = (level, levels.muted && level <= 0.0),
                sound::Change::Muted(muted) => levels.muted = muted,
                sound::Change::Input(level) => levels.input = Some(level),
            }
        }
        if !cfg!(test) {
            std::thread::spawn(move || {
                // Turning it up is also to be heard: a muted output is unmuted.
                if let sound::Change::Output(level) = change
                    && level > 0.0
                {
                    sound::set(sound::Change::Muted(false));
                }
                sound::set(change);
            });
        }
    }

    /// Makes the colour in the picker the accent, and writes its code.
    fn use_picked(&mut self) {
        let Some(p) = &mut self.picker else { return };
        let c = p.hsv.color();
        p.code = color::hex(c);
        self.change(|a| a.accent = Accent::from_color(c));
    }

    /// Changes which way the trackpad or the mouse scrolls, and keeps it:
    /// NeoShell follows, or the desktop's own settings are set.
    fn scroll(&mut self, f: impl FnOnce(&mut Scrolling)) {
        f(&mut self.scrolling);
        self.windows_changed = Some(std::time::Instant::now());
        self.error = self.scrolling.save().err().map(|e| format!("Could not save {}: {e}", Appearance::path().display()));
        // What NeoShell said before is of how things were.
        self.scroller = None;
        if !cfg!(test) {
            pointing::apply(self.scrolling);
        }
    }

    /// Changes how windows are laid out, and keeps it: NeoShell follows.
    fn arrange(&mut self, f: impl FnOnce(&mut Windowing)) {
        f(&mut self.windowing);
        self.windows_changed = Some(std::time::Instant::now());
        self.error = self.windowing.save().err().map(|e| format!("Could not save {}: {e}", Windowing::path().display()));
    }

    fn change(&mut self, f: impl FnOnce(&mut Appearance)) {
        let mut a = self.desktop.appearance;
        f(&mut a);
        self.error = self.desktop.save(a).err().map(|e| format!("Could not save {}: {e}", Appearance::path().display()));
    }
}

impl App for Settings {
    type Message = Msg;

    fn title(&self) -> String {
        "Settings".into()
    }

    fn window(&self) -> WindowSettings {
        WindowSettings { size: Size::new(920.0, 640.0), min_size: Some(Size::new(720.0, 480.0)), app_id: Some("org.neo.Settings".into()), ..Default::default() }
    }

    fn app_menu(&self) -> Vec<MenuEntry<Msg>> {
        self.desktop.app_menu(Msg::Desktop)
    }

    fn theme(&self, system: Scheme) -> Theme {
        self.desktop.theme(system)
    }

    fn start(&mut self, proxy: Proxy<Msg>) {
        self.proxy = Some(proxy);
        // The page it opens on has things to look up too.
        self.arrive();
    }

    fn subscriptions(&self) -> Vec<Subscription<Msg>> {
        let mut subs = vec![Desktop::subscription(Msg::Poll)];
        // While the Sound page shows, it follows the volume keys and devices coming and going.
        if self.page == Page::Sound {
            subs.push(Subscription::every(SOUND_EVERY, Msg::SoundTick));
        }
        // The Network page, where there is Wi-Fi, the networks coming into range and going out of it.
        if self.page == Page::Network && self.wifi.as_ref().is_some_and(|w| w.adapter) {
            subs.push(Subscription::every(WIFI_EVERY, Msg::WifiTick));
        }
        // And the Windows page what NeoShell is doing, and what the tiling's keys change.
        if matches!(self.page, Page::Trackpad | Page::Mouse) {
            subs.push(Subscription::every(WINDOWS_EVERY, Msg::ScrollTick));
        }
        if matches!(self.page, Page::Windows | Page::Accessibility) {
            subs.push(Subscription::every(WINDOWS_EVERY, Msg::WindowTick));
        }
        subs
    }

    fn update(&mut self, m: Msg) {
        match m {
            Msg::Page(p) => {
                self.page = p;
                self.error = None;
                // A page is gone to as it is at first, with nothing open over it.
                (self.picker, self.choosing, self.joining) = (None, None, None);
                self.arrive();
            }
            Msg::Wallpaper(path) => match self.set_wallpaper(&path) {
                Ok(()) => (self.wallpaper, self.error) = (Some(path), None),
                Err(e) => self.error = Some(e),
            },
            Msg::NoPicture => match if cfg!(test) { Ok(()) } else { wallpaper::clear() } {
                Ok(()) => (self.wallpaper, self.error) = (None, None),
                Err(e) => self.error = Some(e),
            },
            Msg::ChoosePicture => {
                let picked = rfd::FileDialog::new().set_title("Choose a Desktop Picture").add_filter("Pictures", &["jpg", "jpeg", "png", "heic", "webp", "tif", "tiff", "bmp"]).pick_file();
                if let Some(path) = picked {
                    // Among those to choose from, so that it can be gone back to.
                    if let Some(all) = &mut self.wallpapers
                        && !all.contains(&path)
                    {
                        all.insert(0, path.clone());
                        self.picture(vec![path.clone()]);
                    }
                    self.update(Msg::Wallpaper(path));
                }
            }
            Msg::Thumb(path, (w, h, rgba)) => {
                self.thumbs.insert(path, Image::new(w, h, rgba));
            }
            Msg::Volume(level) => self.change_sound(sound::Change::Output(level)),
            Msg::Mute(muted) => self.change_sound(sound::Change::Muted(muted)),
            Msg::Input(level) => self.change_sound(sound::Change::Input(level)),
            Msg::SoundTick => {
                // Asked off the main thread, as it takes a moment to answer.
                if let Some(proxy) = self.proxy.clone() {
                    std::thread::spawn(move || {
                        proxy.send(Msg::Levels(sound::read(), sound::devices()));
                    });
                }
            }
            Msg::Levels(levels, devices) => {
                // Not over a change just made here, which it may not have caught up with.
                if self.page == Page::Sound && self.sound_changed.is_none_or(|t| t.elapsed() >= SOUND_SETTLES) {
                    (self.levels, self.devices) = (levels, devices);
                }
            }
            Msg::ChooseDevice(input, under) => self.choosing = Some((input, Point::new(under.x, under.bottom() + 4.0))),
            Msg::CloseChoice => self.choosing = None,
            Msg::PickDevice(id, input) => {
                self.choosing = None;
                self.sound_changed = Some(std::time::Instant::now());
                // Tests must not change what this computer plays through.
                if cfg!(test) || sound::set_default(id, input) {
                    for d in &mut self.devices {
                        if input {
                            d.default_input = d.id == id;
                        } else {
                            d.default_output = d.id == id;
                        }
                    }
                    self.error = None;
                    // Another device has its own loudness.
                    if !cfg!(test) {
                        self.levels = sound::read();
                    }
                } else {
                    self.error = Some("The system would not use that device.".into());
                }
            }
            Msg::Network(found) => {
                // Not while a password is being typed: a card coming or going
                // above the field would move it.
                if self.joining.is_none() {
                    self.network = Some(found);
                }
            }
            Msg::Bluetooth(found) => self.bluetooth = Some(found),
            Msg::BluetoothPower(on) => {
                if cfg!(test) || bluetooth::set_power(on) {
                    if let Some(b) = &mut self.bluetooth {
                        b.on = Some(on);
                    }
                    self.ask(Page::Bluetooth, 2500);
                } else {
                    self.error = Some("Bluetooth could not be changed.".into());
                }
            }
            Msg::WifiFound(found) => {
                // Not over the list while a password is being typed, which
                // could move the field; nor over a switch just made here.
                if self.joining.is_none() && self.wifi_changed.is_none_or(|t| t.elapsed() >= SOUND_SETTLES) {
                    self.wifi = Some(found);
                }
            }
            Msg::WifiTick => {
                if self.joining.is_none() {
                    self.ask(Page::Network, 0);
                }
            }
            Msg::WifiPower(on) => {
                // Tests must not change this computer's Wi-Fi.
                if cfg!(test) || wifi::set_power(on) {
                    if let Some(w) = &mut self.wifi {
                        w.on = Some(on);
                    }
                    (self.error, self.joining) = (None, None);
                    self.wifi_changed = Some(std::time::Instant::now());
                    self.ask(Page::Network, 2500);
                } else {
                    self.error = Some("The system would not change Wi-Fi. It may need an administrator.".into());
                }
            }
            Msg::WifiPick(name) => {
                let Some(network) = self.wifi_network(&name).filter(|_| self.busy.is_none()) else { return };
                self.error = None;
                if network.profile.is_none() && network.security.needs_password() {
                    self.joining = Some((name, String::new()));
                } else {
                    self.join(network, String::new());
                }
            }
            Msg::WifiPassword(typed) => {
                if let Some((_, password)) = &mut self.joining {
                    *password = typed;
                }
            }
            Msg::WifiConnect => {
                let Some((name, password)) = self.joining.clone() else { return };
                let Some(network) = self.wifi_network(&name).filter(|n| wifi::long_enough(n.security, &password) && self.busy.is_none()) else { return };
                self.join(network, password);
            }
            Msg::WifiCancel => self.joining = None,
            Msg::WifiJoined(name, done) => {
                self.busy = None;
                match done {
                    Ok(()) => {
                        if let Some(w) = &mut self.wifi {
                            for n in &mut w.networks {
                                n.connected = n.name == name;
                            }
                        }
                    }
                    Err(e) => self.error = Some(e).filter(|_| self.page == Page::Network),
                }
                self.ask(Page::Network, 500);
            }
            Msg::WifiLeave => {
                if cfg!(test) || wifi::leave() {
                    for n in self.wifi.iter_mut().flat_map(|w| &mut w.networks) {
                        n.connected = false;
                    }
                    self.error = None;
                    self.ask(Page::Network, 1500);
                } else {
                    self.error = Some("The system would not leave that network.".into());
                }
            }
            Msg::WifiForget(name) => {
                let Some(profile) = self.wifi_network(&name).and_then(|n| n.profile) else { return };
                if cfg!(test) || wifi::forget(&profile) {
                    for n in self.wifi.iter_mut().flat_map(|w| &mut w.networks).filter(|n| n.name == name) {
                        (n.profile, n.connected) = (None, false);
                    }
                    self.error = None;
                    self.ask(Page::Network, 1500);
                } else {
                    self.error = Some(format!("The system would not forget {name}. It may need an administrator."));
                }
            }
            Msg::OpenLocation => {
                if cfg!(windows) && !cfg!(test) {
                    let _ = neo_desktop::command("explorer").arg("ms-settings:privacy-location").spawn();
                }
            }
            Msg::OpenMonitor => {
                if !cfg!(test) {
                    neo_desktop::fs::open_with("neo-monitor", "System Monitor", &[]);
                }
            }
            Msg::Starting(i, on) => {
                if let Some(item) = startup::ITEMS.get(i) {
                    // Tests must not change what starts when this computer does.
                    match if cfg!(test) { Ok(()) } else { item.set(on) } {
                        Ok(()) => (self.starting[i], self.error) = (on, None),
                        Err(e) => self.error = Some(e),
                    }
                }
            }
            Msg::TryNotification => {
                let seconds = self.desktop.appearance.notification_seconds;
                let sent = cfg!(test) || neo_desktop::notify::Notification::new("This is a notification", format!("It stays for {seconds:.0} seconds, then goes on its own.")).send();
                self.tried = Some(if sent { (Tone::Good, "Sent. It is at the top right of the screen.".into()) } else { (Tone::Warn, "NeoShell, which shows notifications, is not running.".into()) });
            }
            Msg::StartShell => {
                if !cfg!(test) {
                    neo_desktop::fs::open_with("neo-shell", "NeoShell", &[]);
                }
                self.tried = None;
            }
            Msg::WindowMode(mode) => {
                self.arrange(|w| w.mode = mode);
                // What NeoShell said before is of how things were.
                self.tiler = None;
            }
            Msg::WindowLayout(layout) => self.arrange(|w| w.layout = layout),
            Msg::MasterShare(share) => self.arrange(|w| w.ratio = share.clamp(tiling::RATIOS.0, tiling::RATIOS.1)),
            Msg::Masters(n) => self.arrange(|w| w.masters = n.clamp(1, tiling::MOST_MASTERS)),
            Msg::WindowGap(gap) => self.arrange(|w| w.gap = gap),
            Msg::ScratchSmallest(smallest) => self.scratch(|s| s.smallest = smallest.clamp(tiling::SMALLEST.0, tiling::SMALLEST.1)),
            Msg::ScratchReach(reach) => self.scratch(|s| s.reach = reach.clamp(tiling::REACH.0, tiling::REACH.1)),
            Msg::WindowMargin(margin) => self.arrange(|w| w.margin = margin),
            Msg::NewWindows(place) => self.arrange(|w| w.new_window = place),
            Msg::SampleWindows(n) => self.sample_windows = (n.round() as usize).clamp(1, 6),
            Msg::FloatName(name) => self.float_name = name,
            Msg::AddFloat => {
                let name = std::mem::take(&mut self.float_name).trim().to_owned();
                if !name.is_empty() && !self.windowing.floats(&name) {
                    self.arrange(|w| w.floating.push(name));
                }
            }
            Msg::RemoveFloat(i) => {
                if i < self.windowing.floating.len() {
                    self.arrange(|w| drop(w.floating.remove(i)));
                }
            }
            Msg::WindowTick => {
                // Asked off the main thread: NeoShell not running takes a moment to find out.
                if let Some(proxy) = self.proxy.clone().filter(|_| self.follows) {
                    std::thread::spawn(move || {
                        proxy.send(Msg::Tiler(neo_desktop::notify::shell_running(), tiling::Status::load(), Windowing::load()));
                    });
                }
            }
            Msg::Tiler(running, status, kept) => {
                if matches!(self.page, Page::Windows | Page::Accessibility) {
                    // The keys change the layout too, and what they change shows here.
                    self.tiler = Some((running, status));
                    if self.windows_changed.is_none_or(|t| t.elapsed() >= SOUND_SETTLES) {
                        self.windowing = kept;
                    }
                }
            }
            Msg::TrackpadReversed(on) => self.scroll(|s| s.trackpad_reversed = on),
            Msg::MouseReversed(on) => self.scroll(|s| s.mouse_reversed = on),
            Msg::ScrollTick => {
                if let Some(proxy) = self.proxy.clone().filter(|_| self.follows) {
                    std::thread::spawn(move || {
                        proxy.send(Msg::Scroller(neo_desktop::notify::shell_running(), pointing::Status::load(), Scrolling::load()));
                    });
                }
            }
            Msg::Scroller(running, status, kept) => {
                if matches!(self.page, Page::Trackpad | Page::Mouse) {
                    self.scroller = Some((running, status));
                    // Changed in the file by hand, it shows here; but not over a change just made here.
                    if self.windows_changed.is_none_or(|t| t.elapsed() >= SOUND_SETTLES) {
                        self.scrolling = kept;
                    }
                }
            }
            Msg::OpenSettingsFile => {
                // Written first if it never has been, so that there is something to open.
                self.change(|_| {});
                if self.error.is_none() && !cfg!(test) {
                    let _ = neo_desktop::fs::open_file(&Appearance::path());
                }
            }
            Msg::AllowControl => {
                // NeoShell is the one to be allowed, so it is the one that asks: the
                // system then shows its request, and lists NeoShell with its switch.
                if let Some(dir) = tiling::ask_path().parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                self.error = std::fs::write(tiling::ask_path(), "").err().map(|e| format!("Could not ask NeoShell: {e}"));
                if matches!(self.tiler, Some((false, _))) {
                    self.update(Msg::StartShell);
                }
            }
            Msg::OpenAccessibility => {
                if cfg!(target_os = "macos") && !cfg!(test) {
                    let _ = neo_desktop::command("open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility").spawn();
                }
            }
            Msg::Scheme(s) => self.change(|a| a.scheme = s),
            Msg::Accent(c) => {
                self.picker = None;
                self.change(|a| a.accent = c);
            }
            Msg::PickAccent => {
                self.picker = match self.picker.take() {
                    Some(_) => None,
                    // From the accent there is, so that it starts where things stand.
                    None => Some(Picker::of(self.desktop.appearance.accent.swatch())),
                };
            }
            Msg::Shade(s, down) => {
                if let Some(p) = &mut self.picker {
                    (p.hsv.s, p.hsv.v) = (s.clamp(0.0, 1.0), (1.0 - down).clamp(0.0, 1.0));
                    self.use_picked();
                }
            }
            Msg::Hue(h) => {
                if let Some(p) = &mut self.picker {
                    // A whole turn is the start again, which the strip does not have twice.
                    p.hsv.h = h.clamp(0.0, 0.999);
                    p.shades = color::shades(p.hsv.h);
                    self.use_picked();
                }
            }
            Msg::Code(code) => {
                if let Some(p) = &mut self.picker {
                    p.code = code;
                    // Not a colour until it is finished: nothing changes while it is being typed.
                    if let Some(c) = color::parse_hex(&p.code) {
                        let typed = std::mem::take(&mut p.code);
                        *p = Picker::of(c);
                        p.code = typed;
                        self.change(|a| a.accent = Accent::from_color(c));
                    }
                }
            }
            Msg::Sample => {
                if let Some(proxy) = self.proxy.clone() {
                    color::sample(move |picked| {
                        proxy.send(Msg::Sampled(picked));
                    });
                }
            }
            Msg::Sampled(picked) => {
                // Dismissed, it changes nothing.
                if let Some(c) = picked {
                    self.picker = Some(Picker::of(c));
                    self.change(|a| a.accent = Accent::from_color(c));
                }
            }
            Msg::Radius(r) => self.change(|a| a.radius = r),
            Msg::Glass(g) => self.change(|a| a.glass.enabled = g),
            Msg::GlassOpacity(o) => self.change(|a| a.glass.opacity = o),
            Msg::GlassBlur(b) => self.change(|a| a.glass.blur = b),
            Msg::TextScale(s) => self.change(|a| a.text_scale = s),
            Msg::ReduceMotion(r) => self.change(|a| a.reduce_motion = r),
            Msg::NotificationSeconds(n) => self.change(|a| a.notification_seconds = n),
            Msg::Preview => {}
            Msg::Desktop(m) => {
                self.desktop.update(m);
            }
            Msg::Poll => {
                self.desktop.poll();
            }
        }
    }

    fn view(&self) -> Element<Msg> {
        self.desktop.with_settings(self.content(), "This Window", Msg::Desktop, vec![])
    }
}

impl Settings {
    /// The window's content, which the settings panel goes over.
    fn content(&self) -> Element<Msg> {
        let mut side = column().spacing(2.0).width(Length::Fill).push(section("Settings"));
        // A page for the trackpad only where there is one.
        for p in Page::ALL.into_iter().filter(|p| *p != Page::Trackpad || self.has_trackpad) {
            side = side.push(nav_item(p.icon(), p.name(), p == self.page, Msg::Page(p)));
        }
        let body = match self.page {
            Page::Appearance => self.appearance(),
            Page::Windows => self.windows_page(),
            Page::Sound => self.sound_page(),
            Page::Network => self.network_page(),
            Page::Bluetooth => self.bluetooth_page(),
            Page::Trackpad => self.pointing_page(true),
            Page::Mouse => self.pointing_page(false),
            Page::Notifications => self.notifications(),
            Page::Startup => self.startup_page(),
            Page::Shortcuts => self.shortcuts(),
            Page::Accessibility => self.accessibility(),
            Page::About => self.about(),
        };
        let mut main = column().spacing(20.0).width(Length::Fill).push(text(self.page.name()).role(TextRole::Heading)).push(body);
        if let Some(e) = &self.error {
            main = main.push(notice(Tone::Bad, e.clone()));
        }
        let page = split(side, scrollable(container(main).padding([30.0, 26.0]).max_width(720.0)));
        // The list of sound devices hangs over everything, from the control that opened it.
        let menu = self.choosing.map(|(input, at)| {
            let mut items: Vec<MenuItem<Msg>> = self.devices.iter().filter(|d| if input { d.input } else { d.output }).map(|d| if (input && d.default_input) || (!input && d.default_output) { MenuItem::new(d.name.clone(), Msg::CloseChoice).icon(icons::CHECK) } else { MenuItem::new(d.name.clone(), Msg::PickDevice(d.id, input)) }).collect();
            if items.is_empty() {
                items.push(MenuItem::disabled("None"));
            }
            popup_menu(at, items, Msg::CloseChoice).into()
        });
        neo_desktop::ui::over(page, menu)
    }
}

fn group<M: 'static>(rows: Vec<Element<M>>) -> Element<M> {
    let mut col = column().spacing(16.0).width(Length::Fill);
    let n = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        col = col.push(r);
        if i + 1 < n {
            col = col.push(Divider::horizontal());
        }
    }
    container(col).surface(Surface::Well).padding([20.0, 18.0]).width(Length::Fill).into()
}

impl Settings {
    fn appearance(&self) -> Element<Msg> {
        let a = &self.desktop.appearance;
        let scheme_idx = SchemePref::ALL.iter().position(|s| *s == a.scheme);
        let swatches = Accent::PRESETS.iter().fold(row().spacing(8.0), |r, c| r.push(Button::new(container(Space::new(18.0, 18.0)).background(Background::Color(c.swatch())).radius(9.0)).round().padding(7.0).selected(*c == a.accent).on_press(Msg::Accent(*c))));
        let preview = row().spacing(12.0).align(Align::Center).push(button("Cancel").on_press(Msg::Preview)).push(Button::new(text("Save changes").role(TextRole::Strong)).kind(ButtonKind::Accent).on_press(Msg::Preview)).push(toggle(true, |_| Msg::Preview)).push(container(progress_bar(0.62)).width(120.0));
        // And one of one's own colour: the swatch of it, or the way to choosing one.
        let own = matches!(a.accent, Accent::Custom { .. });
        let own_face: Element<Msg> = if own { container(Space::new(18.0, 18.0)).background(Background::Color(a.accent.swatch())).radius(9.0).into() } else { container(icon(icons::PIPETTE).size(14.0).tone(Tone::Muted)).width(18.0).height(18.0).center().into() };
        let swatches = swatches.push(Button::new(own_face).round().padding(7.0).selected(own || self.picker.is_some()).on_press(Msg::PickAccent));
        let mut look =
            vec![setting("Colour scheme", "Auto follows your system's light or dark setting.", segmented(["Auto", "Light", "Dark"], scheme_idx, |i| Msg::Scheme(SchemePref::ALL[i]))), setting("Accent", &if own { format!("Your own, from {}.", self.picker.as_ref().map_or_else(|| color::hex(a.accent.swatch()), |p| color::hex(p.hsv.color()))) } else { a.accent.name().to_owned() }, swatches)];
        if let Some(p) = &self.picker {
            look.push(self.picker_row(p));
        }
        look.push(setting("Corner radius", &format!("{} px. Applies to windows and controls.", a.radius), container(slider(4.0..=28.0, a.radius, Msg::Radius).step(1.0)).width(220.0)));
        let mut glass = vec![setting("Glass windows", "Makes windows translucent and blurs what is behind them.", toggle(a.glass.enabled, Msg::Glass))];
        if a.glass.enabled {
            glass.push(setting("Opacity", &format!("{:.0}%. Lower shows more of the desktop.", a.glass.opacity * 100.0), container(slider(0.3..=0.95, a.glass.opacity, Msg::GlassOpacity).step(0.05)).width(220.0)));
            glass.push(setting("Blur", &format!("{:.0} px.", a.glass.blur), container(slider(0.0..=40.0, a.glass.blur, Msg::GlassBlur).step(1.0)).width(220.0)));
        }
        column().spacing(18.0).width(Length::Fill).push(group(look)).push(group(glass)).push(section("Wallpaper")).push(self.wallpaper_section()).push(section("Preview")).push(container(preview).surface(Surface::Well).padding(18.0).width(Length::Fill)).into()
    }

    fn accessibility(&self) -> Element<Msg> {
        let a = &self.desktop.appearance;
        let scale_idx = TEXT_SCALES.iter().position(|(s, _)| (s - a.text_scale).abs() < 0.01);
        column()
            .spacing(18.0)
            .width(Length::Fill)
            .push(group(vec![setting("Text size", "Scales text in every Neo app.", segmented(TEXT_SCALES.map(|(_, n)| n), scale_idx, |i| Msg::TextScale(TEXT_SCALES[i].0))), setting("Reduce motion", "Turns off transitions and animation, including notifications sliding in and the flash after a screenshot.", toggle(a.reduce_motion, Msg::ReduceMotion))]))
            .push(text("Text and controls meet WCAG AA contrast in both colour schemes with the royal blue accent.").role(TextRole::Caption).tone(Tone::Muted))
            .push(self.control())
            .into()
    }

    /// Leave for NeoShell to move other apps' windows, which tiling needs:
    /// how it stands, and the way to giving it.
    fn control(&self) -> Element<Msg> {
        if !cfg!(target_os = "macos") {
            return column().into();
        }
        let (said, control): (&str, Element<Msg>) = match &self.tiler {
            None | Some((true, None)) => ("Asking NeoShell…", row().into()),
            Some((false, _)) => ("NeoShell does the moving, and it is not running.", button("Start NeoShell").on_press(Msg::StartShell).into()),
            Some((true, Some(status))) if status.allowed => ("Allowed. Tiling can lay your windows out.", row().spacing(6.0).align(Align::Center).push(icon(icons::CIRCLE_CHECK).tone(Tone::Good)).push(text("On").role(TextRole::Strong).tone(Tone::Good)).into()),
            Some((true, Some(_))) => ("Not allowed yet. Allow asks macOS, which shows NeoShell with a switch to turn on.", row().spacing(8.0).align(Align::Center).push(button("Show the Switch").on_press(Msg::OpenAccessibility)).push(Button::new(text("Allow…").role(TextRole::Strong)).kind(ButtonKind::Accent).on_press(Msg::AllowControl)).into()),
        };
        column()
            .spacing(18.0)
            .width(Length::Fill)
            .push(section("Control of windows"))
            .push(group(vec![setting("Let NeoShell move windows", said, control)]))
            .push(text("Tiling needs this. The switch itself is macOS's: it keeps it in its own list under Privacy & Security, Accessibility, and no app can turn it on for you. This page shows it as on the moment you have.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill))
            .into()
    }

    /// The picker: a plane of the hue's shades and a strip of hues to drag
    /// in, the colour's code to type, and the eyedropper.
    fn picker_row(&self, p: &Picker) -> Element<Msg> {
        let chosen = p.hsv.color();
        let accent = Accent::from_color(chosen);
        let planes = column().spacing(8.0).push(Element::new(color::Plane::new(p.shades.clone(), (p.hsv.s, 1.0 - p.hsv.v), Size::new(PLANE.0, PLANE.1), Msg::Shade))).push(Element::new(color::Plane::new(p.hues.clone(), (p.hsv.h, 0.5), Size::new(PLANE.0, 16.0), |h, _| Msg::Hue(h))));
        // How it comes out in each scheme, which is the colour itself only where that can be read.
        let shown = |label: &str, scheme: Scheme| -> Element<Msg> {
            let pill = container(text(label).role(TextRole::Caption).tone(Tone::Custom(accent.on_tone(scheme)))).background(Background::Color(accent.tone(scheme))).radius(10.0).padding([12.0, 5.0]);
            pill.into()
        };
        let mut side = column()
            .spacing(10.0)
            .width(Length::Fill)
            .push(row().spacing(8.0).align(Align::Center).push(container(Space::new(26.0, 26.0)).background(Background::Color(chosen)).radius(13.0)).push(text_input("#3F5BC4", p.code.clone()).on_input(Msg::Code).width(120.0)))
            .push(row().spacing(6.0).push(shown("On light", Scheme::Light)).push(shown("On dark", Scheme::Dark)))
            .push(text("Drag in the colours, type a code, or pick one off the screen. A colour too pale or too dark to read is shifted just far enough for each scheme.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill));
        if color::can_sample() {
            side = side.push(row().push(Button::new(row().spacing(8.0).align(Align::Center).push(icon(icons::PIPETTE).size(14.0)).push(text("Pick from the Screen"))).on_press(Msg::Sample)));
        }
        row().spacing(18.0).width(Length::Fill).push(planes).push(side).into()
    }

    /// The desktop picture: those there are to choose from, and the one that is set.
    fn wallpaper_section(&self) -> Element<Msg> {
        let now = self.wallpaper.as_deref();
        let said = match now {
            Some(path) => format!("{} is on the desktop.", wallpaper::name(path)),
            None if self.neo_session => "Neo's own backdrop is on the desktop.".to_owned(),
            None => "Choose a picture for the desktop.".to_owned(),
        };
        let top = row().spacing(12.0).align(Align::Center).width(Length::Fill).push(text(said).tone(Tone::Muted).width(Length::Fill)).push(Button::new(row().spacing(8.0).align(Align::Center).push(icon(icons::IMAGE).size(14.0)).push(text("Choose a Picture…"))).on_press(Msg::ChoosePicture));
        let mut grid = column().spacing(TILE_GAP).width(Length::Fill);
        let all = self.wallpapers.as_deref().unwrap_or_default();
        // On Neo's desktop, the first is to have no picture: the backdrop it draws itself.
        let mut tiles: Vec<Option<&PathBuf>> = if self.neo_session { vec![None] } else { vec![] };
        tiles.extend(all.iter().map(Some));
        for chunk in tiles.chunks(TILES_ACROSS) {
            let mut line = row().spacing(TILE_GAP).width(Length::Fill);
            for path in chunk {
                let Some(path) = *path else {
                    let face = container(icon(icons::SPARKLES).size(20.0).tone(Tone::Accent)).surface(Surface::Pressed).radius(6.0).width(TILE.0).height(TILE.1).center();
                    let tile = column().spacing(6.0).align(Align::Center).push(face).push(text("Neo").role(TextRole::Caption).tone(if now.is_none() { Tone::Accent } else { Tone::Muted }).no_wrap().width(TILE.0).align(Align::Center));
                    line = line.push(Button::new(tile).kind(ButtonKind::Ghost).selected(now.is_none()).padding(6.0).radius(10.0).on_press(Msg::NoPicture));
                    continue;
                };
                // The picture itself, or its place while it is being made small.
                let face: Element<Msg> = match self.thumbs.get(path) {
                    Some(small) => container(picture(small).fit(Fit::Cover).width(TILE.0).height(TILE.1)).width(TILE.0).height(TILE.1).into(),
                    None => container(icon(icons::IMAGE).size(20.0).tone(Tone::Faint)).surface(Surface::Pressed).radius(6.0).width(TILE.0).height(TILE.1).center().into(),
                };
                let tile = column().spacing(6.0).align(Align::Center).push(face).push(text(wallpaper::name(path)).role(TextRole::Caption).tone(if now == Some(path.as_path()) { Tone::Accent } else { Tone::Muted }).no_wrap().width(TILE.0).align(Align::Center));
                line = line.push(Button::new(tile).kind(ButtonKind::Ghost).selected(now == Some(path.as_path())).padding(6.0).radius(10.0).on_press(Msg::Wallpaper(path.clone())));
            }
            grid = grid.push(line);
        }
        if all.is_empty() {
            grid = grid.push(text("No pictures were found on this computer. Choose one of your own.").tone(Tone::Muted));
        }
        let note = if cfg!(target_os = "macos") {
            "The picture goes on every screen, for the desktop that is showing now. Pictures of your own in Pictures/Wallpapers are listed here too."
        } else if self.neo_session {
            "The picture goes on every screen, filling it. Neo, the first, is the backdrop the desktop draws itself, in the colours of the accent. Pictures of your own in Pictures/Wallpapers are listed here too."
        } else {
            "The picture is also kept for Neo's own desktop. Pictures of your own in Pictures/Wallpapers are listed here too."
        };
        column().spacing(14.0).width(Length::Fill).push(top).push(grid).push(text(note).role(TextRole::Caption).tone(Tone::Muted)).into()
    }

    fn sound_page(&self) -> Element<Msg> {
        let percent = |level: f32| format!("{:.0}%", level * 100.0);
        // The device in use for sound in or out, as a control that opens the list of them.
        let chooser = |input: bool| -> Element<Msg> {
            let now = self.devices.iter().find(|d| if input { d.default_input } else { d.default_output }).map_or("None".to_owned(), |d| d.name.clone());
            let face = row().spacing(8.0).align(Align::Center).width(Length::Fill).push(text(now).no_wrap().width(Length::Fill)).push(icon(icons::CHEVRONS_UP_DOWN).size(14.0).tone(Tone::Muted));
            mouse_area(container(face).surface(Surface::Raised).radius(8.0).padding([12.0, 7.0]).width(260.0)).on_press_in(move |at| Msg::ChooseDevice(input, at)).into()
        };
        let has = |input: bool| self.devices.iter().any(|d| if input { d.input } else { d.output });
        let mut output = vec![];
        if has(false) {
            output.push(setting("Play through", "Where sound comes out, unless an app chooses otherwise.", chooser(false)));
        }
        match self.levels {
            Some(levels) => {
                output.push(setting("Output volume", &if levels.muted { "Muted.".to_owned() } else { format!("{}. How loud everything plays.", percent(levels.output)) }, container(slider(0.0..=1.0, levels.output, Msg::Volume).step(0.05)).width(260.0)));
                output.push(setting("Mute", "Silences everything without losing where the volume was.", toggle(levels.muted, Msg::Mute)));
            }
            None => output.push(text("How loud this device plays is set on the device itself, such as a display or an audio interface.").tone(Tone::Muted).width(Length::Fill).into()),
        }
        let mut input = vec![];
        if has(true) {
            input.push(setting("Listen through", "The microphone used for recordings and calls, unless an app chooses otherwise.", chooser(true)));
        }
        if let Some(level) = self.levels.and_then(|l| l.input) {
            input.push(setting("Input volume", &format!("{}. How loud the microphone is taken.", percent(level)), container(slider(0.0..=1.0, level, Msg::Input).step(0.05)).width(260.0)));
        }
        let mut page = column().spacing(18.0).width(Length::Fill).push(section("Output")).push(group(output));
        if !input.is_empty() {
            page = page.push(section("Input")).push(group(input));
        }
        page.push(text("These are the system's own: changing them here is the same as changing them in its sound settings or with the keyboard's volume keys.").role(TextRole::Caption).tone(Tone::Muted)).into()
    }

    /// The Network page's part about Wi-Fi.
    fn wifi_part(&self) -> Element<Msg> {
        let Some(wifi) = &self.wifi else {
            return text("Looking for Wi-Fi…").tone(Tone::Muted).into();
        };
        if !wifi.adapter {
            let said = if cfg!(windows) { "Windows sees no Wi-Fi adapter. If this computer has Wi-Fi, look for it in Device Manager, and see that it is turned on in the firmware (BIOS) settings." } else { "No Wi-Fi adapter was found on this computer. One that is turned off in the system or in its firmware does not show here." };
            return group(vec![text(said).tone(Tone::Muted).width(Length::Fill).into()]);
        }
        let mut page = column().spacing(18.0).width(Length::Fill);
        if let Some(on) = wifi.on {
            page = page.push(group(vec![setting("Wi-Fi", if on { "On." } else { "Off. Turning it on looks for networks again." }, toggle(on, Msg::WifiPower))]));
        }
        if wifi.on == Some(false) {
            return page.into();
        }
        if wifi.listing == wifi::Listing::NeedsLocation {
            return page
                .push(notice(Tone::Warn, "Windows tells apps which networks are around only while location access is on, with desktop apps allowed it."))
                .push(button("Open Location Settings").on_press(Msg::OpenLocation))
                .into();
        }
        let rows: Vec<Element<Msg>> = wifi.networks.iter().map(|n| self.wifi_row(n)).collect();
        let remembered = wifi.listing == wifi::Listing::Remembered;
        page = page.push(section(if remembered { "Remembered networks" } else { "Networks" }));
        if rows.is_empty() {
            page = page.push(group(vec![text(if remembered { "No networks are remembered." } else { "No networks in range yet." }).tone(Tone::Muted).into()]));
        } else {
            page = page.push(group(rows));
        }
        if remembered {
            page = page.push(text("macOS lists for apps only the networks it remembers. Join a new one from the Wi-Fi menu in the menu bar.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill));
        }
        page.into()
    }

    /// One network: what it is, what can be done with it, and the field
    /// for its password while that is asked for.
    fn wifi_row(&self, n: &wifi::Network) -> Element<Msg> {
        let about = [Some(n.security.words()), n.profile.as_ref().map(|_| "Remembered"), n.signal.map(wifi::strength)].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
        let words = column().spacing(1.0).width(Length::Fill).push(text(n.name.clone()).role(TextRole::Strong).no_wrap()).push(text(about).role(TextRole::Caption).tone(Tone::Muted));
        let mut line = row().spacing(10.0).align(Align::Center).width(Length::Fill).push(icon(icons::WIFI).size(16.0).tone(if n.connected { Tone::Accent } else { Tone::Faint })).push(words);
        let asking = self.joining.as_ref().filter(|(name, _)| *name == n.name);
        if self.busy.as_ref() == Some(&n.name) {
            line = line.push(text("Joining…").role(TextRole::Caption).tone(Tone::Muted));
        } else {
            if n.connected {
                line = line.push(text("Connected").role(TextRole::Caption).tone(Tone::Good));
                if wifi::CAN_LEAVE {
                    line = line.push(button("Disconnect").on_press(Msg::WifiLeave));
                }
            }
            if n.profile.is_some() {
                line = line.push(button("Forget").on_press(Msg::WifiForget(n.name.clone())));
            }
            if !n.connected && asking.is_none() {
                if n.profile.is_some() || n.security.joinable() {
                    line = line.push(button("Join").on_press_maybe(self.busy.is_none().then(|| Msg::WifiPick(n.name.clone()))));
                } else {
                    line = line.push(text("Join from the system's settings").role(TextRole::Caption).tone(Tone::Muted));
                }
            }
        }
        let Some((_, password)) = asking else { return line.into() };
        let ready = wifi::long_enough(n.security, password);
        let entry = row()
            .spacing(10.0)
            .align(Align::Center)
            .width(Length::Fill)
            .push(text_input("Password", password.clone()).secure(true).autofocus(true).on_input(Msg::WifiPassword).on_submit(Msg::WifiConnect).on_cancel(Msg::WifiCancel))
            .push(button("Cancel").on_press(Msg::WifiCancel))
            .push(button("Join").kind(ButtonKind::Accent).on_press_maybe(ready.then_some(Msg::WifiConnect)));
        column().spacing(12.0).width(Length::Fill).push(line).push(entry).into()
    }

    fn network_page(&self) -> Element<Msg> {
        let Some(net) = &self.network else {
            return text("Asking how this computer is connected…").tone(Tone::Muted).into();
        };
        let mut page = column().spacing(18.0).width(Length::Fill);
        let fact = |k: &str, v: String| -> Element<Msg> { row().spacing(16.0).width(Length::Fill).push(text(k).tone(Tone::Muted).width(140.0)).push(text(v).mono().role(TextRole::Caption).width(Length::Fill)).into() };
        for c in &net.connections {
            let state = if c.connected() {
                ("Connected", Tone::Good)
            } else {
                ("Not connected", Tone::Muted)
            };
            let head = row().spacing(10.0).align(Align::Center).width(Length::Fill).push(icon(if c.wifi { icons::WIFI } else { icons::NETWORK }).size(18.0).tone(Tone::Accent)).push(text(c.name.clone()).role(TextRole::Strong).width(Length::Fill)).push(text(state.0).role(TextRole::Caption).tone(state.1));
            let mut rows: Vec<Element<Msg>> = vec![head.into()];
            if let Some(address) = &c.address {
                rows.push(fact("Address", format!("{address}{}", if c.automatic { "  ·  given by the network" } else { "  ·  set by hand" })));
                if let Some(router) = &c.router {
                    rows.push(fact("Router", router.clone()));
                }
                rows.push(fact("Name servers", if c.dns.is_empty() { "The network's own".to_owned() } else { c.dns.join(", ") }));
            }
            if !c.mac.is_empty() {
                rows.push(fact("Hardware address", c.mac.clone()));
            }
            rows.push(fact("Interface", c.device.clone()));
            page = page.push(group(rows));
        }
        if net.connections.is_empty() {
            page = page.push(group(vec![text("This computer is not connected to a network.").tone(Tone::Muted).into()]));
        }
        // After the connections, which are few: the networks in range can be many.
        page = page.push(section("Wi-Fi")).push(self.wifi_part());
        page.push(row().spacing(12.0).align(Align::Center).width(Length::Fill).push(text("What is passing over the network, and which programs are using it, is in System Monitor.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill)).push(button("Open System Monitor").on_press(Msg::OpenMonitor))).into()
    }

    fn bluetooth_page(&self) -> Element<Msg> {
        let Some(bt) = &self.bluetooth else {
            return text("Asking about Bluetooth…").tone(Tone::Muted).into();
        };
        let Some(on) = bt.on else {
            return group(vec![text("This computer has no Bluetooth, or does not say whether it is on.").tone(Tone::Muted).width(Length::Fill).into()]);
        };
        let mut page = column().spacing(18.0).width(Length::Fill).push(group(vec![setting("Bluetooth", if on { "On." } else { "Off. Devices that connect by it will not." }, toggle(on, Msg::BluetoothPower))]));
        let mut rows: Vec<Element<Msg>> = vec![];
        for d in &bt.devices {
            let about = [d.kind.clone(), d.battery.clone().map(|b| format!("battery {b}")).unwrap_or_default()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("  ·  ");
            let mut words = column().spacing(1.0).width(Length::Fill).push(text(d.name.clone()).role(TextRole::Strong).no_wrap());
            if !about.is_empty() {
                words = words.push(text(about).role(TextRole::Caption).tone(Tone::Muted));
            }
            rows.push(row().spacing(12.0).align(Align::Center).width(Length::Fill).push(icon(icons::BLUETOOTH).size(16.0).tone(if d.connected && on { Tone::Accent } else { Tone::Faint })).push(words).push(text(if d.connected && on { "Connected" } else { "Not connected" }).role(TextRole::Caption).tone(if d.connected && on { Tone::Good } else { Tone::Muted })).into());
        }
        if rows.is_empty() {
            rows.push(text("No devices have been paired with this computer.").tone(Tone::Muted).into());
        }
        page = page.push(section("Devices")).push(group(rows));
        page.push(text("Pairing a new device, and connecting or disconnecting one, are done in the system's own Bluetooth settings for now.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill)).into()
    }

    fn windows_page(&self) -> Element<Msg> {
        let w = &self.windowing;
        let tiling = w.mode == Mode::Tiling;
        // The scratchpad is Neo's own compositor's, which is for Linux.
        let modes: &'static [Mode] = if cfg!(all(unix, not(target_os = "macos"))) { &Mode::ALL } else { &[Mode::Floating, Mode::Tiling] };
        let wide = |control: Slider<Msg>| container(control).width(220.0);
        let mut page = column().spacing(18.0).width(Length::Fill).push(group(vec![setting(
            "Windows are",
            match w.mode {
                Mode::Tiling => "Tiled: laid out to share the screen, and laid out again as they open and close.",
                Mode::Floating => "Floating: each stays where you put it. Coming back from tiling, they return to where they were.",
                Mode::Scratchpad if !modes.contains(&Mode::Scratchpad) => "On a scratchpad, which this system cannot do: here they float.",
                Mode::Scratchpad if self.neo_session => "On a scratchpad: they lie about, and one moved to the side grows smaller.",
                Mode::Scratchpad => "On a scratchpad: they lie about, and one moved to the side grows smaller. This needs Neo's own desktop.",
            },
            segmented(modes.iter().map(|m| m.name()), modes.iter().position(|m| *m == w.mode), |i| Msg::WindowMode(modes[i])),
        )]));
        if w.mode == Mode::Scratchpad && modes.contains(&Mode::Scratchpad) {
            return self.scratchpad_settings(page);
        }
        if !tiling {
            return page.push(text("Tiling arranges the windows of every app so that none covers another, the way a tiling window manager does. Turn it on to choose a layout.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill)).into();
        }
        // How it is going, which is NeoShell's to say.
        let line = |tone: Tone, said: &str, button_for: Option<(&str, Msg)>| -> Element<Msg> {
            let mut line = row().spacing(12.0).align(Align::Center).width(Length::Fill).push(container(notice(tone, said)).width(Length::Fill));
            if let Some((label, m)) = button_for {
                line = line.push(button(label).on_press(m));
            }
            line.into()
        };
        if !cfg!(target_os = "macos") {
            page = page.push(line(Tone::Warn, "On this system the desktop's own window manager places windows. What is set here is kept for Neo's own.", None));
        } else {
            match &self.tiler {
                Some((false, _)) => page = page.push(line(Tone::Warn, "NeoShell lays the windows out, and it is not running.", Some(("Start NeoShell", Msg::StartShell)))),
                Some((true, Some(status))) if !status.allowed => page = page.push(line(Tone::Warn, "NeoShell needs your leave to move other apps' windows, which is given under Accessibility.", Some(("Allow in Accessibility", Msg::Page(Page::Accessibility))))),
                Some((true, Some(status))) => {
                    page = page.push(line(
                        Tone::Good,
                        &match status.windows {
                            0 => "Tiling. No windows are open to lay out.".to_owned(),
                            1 => "Tiling 1 window.".to_owned(),
                            n => format!("Tiling {n} windows."),
                        },
                        None,
                    ))
                }
                _ => {}
            }
        }
        // The layout, with a picture of it.
        let layout_idx = Layout::ALL.iter().position(|l| *l == w.layout);
        let picture = row().spacing(22.0).align(Align::Center).width(Length::Fill).push(Element::new(windowing::Preview::new(w, self.sample_windows, 300.0))).push(
            column()
                .spacing(10.0)
                .width(Length::Fill)
                .push(text(w.layout.name()).role(TextRole::Strong))
                .push(text(w.layout.about()).tone(Tone::Muted).width(Length::Fill))
                .push(text(format!("Shown with {} window{}.", self.sample_windows, if self.sample_windows == 1 { "" } else { "s" })).role(TextRole::Caption).tone(Tone::Muted))
                .push(container(slider(1.0..=6.0, self.sample_windows as f32, Msg::SampleWindows).step(1.0)).width(160.0)),
        );
        let mut layout = vec![picture.into(), setting("Layout", "The tiling's keys change it too.", segmented(["Main + stack", "Columns", "Grid", "Monocle"], layout_idx, |i| Msg::WindowLayout(Layout::ALL[i])))];
        if w.layout == Layout::MasterStack {
            layout.push(setting("Main window's share", &format!("{:.0}% of the screen's width.", w.ratio * 100.0), wide(slider(tiling::RATIOS.0..=tiling::RATIOS.1, w.ratio, Msg::MasterShare).step(0.05))));
            layout.push(setting("Main windows", "How many are large on the left.", segmented(["1", "2", "3", "4"], Some(w.masters as usize - 1), |i| Msg::Masters(i as u32 + 1))));
        }
        layout.push(setting("A new window", if w.new_window == NewWindow::Master { "Becomes the main window." } else { "Goes to the end of the stack." }, segmented(["Joins the stack", "Becomes main"], Some(usize::from(w.new_window == NewWindow::Master)), |i| Msg::NewWindows(if i == 1 { NewWindow::Master } else { NewWindow::Stack }))));
        let spacing = vec![setting("Gap between windows", &format!("{:.0} px.", w.gap), wide(slider(0.0..=tiling::WIDEST_GAP, w.gap, Msg::WindowGap).step(1.0))), setting("Margin at the screen's edge", &format!("{:.0} px.", w.margin), wide(slider(0.0..=tiling::WIDEST_GAP, w.margin, Msg::WindowMargin).step(1.0)))];
        // Apps whose windows are left alone.
        let mut floats: Vec<Element<Msg>> = w.floating.iter().enumerate().map(|(i, app)| row().spacing(16.0).align(Align::Center).width(Length::Fill).push(text(app.clone()).width(Length::Fill)).push(button("Remove").on_press(Msg::RemoveFloat(i))).into()).collect();
        floats.push(row().spacing(10.0).align(Align::Center).width(Length::Fill).push(text_input("An app's name, as in its menu bar", self.float_name.clone()).on_input(Msg::FloatName).on_submit(Msg::AddFloat).width(Length::Fill)).push(button("Add").on_press(Msg::AddFloat)).into());
        let mac = cfg!(target_os = "macos");
        let keys = tiling::KEYS.iter().map(|(key, what)| row().spacing(16.0).align(Align::Center).width(Length::Fill).push(text(*what).width(Length::Fill)).push(container(text(if mac { format!("⌃ ⌥ {key}") } else { format!("Ctrl + Alt + {key}") }).mono().role(TextRole::Strong)).surface(Surface::Pressed).radius(6.0).padding([10.0, 4.0])).into()).collect();
        page.push(section("Layout"))
            .push(group(layout))
            .push(section("Spacing"))
            .push(group(spacing))
            .push(section("Always floating"))
            .push(group(floats))
            .push(text("Windows of these apps are never tiled. Dialogs, panels and windows that are minimised or full screen are left alone as well.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill))
            .push(section("Keys"))
            .push(group(keys))
            .push(text("These work from anywhere while tiling is on. Dragging a window onto another swaps the two; dropped anywhere else it goes back to its place.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill))
            .into()
    }

    /// How the scratchpad makes windows smaller towards the sides, with a
    /// picture of windows across a screen as it would have them.
    fn scratchpad_settings(&self, page: Column<Msg>) -> Element<Msg> {
        let s = self.scratchpad;
        let wide = |control: Slider<Msg>| container(control).width(220.0);
        const SCREEN: (f32, f32) = (300.0, 120.0);
        // Windows of one size, with their middles at these shares of the width.
        let mut screen = stack().width(SCREEN.0).height(SCREEN.1);
        for at in [0.04f32, 0.14, 0.3, 0.5, 0.7, 0.86, 0.96] {
            let scale = s.scale_at(at.min(1.0 - at));
            let (w, h) = (54.0 * scale, 40.0 * scale);
            let window = container(Space::new(w, h)).surface(Surface::Raised).radius(4.0 * scale + 1.0).width(w).height(h);
            screen = screen.push(container(window).padding([((SCREEN.1 - h) / 2.0).round(), 0.0, 0.0, (SCREEN.0 * at - w / 2.0).round()]));
        }
        let picture = container(screen).surface(Surface::Well).radius(8.0).width(SCREEN.0).height(SCREEN.1);
        let rows = vec![
            row().spacing(22.0).align(Align::Center).width(Length::Fill).push(picture).push(text("A window put near a side grows smaller the nearer it is, and full size again when it is brought back to the middle.").tone(Tone::Muted).width(Length::Fill)).into(),
            setting("Smallest, at the edge", &format!("{:.0}% of a window's own size.", s.smallest * 100.0), wide(slider(tiling::SMALLEST.0..=tiling::SMALLEST.1, s.smallest, Msg::ScratchSmallest).step(0.01))),
            setting("Shrinking begins", &format!("{:.0}% of the screen's width in from each side.", s.reach * 100.0), wide(slider(tiling::REACH.0..=tiling::REACH.1, s.reach, Msg::ScratchReach).step(0.01))),
        ];
        let mut page = page.push(section("Scratchpad")).push(group(rows));
        if !self.neo_session {
            page = page.push(text("These are kept for Neo's own desktop, which has the scratchpad. Here windows float.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill));
        }
        page.into()
    }

    /// The trackpad's page, or the mouse's: which way it scrolls.
    fn pointing_page(&self, trackpad: bool) -> Element<Msg> {
        let reversed = if trackpad { self.scrolling.trackpad_reversed } else { self.scrolling.mouse_reversed };
        let help = match (trackpad, reversed) {
            (true, true) => "What is on screen moves the way your fingers do, as paper under them would.",
            (true, false) => "Moving your fingers down brings up what is further down, as a scroll bar does.",
            (false, true) => "What is on screen moves the way the wheel turns, as on a trackpad.",
            (false, false) => "Turning the wheel towards you brings up what is further down.",
        };
        let mut page = column().spacing(18.0).width(Length::Fill).push(group(vec![setting("Reverse scrolling", help, toggle(reversed, if trackpad { Msg::TrackpadReversed } else { Msg::MouseReversed }))]));
        // On a Mac the system has one setting for both, and NeoShell makes the difference.
        if cfg!(target_os = "macos") {
            let line = |tone: Tone, said: &str, button_for: Option<(&str, Msg)>| -> Element<Msg> {
                let mut line = row().spacing(12.0).align(Align::Center).width(Length::Fill).push(container(notice(tone, said)).width(Length::Fill));
                if let Some((label, m)) = button_for {
                    line = line.push(button(label).on_press(m));
                }
                line.into()
            };
            match &self.scroller {
                Some((false, _)) => page = page.push(line(Tone::Warn, "NeoShell sees to this, and it is not running.", Some(("Start NeoShell", Msg::StartShell)))),
                Some((true, Some(status))) if status.needed && !status.working => page = page.push(line(Tone::Warn, "NeoShell needs your leave to control the computer before it can turn scrolling round.", Some(("Allow in Accessibility", Msg::Page(Page::Accessibility))))),
                _ => {}
            }
        }
        let other = if trackpad { "The mouse has a setting of its own, under Mouse." } else if self.has_trackpad { "The trackpad has a setting of its own, under Trackpad." } else { "" };
        let how = if cfg!(target_os = "macos") { "macOS scrolls the trackpad and the mouse the same way, whichever its own settings say; where the two are to differ here, NeoShell turns one of them round, in every app." } else { "On a GNOME desktop this sets the desktop's own setting. Other desktops have theirs in their own settings." };
        page.push(text(format!("{other} {how}").trim().to_owned()).role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill)).into()
    }

    fn notifications(&self) -> Element<Msg> {
        let a = &self.desktop.appearance;
        let mut col = column()
            .spacing(18.0)
            .width(Length::Fill)
            .push(group(vec![setting("Stay for", &format!("{:.0} seconds, then they go on their own.", a.notification_seconds), container(slider(2.0..=15.0, a.notification_seconds, Msg::NotificationSeconds).step(1.0)).width(220.0)), setting("Try one", "Sends a notification, to see where they appear and how long they stay.", button("Send a Notification").on_press(Msg::TryNotification))]));
        if let Some((tone, said)) = &self.tried {
            let mut line = row().spacing(12.0).align(Align::Center).width(Length::Fill).push(container(notice(*tone, said.clone())).width(Length::Fill));
            if *tone == Tone::Warn {
                line = line.push(button("Start NeoShell").on_press(Msg::StartShell));
            }
            col = col.push(line);
        }
        col.push(text("Notifications come from Neo's own apps and are shown by NeoShell at the top right. The clock on one puts it aside to be shown again later. Whether they slide or simply appear follows Reduce motion, in Accessibility.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill)).into()
    }

    fn startup_page(&self) -> Element<Msg> {
        let rows = startup::ITEMS
            .iter()
            .enumerate()
            .map(|(i, item)| {
                // In tests every app is taken to be there, so the page does not turn on what is installed here.
                let installed = cfg!(test) || item.installed().is_some();
                // Neo's own session starts these with the compositor, whatever is set here.
                let control: Element<Msg> = if self.neo_session && neo_desktop::autostart::session_starts(item.id) {
                    text("With the desktop").role(TextRole::Caption).tone(Tone::Muted).into()
                } else if installed { toggle(self.starting[i], move |on| Msg::Starting(i, on)).into() } else { text("Not installed").role(TextRole::Caption).tone(Tone::Faint).into() };
                setting(item.name, item.what, control)
            })
            .collect();
        column().spacing(18.0).width(Length::Fill).push(group(rows)).push(text("These are the apps that work from the background, so each is of use only while it is running. One turned off here stays off; it can still be opened by hand.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill)).into()
    }

    fn shortcuts(&self) -> Element<Msg> {
        let mac = cfg!(target_os = "macos");
        let key = |mac_keys: &str, other: &str| if mac { mac_keys.to_owned() } else { other.to_owned() };
        // NeoCap's can be changed, in NeoCap: what they now are is read from its settings.
        // (Tests show the usual ones, whatever this computer's have been made.)
        let caps = if cfg!(test) { capture_keys::Action::ALL.map(|a| Some(a.default_keys())) } else { capture_keys::load() };
        let cap = |action: capture_keys::Action| caps[action.index()].as_ref().map_or_else(|| "Off".to_owned(), |keys| keys.shown());
        let line = |keys: String, what: &str| -> Element<Msg> { row().spacing(16.0).align(Align::Center).width(Length::Fill).push(text(what).width(Length::Fill)).push(container(text(keys).mono().role(TextRole::Strong)).surface(Surface::Pressed).radius(6.0).padding([10.0, 4.0])).into() };
        column()
            .spacing(18.0)
            .width(Length::Fill)
            .push(section("From anywhere"))
            .push(group(vec![line(key("⌘ '", "Ctrl + '"), "Search for an app and open it"), line(key("⌘ ⇧ A", "Ctrl + Shift + A"), "Ask Apollo"), line(cap(capture_keys::Action::Screenshot), "Take a screenshot"), line(cap(capture_keys::Action::Open), "Open NeoCap, or stop recording"), line(cap(capture_keys::Action::SaveReplay), "Save the last few minutes, with background recording on")]))
            .push(section("In every Neo app"))
            .push(group(vec![line(key("⌘ ,", "Ctrl + ,"), "This window's settings"), line(key("⌘ Q", "Ctrl + Q"), "Quit the app"), line(key("⌘ W", "Ctrl + W"), "Close the window")]))
            .push(text(if mac { "These work while the Launcher and NeoCap are running, which is what Startup is for. NeoCap's are changed in its own settings, the gear in its pane; the others cannot be changed yet." } else { "These work while the Launcher and NeoCap are running. NeoCap's are changed in its own settings, the gear in its pane; the Launcher's cannot be changed yet, and on Linux are bound in the desktop's own settings to neo-launcher and neo-launcher --ask." }).role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill))
            .into()
    }

    fn about(&self) -> Element<Msg> {
        let a = &self.about;
        let fact = |k: &str, v: String| -> Element<Msg> { row().spacing(16.0).width(Length::Fill).push(text(k).tone(Tone::Muted).width(140.0)).push(text(v).role(TextRole::Strong).width(Length::Fill)).into() };
        let up = a.uptime;
        let uptime = match (up / 86_400, up / 3600 % 24, up / 60 % 60) {
            (0, 0, m) => format!("{m} min"),
            (0, h, m) => format!("{h} h {m} min"),
            (d, h, _) => format!("{d} d {h} h"),
        };
        let badge = row().spacing(16.0).align(Align::Center).push(container(icon(icons::SPARKLES).size(30.0).tone(Tone::Accent)).surface(Surface::Pressed).padding(16.0).radius(18.0)).push(column().spacing(2.0).push(text("Neo").role(TextRole::Heading)).push(text(format!("Desktop {}", env!("CARGO_PKG_VERSION"))).tone(Tone::Muted)));
        column()
            .spacing(18.0)
            .width(Length::Fill)
            .push(badge)
            .push(group(vec![fact("Device name", a.host.clone()), fact("Operating system", a.os.clone()), fact("Kernel", a.kernel.clone()), fact("Processor", format!("{} × {}", a.cores, a.cpu)), fact("Memory", human_bytes_binary(a.memory)), fact("Uptime", uptime)]))
            .push(section("Settings file"))
            .push(group(vec![setting("neo.toml", "Everything set here is kept in this file, and whatever is changed in it by hand is taken up here and in every Neo app. Each app's own settings are beside it, in apps.", button("Open File").on_press(Msg::OpenSettingsFile))]))
            .push(text(Appearance::path().display().to_string()).role(TextRole::Caption).tone(Tone::Muted))
            .into()
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--snapshot") {
        snapshots(std::path::PathBuf::from(args.get(i + 1).cloned().unwrap_or_else(|| "target/snapshots".into())));
        return;
    }
    if let Err(e) = neo::run(Settings::new()) {
        eprintln!("neo-settings: {e}");
        std::process::exit(1);
    }
}

fn snapshots(dir: std::path::PathBuf) {
    use neo::testing::Harness;
    std::fs::create_dir_all(&dir).expect("create snapshot dir");
    for (name, page, scheme) in [
        ("settings-appearance", Page::Appearance, SchemePref::Light),
        ("settings-about", Page::About, SchemePref::Dark),
        ("settings-picker", Page::Appearance, SchemePref::Dark),
        ("settings-sound", Page::Sound, SchemePref::Dark),
        ("settings-network", Page::Network, SchemePref::Light),
        ("settings-bluetooth", Page::Bluetooth, SchemePref::Dark),
        ("settings-startup", Page::Startup, SchemePref::Dark),
        ("settings-shortcuts", Page::Shortcuts, SchemePref::Light),
        ("settings-windows", Page::Windows, SchemePref::Dark),
        ("settings-scratchpad", Page::Windows, SchemePref::Light),
        ("settings-appearance-neo", Page::Appearance, SchemePref::Dark),
    ] {
        let mut app = Settings::new();
        app.page = page;
        app.desktop.appearance = Appearance { scheme, ..Appearance::default() };
        app.follows = false;
        app.arrive();
        // With no thread to ask on here, what takes a moment is asked in place.
        match page {
            Page::Network => (app.network, app.wifi) = (Some(network::read()), Some(wifi::read())),
            Page::Bluetooth => app.bluetooth = Some(bluetooth::read()),
            // As it is with tiling on, whatever is set on this computer. (Shown, not saved.)
            // On Neo's own desktop, which has the scratchpad.
            Page::Windows if name == "settings-scratchpad" => (app.windowing.mode, app.scratchpad, app.neo_session) = (Mode::Scratchpad, Scratchpad::default(), true),
            Page::Windows => (app.windowing, app.tiler) = (Windowing { mode: Mode::Tiling, floating: vec!["System Settings".into()], ..Windowing::default() }, Some((true, Some(tiling::Status { allowed: true, windows: 3, possible: true })))),
            // On Neo's own desktop, with its backdrop and no picture.
            Page::Appearance if name == "settings-appearance-neo" => (app.neo_session, app.wallpaper) = (true, None),
            _ => {}
        }
        // The picker, open on a colour of one's own. (Shown, not saved: this is a picture of it.)
        if name == "settings-picker" {
            app.picker = Some(Picker::of(Color::hex(0xE0569B)));
            app.desktop.appearance.accent = Accent::from_color(Color::hex(0xE0569B));
        }
        // With no thread to make them on here, the first pictures are made small in place.
        for path in app.wallpapers.clone().unwrap_or_default().into_iter().take(12) {
            if let Some((w, h, rgba)) = wallpaper::thumbnail(&path) {
                app.thumbs.insert(path, Image::new(w, h, rgba));
            }
        }
        let mut h = Harness::new(app, Size::new(920.0, 640.0)).expect("GPU");
        let path = dir.join(format!("{name}.png"));
        h.save_png(&path, 1.0).expect("write png");
        println!("wrote {}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_reach_other_apps() {
        let dir = std::env::temp_dir().join(format!("neo-settings-{}", std::process::id()));
        // SAFETY: this crate's only test sets the variable before reading it.
        unsafe { std::env::set_var("NEO_CONFIG_DIR", &dir) };
        let mut settings = Settings::new();
        let mut other = Desktop::load();
        settings.update(Msg::Accent(Accent::Teal));
        settings.update(Msg::Scheme(SchemePref::Dark));
        assert!(settings.error.is_none(), "{:?}", settings.error);
        assert!(other.poll(), "another app sees the change");
        assert_eq!(other.appearance.accent, Accent::Teal);
        assert_eq!(other.theme(Scheme::Light).scheme, Scheme::Dark);
        // An accent of one's own colour: picked by dragging, by its code, or off the screen.
        settings.update(Msg::PickAccent);
        assert!(settings.picker.is_some() && settings.desktop.appearance.accent == Accent::Teal, "opening it changes nothing yet");
        settings.update(Msg::Hue(0.9));
        settings.update(Msg::Shade(0.82, 0.0));
        let picked = settings.picker.as_ref().unwrap().hsv.color();
        assert_eq!(settings.desktop.appearance.accent, Accent::from_color(picked));
        assert_eq!(settings.picker.as_ref().unwrap().code, color::hex(picked), "its code is written as it is dragged");
        // Kept as its codes, so what another app reads is the same to the eye.
        let kept = Desktop::load().appearance.accent;
        let codes = |a: Accent| (color::hex(a.tone(Scheme::Light)), color::hex(a.tone(Scheme::Dark)));
        assert_eq!(codes(kept), codes(Accent::from_color(picked)), "and it is written down for other apps to take up");
        // A code half typed changes nothing; finished, it is the accent, and the mark moves to it.
        settings.update(Msg::Code("#3F5B".into()));
        assert_eq!(settings.desktop.appearance.accent, Accent::from_color(picked));
        settings.update(Msg::Code("#3f5bc4".into()));
        assert_eq!(settings.desktop.appearance.accent, Accent::from_color(Color::hex(0x3F5BC4)));
        assert_eq!((settings.picker.as_ref().unwrap().code.as_str(), color::hex(settings.picker.as_ref().unwrap().hsv.color())), ("#3f5bc4", "#3F5BC4".to_owned()), "what was typed is left as typed");
        // Off the screen: a colour comes back, or none if it was dismissed.
        settings.update(Msg::Sampled(None));
        assert_eq!(settings.desktop.appearance.accent, Accent::from_color(Color::hex(0x3F5BC4)));
        settings.update(Msg::Sampled(Some(Color::hex(0xFF2D95))));
        assert_eq!((settings.desktop.appearance.accent, settings.picker.as_ref().unwrap().code.as_str()), (Accent::from_color(Color::hex(0xFF2D95)), "#FF2D95"));
        // It draws, and dragging in the plane of shades picks one.
        let mut h = neo::testing::Harness::new(settings, Size::new(920.0, 640.0)).unwrap();
        h.render(1.0);
        let before = h.app().picker.as_ref().unwrap().hsv;
        let plane = (0..60).map(|i| neo::Point::new(300.0, 120.0 + i as f32 * 8.0)).find(|p| {
            h.move_to(*p);
            h.cursor() == neo::CursorIcon::Crosshair
        });
        h.click(plane.expect("the plane of shades is on the page"));
        let after = h.app().picker.as_ref().unwrap().hsv;
        assert!(after != before && after.h == before.h, "a shade of the same hue: {before:?} then {after:?}");
        let mut settings = std::mem::replace(h.app_mut(), Settings::new());
        // A preset puts the picker away.
        settings.update(Msg::Accent(Accent::Teal));
        assert!(settings.picker.is_none() && settings.desktop.appearance.accent == Accent::Teal);
        settings.update(Msg::Scheme(SchemePref::Dark));
        other.poll();

        // Every page draws, with whatever this computer has or has not.
        use neo::testing::Harness;
        let mut h = Harness::new(settings, Size::new(920.0, 640.0)).unwrap();
        for page in Page::ALL {
            h.app_mut().update(Msg::Page(page));
            h.render(1.0);
        }
        let mut settings = std::mem::replace(h.app_mut(), Settings::new());
        assert_eq!(Page::ALL.len(), 12);

        // The trackpad and the mouse: the one follows the fingers and the other does not, until set otherwise.
        settings.update(Msg::Page(Page::Trackpad));
        assert_eq!((settings.scrolling, settings.subscriptions().len()), (Scrolling { trackpad_reversed: true, mouse_reversed: false }, 2));
        settings.update(Msg::TrackpadReversed(false));
        settings.update(Msg::Page(Page::Mouse));
        settings.update(Msg::MouseReversed(true));
        let set = Scrolling { trackpad_reversed: false, mouse_reversed: true };
        assert_eq!((settings.scrolling, Scrolling::load(), settings.error.clone()), (set, set, None), "kept as it is changed");
        // What NeoShell says of it is shown, and a change made in the file by hand.
        settings.update(Msg::Scroller(true, Some(pointing::Status { needed: true, working: false }), Scrolling::default()));
        assert_eq!(settings.scrolling, set, "but not over a change just made here");
        settings.windows_changed = None;
        settings.update(Msg::Scroller(true, Some(pointing::Status { needed: true, working: false }), Scrolling::default()));
        assert_eq!((settings.scrolling, settings.scroller.map(|s| s.0)), (Scrolling::default(), Some(true)));
        settings.update(Msg::MouseReversed(false));
        settings.windows_changed = None;
        // With no trackpad there is no page for one.
        let mut h = Harness::new(settings, Size::new(920.0, 640.0)).unwrap();
        for (trackpad, scroller) in [(true, None), (false, Some((false, None))), (true, Some((true, Some(pointing::Status { needed: true, working: false })))), (true, Some((true, Some(pointing::Status { needed: true, working: true }))))] {
            (h.app_mut().has_trackpad, h.app_mut().scroller) = (trackpad, scroller);
            for page in [Page::Trackpad, Page::Mouse] {
                h.app_mut().page = page;
                h.render(1.0);
            }
        }
        let mut settings = std::mem::replace(h.app_mut(), Settings::new());
        settings.has_trackpad = true;

        // Windows: floating until tiling is asked for, and what is set is kept for NeoShell to follow.
        settings.update(Msg::Page(Page::Windows));
        assert_eq!((settings.windowing.clone(), neo_desktop::config::File::desktop().has(&["windows"])), (Windowing::default(), false), "nothing is tiled, or written, until asked");
        settings.update(Msg::WindowMode(Mode::Tiling));
        settings.update(Msg::WindowLayout(Layout::Grid));
        settings.update(Msg::WindowLayout(Layout::MasterStack));
        settings.update(Msg::MasterShare(0.65));
        settings.update(Msg::MasterShare(4.0));
        settings.update(Msg::Masters(2));
        settings.update(Msg::Masters(40));
        settings.update(Msg::WindowGap(12.0));
        settings.update(Msg::WindowMargin(0.0));
        settings.update(Msg::NewWindows(NewWindow::Master));
        for name in ["  System Settings ", "", "system settings", "NeoCal"] {
            settings.update(Msg::FloatName(name.into()));
            settings.update(Msg::AddFloat);
        }
        settings.update(Msg::RemoveFloat(1));
        settings.update(Msg::RemoveFloat(7));
        let set = Windowing { mode: Mode::Tiling, layout: Layout::MasterStack, ratio: 0.8, masters: 4, gap: 12.0, margin: 0.0, new_window: NewWindow::Master, floating: vec!["System Settings".into()] };
        assert_eq!((settings.windowing.clone(), Windowing::load(), settings.error.clone(), settings.float_name.as_str()), (set.clone(), set.clone(), None, ""), "kept within bounds, and written as it is changed");
        assert_eq!(settings.subscriptions().len(), 2, "the page follows what NeoShell is doing");
        // What the tiling's keys change shows here, and so does how it is going.
        settings.update(Msg::SampleWindows(5.4));
        settings.update(Msg::Tiler(true, None, Windowing::default()));
        assert_eq!(settings.windowing, set, "what was read just before a change made here does not undo it");
        settings.windows_changed = None;
        settings.update(Msg::Tiler(true, Some(tiling::Status { allowed: false, windows: 0, possible: true }), Windowing { layout: Layout::Columns, ..set.clone() }));
        assert_eq!((settings.windowing.layout, settings.sample_windows, settings.tiler.as_ref().map(|t| t.0)), (Layout::Columns, 5, Some(true)));
        settings.update(Msg::OpenAccessibility);
        // Leave to move windows is asked for from Accessibility: NeoShell is left word to ask.
        settings.update(Msg::Page(Page::Accessibility));
        assert_eq!(settings.subscriptions().len(), 2, "how it stands is followed there too");
        settings.update(Msg::Tiler(true, Some(tiling::Status { allowed: false, windows: 0, possible: true }), set.clone()));
        settings.update(Msg::AllowControl);
        assert_eq!((tiling::ask_path().exists(), settings.error.clone()), (true, None));
        std::fs::remove_file(tiling::ask_path()).unwrap();
        settings.update(Msg::Page(Page::Windows));
        settings.windows_changed = None;
        settings.update(Msg::Tiler(true, Some(tiling::Status { allowed: false, windows: 0, possible: true }), Windowing { layout: Layout::Columns, ..set.clone() }));
        let mut h = Harness::new(settings, Size::new(920.0, 640.0)).unwrap();
        for (running, status) in [(false, None), (true, None), (true, Some(tiling::Status { allowed: false, windows: 0, possible: true })), (true, Some(tiling::Status { allowed: true, windows: 4, possible: true }))] {
            h.app_mut().tiler = Some((running, status));
            for layout in Layout::ALL {
                h.app_mut().update(Msg::WindowLayout(layout));
                h.render(1.0);
            }
        }
        let mut settings = std::mem::replace(h.app_mut(), Settings::new());

        // The scratchpad: how small windows grow towards the sides, kept within bounds for the compositor.
        settings.update(Msg::WindowMode(Mode::Scratchpad));
        settings.update(Msg::ScratchSmallest(0.05));
        settings.update(Msg::ScratchReach(0.3));
        let pad = Scratchpad { smallest: tiling::SMALLEST.0, reach: 0.3 };
        assert_eq!((settings.scratchpad, Scratchpad::load(), Windowing::load().mode, settings.error.clone()), (pad, pad, Mode::Scratchpad, None));
        let mut h = Harness::new(settings, Size::new(920.0, 640.0)).unwrap();
        for neo in [false, true] {
            h.app_mut().neo_session = neo;
            h.render(1.0);
        }
        let mut settings = std::mem::replace(h.app_mut(), Settings::new());
        settings.neo_session = false;

        // Turned off, an answer that comes late from another page is not taken.
        settings.update(Msg::WindowMode(Mode::Floating));
        assert_eq!((settings.tiler.clone(), Windowing::load().mode), (None, Mode::Floating));
        settings.update(Msg::Page(Page::About));
        settings.update(Msg::Tiler(true, None, set));
        assert_eq!((settings.windowing.mode, settings.subscriptions().len()), (Mode::Floating, 1));

        // The desktop picture: one chosen is the one shown as set.
        settings.update(Msg::Page(Page::Appearance));
        assert!(settings.wallpapers.is_some(), "looked for on coming to the page it is on");
        let picture = dir.join("mine.png");
        image::RgbImage::from_pixel(64, 40, image::Rgb([200, 60, 60])).save(&picture).unwrap();
        settings.update(Msg::Wallpaper(picture.clone()));
        assert_eq!((settings.wallpaper.clone(), settings.error.clone()), (Some(picture.clone()), None));
        settings.update(Msg::Thumb(picture.clone(), wallpaper::thumbnail(&picture).unwrap()));
        assert!(settings.thumbs.contains_key(&picture));
        // What Neo's desktop draws is kept in neo.toml; with none, it draws its own backdrop.
        let mut file = neo_desktop::config::File::desktop();
        file.set(&["desktop", "picture"], picture.to_string_lossy().into_owned());
        file.save().unwrap();
        assert_eq!(wallpaper::noted(), Some(picture.clone()));
        wallpaper::clear().unwrap();
        assert_eq!(wallpaper::noted(), None);
        settings.neo_session = true;
        settings.update(Msg::NoPicture);
        assert_eq!((settings.wallpaper.clone(), settings.error.clone()), (None, None));
        let mut h = Harness::new(settings, Size::new(920.0, 640.0)).unwrap();
        h.render(1.0);
        let mut settings = std::mem::replace(h.app_mut(), Settings::new());
        settings.neo_session = false;

        // Sound: a change shows at once; turning the volume up from nothing unmutes it.
        settings.levels = Some(sound::Levels { output: 0.0, muted: true, input: Some(0.5) });
        settings.update(Msg::Page(Page::Sound));
        settings.update(Msg::Volume(0.4));
        assert_eq!(settings.levels, Some(sound::Levels { output: 0.4, muted: false, input: Some(0.5) }));
        settings.update(Msg::Mute(true));
        settings.update(Msg::Input(0.9));
        assert_eq!(settings.levels, Some(sound::Levels { output: 0.4, muted: true, input: Some(0.9) }));
        // With nothing to read, the page says so and the controls do nothing.
        settings.levels = None;
        settings.update(Msg::Volume(0.7));
        assert_eq!(settings.levels, None);

        // Changed elsewhere, by the volume keys say, the page follows; but what the system says
        // just after a change made here does not pull the slider back.
        settings.levels = Some(sound::Levels { output: 0.4, muted: false, input: Some(0.5) });
        settings.update(Msg::Page(Page::Sound));
        settings.sound_changed = None;
        assert_eq!(settings.subscriptions().len(), 2, "the page asks again and again while it shows");
        settings.update(Msg::Levels(Some(sound::Levels { output: 0.7, muted: false, input: Some(0.5) }), vec![]));
        assert_eq!(settings.levels.map(|l| l.output), Some(0.7));
        settings.update(Msg::Volume(0.2));
        settings.update(Msg::Levels(Some(sound::Levels { output: 0.7, muted: false, input: Some(0.5) }), vec![]));
        assert_eq!(settings.levels.map(|l| l.output), Some(0.2), "a stale answer just after the slider moved");
        settings.sound_changed = std::time::Instant::now().checked_sub(SOUND_SETTLES);
        settings.update(Msg::Levels(Some(sound::Levels { output: 0.25, muted: true, input: None }), vec![]));
        assert_eq!(settings.levels, Some(sound::Levels { output: 0.25, muted: true, input: None }));
        // Away from the page nothing is asked, and an answer that comes late is not taken.
        settings.update(Msg::Page(Page::About));
        assert_eq!(settings.subscriptions().len(), 1);
        settings.update(Msg::Levels(None, vec![]));
        assert!(settings.levels.is_some());

        // The devices sound goes through: the list opens under its control, and one picked is the one in use.
        let device = |id, name: &str, input: bool, default: bool| sound::Device { id, name: name.into(), input, output: !input, default_input: input && default, default_output: !input && default };
        settings.devices = vec![device(1, "Speakers", false, true), device(2, "Headphones", false, false), device(3, "Microphone", true, true), device(4, "Headset Mic", true, false)];
        settings.levels = Some(sound::Levels { output: 0.4, muted: false, input: Some(0.5) });
        settings.update(Msg::ChooseDevice(false, Rect::new(500.0, 200.0, 260.0, 32.0)));
        assert_eq!(settings.choosing, Some((false, Point::new(500.0, 236.0))));
        let mut h = Harness::new(settings, Size::new(920.0, 640.0)).unwrap();
        h.render(1.0);
        h.key(neo::Key::Escape, neo::Modifiers::default());
        let mut settings = std::mem::replace(h.app_mut(), Settings::new());
        assert_eq!(settings.choosing, None, "Escape closes the list");
        settings.update(Msg::PickDevice(2, false));
        settings.update(Msg::PickDevice(4, true));
        assert_eq!(settings.devices.iter().filter(|d| d.default_output || d.default_input).map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Headphones", "Headset Mic"], "one of each, and only one");

        // The network and Bluetooth: what the system said is shown, and a switch shows at once.
        settings.update(Msg::Page(Page::Network));
        assert_eq!(settings.network, None, "asked for, and not there yet");
        let wifi = network::Connection { name: "Wi-Fi".into(), device: "en0".into(), mac: "7a:41".into(), address: Some("192.168.1.20".into()), router: Some("192.168.1.1".into()), automatic: true, dns: vec![], wifi: true };
        settings.update(Msg::Network(network::Network { connections: vec![wifi] }));

        // Wi-Fi: a new network asks for its password first, a remembered one does not.
        settings.update(Msg::WifiFound(wifi::Wifi::default()));
        assert_eq!(settings.subscriptions().len(), 1, "with no adapter there is nothing to look again for");
        let net = |name: &str, security, profile: Option<&str>| wifi::Network { name: name.into(), signal: Some(70), security, connected: false, profile: profile.map(str::to_owned) };
        let found = wifi::Wifi { adapter: true, on: Some(true), listing: wifi::Listing::InRange, networks: vec![net("Home", wifi::Security::Wpa2, Some("Home")), net("Cafe", wifi::Security::Wpa2, None)] };
        settings.update(Msg::WifiFound(found.clone()));
        assert_eq!(settings.subscriptions().len(), 2, "the page looks again and again while it shows");
        settings.update(Msg::WifiPick("Cafe".into()));
        settings.update(Msg::WifiPassword("short".into()));
        settings.update(Msg::WifiConnect);
        assert_eq!((settings.joining.clone(), settings.busy.clone()), (Some(("Cafe".into(), "short".into())), None), "too short to be its password");
        // A look that comes back meanwhile does not move the field being typed in.
        settings.update(Msg::WifiFound(wifi::Wifi::default()));
        settings.update(Msg::Network(network::Network::default()));
        assert_eq!((settings.wifi.as_ref(), settings.network.as_ref().map(|n| n.connections.len())), (Some(&found), Some(1)));
        // Its row, with the field, draws.
        let mut h = Harness::new(settings, Size::new(920.0, 640.0)).unwrap();
        h.render(1.0);
        let mut settings = std::mem::replace(h.app_mut(), Settings::new());
        settings.update(Msg::WifiPassword("long enough".into()));
        settings.update(Msg::WifiConnect);
        assert_eq!((settings.joining.clone(), settings.busy.as_deref()), (None, Some("Cafe")), "the password is not kept once handed over");
        settings.update(Msg::WifiPick("Home".into()));
        assert_eq!(settings.busy.as_deref(), Some("Cafe"), "one at a time");
        settings.update(Msg::WifiJoined("Cafe".into(), Err("Could not join Cafe. Check the password.".into())));
        assert!(settings.busy.is_none() && settings.error.as_deref().is_some_and(|e| e.contains("Cafe")));
        settings.update(Msg::WifiPick("Home".into()));
        assert_eq!((settings.joining.clone(), settings.busy.as_deref(), settings.error.clone()), (None, Some("Home"), None));
        settings.update(Msg::WifiJoined("Home".into(), Ok(())));
        assert!(settings.wifi.as_ref().unwrap().networks[0].connected);
        settings.update(Msg::WifiLeave);
        assert!(!settings.wifi.as_ref().unwrap().networks[0].connected);
        settings.update(Msg::WifiForget("Home".into()));
        assert_eq!(settings.wifi.as_ref().unwrap().networks[0].profile, None);
        settings.update(Msg::WifiPower(false));
        assert_eq!(settings.wifi.as_ref().and_then(|w| w.on), Some(false));
        settings.update(Msg::WifiFound(found));
        assert_eq!(settings.wifi.as_ref().and_then(|w| w.on), Some(false), "a stale answer just after the switch");
        settings.update(Msg::OpenLocation);
        settings.update(Msg::Page(Page::Bluetooth));
        settings.update(Msg::Bluetooth(bluetooth::Bluetooth { on: Some(true), devices: vec![bluetooth::Device { name: "Magic Keyboard".into(), kind: "Keyboard".into(), connected: true, battery: Some("80%".into()) }] }));
        settings.update(Msg::BluetoothPower(false));
        assert_eq!(settings.bluetooth.as_ref().and_then(|b| b.on), Some(false));
        settings.update(Msg::OpenMonitor);

        // Startup, and trying a notification.
        settings.update(Msg::Page(Page::Startup));
        settings.update(Msg::Starting(1, true));
        settings.update(Msg::Starting(9, true));
        assert_eq!(settings.starting, [false, true, false, false]);
        settings.update(Msg::Page(Page::Notifications));
        settings.update(Msg::NotificationSeconds(9.0));
        settings.update(Msg::TryNotification);
        assert_eq!((settings.desktop.appearance.notification_seconds, settings.tried.as_ref().map(|t| t.0)), (9.0, Some(Tone::Good)));
        settings.update(Msg::Page(Page::Shortcuts));
        assert_eq!(settings.tried.as_ref().map(|t| t.0), Some(Tone::Good), "kept until the page is come to again");
        settings.update(Msg::Page(Page::Notifications));
        assert_eq!(settings.tried, None);
        let mut h = Harness::new(settings, Size::new(920.0, 640.0)).unwrap();
        for page in Page::ALL {
            h.app_mut().update(Msg::Page(page));
            h.render(1.0);
        }
        drop(h);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
