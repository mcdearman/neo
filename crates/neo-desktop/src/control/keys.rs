//! Keys written in settings files, and the presses they stand for.
//!
//! One notation for every app: modifiers and a key joined with `+`
//! (`mod+shift+k`), and a sequence of them split by spaces (`space f`).
//! `mod` is Command on macOS and Ctrl elsewhere, unless `[vars]` says
//! otherwise; `$name` is replaced by `[vars]`'s `name` first.

use neo::{Key, KeyEvent, Modifiers};

/// One press: the modifiers held and the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Command on macOS, Super or the Windows key elsewhere.
    pub logo: bool,
    pub key: Key,
}

impl Chord {
    /// Reads `ctrl+shift+k`. `mod` is `modifier`'s meaning of it: `cmd`
    /// on macOS, `ctrl` elsewhere, unless the user's `[vars]` set it.
    pub fn parse(text: &str, modifier: &str) -> Result<Chord, String> {
        let mut chord = Chord { ctrl: false, shift: false, alt: false, logo: false, key: Key::Other };
        // `+` on its own, or at the end (`ctrl++`), is the plus key.
        let (mods, key) = match text.strip_suffix("++") {
            Some(m) => (m, "+"),
            None if text == "+" => ("", "+"),
            None => text.rsplit_once('+').unwrap_or(("", text)),
        };
        for m in mods.split('+').filter(|m| !m.is_empty()) {
            let m = if m.eq_ignore_ascii_case("mod") { modifier } else { m };
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => chord.ctrl = true,
                "shift" => chord.shift = true,
                "alt" | "option" | "opt" => chord.alt = true,
                "cmd" | "command" | "super" | "logo" | "win" | "meta" => chord.logo = true,
                other => return Err(format!("“{other}” in “{text}” is not a modifier: ctrl, shift, alt, cmd or mod")),
            }
        }
        chord.key = key_named(key).ok_or_else(|| format!("“{key}” in “{text}” is not a key Neo knows"))?;
        Ok(chord)
    }

    /// Whether a key press is this chord.
    pub fn is(&self, k: &KeyEvent) -> bool {
        let m = &k.modifiers;
        if (m.ctrl, m.alt, m.logo) != (self.ctrl, self.alt, self.logo) {
            return false;
        }
        match (&self.key, &k.key) {
            // Shift turns `1` into `!` on the way in, so a character is
            // matched as written or as what it typed, and shift is only
            // held to it where the chord names a letter.
            (Key::Character(want), Key::Character(got)) => {
                let typed = k.text.as_deref().map(str::to_lowercase);
                let same = got.to_lowercase() == *want || typed.as_deref() == Some(want.as_str());
                let letter = want.chars().all(char::is_alphabetic);
                same && (!letter || m.shift == self.shift)
            }
            (want, got) => want == got && m.shift == self.shift,
        }
    }
}

fn key_named(name: &str) -> Option<Key> {
    let lower = name.to_ascii_lowercase();
    Some(match lower.as_str() {
        "enter" | "return" => Key::Enter,
        "space" => Key::Space,
        "tab" => Key::Tab,
        "escape" | "esc" => Key::Escape,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        f if f.len() > 1 && f.starts_with('f') && f[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) => Key::F(f[1..].parse().ok()?),
        _ if name.chars().count() == 1 => Key::Character(name.to_lowercase()),
        _ => return None,
    })
}

/// The platform's meaning of `mod`.
pub fn default_modifier() -> &'static str {
    if cfg!(target_os = "macos") { "cmd" } else { "ctrl" }
}

/// Replaces each `$name` with its value in `vars`. A name with no value is
/// a mistake, said back.
pub fn substitute(text: &str, vars: &[(String, String)]) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let len = after.find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_')).unwrap_or(after.len());
        let name = &after[..len];
        let value = vars.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).ok_or_else(|| format!("“${name}” in “{text}” is not in [vars]"))?;
        out.push_str(value);
        rest = &after[len..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Reads a whole binding's keys: chords split by spaces.
pub fn parse_sequence(text: &str, vars: &[(String, String)]) -> Result<Vec<Chord>, String> {
    let text = substitute(text, vars)?;
    let modifier = vars.iter().rev().find(|(k, _)| k == "mod").map_or(default_modifier(), |(_, v)| v.as_str()).to_owned();
    let chords = text.split_whitespace().map(|c| Chord::parse(c, &modifier)).collect::<Result<Vec<_>, _>>()?;
    if chords.is_empty() { Err("a binding with no keys".into()) } else { Ok(chords) }
}

/// A key press for tests and for the CLI's `neo keys` explanations.
pub fn press(key: Key, modifiers: Modifiers, text: Option<&str>) -> KeyEvent {
    KeyEvent { key, pressed: true, repeat: false, modifiers, text: text.map(str::to_owned) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(ctrl: bool, shift: bool, alt: bool, logo: bool) -> Modifiers {
        Modifiers { ctrl, shift, alt, logo }
    }

    #[test]
    fn a_chord_is_read_and_matches_its_press() {
        let c = Chord::parse("ctrl+shift+p", "ctrl").unwrap();
        assert!(c.is(&press(Key::Character("p".into()), mods(true, true, false, false), Some("P"))));
        assert!(c.is(&press(Key::Character("P".into()), mods(true, true, false, false), None)));
        assert!(!c.is(&press(Key::Character("p".into()), mods(true, false, false, false), None)), "shift is part of it");
        assert!(!c.is(&press(Key::Character("p".into()), mods(true, true, true, false), None)), "alt is not");
        let mac = Chord::parse("mod+s", "cmd").unwrap();
        assert!(mac.logo && !mac.ctrl);
        assert_eq!(Chord::parse("ctrl+`", "ctrl").unwrap().key, Key::Character("`".into()));
        assert_eq!(Chord::parse("ctrl++", "ctrl").unwrap().key, Key::Character("+".into()));
        assert_eq!(Chord::parse("F5", "ctrl").unwrap().key, Key::F(5));
        assert_eq!(Chord::parse("alt+Return", "ctrl").unwrap(), Chord { ctrl: false, shift: false, alt: true, logo: false, key: Key::Enter });
    }

    #[test]
    fn a_shifted_symbol_matches_what_it_typed() {
        // Ctrl+! on a keyboard where ! is Shift+1.
        let c = Chord::parse("ctrl+!", "ctrl").unwrap();
        assert!(c.is(&press(Key::Character("1".into()), mods(true, true, false, false), Some("!"))));
    }

    #[test]
    fn mistakes_are_said_back() {
        assert!(Chord::parse("hyper+k", "ctrl").unwrap_err().contains("not a modifier"));
        assert!(Chord::parse("ctrl+nothing", "ctrl").unwrap_err().contains("not a key"));
        assert!(parse_sequence("$leader f", &[]).unwrap_err().contains("not in [vars]"));
        assert!(parse_sequence("  ", &[]).is_err());
    }

    #[test]
    fn vars_are_put_in_and_mod_follows_them() {
        let vars = vec![("mod".to_owned(), "alt".to_owned()), ("leader".to_owned(), "space".to_owned())];
        let seq = parse_sequence("$leader mod+f", &vars).unwrap();
        assert_eq!(seq.len(), 2);
        assert_eq!(seq[0].key, Key::Space);
        assert!(seq[1].alt && !seq[1].ctrl);
        assert_eq!(substitute("$mod+s", &vars).unwrap(), "alt+s");
    }
}
