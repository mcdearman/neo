//! Icons by name, as the freedesktop.org icon theme specification has
//! them: the name an app gives in its desktop entry's `Icon=`, or with a
//! notification, looked up in the user's icon theme, the themes it
//! inherits from, `hicolor`, and last `pixmaps`.
//!
//! The theme is the one set as `[desktop] icon-theme` in `neo.toml`, or
//! else GNOME's or KDE's. PNG and SVG icons are drawn; the old XPM ones
//! are not.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use neo::Image;

/// One folder of a theme, as its `index.theme` describes it.
#[derive(Clone, Debug, PartialEq)]
struct Folder {
    path: String,
    size: u32,
    scale: u32,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Fixed,
    Scalable { min: u32, max: u32 },
    Threshold(u32),
}

impl Folder {
    /// How far its icons are from `side` pixels: none, for a size it has.
    fn distance(&self, side: u32) -> u32 {
        let (size, side) = (self.size * self.scale, side);
        match self.kind {
            Kind::Fixed => size.abs_diff(side),
            Kind::Scalable { min, max } => {
                let (min, max) = (min * self.scale, max * self.scale);
                if side < min {
                    min - side
                } else {
                    side.saturating_sub(max)
                }
            }
            Kind::Threshold(t) => size.abs_diff(side).saturating_sub(t),
        }
    }
}

/// A theme: where its folders are, what they hold, and those it inherits from.
#[derive(Clone, Debug, Default, PartialEq)]
struct Theme {
    roots: Vec<PathBuf>,
    folders: Vec<Folder>,
    inherits: Vec<String>,
}

/// Reads a theme's `index.theme`.
fn index(text: &str) -> (Vec<Folder>, Vec<String>) {
    let mut sections: Vec<(String, Vec<(String, String)>)> = vec![];
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((name.to_owned(), vec![]));
        } else if let (Some((key, value)), Some((_, keys))) = (line.split_once('='), sections.last_mut()) {
            keys.push((key.trim().to_owned(), value.trim().to_owned()));
        }
    }
    let get = |section: &[(String, String)], key: &str| section.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let main = sections.iter().find(|(n, _)| n == "Icon Theme").map(|(_, keys)| keys.as_slice()).unwrap_or_default();
    let list = |key: &str| get(main, key).map(|v| v.split(',').map(|d| d.trim().to_owned()).filter(|d| !d.is_empty()).collect::<Vec<_>>()).unwrap_or_default();
    let inherits = list("Inherits");
    let mut folders = vec![];
    for path in list("Directories").into_iter().chain(list("ScaledDirectories")) {
        let Some((_, keys)) = sections.iter().find(|(n, _)| *n == path) else { continue };
        let number = |key: &str| get(keys, key).and_then(|v| v.parse::<u32>().ok());
        let Some(size) = number("Size") else { continue };
        let kind = match get(keys, "Type").as_deref() {
            Some("Fixed") => Kind::Fixed,
            Some("Scalable") => Kind::Scalable { min: number("MinSize").unwrap_or(size), max: number("MaxSize").unwrap_or(size) },
            _ => Kind::Threshold(number("Threshold").unwrap_or(2)),
        };
        if !folders.iter().any(|f: &Folder| f.path == path) {
            folders.push(Folder { path, size, scale: number("Scale").unwrap_or(1).max(1), kind });
        }
    }
    (folders, inherits)
}

/// Where themes are kept, most wanted first.
fn bases() -> Vec<PathBuf> {
    let home = crate::fs::home_dir();
    let data_home = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    let data_dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut out = vec![data_home.join("icons"), home.join(".icons")];
    out.extend(data_dirs.split(':').map(|d| Path::new(d).join("icons")));
    // Flatpak's apps put their icons here.
    out.push(PathBuf::from("/var/lib/flatpak/exports/share/icons"));
    out.push(home.join(".local/share/flatpak/exports/share/icons"));
    out
}

/// The theme the user has chosen, by name: Neo's own setting, else GNOME's, else KDE's.
fn chosen() -> Option<String> {
    if let Some(name) = crate::config::File::desktop().text(&["desktop", "icon-theme"]) {
        return Some(name.to_owned());
    }
    let gnome = crate::command("gsettings").args(["get", "org.gnome.desktop.interface", "icon-theme"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success());
    if let Some(name) = gnome.map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_matches('\'').to_owned()).filter(|n| !n.is_empty()) {
        return Some(name);
    }
    let config = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::fs::home_dir().join(".config"));
    let kde = std::fs::read_to_string(config.join("kdeglobals")).ok()?;
    let mut icons = false;
    for line in kde.lines().map(str::trim) {
        if line.starts_with('[') {
            icons = line == "[Icons]";
        } else if icons && let Some(name) = line.strip_prefix("Theme=") {
            return Some(name.trim().to_owned()).filter(|n| !n.is_empty());
        }
    }
    None
}

/// The icon themes there are to look in, in the order they are looked
/// in. Making one reads the themes' indexes; keep it to look up many.
#[derive(Clone, Debug, Default)]
pub struct Themes {
    themes: Vec<Theme>,
    /// Where icons that belong to no theme are.
    loose: Vec<PathBuf>,
}

impl Themes {
    /// The user's theme and those it inherits from, then `hicolor`.
    pub fn current() -> Self {
        Self::of(chosen().as_deref(), &bases())
    }

    /// The theme named `name`, with what it inherits from and `hicolor`,
    /// as found in `bases`.
    fn of(name: Option<&str>, bases: &[PathBuf]) -> Self {
        let mut out = Self { themes: vec![], loose: bases.iter().cloned().chain(bases.iter().filter_map(|b| b.parent().map(|p| p.join("pixmaps")))).collect() };
        let mut seen = HashSet::new();
        let mut wanted: Vec<String> = name.into_iter().map(str::to_owned).collect();
        let mut at = 0;
        // Breadth first, as the specification asks, with hicolor at the end whatever happens.
        while at < wanted.len() {
            let name = wanted[at].clone();
            at += 1;
            if name == "hicolor" || !seen.insert(name.clone()) {
                continue;
            }
            if let Some(theme) = Self::read(&name, bases) {
                wanted.extend(theme.inherits.iter().cloned());
                out.themes.push(theme);
            }
        }
        out.themes.extend(Self::read("hicolor", bases));
        out
    }

    fn read(name: &str, bases: &[PathBuf]) -> Option<Theme> {
        let roots: Vec<PathBuf> = bases.iter().map(|b| b.join(name)).filter(|r| r.is_dir()).collect();
        let text = roots.iter().find_map(|r| std::fs::read_to_string(r.join("index.theme")).ok())?;
        let (folders, inherits) = index(&text);
        Some(Theme { roots, folders, inherits })
    }

    /// The file of the icon named `name`, as near `side` pixels as there is.
    /// A path is taken as it is.
    pub fn find(&self, name: &str, side: u32) -> Option<PathBuf> {
        if name.starts_with('/') {
            return Some(PathBuf::from(name)).filter(|p| p.is_file());
        }
        if name.is_empty() || name.contains('/') {
            return None;
        }
        for theme in &self.themes {
            let mut best: Option<(u32, PathBuf)> = None;
            for folder in &theme.folders {
                let distance = folder.distance(side);
                if best.as_ref().is_some_and(|(d, _)| *d <= distance) {
                    continue;
                }
                if let Some(file) = theme.roots.iter().flat_map(|r| ["png", "svg"].map(|e| r.join(&folder.path).join(format!("{name}.{e}")))).find(|f| f.is_file()) {
                    best = Some((distance, file));
                    if distance == 0 {
                        break;
                    }
                }
            }
            if let Some((_, file)) = best {
                return Some(file);
            }
        }
        self.loose.iter().flat_map(|d| ["png", "svg"].map(|e| d.join(format!("{name}.{e}")))).find(|f| f.is_file())
    }
}

/// An icon file drawn `side` pixels square, its shape kept and centred:
/// straight-alpha RGBA, as [`Image`] takes it.
pub fn pixels(path: &Path, side: u32) -> Option<Vec<u8>> {
    let side = side.max(1);
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz")) {
        let tree = resvg::usvg::Tree::from_data(&std::fs::read(path).ok()?, &resvg::usvg::Options::default()).ok()?;
        let size = tree.size();
        let scale = side as f32 / size.width().max(size.height());
        let (dx, dy) = ((side as f32 - size.width() * scale) / 2.0, (side as f32 - size.height() * scale) / 2.0);
        let mut pixmap = resvg::tiny_skia::Pixmap::new(side, side)?;
        resvg::render(&tree, resvg::tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, dx, dy), &mut pixmap.as_mut());
        return Some(pixmap.pixels().iter().flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        }).collect());
    }
    let picture = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let fitted = picture.resize(side, side, image::imageops::FilterType::Triangle).into_rgba8();
    // Centred on a square, should it not be one.
    let mut square = image::RgbaImage::new(side, side);
    image::imageops::overlay(&mut square, &fitted, i64::from((side - fitted.width()) / 2), i64::from((side - fitted.height()) / 2));
    Some(square.into_raw())
}

/// The icon named `name`, `side` pixels square, from `themes`.
pub fn named(themes: &Themes, name: &str, side: u32) -> Option<Image> {
    let file = themes.find(name, side)?;
    pixels(&file, side).map(|rgba| Image::frame(side, side, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str = "[Icon Theme]\nName=Mine\nInherits=Parent, hicolor\nDirectories=16x16/apps,48x48/apps,scalable/apps,odd\n\n[16x16/apps]\nSize=16\nType=Fixed\n\n[48x48/apps]\nSize=48\nType=Threshold\n\n[scalable/apps]\nSize=64\nMinSize=8\nMaxSize=512\nType=Scalable\n\n[odd]\nType=Fixed\n";

    #[test]
    fn a_themes_index_is_read() {
        let (folders, inherits) = index(INDEX);
        assert_eq!(inherits, ["Parent", "hicolor"]);
        assert_eq!(folders.iter().map(|f| (f.path.as_str(), f.kind)).collect::<Vec<_>>(), [("16x16/apps", Kind::Fixed), ("48x48/apps", Kind::Threshold(2)), ("scalable/apps", Kind::Scalable { min: 8, max: 512 })], "one with no size is left out");
        assert_eq!((folders[0].distance(64), folders[1].distance(49), folders[1].distance(64), folders[2].distance(64)), (48, 0, 14, 0));
    }

    fn tree(name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("neo-icons-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, bytes) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        root
    }

    const SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="8"><rect width="16" height="8" fill="#ff0000"/></svg>"##;

    #[test]
    fn an_icon_is_found_in_the_theme_then_what_it_inherits_then_hicolor_then_pixmaps() {
        let hicolor = "[Icon Theme]\nDirectories=48x48/apps\n[48x48/apps]\nSize=48\nType=Fixed\n";
        let parent = "[Icon Theme]\nDirectories=32x32/apps\n[32x32/apps]\nSize=32\nType=Fixed\n";
        let root = tree(
            "find",
            &[
                ("icons/Mine/index.theme", INDEX.as_bytes()),
                ("icons/Mine/16x16/apps/both.png", b"x"),
                ("icons/Mine/scalable/apps/both.svg", SVG),
                ("icons/Mine/16x16/apps/small.png", b"x"),
                ("icons/Parent/index.theme", parent.as_bytes()),
                ("icons/Parent/32x32/apps/parents.png", b"x"),
                ("icons/hicolor/index.theme", hicolor.as_bytes()),
                ("icons/hicolor/48x48/apps/parents.png", b"x"),
                ("icons/hicolor/48x48/apps/everyones.png", b"x"),
                ("pixmaps/old.png", b"x"),
            ],
        );
        let themes = Themes::of(Some("Mine"), &[root.join("icons")]);
        let found = |name: &str| themes.find(name, 64).map(|p| p.strip_prefix(&root).unwrap().to_string_lossy().into_owned());
        assert_eq!(found("both").as_deref(), Some("icons/Mine/scalable/apps/both.svg"), "the size wanted, over one far from it");
        assert_eq!(found("small").as_deref(), Some("icons/Mine/16x16/apps/small.png"), "the only size there is");
        assert_eq!(found("parents").as_deref(), Some("icons/Parent/32x32/apps/parents.png"), "what the theme inherits from before hicolor");
        assert_eq!(found("everyones").as_deref(), Some("icons/hicolor/48x48/apps/everyones.png"));
        assert_eq!(found("old").as_deref(), Some("pixmaps/old.png"));
        assert_eq!((found("nowhere"), found("../Mine/index"), found("")), (None, None, None));
        let path = root.join("pixmaps/old.png");
        assert_eq!(themes.find(&path.to_string_lossy(), 64), Some(path), "a path as it is");
        // With no theme chosen, or one that is not there, hicolor all the same.
        assert!(Themes::of(None, &[root.join("icons")]).find("everyones", 48).is_some());
        assert!(Themes::of(Some("Gone"), &[root.join("icons")]).find("everyones", 48).is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn icons_are_drawn_square_whatever_their_shape() {
        let root = tree("draw", &[("wide.svg", SVG)]);
        let rgba = pixels(&root.join("wide.svg"), 16).expect("an SVG is drawn");
        assert_eq!(rgba.len(), 16 * 16 * 4);
        // Twice as wide as it is tall: clear above and below, red across the middle.
        assert_eq!((&rgba[..4], &rgba[(8 * 16 + 8) * 4..(8 * 16 + 8) * 4 + 4]), (&[0, 0, 0, 0][..], &[255, 0, 0, 255][..]));
        let png = root.join("tall.png");
        image::RgbaImage::from_pixel(4, 8, image::Rgba([0, 0, 255, 255])).save(&png).unwrap();
        let rgba = pixels(&png, 16).expect("a PNG is drawn");
        assert_eq!((rgba.len(), &rgba[..4], &rgba[(8 * 16 + 8) * 4..(8 * 16 + 8) * 4 + 4]), (16 * 16 * 4, &[0, 0, 0, 0][..], &[0, 0, 255, 255][..]));
        assert!(pixels(&root.join("missing.png"), 16).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
