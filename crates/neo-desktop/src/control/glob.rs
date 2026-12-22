//! Patterns for `when` conditions: `*.md`, `~/Repositories/idyll/**`.
//!
//! `*` is anything but a `/`, `**` is anything at all, `?` is one
//! character, and a leading `~` is the home folder. Paths are compared with
//! `/` between their parts whatever the system writes, so one pattern
//! serves Windows too. A pattern with no `/` in it is matched against the
//! last part of a path alone, so `*.md` is any Markdown file wherever it is.

/// Whether `text` matches `pattern`.
pub fn matches(pattern: &str, text: &str) -> bool {
    let pattern = expand_home(pattern).replace('\\', "/");
    let text = text.replace('\\', "/");
    let text = if pattern.contains('/') { text.as_str() } else { text.rsplit('/').next().unwrap_or(&text) };
    walk(pattern.as_bytes(), text.as_bytes())
}

fn expand_home(pattern: &str) -> String {
    match pattern.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
            format!("{home}{rest}")
        }
        _ => pattern.to_owned(),
    }
}

fn walk(p: &[u8], t: &[u8]) -> bool {
    match p {
        [] => t.is_empty(),
        // `a/**` matches `a` itself.
        [b'/', b'*', b'*'] if t.is_empty() => true,
        [b'*', b'*', rest @ ..] => {
            // `a/**` also matches `a` itself, and `**/b` matches `b`.
            let rest = rest.strip_prefix(b"/").unwrap_or(rest);
            (0..=t.len()).any(|i| walk(rest, &t[i..])) || (rest.is_empty() && t.is_empty())
        }
        [b'*', rest @ ..] => (0..=t.len()).take_while(|&i| i == 0 || t[i - 1] != b'/').any(|i| walk(rest, &t[i..])),
        [b'?', rest @ ..] => !t.is_empty() && t[0] != b'/' && walk(rest, &t[char_len(t)..]),
        [c, rest @ ..] => t.first() == Some(c) && walk(rest, &t[1..]),
    }
}

fn char_len(t: &[u8]) -> usize {
    match t[0] {
        b if b < 0x80 => 1,
        b if b >= 0xF0 => 4,
        b if b >= 0xE0 => 3,
        _ => 2,
    }
    .min(t.len())
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn patterns_match_as_a_shell_would() {
        assert!(matches("*.md", "/home/sam/notes/today.md"));
        assert!(matches("*.md", "today.md"));
        assert!(!matches("*.md", "/home/sam/notes.md/today.txt"));
        assert!(matches("/home/sam/src/**", "/home/sam/src/a/b/c.rs"));
        assert!(matches("/home/sam/src/**", "/home/sam/src"));
        assert!(!matches("/home/sam/src/**", "/home/sam/srcs/a.rs"));
        assert!(matches("/home/*/src/*.rs", "/home/sam/src/main.rs"));
        assert!(!matches("/home/*/src/*.rs", "/home/sam/src/a/main.rs"));
        assert!(matches("**/Cargo.toml", "/x/y/Cargo.toml"));
        assert!(matches("neo-code", "neo-code") && !matches("neo-code", "neo-codes"));
        assert!(matches("neo-?", "neo-é"));
        assert!(matches("C:/Users/sam/**", "C:\\Users\\sam\\file.txt"));
    }

    #[test]
    fn a_tilde_is_the_home_folder() {
        let home = std::env::var("HOME").unwrap_or_default();
        if !home.is_empty() {
            assert!(matches("~/Repositories/**", &format!("{home}/Repositories/idyll/src/Main.idl")));
        }
    }
}
