//! Which channel each of Neo's apps updates itself from.
//!
//! Each app keeps its channel in its own settings file (`channel` under
//! `[updates]` in `apps/<app>.toml`), as its own settings panel does, and
//! a running app takes up a change made here within a second, looking at
//! the new channel at once.

use neo_desktop::AppPrefs;
use neo_desktop::update::Channel;

/// An app that updates itself: its program's name, and the name it is shown by.
pub const APPS: [(&str, &str); 13] = [
    ("neo-files", "Files"),
    ("neo-terminal", "NeoTerm"),
    ("neo-settings", "Settings"),
    ("neo-monitor", "System Monitor"),
    ("neo-calculator", "NeoCal"),
    ("neo-photos", "Photos"),
    ("neo-videos", "Videos"),
    ("neo-recorder", "NeoCap"),
    ("neo-launcher", "Launcher"),
    ("neo-shell", "NeoShell"),
    ("neo-disk", "NeoDisk"),
    ("neo-apollo", "Apollo"),
    ("neo-code", "NeoCode"),
];

/// Each app's channel, in the order of [`APPS`].
pub fn read() -> Vec<Channel> {
    APPS.iter().map(|(bin, _)| AppPrefs::load(&AppPrefs::path_for(bin)).channel).collect()
}

/// Sets the channel of the app at `i` in [`APPS`].
pub fn set(i: usize, channel: Channel) -> Result<(), String> {
    let (bin, name) = APPS.get(i).ok_or("No such app.")?;
    let path = AppPrefs::path_for(bin);
    let mut prefs = AppPrefs::load(&path);
    prefs.channel = channel;
    prefs.save(&path).map_err(|e| format!("Could not change {name}'s channel: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_app_is_there_once() {
        let mut bins: Vec<&str> = APPS.iter().map(|(b, _)| *b).collect();
        bins.sort();
        bins.dedup();
        assert_eq!(bins.len(), APPS.len());
        assert!(set(APPS.len(), Channel::Nightly).is_err());
    }
}
