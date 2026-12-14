//! Files: browse, open and organise files.
//!
//!     cargo run -p neo-files [folder]
//!     cargo run -p neo-files -- --snapshot target/snapshots
//!
//! Double-click or press Enter to open. Backspace goes back, Delete moves
//! the selection to the Trash, and typing in the search field filters the
//! current folder.

// Release builds on Windows open no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod archive;
mod clip;
mod folders;
mod props;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use neo::prelude::*;
use neo::{Image, Key, KeyEvent, Modifiers, Point, Proxy, Size, WindowGeometry};
use neo_desktop::fs::{file_icon, friendly_time, home_dir, human_size, move_to_trash, natural_cmp, open_file, roots, user_dir};
use neo_desktop::ui::{nav_item, notice, section, split};
use neo_desktop::Desktop;

/// Rows beyond this are not built; searching narrows the list instead.
const MAX_ROWS: usize = 800;
const DOUBLE_CLICK: Duration = Duration::from_millis(450);

#[derive(Clone, Debug)]
struct Entry {
    name: String,
    path: PathBuf,
    dir: bool,
    link: bool,
    size: u64,
    modified: Option<SystemTime>,
    /// When the file was created. Some Linux file systems do not record it.
    created: Option<SystemTime>,
}

impl Entry {
    fn hidden(&self) -> bool {
        self.name.starts_with('.')
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SortBy {
    Name,
    Size,
    Modified,
    Created,
}

/// An inline name field for a new folder or a rename.
#[derive(Clone, Debug)]
enum Naming {
    NewFolder(String),
    Rename { from: PathBuf, name: String },
}

struct Files {
    desktop: Desktop,
    dir: PathBuf,
    entries: Vec<Entry>,
    stamp: Option<SystemTime>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    /// The selected entries, in the order they were chosen.
    selected: Vec<PathBuf>,
    /// Where a Shift-click's range starts: the last entry clicked on its own.
    anchor: Option<PathBuf>,
    last_click: Option<(PathBuf, Instant)>,
    query: String,
    show_hidden: bool,
    sort: SortBy,
    descending: bool,
    naming: Option<Naming>,
    /// The open context menu: what was right-clicked (nothing, for the
    /// folder's own background) and where.
    menu: Option<(Option<PathBuf>, Point)>,
    status: Option<(Tone, String)>,
    proxy: Option<Proxy<Msg>>,
    view: ViewMode,
    /// The window's width, to work out how many tiles fit in a row.
    width: f32,
    thumbs: std::collections::HashMap<PathBuf, Thumb>,
    /// Pictures waiting for the thumbnail worker, tagged with the folder
    /// visit they belong to.
    thumb_queue: Option<std::sync::mpsc::Sender<(u64, PathBuf)>>,
    /// Counts folder visits, so the worker can skip work for a folder that
    /// is no longer shown.
    visit: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// How much each folder seen holds, kept while moving around so going
    /// back shows them at once, and measured again on each visit.
    sizes: std::collections::HashMap<PathBuf, FolderSize>,
    /// Add folders up on the spot when there are no workers to do it:
    /// for tests and pictures, which have none. A window being opened
    /// waits for its workers instead, or it would not appear until every
    /// folder in sight had been read to the bottom.
    measure_now: bool,
    /// Folders waiting for the measuring workers, tagged like thumbnails.
    size_queue: Option<std::sync::mpsc::Sender<(u64, PathBuf)>>,
    /// The folders bookmarked in the sidebar, in order.
    bookmarks: Vec<PathBuf>,
    /// Where they are kept. Tests keep them nowhere unless they say where.
    bookmarks_file: Option<PathBuf>,
    /// The menu open on a bookmark, and where.
    bookmark_menu: Option<(PathBuf, Point)>,
    /// How folders were last shown, for coming back to them, and where
    /// that is kept. Tests keep it nowhere unless they say where.
    views: Vec<(PathBuf, ViewMode)>,
    views_file: Option<PathBuf>,
    /// The file or folder whose Properties are showing.
    props: Option<props::Properties>,
    /// Raised to bring the selection into view, when it has moved without
    /// being clicked: by the keyboard, or by being asked to show a file.
    reveal: u64,
    /// The sheet for making an archive, while it is open.
    compressing: Option<Compressing>,
    /// The format chosen last, offered first the next time.
    format: archive::Format,
    /// What this window last cut or copied. The clipboard itself says what
    /// there is to paste; this says it was cut where the clipboard cannot
    /// (macOS and Linux), and is all there is in tests.
    clip: Option<clip::Clip>,
    /// What was cut, shown faded until it is pasted.
    cut: std::collections::HashSet<PathBuf>,
    /// Whether there is anything to paste, looked at when a menu opens.
    can_paste: bool,
}

/// What is to go in an archive, and as what.
#[derive(Clone, Debug)]
struct Compressing {
    sources: Vec<PathBuf>,
    name: String,
    format: archive::Format,
}

/// What is known of how much a folder holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FolderSize {
    /// Being added up, with nothing known yet.
    Measuring,
    Known(u64),
    /// It could not be read.
    Unknown,
}

#[derive(Clone, Debug)]
enum Msg {
    Go(PathBuf),
    Back,
    Forward,
    Up,
    Click(PathBuf, Modifiers),
    SelectAll,
    Open,
    Query(String),
    Hidden,
    Sort(SortBy),
    NewFolder,
    Rename,
    NameInput(String),
    NameSubmit,
    NameCancel,
    Trash,
    Select(isize),
    /// A right click on an entry, or on the empty part of the folder.
    Context(Option<PathBuf>, Point),
    CloseMenu,
    Choose(Choice),
    /// Files were let go over a folder: this one, a subfolder or a place.
    Drop(PathBuf, Vec<PathBuf>),
    /// A drop finished copying or moving.
    Dropped(Result<neo_desktop::fs::Transferred, String>),
    View(ViewMode),
    Geometry(WindowGeometry),
    /// The worker finished a thumbnail, or found the file is not a picture.
    Thumb(PathBuf, Option<Image>),
    /// A worker finished adding up what a folder holds.
    Measured(PathBuf, Option<u64>),
    /// Take a folder out of the sidebar.
    /// Things were dropped on the Bookmarks heading: the folders among them
    /// are bookmarked, not copied.
    BookmarkDrop(Vec<PathBuf>),
    RemoveBookmark(PathBuf),
    CloseProps,
    /// Put this text on the clipboard: a path, from the menu or from Properties.
    Copy(String),
    /// Put the selection on the clipboard: cut, to be moved, or copied.
    Clip { cut: bool },
    /// Paste what is on the clipboard into this folder, or into the one given.
    Paste(Option<PathBuf>),
    /// A paste finished: what it did, and what was cut if it was moved.
    Pasted(Result<clip::Pasted, String>, Option<Vec<PathBuf>>),
    /// The archive's name, as typed in the sheet.
    ArchiveName(String),
    ArchiveFormat(archive::Format),
    /// Make the archive the sheet describes.
    CompressNow,
    CloseCompress,
    /// An archive was made, or what was in one taken out: the path of what
    /// came of it, to select.
    Archived(Result<PathBuf, String>),
    /// A right click on a bookmark.
    BookmarkMenu(PathBuf, Point),
    CloseBookmarkMenu,
    Poll,
    /// The Settings entry and panel every Neo app has.
    Desktop(neo_desktop::DesktopMsg),
}

/// How the folder's contents are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewMode {
    /// One entry a row, with size and dates.
    List,
    /// The same, with tighter rows to fit more in.
    Compact,
    /// A grid of tiles, with pictures shown as thumbnails.
    Grid,
}

/// A picture's thumbnail for the grid.
/// A video's thumbnail: the frame, with a border round it and a play sign
/// in the middle.
struct VideoMark {
    picture: [Element<Msg>; 1],
    glyph: Option<neo::TextLayout>,
}

impl neo::Widget<Msg> for VideoMark {
    fn children_mut(&mut self) -> &mut [Element<Msg>] {
        &mut self.picture
    }

    fn layout(&mut self, cx: &mut neo::Cx, limits: neo::Limits) -> Size {
        let size = self.picture[0].layout(cx, limits);
        self.picture[0].set_position(Point::ZERO);
        self.glyph = Some(cx.text().layout(&icons::PLAY.0.to_string(), &neo::TextStyle { size: 15.0, family: neo::FontFamily::Icons, line_height: 1.0, ..Default::default() }, None));
        size
    }

    fn draw(&self, cx: &mut neo::DrawCx) {
        use neo::ThemeCx;
        let b = cx.bounds();
        let theme = *cx.theme();
        let p = theme.palette();
        self.picture[0].draw(cx);
        // Over the frame, which is drawn after the shapes of its own layer.
        cx.scene.push_layer();
        // The frame's edge, square as the frame is.
        cx.scene.fill(b, 0.0, neo::Color::TRANSPARENT, Some((1.0, p.line)));
        // The play sign as Neo's own primary button: the accent, with the
        // sign in the colour that goes on it.
        let side = 30.0;
        let centre = b.center();
        let badge = neo::Rect::new((centre.x - side * 0.5).round(), (centre.y - side * 0.5).round(), side, side);
        let mut paint = theme.paint(Surface::Accent);
        paint.border = None;
        cx.scene.paint(badge, theme.small_radius() + 2.0, &paint);
        if let Some(glyph) = &self.glyph {
            let g = glyph.size();
            // Centred on the badge itself, by the sign's own box.
            cx.scene.text(glyph, Point::new(badge.x + (side - g.w) * 0.5, badge.y + (side - g.h) * 0.5), paint.content);
        }
    }

    fn event(&mut self, _cx: &mut neo::EventCx<Msg>, _event: &neo::Event) -> neo::Status {
        neo::Status::Ignored
    }
}

impl ViewMode {
    /// The word the view is written down as.
    fn name(self) -> &'static str {
        match self {
            ViewMode::List => "list",
            ViewMode::Compact => "compact",
            ViewMode::Grid => "grid",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [ViewMode::List, ViewMode::Compact, ViewMode::Grid].into_iter().find(|v| v.name() == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Thumb {
    /// Asked for; the worker has not answered yet.
    Loading,
    Ready(Image),
    /// Not a picture that can be read; the tile shows the file's icon.
    Failed,
}

/// Width of a grid tile and the space between tiles.
const TILE_W: f32 = 132.0;
const TILE_GAP: f32 = 6.0;
/// The longest side of a thumbnail, in pixels. Twice the tile's picture
/// box, so it stays sharp on high-density screens.
const THUMB_SIDE: u32 = 224;

/// Reads a picture and shrinks it to thumbnail size, turned the way the
/// camera recorded it should be shown.
fn thumbnail(path: &Path) -> Option<Image> {
    use image::{DynamicImage, ImageDecoder, ImageReader};
    // A video is shown by a frame of it, made by the system and kept.
    let frame = neo_desktop::fs::has_extension(path, neo_desktop::fs::VIDEO_EXTENSIONS).then(|| folders::video_frame(path, &folders::frames_dir(), THUMB_SIDE * 2));
    let path = match &frame {
        Some(made) => made.as_deref()?,
        None => path,
    };
    let mut decoder = ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    // Shrink large pictures; small ones are shown as they are.
    let small = if picture.width().max(picture.height()) > THUMB_SIDE { picture.thumbnail(THUMB_SIDE, THUMB_SIDE) } else { picture }.into_rgba8();
    let (w, h) = small.dimensions();
    Some(Image::frame(w, h, small.into_raw()))
}

/// A row of the context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Open,
    /// Open a terminal in the folder that was clicked, or in this folder.
    Terminal,
    Rename,
    Trash,
    NewFolder,
    Hidden,
    /// Put the folder clicked, or this one, in the sidebar, or take it out.
    Bookmark,
    /// Open what was clicked, or this folder, in NeoCode.
    Code,
    /// See what is using the space in a folder, in NeoDisk.
    Disk,
    CopyPath,
    Cut,
    Copy,
    /// Paste into the folder clicked, or into this one.
    Paste,
    /// Make a copy beside the original.
    Duplicate,
    /// Put the selection in an archive, from a sheet asking its name and kind.
    Compress,
    /// Take out what is in the selected archives, beside them.
    Extract,
    Properties,
}

fn read_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)?.flatten() {
        let path = e.path();
        let link = e.file_type().is_ok_and(|t| t.is_symlink());
        // Follow links for size and kind, but keep broken ones.
        let meta = std::fs::metadata(&path).or_else(|_| e.metadata());
        let (dir, size, modified, created) = match &meta {
            Ok(m) => (m.is_dir(), if m.is_dir() { 0 } else { m.len() }, m.modified().ok(), m.created().ok()),
            Err(_) => (false, 0, None, None),
        };
        out.push(Entry { name: e.file_name().to_string_lossy().into_owned(), path, dir, link, size, modified, created });
    }
    Ok(out)
}

fn dir_stamp(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).and_then(|m| m.modified()).ok()
}

impl Files {
    fn new(dir: PathBuf) -> Self {
        let mut f = Self {
            desktop: Desktop::load(),
            dir: PathBuf::new(),
            entries: vec![],
            stamp: None,
            back: vec![],
            forward: vec![],
            selected: vec![],
            anchor: None,
            last_click: None,
            query: String::new(),
            show_hidden: false,
            sort: SortBy::Name,
            descending: false,
            naming: None,
            menu: None,
            status: None,
            proxy: None,
            view: ViewMode::List,
            width: 1040.0,
            thumbs: Default::default(),
            thumb_queue: None,
            visit: Default::default(),
            sizes: Default::default(),
            measure_now: cfg!(test),
            size_queue: None,
            bookmarks_file: (!cfg!(test)).then(folders::bookmarks_file),
            bookmarks: vec![],
            bookmark_menu: None,
            views: vec![],
            views_file: (!cfg!(test)).then(folders::views_file),
            props: None,
            reveal: 0,
            compressing: None,
            format: archive::Format::Zip,
            clip: None,
            cut: Default::default(),
            can_paste: false,
        };
        if let Some(file) = &f.bookmarks_file {
            f.bookmarks = folders::load_bookmarks(file);
        }
        if let Some(file) = &f.views_file {
            f.views = folders::load_views(file).into_iter().filter_map(|(path, view)| Some((path, ViewMode::from_name(&view)?))).collect();
            // What a closed window left half-made, cleared in passing.
            std::thread::spawn(|| folders::tidy_frames(&folders::frames_dir()));
        }
        f.load(dir);
        f
    }

    /// Shows `dir` without touching history.
    fn load(&mut self, dir: PathBuf) {
        match read_dir(&dir) {
            Ok(entries) => {
                self.stamp = dir_stamp(&dir);
                self.entries = entries;
                if self.dir != dir {
                    // Shown the way it was last time, or the way the
                    // folder it is in was.
                    self.view = self.view_for(&dir);
                    // Thumbnails belong to the folder; drop them and any still queued.
                    self.thumbs.clear();
                    self.visit.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    self.selected.clear();
                    self.anchor = None;
                    self.query.clear();
                    self.naming = None;
                }
                self.dir = dir;
                self.status = None;
                self.request_thumbs();
                self.request_sizes();
            }
            Err(e) => self.status = Some((Tone::Bad, format!("Could not open {}: {e}", dir.display()))),
        }
    }

    fn navigate(&mut self, dir: PathBuf) {
        if dir == self.dir {
            return;
        }
        let from = self.dir.clone();
        self.load(dir.clone());
        if self.dir == dir {
            self.back.push(from);
            self.forward.clear();
        }
    }

    /// Asks the worker for thumbnails of the pictures shown, in grid view.
    fn request_thumbs(&mut self) {
        if self.view != ViewMode::Grid {
            return;
        }
        let Some(queue) = self.thumb_queue.clone() else { return };
        let visit = self.visit.load(std::sync::atomic::Ordering::Relaxed);
        let wanted: Vec<PathBuf> = self.visible().iter().take(MAX_ROWS).filter(|e| !e.dir && (neo_desktop::fs::has_extension(&e.path, neo_desktop::fs::IMAGE_EXTENSIONS) || neo_desktop::fs::has_extension(&e.path, neo_desktop::fs::VIDEO_EXTENSIONS))).map(|e| e.path.clone()).filter(|p| !self.thumbs.contains_key(p)).collect();
        for path in wanted {
            self.thumbs.insert(path.clone(), Thumb::Loading);
            let _ = queue.send((visit, path));
        }
    }

    /// How a folder is to be shown: the way it was last set, or failing
    /// that the way the nearest folder above it was, or as a list.
    fn view_for(&self, dir: &Path) -> ViewMode {
        dir.ancestors().find_map(|d| self.views.iter().find(|(path, _)| path == d).map(|(_, view)| *view)).unwrap_or(ViewMode::List)
    }

    /// Asks for each folder shown to be measured. What was known from an
    /// earlier visit stays showing until the new count is in.
    fn request_sizes(&mut self) {
        let visit = self.visit.load(std::sync::atomic::Ordering::Relaxed);
        let dirs: Vec<PathBuf> = self.entries.iter().filter(|e| e.dir && !e.link).map(|e| e.path.clone()).collect();
        for path in dirs {
            self.sizes.entry(path.clone()).or_insert(FolderSize::Measuring);
            match &self.size_queue {
                Some(queue) => {
                    let _ = queue.send((visit, path));
                }
                // No workers yet. They ask again when they start; only
                // where there will be none is it done here.
                None if self.measure_now => {
                    let size = folders::measure(&path, &|| true);
                    self.sizes.insert(path, size.map_or(FolderSize::Unknown, FolderSize::Known));
                }
                None => {}
            }
        }
    }

    /// How much an entry holds: a file's length, or a folder's contents
    /// once they have been added up.
    fn size_of(&self, e: &Entry) -> Option<u64> {
        if !e.dir {
            return Some(e.size);
        }
        match self.sizes.get(&e.path) {
            Some(FolderSize::Known(n)) => Some(*n),
            _ => None,
        }
    }

    /// Puts a folder in the sidebar, or takes it out, and writes it down.
    fn set_bookmark(&mut self, path: PathBuf, on: bool) {
        let had = self.bookmarks.contains(&path);
        if on && !had && path.is_dir() {
            self.bookmarks.push(path);
        } else if !on && had {
            self.bookmarks.retain(|b| *b != path);
        } else {
            return;
        }
        if let Some(file) = &self.bookmarks_file
            && let Err(e) = folders::save_bookmarks(file, &self.bookmarks)
        {
            self.status = Some((Tone::Bad, format!("Could not save the sidebar: {e}")));
        }
    }

    /// Selects a file of this folder and brings it into view, as when
    /// another app asks for it to be shown. A hidden file is shown for it.
    fn show(&mut self, file: PathBuf) {
        if self.entries.iter().find(|e| e.path == file).is_some_and(|e| e.hidden()) {
            self.show_hidden = true;
        }
        self.select_only(file);
        self.reveal += 1;
    }

    /// Selects one entry and nothing else, and makes it the range anchor.
    fn select_only(&mut self, path: PathBuf) {
        self.anchor = Some(path.clone());
        self.selected = vec![path];
    }

    fn reload(&mut self) {
        let dir = self.dir.clone();
        self.load(dir);
    }

    /// Entries after the hidden filter, search and sort.
    fn visible(&self) -> Vec<&Entry> {
        let q = self.query.to_lowercase();
        let mut v: Vec<&Entry> = self.entries.iter().filter(|e| self.show_hidden || !e.hidden()).filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q)).collect();
        v.sort_by(|a, b| {
            // Folders come first, except by size: then it is the biggest
            // thing that is wanted at the top, whatever it is.
            let dirs_first = if self.sort == SortBy::Size { std::cmp::Ordering::Equal } else { b.dir.cmp(&a.dir) };
            let by = match self.sort {
                SortBy::Name => natural_cmp(&a.name, &b.name),
                SortBy::Size => self.size_of(a).cmp(&self.size_of(b)).then_with(|| natural_cmp(&a.name, &b.name)),
                SortBy::Modified => a.modified.cmp(&b.modified),
                SortBy::Created => a.created.cmp(&b.created),
            };
            dirs_first.then(if self.descending { by.reverse() } else { by })
        });
        v
    }

    fn open_entry(&mut self, path: PathBuf) {
        let Some(e) = self.entries.iter().find(|e| e.path == path) else { return };
        if e.dir {
            self.navigate(path);
        } else if let Err(err) = open_file(&path) {
            self.status = Some((Tone::Bad, format!("Could not open {}: {err}", e.name)));
        }
    }

    /// Does `work` away from the window, saying `doing` meanwhile, and
    /// reports what came of it as [`Msg::Archived`]. Tests, with no worker
    /// to send it, wait for it.
    fn background(&mut self, doing: String, work: impl FnOnce() -> Result<PathBuf, String> + Send + 'static) {
        match self.proxy.clone() {
            Some(proxy) => {
                self.status = Some((Tone::Muted, doing));
                std::thread::spawn(move || {
                    // A fault in the work still ends the note that it is under way.
                    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err("That stopped with an internal error.".into()));
                    proxy.send(Msg::Archived(done))
                });
            }
            None => self.update(Msg::Archived(work())),
        }
    }

    fn finish_naming(&mut self) {
        let Some(naming) = self.naming.take() else { return };
        let result = match &naming {
            Naming::NewFolder(name) => valid_name(name).and_then(|n| std::fs::create_dir(self.dir.join(n)).map(|_| self.dir.join(n))),
            Naming::Rename { from, name } => valid_name(name).and_then(|n| {
                let to = self.dir.join(n);
                if to.symlink_metadata().is_ok() && &to != from {
                    return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{n} already exists")));
                }
                std::fs::rename(from, &to).map(|_| to)
            }),
        };
        match result {
            Ok(path) => {
                self.reload();
                self.select_only(path);
            }
            Err(e) => {
                self.status = Some((Tone::Bad, e.to_string()));
                self.naming = Some(naming);
            }
        }
    }
}

/// One path's name in quotes, or how many there are: "“notes.md”", "3 items".
fn quoted_or_count(paths: &[PathBuf], many: &str) -> String {
    match paths {
        [one] => format!("“{}”", one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
        _ => format!("{} {many}", paths.len()),
    }
}

fn valid_name(name: &str) -> std::io::Result<&str> {
    let n = name.trim();
    if n.is_empty() || n == "." || n == ".." || n.contains('/') || n.contains('\0') {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "Names can't be empty or contain a slash."));
    }
    Ok(n)
}

impl App for Files {
    type Message = Msg;

    fn title(&self) -> String {
        let name = self.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.dir.display().to_string());
        format!("{name} — Files")
    }

    fn window(&self) -> WindowSettings {
        WindowSettings { size: Size::new(1040.0, 680.0), min_size: Some(Size::new(640.0, 400.0)), app_id: Some("org.neo.Files".into()), ..Default::default() }
    }

    fn app_menu(&self) -> Vec<MenuEntry<Msg>> {
        self.desktop.app_menu(Msg::Desktop)
    }

    fn theme(&self, system: Scheme) -> Theme {
        self.desktop.theme(system)
    }

    fn start(&mut self, proxy: Proxy<Msg>) {
        self.proxy = Some(proxy.clone());
        // One worker makes thumbnails, so a folder of photos does not swamp the machine.
        let (tx, rx) = std::sync::mpsc::channel::<(u64, PathBuf)>();
        let visit = self.visit.clone();
        let thumbs = proxy.clone();
        std::thread::spawn(move || {
            let proxy = thumbs;
            for (wanted_in, path) in rx {
                // The folder has changed since this was asked for.
                if visit.load(std::sync::atomic::Ordering::Relaxed) != wanted_in {
                    continue;
                }
                let image = thumbnail(&path);
                if !proxy.send(Msg::Thumb(path, image)) {
                    return;
                }
            }
        });
        self.thumb_queue = Some(tx);
        self.request_thumbs();
        // A few workers add up folders, each taking the next one waiting, so
        // one huge folder does not hold up the rest.
        let (tx, rx) = std::sync::mpsc::channel::<(u64, PathBuf)>();
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        for _ in 0..3 {
            let (rx, visit, proxy) = (rx.clone(), self.visit.clone(), proxy.clone());
            std::thread::spawn(move || {
                loop {
                    let Ok((wanted_in, path)) = rx.lock().unwrap_or_else(|e| e.into_inner()).recv() else { return };
                    // Given up as soon as the folder shown changes.
                    let current = || visit.load(std::sync::atomic::Ordering::Relaxed) == wanted_in;
                    if !current() {
                        continue;
                    }
                    let size = folders::measure(&path, &current);
                    // Nothing, if it stopped because the folder changed;
                    // otherwise the size, or that it could not be read.
                    if (size.is_some() || current()) && !proxy.send(Msg::Measured(path, size)) {
                        return;
                    }
                }
            });
        }
        self.size_queue = Some(tx);
        self.request_sizes();
    }

    fn on_window_geometry(&self, geometry: WindowGeometry) -> Option<Msg> {
        Some(Msg::Geometry(geometry))
    }

    fn subscriptions(&self) -> Vec<Subscription<Msg>> {
        vec![Desktop::subscription(Msg::Poll)]
    }

    fn on_key(&self, k: &KeyEvent) -> Option<Msg> {
        let cmd = k.modifiers.command();
        match &k.key {
            Key::Up if k.modifiers.alt => Some(Msg::Up),
            Key::Up => Some(Msg::Select(-1)),
            Key::Down => Some(Msg::Select(1)),
            Key::Enter => Some(Msg::Open),
            Key::Backspace if !cmd => Some(Msg::Back),
            Key::Backspace | Key::Delete => Some(Msg::Trash),
            Key::Left if k.modifiers.alt => Some(Msg::Back),
            Key::Right if k.modifiers.alt => Some(Msg::Forward),
            Key::Character(c) if cmd && c == "a" => Some(Msg::SelectAll),
            Key::Character(c) if cmd && c.eq_ignore_ascii_case("x") => Some(Msg::Clip { cut: true }),
            Key::Character(c) if cmd && c.eq_ignore_ascii_case("c") => Some(Msg::Clip { cut: false }),
            // Into the folder that is showing, whatever is selected, as Explorer and Finder do.
            Key::Character(c) if cmd && c.eq_ignore_ascii_case("v") => Some(Msg::Paste(None)),
            Key::Character(c) if cmd && c == "h" => Some(Msg::Hidden),
            Key::Character(c) if cmd && c == "n" && k.modifiers.shift => Some(Msg::NewFolder),
            _ => None,
        }
    }

    fn update(&mut self, m: Msg) {
        match m {
            Msg::Go(p) => self.navigate(p),
            Msg::Back => {
                if let Some(p) = self.back.pop() {
                    let from = self.dir.clone();
                    self.load(p);
                    self.forward.push(from);
                }
            }
            Msg::Forward => {
                if let Some(p) = self.forward.pop() {
                    let from = self.dir.clone();
                    self.load(p);
                    self.back.push(from);
                }
            }
            Msg::Up => {
                if let Some(parent) = self.dir.parent() {
                    let child = self.dir.clone();
                    self.navigate(parent.to_path_buf());
                    self.select_only(child);
                    self.reveal += 1;
                }
            }
            Msg::Click(p, modifiers) => {
                if modifiers.shift {
                    // Everything from the anchor to here, in the order shown.
                    let order: Vec<PathBuf> = self.visible().iter().map(|e| e.path.clone()).collect();
                    let anchor = self.anchor.clone().filter(|a| order.contains(a)).unwrap_or_else(|| p.clone());
                    if let (Some(a), Some(b)) = (order.iter().position(|x| *x == anchor), order.iter().position(|x| *x == p)) {
                        let range = order[a.min(b)..=a.max(b)].to_vec();
                        // With Command or Ctrl too, the range adds to what is selected.
                        if !modifiers.command() {
                            self.selected.clear();
                        }
                        for path in range {
                            if !self.selected.contains(&path) {
                                self.selected.push(path);
                            }
                        }
                        self.anchor = Some(anchor);
                    }
                    self.last_click = None;
                } else if modifiers.command() {
                    // Add or remove this one entry.
                    match self.selected.iter().position(|x| *x == p) {
                        Some(i) => {
                            self.selected.remove(i);
                        }
                        None => self.selected.push(p.clone()),
                    }
                    self.anchor = Some(p);
                    self.last_click = None;
                } else {
                    let now = Instant::now();
                    let double = self.last_click.as_ref().is_some_and(|(q, t)| *q == p && now.duration_since(*t) < DOUBLE_CLICK);
                    self.select_only(p.clone());
                    if double {
                        self.last_click = None;
                        self.open_entry(p);
                    } else {
                        self.last_click = Some((p, now));
                    }
                }
            }
            Msg::SelectAll => {
                self.selected = self.visible().iter().map(|e| e.path.clone()).collect();
                self.anchor = self.selected.first().cloned();
            }
            Msg::Open => {
                // One entry opens as it is. Of several, only the files open:
                // a folder among them would take the view away.
                let several = self.selected.len() > 1;
                let targets: Vec<PathBuf> = self.selected.iter().filter(|p| !several || !p.is_dir()).cloned().collect();
                for p in targets {
                    self.open_entry(p);
                }
            }
            Msg::Query(q) => {
                self.query = q;
                self.request_thumbs();
            }
            Msg::Hidden => {
                self.show_hidden = !self.show_hidden;
                self.request_thumbs();
            }
            Msg::Sort(s) => {
                if self.sort == s {
                    self.descending = !self.descending;
                } else {
                    self.sort = s;
                    self.descending = s != SortBy::Name;
                }
            }
            Msg::NewFolder => self.naming = Some(Naming::NewFolder("New Folder".into())),
            Msg::Rename => {
                // One name at a time.
                if let [p] = self.selected.as_slice() {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.naming = Some(Naming::Rename { from: p.clone(), name });
                }
            }
            Msg::NameInput(s) => match &mut self.naming {
                Some(Naming::NewFolder(n)) | Some(Naming::Rename { name: n, .. }) => *n = s,
                None => {}
            },
            Msg::NameSubmit => self.finish_naming(),
            Msg::NameCancel => self.naming = None,
            Msg::Trash => {
                let targets = std::mem::take(&mut self.selected);
                if targets.is_empty() {
                    return;
                }
                let name = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let mut moved = Vec::new();
                let mut failed: Option<(PathBuf, std::io::Error)> = None;
                for p in &targets {
                    match move_to_trash(p) {
                        Ok(_) => moved.push(p.clone()),
                        Err(e) => {
                            // Stop at the first problem and keep the rest selected.
                            failed = Some((p.clone(), e));
                            break;
                        }
                    }
                }
                self.reload();
                self.selected = targets.into_iter().filter(|p| !moved.contains(p)).collect();
                self.anchor = None;
                self.status = Some(match (&failed, moved.as_slice()) {
                    (Some((p, e)), _) => (Tone::Bad, format!("Could not move {} to the Trash: {e}", name(p))),
                    (None, [one]) => (Tone::Good, format!("Moved {} to the Trash.", name(one))),
                    (None, many) => (Tone::Good, format!("Moved {} items to the Trash.", many.len())),
                });
            }
            Msg::Select(d) => {
                let v = self.visible();
                if v.is_empty() {
                    return;
                }
                // The arrows move from the entry chosen last.
                let cur = self.selected.last().and_then(|s| v.iter().position(|e| &e.path == s));
                let next = match cur {
                    None if d > 0 => 0,
                    None => v.len() - 1,
                    Some(i) => (i as isize + d).clamp(0, v.len() as isize - 1) as usize,
                };
                let path = v[next].path.clone();
                self.select_only(path);
                // The keyboard can carry the selection out of sight.
                self.reveal += 1;
            }
            Msg::Drop(target, sources) => {
                // What came from this folder is moved; anything else is copied.
                let here = self.dir.clone();
                let work = move || neo_desktop::fs::transfer(&sources, &target, Some(&here)).map_err(|e| e.to_string());
                match self.proxy.clone() {
                    // Copying can take a while; keep the window responsive.
                    Some(proxy) => {
                        self.status = Some((Tone::Muted, "Working…".into()));
                        std::thread::spawn(move || proxy.send(Msg::Dropped(work())));
                    }
                    None => self.update(Msg::Dropped(work())),
                }
            }
            Msg::Dropped(result) => {
                self.reload();
                let count = |n: usize| if n == 1 { "1 item".to_string() } else { format!("{n} items") };
                self.status = match result {
                    Ok(done) if done.moved + done.copied == 0 => None,
                    Ok(done) if done.copied == 0 => Some((Tone::Good, format!("Moved {}.", count(done.moved)))),
                    Ok(done) if done.moved == 0 => Some((Tone::Good, format!("Copied {}.", count(done.copied)))),
                    Ok(done) => Some((Tone::Good, format!("Moved {} and copied {}.", count(done.moved), count(done.copied)))),
                    Err(e) => Some((Tone::Bad, format!("That didn't finish: {e}"))),
                };
                self.selected.retain(|p| p.symlink_metadata().is_ok());
            }
            Msg::View(mode) => {
                self.view = mode;
                // Remembered for this folder, and for those inside it that
                // have no view of their own.
                let dir = self.dir.clone();
                self.views.retain(|(path, _)| *path != dir);
                self.views.push((dir, mode));
                if let Some(file) = &self.views_file {
                    let lines: Vec<(PathBuf, String)> = self.views.iter().map(|(path, view)| (path.clone(), view.name().to_owned())).collect();
                    if let Err(e) = folders::save_views(file, &lines) {
                        self.status = Some((Tone::Bad, format!("Could not remember the view: {e}")));
                    }
                }
                self.request_thumbs();
            }
            Msg::Geometry(g) => self.width = g.frame.w,
            Msg::Thumb(path, image) => {
                // Only for a picture still wanted: the folder may have changed.
                if let Some(slot) = self.thumbs.get_mut(&path) {
                    *slot = image.map_or(Thumb::Failed, Thumb::Ready);
                }
            }
            Msg::Measured(path, size) => {
                // A folder that could not be read keeps any size known before.
                match size {
                    Some(n) => {
                        self.sizes.insert(path, FolderSize::Known(n));
                    }
                    None => {
                        let slot = self.sizes.entry(path).or_insert(FolderSize::Unknown);
                        if *slot == FolderSize::Measuring {
                            *slot = FolderSize::Unknown;
                        }
                    }
                }
            }
            Msg::BookmarkDrop(paths) => {
                for path in paths.into_iter().filter(|p| p.is_dir()) {
                    self.set_bookmark(path, true);
                }
            }
            Msg::RemoveBookmark(path) => {
                self.bookmark_menu = None;
                self.set_bookmark(path, false);
            }
            Msg::CloseProps => self.props = None,
            Msg::Copy(text) => {
                // Tests leave the clipboard alone.
                let copied = cfg!(test) || arboard::Clipboard::new().and_then(|mut c| c.set_text(text)).is_ok();
                self.status = Some(if copied { (Tone::Good, "Copied.".into()) } else { (Tone::Bad, "Could not reach the clipboard.".into()) });
            }
            Msg::Clip { cut } => {
                if self.selected.is_empty() {
                    self.status = Some((Tone::Muted, format!("Select something to {} first.", if cut { "cut" } else { "copy" })));
                    return;
                }
                let paths = self.selected.clone();
                // Tests leave the clipboard alone.
                if !cfg!(test)
                    && let Err(e) = clip::put(&paths, cut)
                {
                    self.status = Some((Tone::Bad, e));
                    return;
                }
                let n = items(paths.len());
                self.status = Some((Tone::Good, if cut { format!("Cut {n}. Paste to move them.") } else { format!("Copied {n}.") }));
                self.cut = if cut { paths.iter().cloned().collect() } else { Default::default() };
                self.clip = Some(clip::Clip { paths, cut });
            }
            Msg::Paste(into) => {
                let Some(held) = self.held() else {
                    self.status = Some((Tone::Muted, "There is nothing to paste.".into()));
                    return;
                };
                let target = into.unwrap_or_else(|| self.dir.clone());
                let clip::Clip { paths, cut } = held;
                let moved = cut.then(|| paths.clone());
                let work = move || clip::paste(&paths, &target, cut);
                match self.proxy.clone() {
                    // Copying can take a while; keep the window responsive.
                    Some(proxy) => {
                        self.status = Some((Tone::Muted, "Working…".into()));
                        std::thread::spawn(move || proxy.send(Msg::Pasted(work(), moved)));
                    }
                    None => self.update(Msg::Pasted(work(), moved)),
                }
            }
            Msg::Pasted(result, moved) => {
                self.reload();
                match result {
                    Ok(done) => {
                        if let Some(sources) = moved {
                            // What was cut is where it was to go: there is nothing left to paste,
                            // here or, as Explorer has it, on the clipboard.
                            self.cut.clear();
                            self.clip = None;
                            if !cfg!(test) && clip::read().is_some_and(|c| same_paths(&c.paths, &sources)) {
                                clip::clear();
                            }
                        }
                        self.status = Some(match (done.moved, done.copied) {
                            (0, 0) => (Tone::Muted, "They are already here.".into()),
                            (n, 0) => (Tone::Good, format!("Moved {}.", items(n))),
                            (0, n) => (Tone::Good, format!("Pasted {}.", items(n))),
                            (m, c) => (Tone::Good, format!("Moved {} and pasted {}.", items(m), items(c))),
                        });
                        // What was pasted into this folder is selected, to see and act on.
                        let here: Vec<PathBuf> = done.made.into_iter().filter(|p| p.parent() == Some(self.dir.as_path())).collect();
                        if !here.is_empty() {
                            self.anchor = here.last().cloned();
                            self.selected = here;
                            self.reveal += 1;
                        }
                    }
                    Err(e) => self.status = Some((Tone::Bad, format!("Could not paste: {e}"))),
                }
                self.selected.retain(|p| p.symlink_metadata().is_ok());
            }
            Msg::ArchiveName(name) => {
                if let Some(c) = &mut self.compressing {
                    c.name = name;
                }
            }
            Msg::ArchiveFormat(format) => {
                if let Some(c) = &mut self.compressing {
                    c.format = format;
                }
            }
            Msg::CloseCompress => self.compressing = None,
            Msg::CompressNow => {
                let Some(c) = self.compressing.take() else { return };
                self.format = c.format;
                let dir = self.dir.clone();
                let what = quoted_or_count(&c.sources, "items");
                self.background(format!("Compressing {what}…"), move || archive::compress(&c.sources, &dir, &c.name, c.format).map_err(|e| format!("Could not compress {what}: {e}")));
            }
            Msg::Archived(result) => {
                self.reload();
                match result {
                    Ok(path) => {
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        self.status = Some((Tone::Good, format!("Made “{name}”.")));
                        // What came of it, selected and in sight, if it is here.
                        if path.parent() == Some(self.dir.as_path()) {
                            self.show(path);
                        }
                    }
                    Err(e) => self.status = Some((Tone::Bad, e)),
                }
            }
            Msg::BookmarkMenu(path, at) => self.bookmark_menu = Some((path, at)),
            Msg::CloseBookmarkMenu => self.bookmark_menu = None,
            Msg::Context(path, at) => {
                // Right-clicking an entry selects it, as file managers do,
                // unless it is already part of a selection to act on.
                if let Some(p) = &path
                    && !self.selected.contains(p)
                {
                    self.select_only(p.clone());
                }
                self.menu = Some((path, at));
                self.can_paste = self.held().is_some();
            }
            Msg::CloseMenu => self.menu = None,
            Msg::Choose(choice) => {
                let Some((target, _)) = self.menu.take() else { return };
                match choice {
                    Choice::Open => self.update(Msg::Open),
                    Choice::Rename => self.update(Msg::Rename),
                    Choice::Trash => self.update(Msg::Trash),
                    Choice::NewFolder => self.update(Msg::NewFolder),
                    Choice::Hidden => self.update(Msg::Hidden),
                    Choice::Bookmark => {
                        let dir = target.filter(|p| p.is_dir()).unwrap_or_else(|| self.dir.clone());
                        let on = !self.bookmarks.contains(&dir);
                        self.set_bookmark(dir, on);
                    }
                    Choice::Code => {
                        let path = target.unwrap_or_else(|| self.dir.clone());
                        if !neo_desktop::fs::open_in("neo-code", "NeoCode", &path) {
                            self.status = Some((Tone::Bad, "NeoCode is not installed.".into()));
                        }
                    }
                    Choice::Disk => {
                        let dir = target.filter(|p| p.is_dir()).unwrap_or_else(|| self.dir.clone());
                        if !neo_desktop::fs::open_in("neo-disk", "NeoDisk", &dir) {
                            self.status = Some((Tone::Bad, "NeoDisk is not installed.".into()));
                        }
                    }
                    Choice::CopyPath => {
                        // Every selected entry, a line each; or this folder.
                        let paths: Vec<String> = if target.is_some() { self.selected.iter().map(|p| p.display().to_string()).collect() } else { vec![self.dir.display().to_string()] };
                        self.update(Msg::Copy(paths.join("\n")));
                    }
                    Choice::Cut => self.update(Msg::Clip { cut: true }),
                    Choice::Copy => self.update(Msg::Clip { cut: false }),
                    // Onto a folder, into it; anywhere else, into this one.
                    Choice::Paste => self.update(Msg::Paste(target.filter(|p| p.is_dir()))),
                    Choice::Duplicate => {
                        let sources = self.selected.clone();
                        let work = move || {
                            let mut done = neo_desktop::fs::Transferred::default();
                            for src in &sources {
                                let (Some(dir), Some(name)) = (src.parent(), src.file_name()) else { continue };
                                neo_desktop::fs::copy_all(src, &neo_desktop::fs::free_name(dir, &name.to_string_lossy())).map_err(|e| e.to_string())?;
                                done.copied += 1;
                            }
                            Ok(done)
                        };
                        match self.proxy.clone() {
                            Some(proxy) => {
                                self.status = Some((Tone::Muted, "Working…".into()));
                                std::thread::spawn(move || proxy.send(Msg::Dropped(work())));
                            }
                            None => self.update(Msg::Dropped(work())),
                        }
                    }
                    Choice::Compress => {
                        if !self.selected.is_empty() {
                            self.compressing = Some(Compressing { name: archive::suggested_name(&self.selected), sources: self.selected.clone(), format: self.format });
                        }
                    }
                    Choice::Extract => {
                        let archives: Vec<PathBuf> = self.selected.iter().filter(|p| archive::can_extract(p)).cloned().collect();
                        if archives.is_empty() {
                            return;
                        }
                        let dir = self.dir.clone();
                        let what = quoted_or_count(&archives, "archives");
                        self.background(format!("Extracting {what}…"), move || {
                            let mut last = None;
                            for a in &archives {
                                last = Some(archive::extract(a, &dir).map_err(|e| format!("Could not extract {}: {e}", quoted_or_count(std::slice::from_ref(a), "")))?);
                            }
                            last.ok_or_else(|| "There was nothing to extract.".to_owned())
                        });
                    }
                    Choice::Properties => {
                        let path = target.unwrap_or_else(|| self.dir.clone());
                        self.props = props::Properties::read(&path);
                        // A folder not among those listed, such as this one,
                        // has not been added up yet.
                        if path.is_dir() && !self.sizes.contains_key(&path) {
                            self.sizes.insert(path.clone(), FolderSize::Measuring);
                            match &self.size_queue {
                                Some(queue) => {
                                    let _ = queue.send((self.visit.load(std::sync::atomic::Ordering::Relaxed), path.clone()));
                                }
                                None if self.measure_now => {
                                    let size = folders::measure(&path, &|| true);
                                    self.sizes.insert(path.clone(), size.map_or(FolderSize::Unknown, FolderSize::Known));
                                }
                                None => {}
                            }
                        }
                        if self.props.is_none() {
                            self.status = Some((Tone::Bad, format!("{} is no longer there.", path.display())));
                        }
                    }
                    Choice::Terminal => {
                        let dir = target.filter(|p| p.is_dir()).unwrap_or_else(|| self.dir.clone());
                        if !neo_desktop::fs::open_in("neo-terminal", "NeoTerm", &dir) {
                            self.status = Some((Tone::Bad, "NeoTerm is not installed.".into()));
                        }
                    }
                }
            }
            Msg::Desktop(m) => {
                self.desktop.update(m);
            }
            Msg::Poll => {
                self.desktop.poll();
                if dir_stamp(&self.dir) != self.stamp {
                    let status = self.status.take();
                    self.reload();
                    self.status = self.status.take().or(status);
                }
            }
        }
    }

    fn view(&self) -> Element<Msg> {
        self.desktop.with_settings(self.content(), "Files Settings", Msg::Desktop, vec![])
    }
}

impl Files {
    /// The window's content, which the settings panel goes over.
    fn content(&self) -> Element<Msg> {
        let main = split(self.places(), column().width(Length::Fill).height(Length::Fill).push(self.toolbar()).push(Divider::horizontal()).push(self.list()).push(Divider::horizontal()).push(self.status_bar()));
        // Whatever goes over the folder leaves it where it is in the tree,
        // so it stays scrolled where it was (see `over`).
        if let Some(c) = &self.compressing {
            return neo_desktop::ui::modal(main, self.compress_sheet(c), 440.0, Msg::CloseCompress);
        }
        // Properties, over everything else until it is closed.
        if let Some(p) = &self.props {
            return neo_desktop::ui::modal(main, self.properties(p), 460.0, Msg::CloseProps);
        }
        // The menu on a bookmark in the sidebar.
        if let Some((path, at)) = &self.bookmark_menu {
            let items = vec![MenuItem::new("Open", Msg::Go(path.clone())).icon(icons::FOLDER_OPEN), MenuItem::separator(), MenuItem::new("Remove from Sidebar", Msg::RemoveBookmark(path.clone())).icon(icons::BOOKMARK_MINUS)];
            return neo_desktop::ui::over(main, Some(popup_menu(*at, items, Msg::CloseBookmarkMenu).into()));
        }
        let Some((target, at)) = &self.menu else { return neo_desktop::ui::over(main, None) };
        let entry = target.as_ref().and_then(|p| self.entries.iter().find(|e| &e.path == p));
        let items = match entry {
            // Several entries are selected: the menu acts on all of them.
            Some(_) if self.selected.len() > 1 => vec![
                MenuItem::new(format!("Open {} Items", self.selected.len()), Msg::Choose(Choice::Open)).icon(icons::EXTERNAL_LINK),
                MenuItem::separator(),
                MenuItem::new(format!("Cut {} Items", self.selected.len()), Msg::Choose(Choice::Cut)).icon(icons::SCISSORS),
                MenuItem::new(format!("Copy {} Items", self.selected.len()), Msg::Choose(Choice::Copy)).icon(icons::COPY),
                MenuItem::new("Copy Paths", Msg::Choose(Choice::CopyPath)).icon(icons::CLIPBOARD_COPY),
                MenuItem::new(format!("Duplicate {} Items", self.selected.len()), Msg::Choose(Choice::Duplicate)).icon(icons::COPY_PLUS),
                MenuItem::disabled("Rename…").icon(icons::PENCIL),
                MenuItem::separator(),
                match self.selected.iter().filter(|p| archive::can_extract(p)).count() {
                    0 => MenuItem::disabled("Extract Here").icon(icons::PACKAGE_OPEN),
                    1 => MenuItem::new("Extract the Archive Here", Msg::Choose(Choice::Extract)).icon(icons::PACKAGE_OPEN),
                    n => MenuItem::new(format!("Extract {n} Archives Here"), Msg::Choose(Choice::Extract)).icon(icons::PACKAGE_OPEN),
                },
                MenuItem::new(format!("Compress {} Items…", self.selected.len()), Msg::Choose(Choice::Compress)).icon(icons::FILE_ARCHIVE),
                MenuItem::separator(),
                MenuItem::new(format!("Move {} Items to Trash", self.selected.len()), Msg::Choose(Choice::Trash)).icon(icons::TRASH_2).danger(),
            ],
            Some(e) => {
                let mut items = vec![MenuItem::new("Open", Msg::Choose(Choice::Open)).icon(if e.dir { icons::FOLDER_OPEN } else { icons::EXTERNAL_LINK })];
                if e.dir {
                    items.push(MenuItem::new("Open in Terminal", Msg::Choose(Choice::Terminal)).icon(icons::SQUARE_TERMINAL));
                }
                items.push(MenuItem::new("Open in NeoCode", Msg::Choose(Choice::Code)).icon(icons::CODE));
                if e.dir {
                    items.push(MenuItem::new("See What Is Using It", Msg::Choose(Choice::Disk)).icon(icons::CHART_PIE));
                    let marked = self.bookmarks.contains(&e.path);
                    items.push(MenuItem::new(if marked { "Remove from Sidebar" } else { "Add to Sidebar" }, Msg::Choose(Choice::Bookmark)).icon(if marked { icons::BOOKMARK_MINUS } else { icons::BOOKMARK_PLUS }));
                }
                items.extend([MenuItem::separator(), MenuItem::new("Cut", Msg::Choose(Choice::Cut)).icon(icons::SCISSORS), MenuItem::new("Copy", Msg::Choose(Choice::Copy)).icon(icons::COPY)]);
                if e.dir {
                    items.push(self.paste_item("Paste into Folder"));
                }
                items.extend([
                    MenuItem::new("Copy Path", Msg::Choose(Choice::CopyPath)).icon(icons::CLIPBOARD_COPY),
                    MenuItem::new("Duplicate", Msg::Choose(Choice::Duplicate)).icon(icons::COPY_PLUS),
                    MenuItem::new("Rename…", Msg::Choose(Choice::Rename)).icon(icons::PENCIL),
                    MenuItem::separator(),
                ]);
                if !e.dir && archive::can_extract(&e.path) {
                    items.push(MenuItem::new("Extract Here", Msg::Choose(Choice::Extract)).icon(icons::PACKAGE_OPEN));
                }
                items.extend([
                    MenuItem::new("Compress…", Msg::Choose(Choice::Compress)).icon(icons::FILE_ARCHIVE),
                    MenuItem::separator(),
                    MenuItem::new("Properties", Msg::Choose(Choice::Properties)).icon(icons::INFO),
                    MenuItem::separator(),
                    MenuItem::new("Move to Trash", Msg::Choose(Choice::Trash)).icon(icons::TRASH_2).danger(),
                ]);
                items
            }
            None => vec![
                MenuItem::new("New Folder", Msg::Choose(Choice::NewFolder)).icon(icons::FOLDER_PLUS),
                self.paste_item("Paste"),
                MenuItem::separator(),
                MenuItem::new("Open Terminal Here", Msg::Choose(Choice::Terminal)).icon(icons::SQUARE_TERMINAL),
                MenuItem::new("Open This Folder in NeoCode", Msg::Choose(Choice::Code)).icon(icons::CODE),
                MenuItem::new("See What Is Using It", Msg::Choose(Choice::Disk)).icon(icons::CHART_PIE),
                MenuItem::new("Copy Path", Msg::Choose(Choice::CopyPath)).icon(icons::CLIPBOARD_COPY),
                {
                    let marked = self.bookmarks.contains(&self.dir);
                    MenuItem::new(if marked { "Remove This Folder from Sidebar" } else { "Add This Folder to Sidebar" }, Msg::Choose(Choice::Bookmark)).icon(if marked { icons::BOOKMARK_MINUS } else { icons::BOOKMARK_PLUS })
                },
                MenuItem::separator(),
                MenuItem::new(if self.show_hidden { "Hide Hidden Files" } else { "Show Hidden Files" }, Msg::Choose(Choice::Hidden)).icon(if self.show_hidden { icons::EYE_OFF } else { icons::EYE }),
                MenuItem::separator(),
                MenuItem::new("Properties", Msg::Choose(Choice::Properties)).icon(icons::INFO),
            ],
        };
        neo_desktop::ui::over(main, Some(popup_menu(*at, items, Msg::CloseMenu).into()))
    }

    /// Paste in a menu, greyed out when there is nothing to paste.
    fn paste_item(&self, label: &str) -> MenuItem<Msg> {
        if self.can_paste { MenuItem::new(label, Msg::Choose(Choice::Paste)) } else { MenuItem::disabled(label) }.icon(icons::CLIPBOARD_PASTE)
    }

    /// What there is to paste: what is on the clipboard, taken as cut if
    /// the clipboard says so or this window cut it. Tests leave the
    /// clipboard alone and have only what was cut or copied here.
    fn held(&self) -> Option<clip::Clip> {
        if cfg!(test) {
            return self.clip.clone();
        }
        let mut held = clip::read()?;
        held.cut |= self.clip.as_ref().is_some_and(|mine| mine.cut && same_paths(&mine.paths, &held.paths));
        Some(held)
    }
}

/// "1 item", "3 items".
fn items(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}

/// Whether two lists name the same files, however the system wrote them
/// down: Windows may hand back a path with `\\?\` before it, or in other case.
fn same_paths(a: &[PathBuf], b: &[PathBuf]) -> bool {
    let plain = |p: &PathBuf| {
        let s = p.to_string_lossy();
        let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
        if cfg!(windows) { s.to_lowercase() } else { s.to_owned() }
    };
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| plain(x) == plain(y))
}

impl Files {
    fn places(&self) -> Element<Msg> {
        let home = home_dir();
        let mut places = vec![(icons::HOUSE, "Home".to_string(), home.clone())];
        for (glyph, key) in [(icons::MONITOR, "DESKTOP"), (icons::FILE_TEXT, "DOCUMENTS"), (icons::DOWNLOAD, "DOWNLOAD"), (icons::IMAGE, "PICTURES"), (icons::MUSIC, "MUSIC"), (icons::VIDEO, "VIDEOS")] {
            let p = user_dir(key);
            if p.is_dir() && p != home {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                places.push((glyph, name, p));
            }
        }
        let mut col = column().spacing(2.0).width(Length::Fill).push(section("Places"));
        for (glyph, name, path) in places {
            let here = self.dir == path;
            // Files can be dropped on a place to put them there.
            let target = path.clone();
            col = col.push(mouse_area(nav_item(glyph, name, here, Msg::Go(path))).on_drop(move |files| Msg::Drop(target.clone(), files)));
        }
        // Bookmarks: folders put here from the right-click menu, or by
        // dropping them on the heading.
        let heading = mouse_area(section("Bookmarks")).on_drop(Msg::BookmarkDrop);
        col = col.push(heading);
        for path in &self.bookmarks {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
            let (target, menu) = (path.clone(), path.clone());
            let glyph = if path.is_dir() { icons::FOLDER } else { icons::FOLDER_X };
            col = col.push(mouse_area(nav_item(glyph, name, self.dir == *path, Msg::Go(path.clone()))).on_drop(move |files| Msg::Drop(target.clone(), files)).on_secondary_press(move |at| Msg::BookmarkMenu(menu.clone(), at)));
        }
        if self.bookmarks.is_empty() {
            col = col.push(container(text("Right-click a folder and choose Add to Sidebar, or drop one here.").role(TextRole::Caption).tone(Tone::Faint)).padding([4.0, 10.0]));
        }
        col = col.push(section("Devices"));
        for (name, root) in roots() {
            let here = self.dir == root;
            col = col.push(nav_item(icons::HARD_DRIVE, name, here, Msg::Go(root)));
        }
        scrollable(col).into()
    }

    fn toolbar(&self) -> Element<Msg> {
        let nav = |glyph, enabled: bool, m: Msg| icon_button(glyph, 34.0).kind(ButtonKind::Ghost).on_press_maybe(enabled.then_some(m));
        // Breadcrumb: the last few ancestors of the current folder.
        let mut crumbs: Vec<(String, PathBuf)> = self.dir.ancestors().map(|a| (a.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into()), a.to_path_buf())).collect();
        crumbs.reverse();
        let skip = crumbs.len().saturating_sub(3);
        let mut path = row().spacing(2.0).align(Align::Center);
        if skip > 0 {
            path = path.push(text("…").tone(Tone::Muted)).push(icon(icons::CHEVRON_RIGHT).size(14.0).tone(Tone::Faint));
        }
        let last = crumbs.len() - 1;
        for (i, (name, p)) in crumbs.into_iter().enumerate().skip(skip) {
            let current = i == last;
            let label = text(name).role(TextRole::Strong).no_wrap().tone(if current { Tone::Inherit } else { Tone::Muted });
            // A long folder name is cut short so it cannot crowd out the toolbar.
            path = path.push(Button::new(container(label).max_width(if current { 136.0 } else { 84.0 })).kind(ButtonKind::Ghost).padding([8.0, 6.0]).on_press(Msg::Go(p)));
            if !current {
                path = path.push(icon(icons::CHEVRON_RIGHT).size(14.0).tone(Tone::Faint));
            }
        }
        row()
            .spacing(4.0)
            .align(Align::Center)
            .width(Length::Fill)
            .padding([10.0, 12.0])
            .push(nav(icons::ARROW_LEFT, !self.back.is_empty(), Msg::Back))
            .push(nav(icons::ARROW_RIGHT, !self.forward.is_empty(), Msg::Forward))
            .push(nav(icons::ARROW_UP, self.dir.parent().is_some(), Msg::Up))
            .push(Space::new(6.0, 0.0))
            .push(path)
            .push(Space::fill_x())
            .push(container(text_input("Search this folder", self.query.clone()).on_input(Msg::Query).on_cancel(Msg::Query(String::new()))).width(170.0))
            .push(icon_button(if self.show_hidden { icons::EYE } else { icons::EYE_OFF }, 34.0).kind(ButtonKind::Ghost).selected(self.show_hidden).on_press(Msg::Hidden))
            .push(icon_button(icons::FOLDER_PLUS, 34.0).kind(ButtonKind::Ghost).on_press(Msg::NewFolder))
            .push(icon_button(icons::PENCIL, 34.0).kind(ButtonKind::Ghost).on_press_maybe((self.selected.len() == 1).then_some(Msg::Rename)))
            .push(icon_button(icons::TRASH_2, 34.0).kind(ButtonKind::Ghost).on_press_maybe((!self.selected.is_empty()).then_some(Msg::Trash)))
            .into()
    }

    fn header(&self) -> Element<Msg> {
        let col = |label: &str, by: SortBy, width: Length, align: Align| -> Element<Msg> {
            let mut r = row().spacing(4.0).align(Align::Center).push(text(label).role(TextRole::Label).tone(if self.sort == by { Tone::Accent } else { Tone::Muted }));
            if self.sort == by {
                r = r.push(icon(if self.descending { icons::CHEVRON_DOWN } else { icons::CHEVRON_UP }).size(12.0).tone(Tone::Accent));
            }
            Button::new(r).kind(ButtonKind::Ghost).padding([6.0, 6.0]).width(width).align_x(align).on_press(Msg::Sort(by)).into()
        };
        row()
            .spacing(12.0)
            .width(Length::Fill)
            .padding([4.0, 12.0, 4.0, 40.0])
            .push(col("Name", SortBy::Name, Length::Fill, Align::Start))
            .push(col("Size", SortBy::Size, Length::Fixed(90.0), Align::End))
            .push(col("Modified", SortBy::Modified, Length::Fixed(130.0), Align::Start))
            .push(col("Created", SortBy::Created, Length::Fixed(130.0), Align::Start))
            .into()
    }

    /// Wraps an entry's button with what every view shares: the context
    /// menu, dragging it away, and dropping onto it if it is a folder.
    fn entry_area(&self, e: &Entry, button: Button<Msg>) -> Element<Msg> {
        let path = e.path.clone();
        // Dragging a selected entry takes the whole selection with it.
        let dragged = if self.selected.contains(&e.path) { self.selected.clone() } else { vec![e.path.clone()] };
        let mut area = mouse_area(button).on_secondary_press(move |at| Msg::Context(Some(path.clone()), at)).drag_files(dragged);
        if e.dir {
            let folder = e.path.clone();
            area = area.on_drop(move |files| Msg::Drop(folder.clone(), files));
        }
        area.into()
    }

    fn entry_icon(e: &Entry) -> neo::theme::Icon {
        if e.link && e.dir {
            icons::FOLDER_SYMLINK
        } else if e.link {
            icons::FILE_SYMLINK
        } else {
            file_icon(&e.path, e.dir)
        }
    }

    fn row(&self, e: &Entry) -> Element<Msg> {
        let selected = self.selected.contains(&e.path);
        if let Some(Naming::Rename { from, name }) = &self.naming
            && from == &e.path
        {
            return self.name_field(file_icon(&e.path, e.dir), name.clone());
        }
        let compact = self.view == ViewMode::Compact;
        // A folder's size once added up; a pause while that happens.
        let size = match (e.dir, self.sizes.get(&e.path)) {
            (false, _) => human_size(e.size),
            (true, Some(FolderSize::Known(n))) => human_size(*n),
            (true, Some(FolderSize::Measuring)) => "…".to_string(),
            (true, _) => "—".to_string(),
        };
        let when = e.modified.map(friendly_time).unwrap_or_default();
        let created = e.created.map(friendly_time).unwrap_or_else(|| "—".into());
        let faded = if e.hidden() || self.cut.contains(&e.path) { Tone::Muted } else { Tone::Inherit };
        let name = text(e.name.clone()).no_wrap().tone(faded).width(Length::Fill);
        let content = row()
            .spacing(12.0)
            .align(Align::Center)
            .width(Length::Fill)
            .push(icon(Self::entry_icon(e)).size(if compact { 15.0 } else { 17.0 }).tone(if e.dir { Tone::Accent } else { Tone::Muted }))
            .push(if compact { name.role(TextRole::Caption) } else { name })
            .push(text(size).role(TextRole::Caption).tone(Tone::Muted).align(Align::End).width(90.0))
            .push(text(when).role(TextRole::Caption).tone(Tone::Muted).no_wrap().width(130.0))
            .push(text(created).role(TextRole::Caption).tone(Tone::Muted).no_wrap().width(130.0));
        let clicked = e.path.clone();
        let button = Button::new(content).kind(ButtonKind::Ghost).selected(selected).padding([10.0, if compact { 2.0 } else { 6.0 }]).width(Length::Fill).align_x(Align::Start).on_press_with(move |modifiers| Msg::Click(clicked.clone(), modifiers));
        self.entry_area(e, button)
    }

    /// One tile of the grid: a thumbnail or a large icon over the name.
    fn tile(&self, e: &Entry) -> Element<Msg> {
        let selected = self.selected.contains(&e.path);
        let preview: Element<Msg> = match self.thumbs.get(&e.path) {
            // A video's frame is marked as one: a border round it and a
            // play sign over it, so it is not taken for a picture.
            Some(Thumb::Ready(image)) if neo_desktop::fs::has_extension(&e.path, neo_desktop::fs::VIDEO_EXTENSIONS) => Element::new(VideoMark { picture: [picture(image).fit(Fit::Cover).width(108.0).height(84.0).into()], glyph: None }),
            Some(Thumb::Ready(image)) => picture(image).width(108.0).height(84.0).into(),
            _ => icon(Self::entry_icon(e)).size(44.0).tone(if e.dir { Tone::Accent } else { Tone::Muted }).into(),
        };
        let faded = if e.hidden() || self.cut.contains(&e.path) { Tone::Muted } else { Tone::Inherit };
        let content = column()
            .spacing(6.0)
            .align(Align::Center)
            .width(Length::Fill)
            .push(container(preview).width(108.0).height(84.0).center())
            .push(text(e.name.clone()).role(TextRole::Caption).tone(faded).no_wrap().align(Align::Center).width(Length::Fill));
        let clicked = e.path.clone();
        let button = Button::new(content).kind(ButtonKind::Ghost).selected(selected).padding([8.0, 8.0]).width(TILE_W).on_press_with(move |modifiers| Msg::Click(clicked.clone(), modifiers));
        self.entry_area(e, button)
    }

    /// How many tiles fit across the folder view.
    fn columns(&self) -> usize {
        // The view is the window less the sidebar, its margins and the list's padding.
        let room = self.width - neo_desktop::ui::SIDEBAR_W - 12.0 - 20.0;
        (((room + TILE_GAP) / (TILE_W + TILE_GAP)).floor() as usize).max(1)
    }

    fn name_field(&self, glyph: neo::theme::Icon, value: String) -> Element<Msg> {
        row()
            .spacing(12.0)
            .align(Align::Center)
            .width(Length::Fill)
            .padding([10.0, 2.0])
            .push(icon(glyph).size(17.0).tone(Tone::Accent))
            .push(text_input("Name", value).on_input(Msg::NameInput).on_submit(Msg::NameSubmit).on_cancel(Msg::NameCancel).autofocus(true))
            .push(button("Cancel").on_press(Msg::NameCancel))
            .into()
    }

    fn list(&self) -> Element<Msg> {
        let v = self.visible();
        let grid = self.view == ViewMode::Grid;
        let mut rows = column().spacing(if grid { TILE_GAP } else { 1.0 }).width(Length::Fill).padding([if grid { 10.0 } else { 4.0 }, 10.0, 10.0, 10.0]);
        if let Some(Naming::NewFolder(name)) = &self.naming {
            rows = rows.push(self.name_field(icons::FOLDER_PLUS, name.clone()));
        }
        if v.is_empty() && self.naming.is_none() {
            let (glyph, msg) = if self.query.is_empty() { (icons::FOLDER_OPEN, "This folder is empty.".to_string()) } else { (icons::SEARCH, format!("Nothing here matches “{}”.", self.query)) };
            let empty = column().spacing(10.0).align(Align::Center).push(icon(glyph).size(36.0).tone(Tone::Faint)).push(text(msg).tone(Tone::Muted));
            return column().width(Length::Fill).height(Length::Fill).push(self.header()).push(container(empty).width(Length::Fill).height(Length::Fill).center()).into();
        }
        if self.view == ViewMode::Grid {
            // Renaming takes a full-width field above the tiles.
            if let Some(Naming::Rename { from, name }) = &self.naming {
                rows = rows.push(self.name_field(file_icon(from, from.is_dir()), name.clone()));
            }
            for chunk in v.iter().take(MAX_ROWS).collect::<Vec<_>>().chunks(self.columns()) {
                rows = rows.push(chunk.iter().fold(row().spacing(TILE_GAP).width(Length::Fill), |r, e| r.push(self.tile(e))));
            }
        } else {
            for e in v.iter().take(MAX_ROWS) {
                rows = rows.push(self.row(e));
            }
        }
        if v.len() > MAX_ROWS {
            rows = rows.push(container(text(format!("Showing {MAX_ROWS} of {} items. Search to find the rest.", v.len())).role(TextRole::Caption).tone(Tone::Muted)).padding(12.0));
        }
        // A right click on the empty part of the folder, below the rows.
        let here = self.dir.clone();
        // Where the selection is among the rows, to bring it into view
        // when asked: after any field for a name, and in the grid by row.
        let lead = match &self.naming {
            Some(Naming::NewFolder(_)) => 1,
            Some(Naming::Rename { .. }) if grid => 1,
            _ => 0,
        };
        let at = self.selected.last().and_then(|s| v.iter().position(|e| &e.path == s)).map(|i| lead + if grid { i / self.columns() } else { i });
        let rows = mouse_area(scrollable(rows).height(Length::Fill).reveal(if at.is_some() { self.reveal } else { 0 }, at.unwrap_or(0))).on_secondary_press(|at| Msg::Context(None, at)).on_drop(move |files| Msg::Drop(here.clone(), files));
        // The grid has no columns to label.
        let mut view = column().width(Length::Fill).height(Length::Fill);
        if !grid {
            view = view.push(self.header());
        }
        view.push(rows).into()
    }

    /// The sheet for making an archive: its name and its kind.
    fn compress_sheet(&self, c: &Compressing) -> Element<Msg> {
        let name = row()
            .spacing(8.0)
            .align(Align::Center)
            .width(Length::Fill)
            .push(text_input("Name", c.name.clone()).on_input(Msg::ArchiveName).on_submit(Msg::CompressNow).on_cancel(Msg::CloseCompress).autofocus(true))
            .push(text(c.format.extension()).tone(Tone::Muted));
        let all = archive::Format::ALL;
        let formats = segmented(all.iter().map(|f| f.label()), all.iter().position(|f| *f == c.format), move |i| Msg::ArchiveFormat(all[i.min(all.len() - 1)]));
        let ready = !c.name.trim().is_empty();
        let foot = row()
            .spacing(8.0)
            .width(Length::Fill)
            .push(Space::fill_x())
            .push(button("Cancel").on_press(Msg::CloseCompress))
            .push(Button::new(text("Compress").role(TextRole::Strong)).kind(ButtonKind::Accent).on_press_maybe(ready.then_some(Msg::CompressNow)));
        column()
            .spacing(14.0)
            .width(Length::Fill)
            .push(text(format!("Compress {}", quoted_or_count(&c.sources, "Items"))).role(TextRole::Title))
            .push(name)
            .push(formats)
            .push(text(c.format.about()).role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill))
            .push(foot)
            .into()
    }

    /// Everything known about one file or folder.
    fn properties(&self, p: &props::Properties) -> Element<Msg> {
        let head = row()
            .spacing(12.0)
            .align(Align::Center)
            .width(Length::Fill)
            .push(icon(if p.dir { icons::FOLDER } else { file_icon(&p.path, false) }).size(30.0).tone(if p.dir { Tone::Accent } else { Tone::Muted }))
            .push(column().spacing(2.0).width(Length::Fill).push(text(p.name.clone()).role(TextRole::Title)).push(text(p.kind.clone()).role(TextRole::Caption).tone(Tone::Muted)))
            .push(icon_button(icons::X, 28.0).kind(ButtonKind::Ghost).on_press(Msg::CloseProps));
        let line = |name: &str, value: String| row().spacing(12.0).width(Length::Fill).push(container(text(name.to_owned()).role(TextRole::Caption).tone(Tone::Muted)).width(110.0)).push(text(value).role(TextRole::Caption).width(Length::Fill));
        let exact = |n: u64| if n < 1000 { format!("{n} bytes") } else { format!("{} ({n} bytes)", human_size(n)) };
        let mut rows = column().spacing(8.0).width(Length::Fill);
        // A folder's size is everything in it, once that has been added up.
        rows = rows.push(line(
            "Size",
            match (p.dir, self.sizes.get(&p.path)) {
                (false, _) => exact(p.size),
                (true, Some(FolderSize::Known(n))) => exact(*n),
                (true, Some(FolderSize::Measuring)) => "Being added up…".into(),
                (true, _) => "—".into(),
            },
        ));
        if let Some(on_disk) = p.on_disk.filter(|d| *d != p.size) {
            rows = rows.push(line("On disk", exact(on_disk)));
        }
        if let Some(n) = p.items {
            rows = rows.push(line("Contains", if n == 1 { "1 item".into() } else { format!("{n} items") }));
        }
        if let Some((w, h)) = p.pixels {
            rows = rows.push(line("Dimensions", format!("{w} × {h} pixels")));
        }
        if let Some(target) = &p.link {
            rows = rows.push(line("Points to", target.display().to_string()));
        }
        rows = rows.push(line("Where", p.path.parent().map(|d| d.display().to_string()).unwrap_or_default()));
        rows = rows.push(Divider::horizontal());
        for (name, time) in [("Created", p.created), ("Modified", p.modified), ("Last opened", p.accessed)] {
            if let Some(t) = time {
                rows = rows.push(line(name, neo_desktop::fs::full_time(t)));
            }
        }
        if p.permissions.is_some() || p.owner.is_some() {
            rows = rows.push(Divider::horizontal());
        }
        if let Some((user, group)) = &p.owner {
            rows = rows.push(line("Owner", format!("{user}, group {group}")));
        }
        if let Some((letters, number)) = &p.permissions {
            rows = rows.push(line("Permissions", format!("{letters}  ({number:o})")));
        }
        let mut notes = vec![];
        if p.read_only {
            notes.push("Read-only");
        }
        if p.hidden {
            notes.push("Hidden");
        }
        if !notes.is_empty() {
            rows = rows.push(line("Also", notes.join(", ")));
        }
        let foot = row().spacing(8.0).width(Length::Fill).push(Space::fill_x()).push(button("Copy Path").on_press(Msg::Copy(p.path.display().to_string()))).push(Button::new(text("Done").role(TextRole::Strong)).kind(ButtonKind::Accent).on_press(Msg::CloseProps));
        column().spacing(16.0).width(Length::Fill).push(head).push(Divider::horizontal()).push(rows).push(foot).into()
    }

    fn status_bar(&self) -> Element<Msg> {
        let v = self.visible();
        let folders = v.iter().filter(|e| e.dir).count();
        let files = v.len() - folders;
        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let mut summary = format!("{}, {}", plural(folders, "folder", "folders"), plural(files, "file", "files"));
        let chosen: Vec<&Entry> = self.entries.iter().filter(|e| self.selected.contains(&e.path)).collect();
        match chosen.as_slice() {
            [] => {}
            [e] => summary = match self.size_of(e) {
                Some(n) => format!("“{}” selected ({})", e.name, human_size(n)),
                None => format!("“{}” selected", e.name),
            },
            many => {
                // Folders count once they have been added up.
                let sizes: Vec<Option<u64>> = many.iter().map(|e| self.size_of(e)).collect();
                summary = if sizes.iter().all(Option::is_some) { format!("{} items selected ({})", many.len(), human_size(sizes.iter().flatten().sum())) } else { format!("{} items selected", many.len()) };
            }
        }
        let mut r = row().spacing(12.0).align(Align::Center).width(Length::Fill).padding([16.0, 10.0]).push(text(summary).role(TextRole::Caption).tone(Tone::Muted)).push(Space::fill_x());
        if let Some((tone, msg)) = &self.status {
            r = r.push(notice(*tone, msg.clone()));
        }
        // How the folder is shown: list, compact list or thumbnails.
        let mode = |glyph, mode: ViewMode| icon_button(glyph, 28.0).kind(ButtonKind::Ghost).selected(self.view == mode).on_press(Msg::View(mode));
        r.push(row().spacing(2.0).align(Align::Center).push(mode(icons::LIST, ViewMode::List)).push(mode(icons::ALIGN_JUSTIFY, ViewMode::Compact)).push(mode(icons::LAYOUT_GRID, ViewMode::Grid))).into()
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--snapshot") {
        snapshots(PathBuf::from(args.get(i + 1).cloned().unwrap_or_else(|| "target/snapshots".into())));
        return;
    }
    let dir = args.first().map(PathBuf::from).unwrap_or_else(home_dir);
    let dir = std::path::absolute(&dir).unwrap_or(dir);
    // Given a file, show its folder with the file selected.
    let (dir, select) = match dir.parent() {
        Some(parent) if !dir.is_dir() && dir.exists() => (parent.to_path_buf(), Some(dir.clone())),
        _ => (dir, None),
    };
    let mut files = Files::new(dir);
    if let Some(file) = select {
        files.show(file);
    }
    if let Err(e) = neo::run(files) {
        eprintln!("neo-files: {e}");
        std::process::exit(1);
    }
}

fn snapshots(dir: PathBuf) {
    use neo::testing::Harness;
    std::fs::create_dir_all(&dir).expect("create snapshot dir");

    // The grid, on a folder of made-up pictures.
    let album = std::env::temp_dir().join(format!("neo-files-album-{}", std::process::id()));
    std::fs::create_dir_all(album.join("Holiday")).expect("create album");
    for (i, (name, w, h)) in [("Beach at dusk.png", 640, 400), ("Mountain path.png", 400, 640), ("Harbour.png", 800, 450), ("Old town, a street with a rather long name.png", 500, 500), ("Market.png", 640, 360)].into_iter().enumerate() {
        let hue = i as f32 * 1.3;
        image::RgbaImage::from_fn(w, h, |x, y| {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let wave = 0.55 + 0.12 * (u * 8.0 + hue).sin();
            let c = if v > wave { [40.0 + 60.0 * (hue).sin().abs(), 110.0, 90.0 + 50.0 * (hue).cos().abs()] } else { [120.0 + 100.0 * v, 150.0 + 60.0 * (hue + v).cos().abs(), 215.0] };
            image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255])
        })
        .save(album.join(name))
        .expect("write sample");
    }
    std::fs::write(album.join("Notes.txt"), "sample").expect("write sample");
    let mut app = Files::new(album.clone());
    app.desktop.appearance.scheme = neo_desktop::SchemePref::Light;
    let mut h = Harness::new(app, Size::new(1040.0, 680.0)).expect("GPU");
    h.app_mut().update(Msg::View(ViewMode::Grid));
    h.app_mut().update(Msg::Click(album.join("Harbour.png"), Modifiers::default()));
    // The thumbnails arrive from the worker.
    for _ in 0..100 {
        if h.app().thumbs.values().all(|t| *t != Thumb::Loading) && !h.app().thumbs.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        h.advance(Duration::from_millis(20));
    }
    let path = dir.join("files-grid.png");
    h.save_png(&path, 1.0).expect("write png");
    println!("wrote {}", path.display());
    let _ = std::fs::remove_dir_all(album);

    let root = std::path::absolute(".").expect("cwd");
    for (name, scheme) in [("files-light", neo_desktop::SchemePref::Light), ("files-dark", neo_desktop::SchemePref::Dark)] {
        let mut app = Files::new(root.clone());
        app.measure_now = true;
        app.request_sizes();
        app.desktop.appearance.scheme = scheme;
        app.selected = vec![root.join("Cargo.toml")];
        // Two folders in the sidebar's Bookmarks.
        app.bookmarks = vec![root.join("crates"), root.join("apps")];
        let mut h = Harness::new(app, Size::new(1040.0, 680.0)).expect("GPU");
        if name == "files-dark" {
            h.app_mut().show_hidden = true;
            h.app_mut().update(Msg::NewFolder);
        } else {
            // The context menu, as a right click on a folder shows it.
            h.app_mut().update(Msg::Context(Some(root.join("crates")), Point::new(420.0, 212.0)));
        }
        let path = dir.join(format!("{name}.png"));
        h.save_png(&path, 1.0).expect("write png");
        println!("wrote {}", path.display());
    }

    // The sheet for making an archive.
    let mut app = Files::new(root.clone());
    app.desktop.appearance.scheme = neo_desktop::SchemePref::Light;
    app.selected = vec![root.join("src"), root.join("Cargo.toml")];
    app.update(Msg::Context(Some(root.join("Cargo.toml")), Point::new(420.0, 212.0)));
    app.update(Msg::Choose(Choice::Compress));
    app.update(Msg::ArchiveFormat(archive::Format::TarZst));
    let mut h = Harness::new(app, Size::new(1040.0, 680.0)).expect("GPU");
    let path = dir.join("files-compress.png");
    h.save_png(&path, 1.0).expect("write png");
    println!("wrote {}", path.display());

    // A file's Properties.
    let mut app = Files::new(root.clone());
    app.desktop.appearance.scheme = neo_desktop::SchemePref::Dark;
    app.update(Msg::Context(Some(root.join("Cargo.lock")), Point::new(300.0, 300.0)));
    app.update(Msg::Choose(Choice::Properties));
    let mut h = Harness::new(app, Size::new(1040.0, 680.0)).expect("GPU");
    let path = dir.join("files-properties.png");
    h.save_png(&path, 1.0).expect("write png");
    println!("wrote {}", path.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("neo-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("alpha")).unwrap();
        std::fs::write(d.join("notes.txt"), "hi").unwrap();
        d
    }

    #[test]
    fn folders_show_how_much_they_hold_and_sort_by_it() {
        let root = temp_dir("sizes");
        std::fs::create_dir_all(root.join("big/deeper")).unwrap();
        std::fs::write(root.join("big/deeper/data.bin"), vec![0u8; 5000]).unwrap();
        std::fs::write(root.join("big/more.bin"), vec![0u8; 1000]).unwrap();
        std::fs::write(root.join("alpha/a.txt"), vec![0u8; 300]).unwrap();
        let mut f = Files::new(root.clone());
        let size = |f: &Files, name: &str| f.entries.iter().find(|e| e.name == name).and_then(|e| f.size_of(e));
        assert_eq!((size(&f, "big"), size(&f, "alpha"), size(&f, "notes.txt")), (Some(6000), Some(300), Some(2)), "everything under a folder, however deep");
        // Sorting by size puts the biggest thing first, folder or file:
        // a file bigger than a folder goes above it.
        std::fs::write(root.join("middling.bin"), vec![0u8; 2000]).unwrap();
        f.reload();
        f.update(Msg::Sort(SortBy::Size));
        assert!(f.descending, "the biggest first, to begin with");
        assert_eq!(f.visible().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["big", "middling.bin", "alpha", "notes.txt"]);
        // Again, the smallest first.
        f.update(Msg::Sort(SortBy::Size));
        assert_eq!(f.visible().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["notes.txt", "alpha", "middling.bin", "big"]);
        f.update(Msg::Sort(SortBy::Size));
        // A folder still being added up waits at the bottom, not the top.
        f.sizes.insert(root.join("alpha"), FolderSize::Measuring);
        assert_eq!(f.visible().last().map(|e| e.name.as_str()), Some("alpha"));
        f.sizes.insert(root.join("alpha"), FolderSize::Known(300));
        // By name, folders are back on top.
        f.update(Msg::Sort(SortBy::Name));
        assert_eq!(f.visible().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["alpha", "big", "middling.bin", "notes.txt"]);
        f.update(Msg::Sort(SortBy::Size));
        // A selection's size counts the folders in it.
        f.update(Msg::Click(root.join("big"), Modifiers::default()));
        f.update(Msg::Click(root.join("notes.txt"), Modifiers { shift: true, ..Default::default() }));
        let mut h = neo::testing::Harness::new(f, Size::new(1040.0, 680.0)).unwrap();
        h.render(1.0);
        // While a worker is still counting, the folder says so.
        h.app_mut().sizes.insert(root.join("alpha"), FolderSize::Measuring);
        let alpha = h.app().entries.iter().find(|e| e.name == "alpha").unwrap().clone();
        assert_eq!(h.app().size_of(&alpha), None);
        // A late answer for a folder that could not be read keeps what was known.
        h.app_mut().update(Msg::Measured(root.join("big"), None));
        assert_eq!(h.app().sizes[&root.join("big")], FolderSize::Known(6000));
        h.app_mut().update(Msg::Measured(root.join("alpha"), None));
        assert_eq!(h.app().sizes[&root.join("alpha")], FolderSize::Unknown);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn folders_can_be_bookmarked_in_the_sidebar_and_kept() {
        let root = temp_dir("bookmarks");
        let file = root.join("kept/files-bookmarks");
        let mut f = Files::new(root.clone());
        assert!(f.bookmarks_file.is_none() && f.bookmarks.is_empty(), "tests keep nothing unless they say where");
        f.bookmarks_file = Some(file.clone());
        // From a folder's right-click menu.
        f.update(Msg::Context(Some(root.join("alpha")), Point::new(300.0, 200.0)));
        f.update(Msg::Choose(Choice::Bookmark));
        assert_eq!(f.bookmarks, [root.join("alpha")]);
        // From the folder's own background: the folder being shown.
        f.update(Msg::Context(None, Point::new(300.0, 400.0)));
        f.update(Msg::Choose(Choice::Bookmark));
        assert_eq!(f.bookmarks, [root.join("alpha"), root.clone()]);
        // Dropped on the heading: folders are bookmarked, files are not, and nothing twice.
        f.update(Msg::BookmarkDrop(vec![root.join("notes.txt"), root.join("alpha")]));
        assert_eq!(f.bookmarks.len(), 2);
        // Kept for next time, in order.
        assert_eq!(folders::load_bookmarks(&file), [root.join("alpha"), root.clone()]);
        // A bookmark goes where it points, and its own menu takes it out.
        f.update(Msg::Go(root.join("alpha")));
        assert_eq!(f.dir, root.join("alpha"));
        f.update(Msg::BookmarkMenu(root.join("alpha"), Point::new(40.0, 300.0)));
        assert!(f.bookmark_menu.is_some());
        f.update(Msg::RemoveBookmark(root.join("alpha")));
        assert!(f.bookmark_menu.is_none());
        assert_eq!(folders::load_bookmarks(&file), std::slice::from_ref(&root));
        // The same choice on a bookmarked folder takes it out too.
        f.update(Msg::Go(root.clone()));
        f.update(Msg::Context(None, Point::new(300.0, 400.0)));
        f.update(Msg::Choose(Choice::Bookmark));
        assert!(f.bookmarks.is_empty());
        // The sidebar shows them.
        f.update(Msg::BookmarkDrop(vec![root.join("alpha")]));
        let mut h = neo::testing::Harness::new(f, Size::new(1040.0, 680.0)).unwrap();
        let with = h.render(1.0);
        h.app_mut().update(Msg::RemoveBookmark(root.join("alpha")));
        assert!(h.render(1.0) != with);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_file_asked_for_is_scrolled_into_view() {
        let root = temp_dir("reveal");
        for i in 0..120 {
            std::fs::write(root.join(format!("file-{i:03}.txt")), "x").unwrap();
        }
        std::fs::write(root.join(".hidden-one"), "x").unwrap();
        let size = Size::new(1040.0, 680.0);
        // Opened as it is: the top of the folder, with the last file far below.
        let plain = neo::testing::Harness::new(Files::new(root.clone()), size).unwrap().render(1.0);
        // Opened to show the last file: it is selected, and the list has moved to it.
        let mut f = Files::new(root.clone());
        f.show(root.join("file-119.txt"));
        assert_eq!(f.selected, [root.join("file-119.txt")]);
        let mut h = neo::testing::Harness::new(f, size).unwrap();
        let shown = h.render(1.0);
        assert!(shown != plain);
        // Selected but not brought into view, it would look as it did
        // before but for a row nobody can see.
        let mut unmoved = Files::new(root.clone());
        unmoved.select_only(root.join("file-119.txt"));
        let unmoved = neo::testing::Harness::new(unmoved, size).unwrap().render(1.0);
        assert!(unmoved != shown, "the list really has scrolled");
        // The selected row is drawn: its highlight is somewhere in the list.
        // Scrolled, the first rows are gone; one more reveal changes nothing.
        let again = h.render(1.0);
        assert!(again == shown, "it is brought into view once, not on every frame");
        // The arrow keys carry the view with the selection, back to the top.
        for _ in 0..125 {
            h.app_mut().update(Msg::Select(-1));
        }
        assert_eq!(h.app().selected, [root.join("alpha")]);
        assert!(h.render(1.0) != shown);
        // A hidden file asked for is shown, not selected out of sight.
        let mut f = Files::new(root.clone());
        assert!(!f.show_hidden);
        f.show(root.join(".hidden-one"));
        assert!(f.show_hidden && f.visible().iter().any(|e| e.name == ".hidden-one"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_menu_opened_over_the_list_leaves_it_scrolled_where_it_was() {
        let root = temp_dir("menu-scroll");
        for i in 0..120 {
            std::fs::write(root.join(format!("file-{i:03}.txt")), "x").unwrap();
        }
        let mut h = neo::testing::Harness::new(Files::new(root.clone()), Size::new(1040.0, 680.0)).unwrap();
        let top = h.render(1.0);
        h.event(neo::Event::Wheel { pos: Point::new(500.0, 400.0), delta: Point::new(0.0, 2000.0) });
        let scrolled = h.render(1.0);
        assert!(scrolled != top, "the wheel scrolled the list");
        // A right click on the folder's background, drawn, and put away again.
        for (menu, close) in [(Msg::Context(None, Point::new(500.0, 400.0)), Msg::CloseMenu), (Msg::BookmarkMenu(root.join("alpha"), Point::new(100.0, 300.0)), Msg::CloseBookmarkMenu)] {
            h.app_mut().update(menu);
            let open = h.render(1.0);
            assert!(open != scrolled);
            h.app_mut().update(close);
            assert!(h.render(1.0) == scrolled, "back where it was, not at the top");
        }
        // And the same with a sheet over it.
        h.app_mut().selected = vec![root.join("notes.txt")];
        h.app_mut().update(Msg::Context(Some(root.join("notes.txt")), Point::new(500.0, 400.0)));
        h.app_mut().update(Msg::Choose(Choice::Compress));
        h.render(1.0);
        h.app_mut().update(Msg::CloseCompress);
        h.app_mut().selected.clear();
        assert!(h.render(1.0) == scrolled);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn files_are_compressed_and_extracted_from_the_menu() {
        let root = temp_dir("archive");
        std::fs::write(root.join("alpha/inner.txt"), "inside").unwrap();
        let mut f = Files::new(root.clone());
        // Two things chosen: offered as "Archive", as a ZIP to begin with.
        f.update(Msg::Click(root.join("alpha"), Modifiers::default()));
        f.update(Msg::Click(root.join("notes.txt"), Modifiers { ctrl: !cfg!(target_os = "macos"), logo: cfg!(target_os = "macos"), ..Default::default() }));
        f.update(Msg::Context(Some(root.join("notes.txt")), Point::new(300.0, 200.0)));
        f.update(Msg::Choose(Choice::Compress));
        let c = f.compressing.clone().expect("the sheet");
        assert_eq!((c.name.as_str(), c.format, c.sources.len()), ("Archive", archive::Format::Zip, 2));
        // Named and made as another kind, which is offered first the next time.
        f.update(Msg::ArchiveName("Both".into()));
        f.update(Msg::ArchiveFormat(archive::Format::TarZst));
        f.update(Msg::CompressNow);
        let made = root.join("Both.tar.zst");
        assert!(made.is_file(), "{:?}", f.status);
        assert!(f.compressing.is_none() && f.format == archive::Format::TarZst);
        assert_eq!(f.selected, [made.clone()], "what was made is selected");
        // Extracted beside it: two things, so in a folder of the archive's name.
        f.update(Msg::Context(Some(made.clone()), Point::new(300.0, 200.0)));
        f.update(Msg::Choose(Choice::Extract));
        assert_eq!(f.selected, [root.join("Both")], "{:?}", f.status);
        assert_eq!(std::fs::read_to_string(root.join("Both/alpha/inner.txt")).unwrap(), "inside");
        assert_eq!(std::fs::read_to_string(root.join("Both/notes.txt")).unwrap(), "hi");
        // One file on its own comes out beside itself, under a name not taken.
        f.update(Msg::Click(root.join("notes.txt"), Modifiers::default()));
        f.update(Msg::Context(Some(root.join("notes.txt")), Point::new(300.0, 200.0)));
        f.update(Msg::Choose(Choice::Compress));
        assert_eq!(f.compressing.as_ref().map(|c| c.name.as_str()), Some("notes"));
        f.update(Msg::ArchiveFormat(archive::Format::Zip));
        f.update(Msg::CompressNow);
        f.update(Msg::Context(Some(root.join("notes.zip")), Point::new(300.0, 200.0)));
        f.update(Msg::Choose(Choice::Extract));
        assert_eq!(f.selected, [root.join("notes 2.txt")]);
        assert_eq!(std::fs::read_to_string(root.join("notes 2.txt")).unwrap(), "hi");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_menu_offers_properties_a_copy_of_the_path_and_a_duplicate() {
        let root = temp_dir("menu-more");
        std::fs::write(root.join("alpha/inner.txt"), vec![0u8; 700]).unwrap();
        let mut f = Files::new(root.clone());
        // Properties of a file: read when asked, shown over the window.
        f.update(Msg::Context(Some(root.join("notes.txt")), Point::new(300.0, 200.0)));
        f.update(Msg::Choose(Choice::Properties));
        let p = f.props.clone().expect("its properties");
        assert_eq!((p.name.as_str(), p.kind.as_str(), p.size, p.dir), ("notes.txt", "Plain text", 2, false));
        assert!(f.menu.is_none(), "the menu has gone");
        let mut h = neo::testing::Harness::new(f, Size::new(1040.0, 680.0)).unwrap();
        let shown = h.render(1.0);
        // Escape, or a click outside it, puts it away.
        h.key(Key::Escape, Modifiers::default());
        assert!(h.app().props.is_none());
        assert!(h.render(1.0) != shown);
        let mut f = Files::new(root.clone());
        // Of a folder: what it holds, from the sizes already added up.
        f.update(Msg::Context(Some(root.join("alpha")), Point::new(300.0, 200.0)));
        f.update(Msg::Choose(Choice::Properties));
        let p = f.props.clone().unwrap();
        assert_eq!((p.dir, p.items, p.kind.as_str()), (true, Some(1), "Folder"));
        assert_eq!(f.sizes[&root.join("alpha")], FolderSize::Known(700));
        f.update(Msg::CloseProps);
        // Of the folder being shown, from its own background: added up now.
        f.update(Msg::Context(None, Point::new(300.0, 400.0)));
        f.update(Msg::Choose(Choice::Properties));
        assert_eq!(f.props.as_ref().map(|p| p.path.clone()), Some(root.clone()));
        assert_eq!(f.sizes[&root], FolderSize::Known(702));
        f.update(Msg::CloseProps);
        // Copying a path says so; several selected are copied a line each.
        f.update(Msg::Context(Some(root.join("notes.txt")), Point::new(300.0, 200.0)));
        f.update(Msg::Choose(Choice::CopyPath));
        assert_eq!(f.status, Some((Tone::Good, "Copied.".into())));
        // A duplicate is made beside the original, folder and all.
        f.update(Msg::Context(Some(root.join("notes.txt")), Point::new(300.0, 200.0)));
        f.update(Msg::Choose(Choice::Duplicate));
        assert_eq!(std::fs::read_to_string(root.join("notes copy.txt")).unwrap(), "hi");
        f.update(Msg::Context(Some(root.join("alpha")), Point::new(300.0, 200.0)));
        f.update(Msg::Choose(Choice::Duplicate));
        assert!(root.join("alpha copy/inner.txt").is_file());
        assert!(f.entries.iter().any(|e| e.name == "alpha copy"), "and the list shows it");
        // Something that has gone has no properties to show.
        std::fs::remove_file(root.join("notes copy.txt")).unwrap();
        f.menu = Some((Some(root.join("notes copy.txt")), Point::new(1.0, 1.0)));
        f.update(Msg::Choose(Choice::Properties));
        assert!(f.props.is_none() && f.status.as_ref().is_some_and(|(tone, _)| *tone == Tone::Bad));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opening_a_window_does_not_wait_for_folders_to_be_added_up() {
        let root = temp_dir("opening");
        std::fs::write(root.join("alpha/inner.txt"), vec![0u8; 700]).unwrap();
        // As the app itself starts, with workers still to come: the folder
        // is listed at once, its size left to be filled in.
        let mut f = Files::new(root.clone());
        f.sizes.clear();
        f.measure_now = false;
        f.request_sizes();
        assert_eq!(f.sizes[&root.join("alpha")], FolderSize::Measuring, "nothing was read to the bottom to show the window");
        let alpha = f.entries.iter().find(|e| e.name == "alpha").unwrap().clone();
        assert_eq!(f.size_of(&alpha), None);
        // The worker's answer fills it in.
        f.update(Msg::Measured(root.join("alpha"), Some(700)));
        assert_eq!(f.size_of(&alpha), Some(700));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A real video's thumbnail, made as the grid's worker makes it:
    /// `NEO_VIDEO=/path/clip.mov cargo test -p neo-files -- --ignored --nocapture a_real_video_thumbnail`.
    #[test]
    #[ignore]
    fn a_real_video_thumbnail() {
        let video = PathBuf::from(std::env::var("NEO_VIDEO").expect("set NEO_VIDEO"));
        println!("frames kept in {}", folders::frames_dir().display());
        println!("thumbnail made: {}", thumbnail(&video).is_some());
        let mut f = Files::new(video.parent().unwrap().to_path_buf());
        f.view = ViewMode::Grid;
        // Every video in the folder, in the order the worker takes them.
        let began = Instant::now();
        for e in f.visible().iter().filter(|e| neo_desktop::fs::has_extension(&e.path, neo_desktop::fs::VIDEO_EXTENSIONS)) {
            let one = Instant::now();
            let made = thumbnail(&e.path).is_some();
            println!("  {:<48} {} in {:?}", e.name, if made { "made" } else { "none" }, one.elapsed());
        }
        println!("the whole folder took {:?}", began.elapsed());
    }

    /// How long the home folder takes to list, as a window opening would,
    /// and how long adding its folders up would have held it. By hand:
    /// `cargo test --release -p neo-files -- --ignored --nocapture time_to_open`.
    #[test]
    #[ignore]
    fn time_to_open_the_home_folder() {
        let began = Instant::now();
        let mut f = Files::new(home_dir());
        f.sizes.clear();
        println!("listed {} entries in {:?}", f.entries.len(), began.elapsed());
        let began = Instant::now();
        f.measure_now = true;
        f.request_sizes();
        println!("adding up its {} folders took {:?}", f.entries.iter().filter(|e| e.dir).count(), began.elapsed());
    }

    #[test]
    fn each_folder_comes_back_in_the_view_it_was_left_in() {
        let root = temp_dir("views");
        std::fs::create_dir_all(root.join("alpha/deeper")).unwrap();
        std::fs::create_dir_all(root.join("beta")).unwrap();
        let file = root.join("kept/files-views");
        let mut f = Files::new(root.clone());
        assert!(f.views_file.is_none(), "tests keep nothing unless they say where");
        f.views_file = Some(file.clone());
        assert_eq!(f.view, ViewMode::List);
        // Set the grid in one folder: it is that folder's, and the ones inside it.
        f.update(Msg::Go(root.join("alpha")));
        f.update(Msg::View(ViewMode::Grid));
        f.update(Msg::Go(root.join("alpha/deeper")));
        assert_eq!(f.view, ViewMode::Grid, "a folder inside, with no view of its own, follows");
        f.update(Msg::View(ViewMode::Compact));
        // Its neighbour and the folder above are as they were.
        f.update(Msg::Go(root.join("beta")));
        assert_eq!(f.view, ViewMode::List);
        f.update(Msg::Go(root.clone()));
        assert_eq!(f.view, ViewMode::List);
        // Going back and forth, each is as it was left.
        f.update(Msg::Go(root.join("alpha")));
        assert_eq!(f.view, ViewMode::Grid);
        f.update(Msg::Go(root.join("alpha/deeper")));
        assert_eq!(f.view, ViewMode::Compact);
        f.update(Msg::Back);
        assert_eq!(f.view, ViewMode::Grid);
        // Another run of the app, opened straight on a folder: the same.
        let lines = folders::load_views(&file);
        assert_eq!(lines.len(), 2);
        let mut again = Files::new(root.clone());
        again.views = lines.into_iter().filter_map(|(path, view)| Some((path, ViewMode::from_name(&view)?))).collect();
        again.update(Msg::Go(root.join("alpha/deeper")));
        assert_eq!(again.view, ViewMode::Compact);
        again.update(Msg::Up);
        assert_eq!(again.view, ViewMode::Grid);
        // Changing a folder's view again replaces what was kept for it.
        f.update(Msg::View(ViewMode::List));
        assert_eq!(folders::load_views(&file).len(), 2);
        for view in [ViewMode::List, ViewMode::Compact, ViewMode::Grid] {
            assert_eq!(ViewMode::from_name(view.name()), Some(view));
        }
        assert_eq!(ViewMode::from_name("tiles"), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_videos_thumbnail_is_marked_as_a_video() {
        let root = temp_dir("video-mark");
        std::fs::write(root.join("clip.mov"), "x").unwrap();
        std::fs::write(root.join("shot.png"), "x").unwrap();
        let frame = || Image::frame(4, 3, vec![200u8; 4 * 3 * 4]);
        let render = |video: bool| {
            let mut f = Files::new(root.clone());
            f.view = ViewMode::Grid;
            // The same frame for one of the two; the other left as an icon.
            f.thumbs.insert(root.join(if video { "clip.mov" } else { "shot.png" }), Thumb::Ready(frame()));
            let mut h = neo::testing::Harness::new(f, Size::new(1040.0, 680.0)).unwrap();
            if let Some(dir) = std::env::var_os("NEO_SHOTS") {
                h.save_png(PathBuf::from(dir).join(if video { "video-tile.png" } else { "still-tile.png" }), 1.0).unwrap();
            }
            h.render(1.0)
        };
        let (video, still) = (render(true), render(false));
        // The frame is an even grey. Over the video's there is the play
        // sign, white; a picture's is left exactly as it is.
        let white_in = |px: &[u8], x0: usize| (130..212).flat_map(|y| (x0..x0 + 108).map(move |x| (x, y))).filter(|(x, y)| px[(y * 1040 + x) * 4..(y * 1040 + x) * 4 + 3].iter().all(|c| *c > 240)).count();
        // The second tile is the video; the fourth, the picture.
        assert!(white_in(&video, 372) >= 8, "a play sign on the video: {}", white_in(&video, 372));
        assert_eq!(white_in(&still, 648), 0, "nothing over a picture");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn double_click_opens_folders_and_history_works() {
        let root = temp_dir("nav");
        let mut f = Files::new(root.clone());
        assert_eq!(f.visible().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["alpha", "notes.txt"]);
        f.update(Msg::Click(root.join("alpha"), Modifiers::default()));
        assert_eq!(f.dir, root, "a single click only selects");
        f.update(Msg::Click(root.join("alpha"), Modifiers::default()));
        assert_eq!(f.dir, root.join("alpha"));
        f.update(Msg::Back);
        assert_eq!(f.dir, root);
        f.update(Msg::Forward);
        assert_eq!(f.dir, root.join("alpha"));
        f.update(Msg::Up);
        assert_eq!(f.dir, root);
        assert_eq!(f.selected, [root.join("alpha")], "going up selects the folder you came from");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn creates_and_renames() {
        let root = temp_dir("naming");
        let mut f = Files::new(root.clone());
        f.update(Msg::NewFolder);
        f.update(Msg::NameInput("beta".into()));
        f.update(Msg::NameSubmit);
        assert!(root.join("beta").is_dir());
        assert_eq!(f.selected, [root.join("beta")]);
        f.update(Msg::Rename);
        f.update(Msg::NameInput("notes.txt".into()));
        f.update(Msg::NameSubmit);
        assert!(f.naming.is_some(), "renaming onto an existing name is refused");
        assert!(f.status.as_ref().is_some_and(|(t, _)| *t == Tone::Bad));
        f.update(Msg::NameInput("gamma".into()));
        f.update(Msg::NameSubmit);
        assert!(root.join("gamma").is_dir() && !root.join("beta").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_right_click_selects_and_the_menu_acts_on_it() {
        let root = temp_dir("menu");
        let mut f = Files::new(root.clone());
        f.update(Msg::Context(Some(root.join("notes.txt")), Point::new(300.0, 200.0)));
        assert_eq!(f.selected, [root.join("notes.txt")]);
        assert!(f.menu.is_some());
        f.update(Msg::Choose(Choice::Rename));
        assert!(f.menu.is_none(), "choosing closes the menu");
        assert!(matches!(&f.naming, Some(Naming::Rename { name, .. }) if name == "notes.txt"));
        f.update(Msg::NameCancel);
        // On the folder's background the menu makes folders and shows hidden files.
        f.update(Msg::Context(None, Point::new(300.0, 400.0)));
        assert_eq!(f.selected, [root.join("notes.txt")], "the selection is left alone");
        f.update(Msg::Choose(Choice::Hidden));
        assert!(f.show_hidden);
        f.update(Msg::Context(None, Point::new(300.0, 400.0)));
        f.update(Msg::CloseMenu);
        assert!(f.menu.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shift_and_command_clicks_select_several() {
        let root = temp_dir("multi");
        for name in ["b.txt", "c.txt", "d.txt"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        let mut f = Files::new(root.clone());
        // Shown as: alpha, b.txt, c.txt, d.txt, notes.txt.
        let p = |n: &str| root.join(n);
        let plain = Modifiers::default();
        let shift = Modifiers { shift: true, ..plain };
        let toggle = if cfg!(target_os = "macos") { Modifiers { logo: true, ..plain } } else { Modifiers { ctrl: true, ..plain } };
        f.update(Msg::Click(p("b.txt"), plain));
        f.update(Msg::Click(p("d.txt"), shift));
        assert_eq!(f.selected, [p("b.txt"), p("c.txt"), p("d.txt")], "a range from the anchor");
        f.update(Msg::Click(p("alpha"), shift));
        assert_eq!(f.selected, [p("alpha"), p("b.txt")], "a new range from the same anchor, the other way");
        f.update(Msg::Click(p("notes.txt"), toggle));
        assert_eq!(f.selected, [p("alpha"), p("b.txt"), p("notes.txt")], "added one");
        f.update(Msg::Click(p("alpha"), toggle));
        assert_eq!(f.selected, [p("b.txt"), p("notes.txt")], "and took one away");
        f.update(Msg::Rename);
        assert!(f.naming.is_none(), "renaming needs exactly one entry");
        // A right click inside the selection keeps it; outside replaces it.
        f.update(Msg::Context(Some(p("b.txt")), Point::new(1.0, 1.0)));
        assert_eq!(f.selected.len(), 2);
        f.update(Msg::CloseMenu);
        f.update(Msg::Context(Some(p("c.txt")), Point::new(1.0, 1.0)));
        assert_eq!(f.selected, [p("c.txt")]);
        f.update(Msg::CloseMenu);
        f.update(Msg::SelectAll);
        assert_eq!(f.selected.len(), 5);
        f.update(Msg::Click(p("c.txt"), plain));
        assert_eq!(f.selected, [p("c.txt")], "a plain click goes back to one");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dropping_on_a_folder_moves_and_from_outside_copies() {
        let root = temp_dir("drop");
        let outside = temp_dir("drop-outside");
        std::fs::write(outside.join("photo.png"), "p").unwrap();
        let mut f = Files::new(root.clone());
        // Dragged within the folder onto a subfolder.
        f.update(Msg::Drop(root.join("alpha"), vec![root.join("notes.txt")]));
        assert!(root.join("alpha/notes.txt").exists() && !root.join("notes.txt").exists());
        assert!(f.status.as_ref().is_some_and(|(t, m)| *t == Tone::Good && m == "Moved 1 item."));
        assert!(f.entries.iter().all(|e| e.name != "notes.txt"), "the list is refreshed");
        // Dropped from another folder, as from another app.
        f.update(Msg::Drop(root.clone(), vec![outside.join("photo.png")]));
        assert!(root.join("photo.png").exists() && outside.join("photo.png").exists());
        assert!(f.status.as_ref().is_some_and(|(_, m)| m == "Copied 1 item."));
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn copy_cut_and_paste_by_the_keys_and_from_the_menus() {
        let root = temp_dir("clip");
        std::fs::write(root.join("other.txt"), "o").unwrap();
        let cmd = Modifiers { ctrl: !cfg!(target_os = "macos"), logo: cfg!(target_os = "macos"), ..Default::default() };
        let mut h = neo::testing::Harness::new(Files::new(root.clone()), Size::new(1040.0, 680.0)).unwrap();
        // A paste is done by a worker; wait for its word.
        fn settle(h: &mut neo::testing::Harness<Files>) {
            for _ in 0..500 {
                if !h.app().status.as_ref().is_some_and(|(_, m)| m == "Working…") {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
                h.advance(Duration::from_millis(5));
            }
        }
        let key = |h: &mut neo::testing::Harness<Files>, c: &str| {
            h.key(Key::Character(c.into()), cmd);
            settle(h);
        };
        // Nothing yet: nothing to paste, and nothing selected to copy.
        key(&mut h, "v");
        assert_eq!(h.app().status.as_ref().map(|(_, m)| m.as_str()), Some("There is nothing to paste."));
        key(&mut h, "c");
        assert_eq!(h.app().status.as_ref().map(|(_, m)| m.as_str()), Some("Select something to copy first."));
        // Copied and pasted in the same folder: a copy beside it, selected.
        h.app_mut().update(Msg::Click(root.join("notes.txt"), Modifiers::default()));
        key(&mut h, "c");
        key(&mut h, "v");
        assert_eq!(std::fs::read_to_string(root.join("notes copy.txt")).unwrap(), "hi");
        assert_eq!(h.app().selected, [root.join("notes copy.txt")]);
        assert_eq!(h.app().status.as_ref().map(|(_, m)| m.as_str()), Some("Pasted 1 item."));
        // Pasted again, into a folder from its menu: the copy is still held.
        h.app_mut().update(Msg::Context(Some(root.join("alpha")), Point::new(300.0, 200.0)));
        assert!(h.app().can_paste);
        h.app_mut().update(Msg::Choose(Choice::Paste));
        settle(&mut h);
        assert!(root.join("alpha/notes.txt").exists() && root.join("notes.txt").exists());
        // Cut: faded until pasted, then moved, and nothing is left to paste.
        h.app_mut().update(Msg::Click(root.join("other.txt"), Modifiers::default()));
        h.app_mut().update(Msg::Click(root.join("notes copy.txt"), Modifiers { shift: true, ..Default::default() }));
        let cut: std::collections::HashSet<PathBuf> = h.app().selected.iter().cloned().collect();
        assert_eq!(cut.len(), 3, "notes copy.txt to other.txt: {cut:?}");
        key(&mut h, "x");
        assert_eq!(h.app().cut, cut);
        h.app_mut().update(Msg::Go(root.join("alpha")));
        // There is a notes.txt here already: nothing is written over, and nothing moves.
        key(&mut h, "v");
        assert!(h.app().status.as_ref().is_some_and(|(t, m)| *t == Tone::Bad && m.contains("already a notes.txt")), "{:?}", h.app().status);
        assert!(root.join("other.txt").exists());
        std::fs::remove_file(root.join("alpha/notes.txt")).unwrap();
        key(&mut h, "v");
        assert_eq!(h.app().status.as_ref().map(|(_, m)| m.as_str()), Some("Moved 3 items."));
        assert!(!root.join("other.txt").exists() && root.join("alpha/other.txt").exists() && root.join("alpha/notes copy.txt").exists());
        assert!(h.app().cut.is_empty() && h.app().clip.is_none());
        assert_eq!(h.app().selected.len(), 3);
        h.app_mut().update(Msg::Context(None, Point::new(300.0, 200.0)));
        assert!(!h.app().can_paste, "what was cut has been pasted");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_grid_fits_tiles_to_the_window_and_asks_for_thumbnails() {
        let root = temp_dir("grid");
        image::RgbaImage::from_pixel(40, 20, image::Rgba([10, 200, 90, 255])).save(root.join("pic.png")).unwrap();
        let mut f = Files::new(root.clone());
        // 1040 wide: 1040 − 212 − 12 − 20 leaves room for five 132-wide tiles and their gaps.
        assert_eq!(f.columns(), 5);
        f.update(Msg::Geometry(WindowGeometry { frame: neo::Rect::new(0.0, 0.0, 640.0, 480.0), screen: neo::Rect::ZERO, scale: 1.0 }));
        assert_eq!(f.columns(), 2);
        // Thumbnails are only wanted in the grid, and only for pictures.
        let (tx, rx) = std::sync::mpsc::channel();
        f.thumb_queue = Some(tx);
        f.request_thumbs();
        assert!(rx.try_recv().is_err(), "the list needs no thumbnails");
        f.update(Msg::View(ViewMode::Grid));
        assert_eq!(rx.try_iter().map(|(_, p)| p).collect::<Vec<_>>(), [root.join("pic.png")]);
        assert_eq!(f.thumbs.get(&root.join("pic.png")), Some(&Thumb::Loading));
        // The worker's answer fills it in, scaled down with its shape kept.
        let thumb = thumbnail(&root.join("pic.png")).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (40, 20), "a small picture is not scaled up");
        f.update(Msg::Thumb(root.join("pic.png"), Some(thumb)));
        assert!(matches!(f.thumbs.get(&root.join("pic.png")), Some(Thumb::Ready(_))));
        assert!(thumbnail(&root.join("notes.txt")).is_none());
        // Leaving the folder drops its thumbnails.
        f.update(Msg::Go(root.join("alpha")));
        assert!(f.thumbs.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_bad_names() {
        assert!(valid_name("  ").is_err());
        assert!(valid_name("a/b").is_err());
        assert_eq!(valid_name(" notes ").unwrap(), "notes");
    }
}
