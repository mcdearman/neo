//! NeoCap's shortcuts, which work from anywhere: what they are for, what
//! they are unless chosen otherwise, and how they are written. NeoCap
//! binds them and changes them; Settings lists them.
//!
//! Kept under `keys` in `apps/neo-recorder.toml`, as `"Ctrl+Shift+R"`, or
//! `"none"` for one that has been turned off.

use crate::config::File;

/// The app whose settings they are kept with.
const APP: &str = "neo-recorder";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Show or hide NeoCap; stop the recording going on.
    Open,
    Screenshot,
    /// Save what the background recording holds: the last few minutes.
    SaveReplay,
}

impl Action {
    pub const ALL: [Action; 3] = [Action::SaveReplay, Action::Open, Action::Screenshot];

    fn name(self) -> &'static str {
        match self {
            Action::Open => "open",
            Action::Screenshot => "screenshot",
            Action::SaveReplay => "save-replay",
        }
    }

    /// Its place in [`Action::ALL`].
    pub fn index(self) -> usize {
        Action::ALL.iter().position(|a| *a == self).unwrap_or(0)
    }

    pub fn label(self) -> &'static str {
        match self {
            Action::Open => "Open NeoCap, or stop recording",
            Action::Screenshot => "Take a screenshot",
            Action::SaveReplay => "Save the last few minutes",
        }
    }

    pub fn default_keys(self) -> Combo {
        let mac = cfg!(target_os = "macos");
        let (shift, alt, key) = match self {
            Action::Open => (true, false, "R"),
            Action::Screenshot => (true, false, "S"),
            Action::SaveReplay => (false, true, "S"),
        };
        Combo { ctrl: !mac, logo: mac, shift, alt, key: key.into() }
    }
}

/// Keys pressed together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Windows key, or Command.
    pub logo: bool,
    /// The one that is not a modifier: `R`, `7`, `F9`, `Space`, `/`.
    pub key: String,
}

impl Combo {
    /// Reads `Ctrl+Shift+R`. `None` if it names no key, or a modifier
    /// that is not one.
    pub fn parse(text: &str) -> Option<Combo> {
        let mut combo = Combo::default();
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let key = parts.pop().filter(|k| !k.is_empty())?;
        for part in parts {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => combo.ctrl = true,
                "alt" | "option" => combo.alt = true,
                "shift" => combo.shift = true,
                "win" | "super" | "cmd" | "command" | "meta" => combo.logo = true,
                _ => return None,
            }
        }
        // Letters are written large, and the named keys as they are.
        combo.key = if key.chars().count() == 1 { key.to_uppercase() } else { key.to_owned() };
        Some(combo)
    }

    /// As it is written in the settings file.
    pub fn written(&self) -> String {
        let logo = if cfg!(target_os = "macos") { "Cmd" } else { "Win" };
        let held = [(self.ctrl, "Ctrl"), (self.alt, "Alt"), (self.shift, "Shift"), (self.logo, logo)];
        held.into_iter().filter_map(|(on, name)| on.then_some(name)).chain(std::iter::once(self.key.as_str())).collect::<Vec<_>>().join("+")
    }

    /// As it is shown: on a Mac, by the signs on its keys.
    pub fn shown(&self) -> String {
        if !cfg!(target_os = "macos") {
            return self.written();
        }
        let held = [(self.ctrl, "⌃"), (self.alt, "⌥"), (self.shift, "⇧"), (self.logo, "⌘")];
        held.into_iter().filter_map(|(on, sign)| on.then_some(sign)).collect::<String>() + &self.key
    }
}

/// The keys for `action` as `file` has them: `None` if it is turned off.
pub fn from(file: &File, action: Action) -> Option<Combo> {
    match file.text(&["keys", action.name()]) {
        Some("none") => None,
        // Something that cannot be read leaves the usual keys.
        Some(text) => Combo::parse(text).or_else(|| Some(action.default_keys())),
        None => Some(action.default_keys()),
    }
}

/// Every action's keys, in the order of [`Action::ALL`].
pub fn load() -> [Option<Combo>; 3] {
    let file = File::app(APP);
    Action::ALL.map(|action| from(&file, action))
}

/// Writes `action`'s keys into `file`.
pub fn put(file: &mut File, action: Action, keys: Option<&Combo>) {
    file.set(&["keys", action.name()], keys.map_or_else(|| "none".to_owned(), Combo::written));
}

pub fn save(action: Action, keys: Option<&Combo>) -> std::io::Result<()> {
    let mut file = File::app(APP);
    put(&mut file, action, keys);
    file.save()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_and_read_back() {
        let nine = Combo { alt: true, key: "F9".into(), ..Default::default() };
        assert_eq!(nine.written(), "Alt+F9");
        assert_eq!(Combo::parse("Alt+F9"), Some(nine));
        assert_eq!(Combo::parse("control + shift + r"), Some(Combo { ctrl: true, shift: true, key: "R".into(), ..Default::default() }));
        assert_eq!(Combo::parse("Ctrl+Space").map(|c| c.key), Some("Space".into()));
        assert!(Combo::parse("").is_none() && Combo::parse("Ctrl+").is_none() && Combo::parse("Hyper+R").is_none());
        for action in Action::ALL {
            let keys = action.default_keys();
            assert_eq!(Combo::parse(&keys.written()), Some(keys));
            assert_eq!(Action::ALL[action.index()], action);
        }
    }

    #[test]
    fn what_the_file_says_is_used_and_a_key_turned_off_stays_off() {
        let mut file = File::parse("");
        assert_eq!(from(&file, Action::SaveReplay), Some(Action::SaveReplay.default_keys()));
        put(&mut file, Action::SaveReplay, Some(&Combo { alt: true, key: "F10".into(), ..Default::default() }));
        put(&mut file, Action::Screenshot, None);
        let again = File::parse(&file.encode());
        assert_eq!(from(&again, Action::SaveReplay).map(|c| c.written()), Some("Alt+F10".into()));
        assert_eq!(from(&again, Action::Screenshot), None);
        assert_eq!(from(&again, Action::Open), Some(Action::Open.default_keys()));
        assert_eq!(from(&File::parse("[keys]\nopen = \"nonsense+\""), Action::Open), Some(Action::Open.default_keys()));
    }
}
