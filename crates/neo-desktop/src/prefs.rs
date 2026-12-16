use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::{self, File};
use crate::update::Channel;

/// Settings that belong to one app rather than the whole desktop.
///
/// Kept in `apps/<app>.toml` in the settings folder: see [`crate::config`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppPrefs {
    /// Whether this app's window is glass when the desktop's windows are.
    /// Off makes this one app solid.
    pub glass: bool,
    /// Which releases this app updates itself from: `channel` under
    /// `[updates]`. To begin with, the channel it was built for.
    pub channel: Channel,
    /// Whether an update is installed when the app starts, or only told
    /// of: `auto` under `[updates]`.
    pub auto_update: bool,
}

impl Default for AppPrefs {
    fn default() -> Self {
        // An app installed from nightly stays on nightly until told otherwise.
        Self { glass: true, channel: crate::update::Build::current().channel.unwrap_or_default(), auto_update: true }
    }
}

impl AppPrefs {
    /// The name this app's settings are kept under: its program's name.
    pub fn app_name() -> String {
        std::env::current_exe().ok().and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned())).unwrap_or_else(|| "app".into())
    }

    /// Where the settings of the app called `app` are kept.
    pub fn path_for(app: &str) -> PathBuf {
        config::app_path(app)
    }

    pub fn parse(src: &str) -> Self {
        Self::read(&File::parse(src))
    }

    pub fn read(file: &File) -> Self {
        let d = Self::default();
        Self {
            glass: file.flag(&["glass"]).unwrap_or(d.glass),
            channel: file.text(&["updates", "channel"]).and_then(Channel::parse).unwrap_or(d.channel),
            auto_update: file.flag(&["updates", "auto"]).unwrap_or(d.auto_update),
        }
    }

    /// Reads the `key = value` lines these were kept in before.
    fn legacy(src: &str) -> Self {
        let mut p = Self::default();
        for line in src.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            if k.trim() == "glass" {
                match v.trim() {
                    "true" | "yes" | "on" => p.glass = true,
                    "false" | "no" | "off" => p.glass = false,
                    _ => {}
                }
            }
        }
        p
    }

    pub fn serialize(&self) -> String {
        let mut file = File::parse("");
        self.write(&mut file);
        file.encode()
    }

    /// Writes these into `file`. The updates table is only written once
    /// it is not the default, so a file nobody changed it in stays short.
    fn write(&self, file: &mut File) {
        file.set(&["glass"], self.glass);
        let d = Self::default();
        if self.channel != d.channel || file.has(&["updates", "channel"]) {
            file.set(&["updates", "channel"], self.channel.key());
        }
        if self.auto_update != d.auto_update || file.has(&["updates", "auto"]) {
            file.set(&["updates", "auto"], self.auto_update);
        }
    }

    /// Reads the settings file. A missing or unreadable file gives the defaults.
    pub fn load(path: &Path) -> Self {
        let mut file = File::open(path.to_owned());
        // Kept in a `.conf` beside it before: brought over, the once.
        if !path.exists()
            && let Ok(old) = std::fs::read_to_string(path.with_extension("conf"))
        {
            let p = Self::legacy(&old);
            p.write(&mut file);
            let _ = file.save();
            return p;
        }
        Self::read(&file)
    }

    pub(crate) fn modified(path: &Path) -> Option<SystemTime> {
        config::modified(path)
    }

    /// Writes the settings atomically, so readers never see half a file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut file = File::open(path.to_owned());
        self.write(&mut file);
        file.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_defaults_to_glass() {
        assert!(AppPrefs::default().glass);
        assert_eq!(AppPrefs::parse(""), AppPrefs::default());
        assert_eq!(AppPrefs::parse("glass = \"maybe\"\nother = 1"), AppPrefs::default(), "junk keeps the default");
        let solid = AppPrefs { glass: false, ..AppPrefs::default() };
        assert_eq!(AppPrefs::parse(&solid.serialize()), solid);
        assert_eq!(solid.serialize(), "glass = false\n", "the updates table only once it is changed");
        let nightly = AppPrefs { channel: Channel::Nightly, auto_update: false, ..AppPrefs::default() };
        assert_eq!(AppPrefs::parse(&nightly.serialize()), nightly);
        assert_eq!(AppPrefs::parse("[updates]\nchannel = \"weekly\"").channel, Channel::Stable, "a channel Neo does not know is stable");
    }

    #[test]
    fn saves_to_and_loads_from_its_file() {
        let path = std::env::temp_dir().join(format!("neo-prefs-{}", std::process::id())).join("apps").join("demo.toml");
        assert_eq!(AppPrefs::load(&path), AppPrefs::default(), "no file yet");
        AppPrefs { glass: false, ..AppPrefs::default() }.save(&path).unwrap();
        assert!(!AppPrefs::load(&path).glass);
        std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    }
}
