//! What is known of an app to install it and draw its icon.

use neo_theme::{Color, Icon};

#[derive(Clone, Copy, Debug)]
pub struct AppInfo {
    /// Cargo package and binary name.
    pub bin: &'static str,
    /// Reverse-DNS ID: the Wayland app ID, `.desktop` file name and macOS bundle ID.
    pub id: &'static str,
    /// The app's name, everywhere it is shown.
    pub name: &'static str,
    /// What it was called on macOS and Windows before, so an install can
    /// clear away the copy under the old name.
    pub former: &'static str,
    pub glyph: Icon,
    /// Icon background, top and bottom of the gradient.
    pub top: Color,
    pub bottom: Color,
    pub ink: Color,
    /// Lives in the background, behind a shortcut or a tray icon, so it has
    /// no Dock icon on macOS.
    pub background: bool,
}
