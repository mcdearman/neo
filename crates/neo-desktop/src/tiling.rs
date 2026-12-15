//! How windows are laid out: left where they are put, or tiled.
//!
//! Tiled, the windows on a screen share it between them with none over
//! another, and are laid out afresh as windows come and go, the way a
//! dynamic tiling window manager does it. This is the part that knows
//! the layouts and keeps the settings; NeoShell is the part that moves
//! the windows.

use std::path::PathBuf;

use neo::Rect;

use crate::config::{self, File};

/// How windows are kept: where they are put, tiled, or on a scratchpad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Windows stay where they are put, as on any desktop.
    Floating,
    /// Windows are laid out to share the screen.
    Tiling,
    /// Windows lie about, and one moved to the side grows smaller. Only
    /// Neo's own compositor can do it; elsewhere windows are left to float.
    Scratchpad,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Floating, Mode::Tiling, Mode::Scratchpad];

    /// What it is called in `neo.toml`.
    pub fn id(self) -> &'static str {
        match self {
            Mode::Floating => "floating",
            Mode::Tiling => "tiling",
            Mode::Scratchpad => "scratchpad",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Floating => "Floating",
            Mode::Tiling => "Tiling",
            Mode::Scratchpad => "Scratchpad",
        }
    }

    /// The mode with this name in `neo.toml`, if there is one.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == id)
    }
}

/// How tiled windows share a screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// One window, or a few, large on the left; the rest stacked on the right.
    MasterStack,
    /// Side by side, each the screen's height.
    Columns,
    /// In rows and columns, as near square as their number allows.
    Grid,
    /// Each fills the screen; one is seen at a time.
    Monocle,
}

impl Layout {
    pub const ALL: [Layout; 4] = [Layout::MasterStack, Layout::Columns, Layout::Grid, Layout::Monocle];

    pub fn id(self) -> &'static str {
        match self {
            Layout::MasterStack => "master-stack",
            Layout::Columns => "columns",
            Layout::Grid => "grid",
            Layout::Monocle => "monocle",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Layout::MasterStack => "Master and stack",
            Layout::Columns => "Columns",
            Layout::Grid => "Grid",
            Layout::Monocle => "Monocle",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Layout::MasterStack => "The main window is large on the left, and the rest are stacked on the right.",
            Layout::Columns => "The windows stand side by side, each the height of the screen.",
            Layout::Grid => "The windows are in rows and columns, as near square as their number allows.",
            Layout::Monocle => "Every window fills the screen, and one is seen at a time.",
        }
    }

    /// The one after this, round again to the first.
    pub fn next(self) -> Self {
        Self::ALL[(Self::ALL.iter().position(|l| *l == self).unwrap_or(0) + 1) % Self::ALL.len()]
    }
}

/// Where a window that has just opened goes among the tiled ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewWindow {
    /// It becomes the main window, and the one that was moves to the stack.
    Master,
    /// It goes to the end of the stack.
    Stack,
}

/// The windowing settings, kept under `[windows]` in `neo.toml`.
#[derive(Clone, Debug, PartialEq)]
pub struct Windowing {
    pub mode: Mode,
    pub layout: Layout,
    /// The share of the screen's width the main windows take, in the
    /// master and stack layout.
    pub ratio: f32,
    /// How many windows are main ones.
    pub masters: u32,
    /// The room between one window and the next, in points.
    pub gap: f32,
    /// The room between the windows and the screen's edges.
    pub margin: f32,
    pub new_window: NewWindow,
    /// Apps whose windows are never tiled, by name.
    pub floating: Vec<String>,
}

/// The least and most of the screen the main windows may take.
pub const RATIOS: (f32, f32) = (0.3, 0.8);
/// The most windows that can be main ones.
pub const MOST_MASTERS: u32 = 4;
/// The widest the gaps can be.
pub const WIDEST_GAP: f32 = 40.0;

impl Default for Windowing {
    fn default() -> Self {
        Self { mode: Mode::Floating, layout: Layout::MasterStack, ratio: 0.55, masters: 1, gap: 8.0, margin: 8.0, new_window: NewWindow::Stack, floating: vec![] }
    }
}

impl Windowing {
    /// The file these are kept in: `neo.toml`, under `[windows]`.
    pub fn path() -> PathBuf {
        config::desktop_path()
    }

    pub fn load() -> Self {
        Self::try_load().unwrap_or_default()
    }

    /// Reads the settings file, or says what is wrong with it.
    pub fn try_load() -> Result<Self, String> {
        let mut file = File::desktop();
        if let Some(problem) = file.problem() {
            return Err(problem);
        }
        // Kept in a file of its own before: brought over, the once.
        if !file.has(&["windows"])
            && let Ok(old) = std::fs::read_to_string(crate::config_dir().join("windowing.conf"))
        {
            let w = Self::legacy(&old);
            w.write(&mut file);
            let _ = file.save();
            return Ok(w);
        }
        Ok(Self::read(&file))
    }

    pub fn save(&self) -> std::io::Result<()> {
        let mut file = File::desktop();
        self.write(&mut file);
        file.save()
    }

    /// The settings in a file. What is missing or makes no sense keeps
    /// its default, and numbers are kept within bounds.
    pub fn read(file: &File) -> Self {
        let mut w = Self::default();
        let num = |key: &str, lo: f32, hi: f32, or: f32| file.number(&["windows", key]).map_or(or, |n| (n as f32).clamp(lo, hi));
        w.mode = file.text(&["windows", "mode"]).and_then(Mode::from_id).unwrap_or(w.mode);
        w.layout = file.text(&["windows", "layout"]).and_then(|v| Layout::ALL.into_iter().find(|l| l.id() == v)).unwrap_or(w.layout);
        w.ratio = num("main-share", RATIOS.0, RATIOS.1, w.ratio);
        w.masters = num("main-windows", 1.0, MOST_MASTERS as f32, w.masters as f32).round() as u32;
        w.gap = num("gap", 0.0, WIDEST_GAP, w.gap);
        w.margin = num("margin", 0.0, WIDEST_GAP, w.margin);
        w.new_window = if file.text(&["windows", "new-window"]) == Some("main") { NewWindow::Master } else { NewWindow::Stack };
        for app in file.list(&["windows", "float"]).unwrap_or_default() {
            if !app.trim().is_empty() && !w.floats(&app) {
                w.floating.push(app);
            }
        }
        w
    }

    /// Puts the settings into a file, leaving whatever else is in it.
    pub fn write(&self, file: &mut File) {
        file.set(&["windows", "mode"], self.mode.id());
        file.set(&["windows", "layout"], self.layout.id());
        file.set_number(&["windows", "main-share"], self.ratio);
        file.set(&["windows", "main-windows"], i64::from(self.masters));
        file.set_number(&["windows", "gap"], self.gap);
        file.set_number(&["windows", "margin"], self.margin);
        file.set(&["windows", "new-window"], if self.new_window == NewWindow::Master { "main" } else { "stack" });
        file.set_list(&["windows", "float"], &self.floating);
    }

    /// The settings as a file of their own would have them.
    pub fn encode(&self) -> String {
        let mut file = File::parse("");
        self.write(&mut file);
        file.encode()
    }

    /// The settings in a file's text.
    pub fn parse(text: &str) -> Self {
        Self::read(&File::parse(text))
    }

    /// Reads the `key = value` lines of `windowing.conf`, where these
    /// were kept before `neo.toml`.
    fn legacy(text: &str) -> Self {
        let mut w = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            match key.trim() {
                "mode" => w.mode = if value == "tiling" { Mode::Tiling } else { Mode::Floating },
                "layout" => w.layout = Layout::ALL.into_iter().find(|l| l.id() == value).unwrap_or(w.layout),
                "ratio" => w.ratio = value.parse().map_or(w.ratio, |r: f32| r.clamp(RATIOS.0, RATIOS.1)),
                "masters" => w.masters = value.parse().map_or(w.masters, |m: u32| m.clamp(1, MOST_MASTERS)),
                "gap" => w.gap = value.parse().map_or(w.gap, |g: f32| g.clamp(0.0, WIDEST_GAP)),
                "margin" => w.margin = value.parse().map_or(w.margin, |g: f32| g.clamp(0.0, WIDEST_GAP)),
                "new-window" => w.new_window = if value == "master" { NewWindow::Master } else { NewWindow::Stack },
                "float" if !value.is_empty() && !w.floating.iter().any(|a| a == value) => w.floating.push(value.to_owned()),
                _ => {}
            }
        }
        w
    }

    /// Whether an app's windows are left out of the tiling.
    pub fn floats(&self, app: &str) -> bool {
        self.floating.iter().any(|a| a.eq_ignore_ascii_case(app))
    }

    /// Where each of `n` windows goes in `area`, the first being the main
    /// one: the layout, with the margin kept round the edge and the gap
    /// between one window and the next.
    pub fn arrange(&self, n: usize, area: Rect) -> Vec<Rect> {
        if n == 0 {
            return vec![];
        }
        let inside = Rect::new(area.x + self.margin, area.y + self.margin, (area.w - self.margin * 2.0).max(1.0), (area.h - self.margin * 2.0).max(1.0));
        let whole = |r: Rect| Rect::new(r.x.round(), r.y.round(), r.w.round().max(1.0), r.h.round().max(1.0));
        // `count` rectangles down a column, or across a row, with the gap between.
        let down = |column: Rect, count: usize| -> Vec<Rect> {
            let each = (column.h - self.gap * (count as f32 - 1.0)) / count as f32;
            (0..count).map(|i| whole(Rect::new(column.x, column.y + i as f32 * (each + self.gap), column.w, each))).collect()
        };
        let across = |row: Rect, count: usize| -> Vec<Rect> {
            let each = (row.w - self.gap * (count as f32 - 1.0)) / count as f32;
            (0..count).map(|i| whole(Rect::new(row.x + i as f32 * (each + self.gap), row.y, each, row.h))).collect()
        };
        match self.layout {
            Layout::Monocle => vec![whole(inside); n],
            Layout::Columns => across(inside, n),
            Layout::Grid => {
                let columns = (n as f32).sqrt().ceil() as usize;
                let rows = n.div_ceil(columns);
                let mut out = Vec::with_capacity(n);
                for (r, strip) in down(inside, rows).into_iter().enumerate() {
                    // The last row has what is left, and they share its width.
                    let in_row = if r + 1 == rows { n - columns * (rows - 1) } else { columns };
                    out.extend(across(strip, in_row));
                }
                out
            }
            Layout::MasterStack => {
                let masters = (self.masters as usize).clamp(1, n);
                // With nothing to stack, the main windows have the screen.
                if masters == n {
                    return down(inside, n);
                }
                let wide = ((inside.w - self.gap) * self.ratio).round();
                let mut out = down(Rect::new(inside.x, inside.y, wide, inside.h), masters);
                out.extend(down(Rect::new(inside.x + wide + self.gap, inside.y, inside.w - wide - self.gap, inside.h), n - masters));
                out
            }
        }
    }
}

/// How the scratchpad makes windows smaller towards the sides of the
/// screen, kept under `[scratchpad]` in `neo.toml`. Neo's compositor reads
/// these, with the same bounds and defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scratchpad {
    /// The size of a window right at the edge, as a share of its own.
    pub smallest: f32,
    /// How far in from each side windows shrink, as a share of the screen's width.
    pub reach: f32,
}

/// The least and most [`Scratchpad::smallest`] can be.
pub const SMALLEST: (f32, f32) = (0.1, 0.8);
/// The least and most [`Scratchpad::reach`] can be.
pub const REACH: (f32, f32) = (0.05, 0.45);

impl Default for Scratchpad {
    fn default() -> Self {
        Self { smallest: 0.22, reach: 0.2 }
    }
}

impl Scratchpad {
    pub fn load() -> Self {
        Self::read(&File::desktop())
    }

    pub fn read(file: &File) -> Self {
        let d = Self::default();
        let num = |key: &str, (lo, hi): (f32, f32), or: f32| file.number(&["scratchpad", key]).map_or(or, |n| (n as f32).clamp(lo, hi));
        Self { smallest: num("smallest", SMALLEST, d.smallest), reach: num("reach", REACH, d.reach) }
    }

    pub fn write(&self, file: &mut File) {
        file.set_number(&["scratchpad", "smallest"], self.smallest);
        file.set_number(&["scratchpad", "reach"], self.reach);
    }

    pub fn save(&self) -> std::io::Result<()> {
        let mut file = File::desktop();
        if let Some(problem) = file.problem() {
            return Err(std::io::Error::other(problem));
        }
        self.write(&mut file);
        file.save()
    }

    /// How big a window is with its middle `from_side` of the screen's
    /// width in from the nearer side, as the compositor works it out.
    pub fn scale_at(&self, from_side: f32) -> f32 {
        // The outermost part is all the smallest size.
        let start = self.reach * 0.2;
        let t = ((from_side - start) / (self.reach - start)).clamp(0.0, 1.0);
        self.smallest + (1.0 - self.smallest) * t * t * (3.0 - 2.0 * t)
    }
}

/// The keys that work the tiling while it is on, each held with Control
/// and Option (Alt): the key, and what it does. NeoShell binds them and
/// Settings lists them.
pub const KEYS: [(&str, &str); 10] =
    [("J", "Go to the next window"), ("K", "Go to the window before"), ("Return", "Make this the main window"), ("L", "Give the main window more room"), ("H", "Give the main window less room"), (".", "One more main window"), (",", "One fewer main window"), ("Space", "Change to the next layout"), ("F", "Let this window float, or tile it again"), ("R", "Lay the windows out again")];

/// What NeoShell says of how the tiling is going, for Settings to show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Whether it has been given leave to move other apps' windows.
    pub allowed: bool,
    /// How many windows it is laying out.
    pub windows: u32,
    /// Whether this system's windows can be laid out by it at all.
    pub possible: bool,
}

/// A file Settings leaves for NeoShell to find: the user has asked for it
/// to be allowed to move windows, and NeoShell is to have the system ask.
pub fn ask_path() -> PathBuf {
    crate::config_dir().join("windowing.ask")
}

impl Status {
    pub fn path() -> PathBuf {
        crate::config_dir().join("windowing.status")
    }

    pub fn load() -> Option<Self> {
        let text = std::fs::read_to_string(Self::path()).ok()?;
        let said = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
        Some(Self { allowed: said("allowed =") == Some("true"), windows: said("windows =").and_then(|v| v.parse().ok()).unwrap_or(0), possible: said("possible =") != Some("false") })
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, format!("allowed = {}\nwindows = {}\npossible = {}\n", self.allowed, self.windows, self.possible))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect { x: 0.0, y: 30.0, w: 1440.0, h: 870.0 };

    fn plain() -> Windowing {
        Windowing { mode: Mode::Tiling, gap: 10.0, margin: 20.0, ..Windowing::default() }
    }

    fn check(rects: &[Rect], w: &Windowing) {
        for (i, a) in rects.iter().enumerate() {
            assert!(a.x >= SCREEN.x + w.margin - 1.0 && a.y >= SCREEN.y + w.margin - 1.0 && a.right() <= SCREEN.right() - w.margin + 1.0 && a.bottom() <= SCREEN.bottom() - w.margin + 1.0, "inside the margin: {a:?}");
            if w.layout != Layout::Monocle {
                for b in &rects[i + 1..] {
                    assert!(a.right() <= b.x + 0.5 || b.right() <= a.x + 0.5 || a.bottom() <= b.y + 0.5 || b.bottom() <= a.y + 0.5, "{a:?} and {b:?} overlap");
                }
            }
        }
    }

#[test]
    fn the_scratchpad_is_kept_beside_the_windows_and_within_bounds() {
        let mut file = File::parse("[windows]\nmode = \"scratchpad\"\n[scratchpad]\nsmallest = 0.01\n");
        assert_eq!(Scratchpad::read(&file), Scratchpad { smallest: 0.1, reach: 0.2 }, "too small is the least, and what is missing its default");
        Scratchpad { smallest: 0.5, reach: 0.3 }.write(&mut file);
        assert_eq!(Scratchpad::read(&file), Scratchpad { smallest: 0.5, reach: 0.3 });
        assert_eq!(Windowing::read(&file).mode, Mode::Scratchpad, "the windows' own are left as they were");
        let s = Scratchpad::default();
        assert_eq!((s.scale_at(0.0), s.scale_at(0.02), s.scale_at(0.5)), (0.22, 0.22, 1.0));
        assert!(s.scale_at(0.1) > 0.22 && s.scale_at(0.1) < 1.0);
    }

        #[test]
    fn a_main_window_and_a_stack() {
        let w = plain();
        assert_eq!(w.arrange(0, SCREEN), vec![]);
        assert_eq!(w.arrange(1, SCREEN), [Rect::new(20.0, 50.0, 1400.0, 830.0)], "one window has the screen, less the margin");
        let two = w.arrange(2, SCREEN);
        assert_eq!(two, [Rect::new(20.0, 50.0, 765.0, 830.0), Rect::new(795.0, 50.0, 625.0, 830.0)], "55% for the main one, the gap, and the rest");
        let four = w.arrange(4, SCREEN);
        assert_eq!((four[0], four[1].x, four[1].w), (two[0], 795.0, 625.0), "the main window keeps its place as the stack fills");
        assert_eq!((four[1].y, four[2].y - four[1].bottom(), four[3].bottom()), (50.0, 10.0, 880.0), "the stack shares the height, with the gap between");
        check(&four, &w);
        // More main windows, and a wider share for them.
        let w = Windowing { masters: 2, ratio: 0.7, ..plain() };
        let five = w.arrange(5, SCREEN);
        assert_eq!((five[0].x, five[1].x, five[2].x, five[0].w), (20.0, 20.0, five[4].x, 973.0), "two on the left, three on the right");
        assert_eq!(w.arrange(2, SCREEN).iter().map(|r| r.w).collect::<Vec<_>>(), [1400.0, 1400.0], "with none to stack, the main ones have it all");
        check(&five, &w);
    }

    #[test]
    fn columns_a_grid_and_one_at_a_time() {
        let w = Windowing { layout: Layout::Columns, ..plain() };
        let three = w.arrange(3, SCREEN);
        assert_eq!((three.len(), three[0].h, three[0].w, three[1].x - three[0].right()), (3, 830.0, 460.0, 10.0));
        check(&three, &w);
        let w = Windowing { layout: Layout::Grid, ..plain() };
        let five = w.arrange(5, SCREEN);
        assert_eq!((five[0].y, five[2].y, five[3].y, five[3].w, five[4].right()), (50.0, 50.0, five[4].y, 695.0, 1420.0), "three above and two below, the two sharing the width");
        assert_eq!(w.arrange(4, SCREEN).iter().map(|r| (r.w, r.h)).collect::<Vec<_>>(), vec![(695.0, 410.0); 4], "four are two by two");
        check(&five, &w);
        let w = Windowing { layout: Layout::Monocle, ..plain() };
        assert_eq!(w.arrange(3, SCREEN), vec![Rect::new(20.0, 50.0, 1400.0, 830.0); 3]);
        for n in 1..=9 {
            for layout in Layout::ALL {
                let w = Windowing { layout, masters: 2, ..plain() };
                let rects = w.arrange(n, SCREEN);
                assert_eq!(rects.len(), n);
                check(&rects, &w);
            }
        }
    }

    #[test]
    fn every_mode_is_kept_as_it_was_chosen() {
        for mode in Mode::ALL {
            let w = Windowing { mode, ..Windowing::default() };
            assert_eq!(Windowing::parse(&w.encode()).mode, mode);
        }
        // Read, changed in something else and written, the mode stays.
        let mut file = File::parse("[windows]\nmode = \"scratchpad\" # mine\ngap = 4\n");
        Windowing { gap: 8.0, ..Windowing::read(&file) }.write(&mut file);
        assert!(file.encode().contains("mode = \"scratchpad\" # mine"), "{}", file.encode());
        assert_eq!(Windowing::parse("[windows]\nmode = \"sideways\"").mode, Mode::Floating, "what makes no sense keeps the default");
    }

    #[test]
    fn the_settings_are_written_and_read_back() {
        let w = Windowing { mode: Mode::Tiling, layout: Layout::Grid, ratio: 0.65, masters: 2, gap: 12.0, margin: 4.0, new_window: NewWindow::Master, floating: vec!["System Settings".into(), "NeoCal".into()] };
        assert_eq!(Windowing::parse(&w.encode()), w);
        assert_eq!(Windowing::parse(""), Windowing::default());
        assert_eq!(Windowing::default().mode, Mode::Floating, "nothing is moved until it is asked for");
        // What makes no sense is kept within bounds or left as it was.
        assert_eq!(w.encode(), "[windows]\nmode = \"tiling\"\nlayout = \"grid\"\nmain-share = 0.65\nmain-windows = 2\ngap = 12\nmargin = 4\nnew-window = \"main\"\nfloat = [\"System Settings\", \"NeoCal\"]\n");
        // What was kept in windowing.conf before is read as it was.
        assert_eq!(Windowing::legacy("mode = tiling\nlayout = grid\nratio = 0.65\nmasters = 2\ngap = 12\nmargin = 4\nnew-window = master\nfloat = System Settings\nfloat = NeoCal\n"), w);
        let odd = Windowing::parse("[windows]\nmode = \"sideways\"\nlayout = \"spiral\"\nmain-share = 9\nmain-windows = 0\ngap = -4\nmargin = 900\nfloat = [\"\", \"Notes\", \"notes\"]\n");
        assert_eq!((odd.mode, odd.layout, odd.ratio, odd.masters, odd.gap, odd.margin, odd.floating.clone()), (Mode::Floating, Layout::MasterStack, 0.8, 1, 0.0, 40.0, vec!["Notes".to_owned()]));
        assert!(odd.floats("notes") && !odd.floats("Safari"));
        assert_eq!(Layout::ALL.map(Layout::next), [Layout::Columns, Layout::Grid, Layout::Monocle, Layout::MasterStack]);
    }
}
