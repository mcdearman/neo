//! Starting an app when the user logs in.
//!
//! - macOS: a LaunchAgent in `~/Library/LaunchAgents`.
//! - Linux: a desktop entry in `~/.config/autostart`, which GNOME, KDE and
//!   other freedesktop.org sessions run.
//! - Windows: a value under the user's `Run` registry key.
//!
//! Neo's own desktop session on Linux starts the apps it is made of itself
//! (see [`SESSION_STARTS`]). Their startup items are for other desktops
//! only: the entry says `NotShowIn=Neo;`, and in a Neo session the apps
//! do not add one.

use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

/// What to start at login.
pub struct Entry<'a> {
    /// Reverse-DNS app ID, such as `org.neo.Recorder`.
    pub id: &'a str,
    /// Name shown in the system's list of startup items.
    pub name: &'a str,
    pub program: &'a Path,
    pub args: &'a [&'a str],
}

/// The apps that Neo's own session starts with the compositor: the
/// search, the notifications and the bar. Started again from a startup
/// item there would make two of each.
pub const SESSION_STARTS: [&str; 3] = ["org.neo.Launcher", "org.neo.Shell", "org.neo.Bar"];

/// Whether this app is one Neo's session starts itself.
pub fn session_starts(id: &str) -> bool {
    SESSION_STARTS.contains(&id)
}

/// Whether this is Neo's own desktop session: `XDG_CURRENT_DESKTOP` names
/// Neo, or the compositor has said where it listens.
pub fn neo_session() -> bool {
    if !cfg!(all(unix, not(target_os = "macos"))) {
        return false;
    }
    let var = |name| std::env::var(name).unwrap_or_default();
    names_neo(&var("XDG_CURRENT_DESKTOP")) || !var("NEO_SOCKET").is_empty()
}

/// `XDG_CURRENT_DESKTOP` is a list split by colons, such as `Neo:GNOME`.
fn names_neo(desktops: &str) -> bool {
    desktops.split(':').any(|d| d.trim().eq_ignore_ascii_case("neo"))
}

#[cfg(unix)]
fn home() -> PathBuf {
    crate::fs::home_dir()
}

#[cfg(target_os = "macos")]
fn file(id: &str) -> PathBuf {
    home().join("Library/LaunchAgents").join(format!("{id}.plist"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn file(id: &str) -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".config"));
    config.join("autostart").join(format!("{id}.desktop"))
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The file that starts the app, for the platforms that use one.
#[cfg_attr(windows, allow(dead_code))]
fn contents(e: &Entry) -> String {
    let program = e.program.to_string_lossy();
    if cfg!(target_os = "macos") {
        let args: String = std::iter::once(program.as_ref()).chain(e.args.iter().copied()).map(|a| format!("        <string>{}</string>\n", xml(a))).collect();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n    <key>Label</key><string>{}</string>\n    <key>ProgramArguments</key>\n    <array>\n{args}    </array>\n    <key>RunAtLoad</key><true/>\n    <key>ProcessType</key><string>Interactive</string>\n</dict>\n</plist>\n",
            xml(e.id)
        )
    } else {
        // Desktop entries quote arguments with double quotes.
        let quote = |a: &str| format!("\"{}\"", a.replace('\\', "\\\\").replace('"', "\\\""));
        let exec: Vec<String> = std::iter::once(program.as_ref()).chain(e.args.iter().copied()).map(quote).collect();
        let elsewhere = if session_starts(e.id) { "NotShowIn=Neo;\n" } else { "" };
        format!("[Desktop Entry]\nType=Application\nName={}\nExec={}\nX-GNOME-Autostart-enabled=true\nNoDisplay=true\n{elsewhere}", e.name, exec.join(" "))
    }
}

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(windows)]
fn command_line(e: &Entry) -> String {
    std::iter::once(e.program.to_string_lossy().into_owned()).chain(e.args.iter().map(|a| a.to_string())).map(|a| format!("\"{a}\"")).collect::<Vec<_>>().join(" ")
}

/// The name an app goes by under `[startup]` in `neo.toml`: the last
/// part of its ID, `shell` for `org.neo.Shell`.
fn key(id: &str) -> String {
    id.rsplit('.').next().unwrap_or(id).to_ascii_lowercase()
}

/// The `[startup]` table, with what was kept in `startup.conf` before
/// brought over, the once.
fn startup() -> crate::config::File {
    let mut file = crate::config::File::desktop();
    if file.problem().is_none()
        && !file.has(&["startup"])
        && let Ok(old) = std::fs::read_to_string(crate::config_dir().join("startup.conf"))
    {
        for id in declined_in(&old) {
            file.set(&["startup", &key(&id)], false);
        }
        let _ = file.save();
    }
    file
}

/// The apps noted in the old `startup.conf` as not to start at login, by their IDs.
fn declined_in(text: &str) -> Vec<String> {
    text.lines().filter_map(|l| l.split_once('=')).filter(|(_, v)| v.trim() == "false").map(|(id, _)| id.trim().to_owned()).filter(|id| !id.is_empty()).collect()
}

/// Whether the user has said this app is not to start at login. Neo's
/// background apps set themselves to start when they are first run, so
/// that their shortcuts work after a restart; one turned off in Settings
/// is to stay off, and this is how it knows.
pub fn declined(id: &str) -> bool {
    startup().flag(&["startup", &key(id)]) == Some(false)
}

/// Notes that the user does not want this app started at login, or that
/// they do again.
pub fn set_declined(id: &str, declined: bool) -> std::io::Result<()> {
    let mut file = startup();
    file.set(&["startup", &key(id)], !declined);
    file.save()
}

/// Whether the app is set to start at login exactly as `e` describes. A
/// startup item that points at an older copy of the program counts as not set.
pub fn is_enabled(e: &Entry) -> bool {
    #[cfg(unix)]
    {
        std::fs::read_to_string(file(e.id)).is_ok_and(|s| s == contents(e))
    }
    #[cfg(windows)]
    {
        let out = crate::command("reg").args(["query", RUN_KEY, "/v", e.name]).output();
        out.is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains(&command_line(e)))
    }
}

/// Makes the app start at login, replacing any earlier startup item for it.
pub fn enable(e: &Entry) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let path = file(e.id);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, contents(e))
    }
    #[cfg(windows)]
    {
        let status = crate::command("reg").args(["add", RUN_KEY, "/v", e.name, "/t", "REG_SZ", "/d", &command_line(e), "/f"]).output()?.status;
        if status.success() { Ok(()) } else { Err(std::io::Error::other("could not write the startup registry value")) }
    }
}

/// Keeps an app starting at login the way it describes itself in `e`,
/// unless the user has said it is not to, in Settings or in `neo.toml`.
/// It is what the background apps call when they start.
///
/// In Neo's own session, an app the session starts itself adds no startup
/// item: it only brings one that is there up to date, which another
/// desktop's session still runs.
pub fn keep(e: &Entry, wanted: bool) -> std::io::Result<()> {
    let wanted = wanted && !declined(e.id);
    if !wanted {
        return disable(e);
    }
    if is_enabled(e) {
        return Ok(());
    }
    #[cfg(unix)]
    if neo_session() && session_starts(e.id) && !file(e.id).exists() {
        return Ok(());
    }
    enable(e)
}

/// Stops the app starting at login. Succeeds if it was not set to.
pub fn disable(e: &Entry) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        match std::fs::remove_file(file(e.id)) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        }
    }
    #[cfg(windows)]
    {
        // Deleting a value that is not there fails, which is fine.
        let _ = crate::command("reg").args(["delete", RUN_KEY, "/v", e.name, "/f"]).output()?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn apps_turned_off_at_login_are_noted() {
        assert_eq!(declined_in("org.neo.Shell = false\norg.neo.Launcher=true\n\n org.neo.Apollo = false \nnonsense\n"), ["org.neo.Shell", "org.neo.Apollo"]);
        assert_eq!(declined_in(""), Vec::<String>::new());
    }

    #[test]
    fn neo_is_found_among_the_desktops() {
        assert!(names_neo("Neo") && names_neo("GNOME:neo") && names_neo(" NEO "));
        assert!(!names_neo("") && !names_neo("GNOME") && !names_neo("Neon:KDE"));
    }

    #[test]
    fn what_neos_session_starts_is_started_by_others_alone() {
        let entry = |id| Entry { id, name: "X", program: Path::new("/usr/bin/x"), args: &[] };
        if cfg!(target_os = "macos") {
            return;
        }
        assert!(contents(&entry("org.neo.Shell")).ends_with("NotShowIn=Neo;\n"));
        assert!(contents(&entry("org.neo.Launcher")).contains("NotShowIn=Neo;"));
        assert!(!contents(&entry("org.neo.Recorder")).contains("NotShowIn"), "NeoCap is not started by the session");
    }

    #[test]
    fn describes_the_program_and_its_arguments() {
        let e = Entry { id: "org.neo.Test", name: "Neo Test", program: Path::new("/Apps/Neo Test.app/Contents/MacOS/neo-test"), args: &["--hidden"] };
        let c = contents(&e);
        assert!(c.contains("/Apps/Neo Test.app/Contents/MacOS/neo-test"));
        assert!(c.contains("--hidden"));
        if cfg!(target_os = "macos") {
            assert!(c.contains("<key>Label</key><string>org.neo.Test</string>") && c.contains("<key>RunAtLoad</key><true/>"));
        } else {
            assert!(c.contains("Exec=\"/Apps/Neo Test.app/Contents/MacOS/neo-test\" \"--hidden\""));
        }
    }
}
