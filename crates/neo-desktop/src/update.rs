//! Keeping an app up to date from Neo's releases.
//!
//! Neo is released on two channels. **Stable** is a release of its own,
//! made from a version tag; **nightly** is built from the main branch
//! each night that it has changed. Each release carries a
//! `manifest.toml` that says what it is (its channel, version, commit and
//! the time it was built) and lists one compressed program for each app
//! on each platform, with its SHA-256.
//!
//! Every app follows a channel of its own, stable unless its settings say
//! otherwise (`channel` under `[updates]` in `apps/<app>.toml`). When the
//! app starts it looks at the newest release on its channel, and if that
//! is newer than itself it fetches its own program from it, checks it,
//! and puts it in place of the installed one, to be run from the next time
//! the app opens; NeoShell says so. While it runs it looks again every few
//! hours, and says when there is something new, to be installed when it
//! next starts. With `auto = false` it only says so, and installing is a
//! button in its settings.
//!
//! A program that was not built for a channel (`cargo build` or `cargo
//! run`) never updates itself: `cargo xtask install` and the release
//! builds say which channel a build is for, through `NEO_CHANNEL`,
//! `NEO_COMMIT` and `NEO_BUILD_DATE` when it is compiled, and
//! `NEO_REPOSITORY` names the GitHub repository it is released from. `NEO_UPDATES=off`
//! in the environment turns updating off, and `NEO_UPDATE_URL` fetches
//! releases from `<url>/<channel>/` instead of GitHub, for trying it out.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::config::File;
use crate::notify::Notification;

/// Which releases an app follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Channel {
    /// Released versions: tested, and made now and then.
    #[default]
    Stable,
    /// Built from the main branch every night it changes.
    Nightly,
}

impl Channel {
    pub const ALL: [Channel; 2] = [Channel::Stable, Channel::Nightly];

    /// As it is written in the settings files and the release manifests.
    pub fn key(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Nightly => "nightly",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Channel::Stable => "Stable",
            Channel::Nightly => "Nightly",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "stable" => Some(Channel::Stable),
            "nightly" => Some(Channel::Nightly),
            _ => None,
        }
    }
}

/// What this program was built as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Build {
    /// The channel it was built for. None for a build of one's own, which
    /// is never replaced.
    pub channel: Option<Channel>,
    pub version: &'static str,
    /// The commit it was built from, in full.
    pub commit: &'static str,
    /// When it was built, as `2026-12-16T03:12:00Z`.
    pub date: &'static str,
}

impl Build {
    /// This program.
    pub fn current() -> Self {
        Self {
            channel: option_env!("NEO_CHANNEL").and_then(Channel::parse),
            version: env!("CARGO_PKG_VERSION"),
            commit: option_env!("NEO_COMMIT").unwrap_or(""),
            date: option_env!("NEO_BUILD_DATE").unwrap_or(""),
        }
    }

    /// Said for the user: `0.2.0`, or `nightly of 16 Dec 2026 (1a2b3c4)`.
    pub fn label(&self) -> String {
        label(self.channel, self.version, self.commit, self.date)
    }
}

fn label(channel: Option<Channel>, version: &str, commit: &str, date: &str) -> String {
    let short = &commit[..commit.len().min(7)];
    match channel {
        Some(Channel::Nightly) => {
            let day = date.get(..10).unwrap_or(date);
            if short.is_empty() { format!("nightly of {day}") } else { format!("nightly of {day} ({short})") }
        }
        _ => version.to_owned(),
    }
}

/// One app's program for one platform, in a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    /// The program's name, `neo-files`.
    pub app: String,
    /// The app's name as it is shown, `Files`.
    pub name: String,
    /// `linux-x86_64`, `macos-aarch64`, `windows-x86_64`: see [`platform`].
    pub platform: String,
    /// The file in the release: the program, gzipped.
    pub file: String,
    /// SHA-256 of that file, in hex.
    pub sha256: String,
    pub size: u64,
}

/// A release, as its `manifest.toml` describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub channel: Channel,
    pub version: String,
    pub commit: String,
    pub date: String,
    pub assets: Vec<Asset>,
}

impl Release {
    /// Reads a release manifest.
    pub fn parse(text: &str) -> Result<Self, String> {
        let file = File::parse(text);
        if let Some(problem) = file.problem() {
            return Err(problem);
        }
        let field = |f: &File, key: &str| f.text(&[key]).map(str::to_owned).ok_or_else(|| format!("the release manifest has no {key}"));
        let channel = Channel::parse(&field(&file, "channel")?).ok_or("the release manifest names a channel Neo does not know")?;
        let assets = file
            .each(&["assets"])
            .iter()
            .map(|a| {
                Ok(Asset {
                    app: field(a, "app")?,
                    name: a.text(&["name"]).map(str::to_owned).unwrap_or_else(|| a.text(&["app"]).unwrap_or_default().to_owned()),
                    platform: field(a, "platform")?,
                    file: field(a, "file")?,
                    sha256: field(a, "sha256")?.to_ascii_lowercase(),
                    size: a.number(&["size"]).unwrap_or(0.0) as u64,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Self { channel, version: field(&file, "version")?, commit: field(&file, "commit")?, date: field(&file, "date")?, assets })
    }

    /// Said for the user, as [`Build::label`].
    pub fn label(&self) -> String {
        label(Some(self.channel), &self.version, &self.commit, &self.date)
    }

    /// This app's program for this platform, if the release has one.
    pub fn asset(&self, app: &str, platform: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.app == app && a.platform == platform)
    }

    /// Whether the user, following `chosen`, should have this release in
    /// place of `build`. A build from another channel is replaced by
    /// whatever is on the chosen one, so that changing channel takes effect;
    /// on the same channel, a stable release has to be a later version and
    /// a nightly a later night.
    pub fn is_newer_than(&self, build: &Build, chosen: Channel) -> bool {
        if self.channel != chosen || self.commit == build.commit {
            return false;
        }
        if build.channel != Some(chosen) {
            return true;
        }
        match chosen {
            Channel::Stable => version_key(&self.version) > version_key(build.version),
            // Written as RFC 3339 in UTC, the dates sort as text.
            Channel::Nightly => self.date.as_str() > build.date,
        }
    }
}

/// `1.2.3` as numbers to compare, ignoring anything after a `-` or `+`.
fn version_key(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches('v').split(['-', '+']).next().unwrap_or("").split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

/// This computer's kind, as releases name it: `linux-x86_64`,
/// `macos-aarch64`, `windows-x86_64`.
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Where a channel's releases are published, ending in `/`.
pub fn release_url(channel: Channel) -> String {
    if let Some(base) = std::env::var("NEO_UPDATE_URL").ok().filter(|b| !b.is_empty()) {
        return format!("{}/{}/", base.trim_end_matches('/'), channel.key());
    }
    // The app's own repository, which the build names; else Neo's.
    let repo = option_env!("NEO_REPOSITORY").unwrap_or(env!("CARGO_PKG_REPOSITORY")).trim_end_matches('/');
    match channel {
        // The newest release that is not a pre-release: nightlies are.
        Channel::Stable => format!("{repo}/releases/latest/download/"),
        Channel::Nightly => format!("{repo}/releases/download/nightly/"),
    }
}

/// Fetches `url` into `to` with `curl`, which every system Neo runs on has.
fn fetch(url: &str, to: &Path) -> Result<(), String> {
    let out = Command::new(crate::fs::tool("curl"))
        .args(["--location", "--fail", "--silent", "--show-error", "--connect-timeout", "15", "--max-time", "900", "--output"])
        .arg(to)
        .arg(url)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("curl could not be run: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let said = String::from_utf8_lossy(&out.stderr);
        Err(format!("could not fetch {url}: {}", said.trim().trim_start_matches("curl: ")))
    }
}

/// Where notes of what updating has done are kept.
fn state_dir() -> PathBuf {
    crate::config_dir().join("updates")
}

/// The newest release on `channel`.
pub fn latest(channel: Channel) -> Result<Release, String> {
    let to = std::env::temp_dir().join(format!("neo-{}-{}-{:?}.manifest.toml", channel.key(), std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
    let fetched = fetch(&format!("{}manifest.toml", release_url(channel)), &to);
    let text = std::fs::read_to_string(&to);
    let _ = std::fs::remove_file(&to);
    // GitHub says 404 until the channel has had a release.
    fetched.map_err(|e| if e.contains(" 404") { format!("there is no {} release yet", channel.key()) } else { e })?;
    let release = Release::parse(&text.map_err(|e| e.to_string())?)?;
    if release.channel != channel {
        return Err(format!("the {} channel's manifest is for {}", channel.key(), release.channel.key()));
    }
    Ok(release)
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Puts `release`'s program for `app` in place of the program at `exe`,
/// having checked that it is what the release says it is. The program
/// already running goes on running; the new one is run from the next
/// time the app opens.
pub fn install(release: &Release, app: &str, exe: &Path) -> Result<(), String> {
    let asset = release.asset(app, &platform()).ok_or_else(|| format!("this release has no {app} for {}", platform()))?;
    let dir = exe.parent().ok_or("the program is in no folder")?;
    let name = exe.file_name().ok_or("the program has no name")?.to_string_lossy().into_owned();
    // Beside the program, so that it is moved into place, never half copied.
    let download = dir.join(format!(".{name}.download"));
    let fresh = dir.join(format!(".{name}.new"));
    let result = (|| {
        fetch(&format!("{}{}", release_url(release.channel), asset.file), &download)?;
        let packed = std::fs::read(&download).map_err(|e| e.to_string())?;
        if asset.size != 0 && packed.len() as u64 != asset.size {
            return Err(format!("{} came to {} bytes, not the {} the release lists", asset.file, packed.len(), asset.size));
        }
        if sha256_hex(&packed) != asset.sha256 {
            return Err(format!("{} is not what the release lists: its SHA-256 differs", asset.file));
        }
        let mut program = Vec::new();
        flate2::read::GzDecoder::new(&packed[..]).read_to_end(&mut program).map_err(|e| format!("{} could not be unpacked: {e}", asset.file))?;
        std::fs::write(&fresh, &program).map_err(|e| format!("could not write {}: {e}", fresh.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        }
        // Windows will not have a running program written over, but will
        // have it moved aside.
        #[cfg(windows)]
        {
            let old = dir.join(format!("{name}.old"));
            let _ = std::fs::remove_file(&old);
            if exe.exists() {
                std::fs::rename(exe, &old).map_err(|e| format!("could not move {} aside: {e}", exe.display()))?;
            }
        }
        std::fs::rename(&fresh, exe).map_err(|e| format!("could not put the new {app} in place: {e}"))?;
        resign(exe);
        Ok(())
    })();
    let _ = std::fs::remove_file(&download);
    let _ = std::fs::remove_file(&fresh);
    result
}

/// On macOS an app's bundle is signed as a whole, and a new program in it
/// breaks that seal: it is signed again, as `cargo xtask install` signs it,
/// under the app's ID so that the permissions it was given stay with it.
fn resign(exe: &Path) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let Some(contents) = exe.parent().and_then(Path::parent).filter(|c| c.file_name().is_some_and(|n| n == "Contents")) else { return };
    let Some(bundle) = contents.parent() else { return };
    let plist = std::fs::read_to_string(contents.join("Info.plist")).unwrap_or_default();
    let Some(id) = plist.split("<key>CFBundleIdentifier</key>").nth(1).and_then(|s| s.split("<string>").nth(1)).and_then(|s| s.split("</string>").next()) else { return };
    let requirement = format!("=designated => identifier \"{id}\"");
    let _ = Command::new("codesign").args(["--force", "--deep", "--sign", "-", "--identifier", id, "-r", &requirement]).arg(bundle).output();
}

// ---------------------------------------------------------------------------
// The app's own updater, run in the background

/// Where updating stands, for showing in the app's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// This build does not update itself, and why.
    Off(&'static str),
    /// Not looked yet.
    Idle,
    Checking,
    /// Nothing newer on the channel.
    UpToDate,
    /// Something newer, not installed: installing is the user's to ask for,
    /// or happens the next time the app starts.
    Available(Release),
    Installing(Release),
    /// Installed, and used from the next time the app opens.
    Installed(Release),
    Failed(String),
}

impl Status {
    /// Said for the user, in a line.
    pub fn describe(&self, app: &str) -> String {
        match self {
            Status::Off(why) => (*why).to_owned(),
            Status::Idle => "Not checked yet.".into(),
            Status::Checking => "Checking for updates…".into(),
            Status::UpToDate => format!("Up to date: {}.", Build::current().label()),
            Status::Available(r) => format!("{} is available.", capitalised(&r.label())),
            Status::Installing(r) => format!("Installing {}…", r.label()),
            Status::Installed(r) => format!("{} is installed. Restart {app} to use it.", capitalised(&r.label())),
            Status::Failed(e) => format!("Could not update: {e}."),
        }
    }
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// How often a running app looks for something new.
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

struct Updater {
    status: Status,
    channel: Channel,
    /// When it last looked, and whether a look is under way.
    checked: Option<Instant>,
    busy: bool,
    /// The first look is the one at startup, which installs.
    started: bool,
}

static UPDATER: Mutex<Updater> = Mutex::new(Updater { status: Status::Idle, channel: Channel::Stable, checked: None, busy: false, started: false });

fn updater() -> std::sync::MutexGuard<'static, Updater> {
    UPDATER.lock().unwrap_or_else(|e| e.into_inner())
}

/// Why this program does not update itself, if it does not.
fn off() -> Option<&'static str> {
    if std::env::var("NEO_UPDATES").is_ok_and(|v| matches!(v.trim(), "off" | "0" | "false" | "no")) {
        return Some("Updates are turned off by NEO_UPDATES.");
    }
    if Build::current().channel.is_none() {
        return Some("This is a build of your own, which does not update itself. Install with cargo xtask install to follow a channel.");
    }
    None
}

/// Where updating stands.
pub fn status() -> Status {
    match off() {
        Some(why) => Status::Off(why),
        None => updater().status.clone(),
    }
}

/// What a running app does about updates, called about once a second by
/// [`Desktop::poll`](crate::Desktop::poll): looks when the app starts, when
/// its channel changes, and every [`CHECK_EVERY`] after. Returns true if
/// the status changed since the last call.
pub fn tick(app: &str, channel: Channel, auto: bool) -> bool {
    let mut u = updater();
    let before = u.status.clone();
    if off().is_some() {
        return false;
    }
    let first = !u.started;
    let due = first || u.channel != channel || u.checked.is_none_or(|t| t.elapsed() >= CHECK_EVERY);
    if due && !u.busy {
        if first {
            u.started = true;
            clean_up_after_windows();
        }
        u.channel = channel;
        u.busy = true;
        u.checked = Some(Instant::now());
        u.status = Status::Checking;
        let app = app.to_owned();
        // Installing is for when the app starts; later looks only say so.
        std::thread::spawn(move || run(&app, channel, auto && first, auto, false));
    }
    u.status != before
}

/// Looks now, as Check for Updates does.
pub fn check_now(app: &str, channel: Channel) {
    start(app, channel, false);
}

/// Installs what is available now, as the Install button does.
pub fn install_now(app: &str, channel: Channel) {
    start(app, channel, true);
}

fn start(app: &str, channel: Channel, install: bool) {
    let mut u = updater();
    if u.busy || off().is_some() {
        return;
    }
    u.started = true;
    u.channel = channel;
    u.busy = true;
    u.checked = Some(Instant::now());
    u.status = Status::Checking;
    let app = app.to_owned();
    std::thread::spawn(move || run(&app, channel, install, false, true));
}

fn set(status: Status) {
    updater().status = status;
}

/// Looks at the channel and does what is called for. `asked` is a look
/// the user asked for, which says what it found even if it said so before.
fn run(app: &str, channel: Channel, install_it: bool, auto: bool, asked: bool) {
    let outcome = std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| {
        // Not through a link: the program itself is replaced.
        let exe = exe.canonicalize().unwrap_or(exe);
        let here = Here { build: Build::current(), exe, state: state_dir() };
        here.run(app, channel, install_it, auto, asked, &set)
    });
    let mut u = updater();
    u.busy = false;
    u.status = outcome.unwrap_or_else(Status::Failed);
}

/// What an update is done to: the build running, where its program is,
/// and where notes of what was done are kept.
struct Here {
    build: Build,
    exe: PathBuf,
    state: PathBuf,
}

impl Here {
    /// `auto` says whether what is found is installed the next time the
    /// app starts, for saying so.
    fn run(&self, app: &str, channel: Channel, install_it: bool, auto: bool, asked: bool, progress: &dyn Fn(Status)) -> Result<Status, String> {
        let release = latest(channel)?;
        if !release.is_newer_than(&self.build, channel) {
            return Ok(Status::UpToDate);
        }
        if self.note(app, "installed").as_deref() == Some(release.commit.as_str()) {
            // Another window of this app, or an earlier run, put it in place.
            return Ok(Status::Installed(release));
        }
        let asset = release.asset(app, &platform()).ok_or_else(|| format!("the {} release has no {app} for {}", channel.key(), platform()))?;
        let name = asset.name.clone();
        if !install_it {
            if asked || self.note(app, "told").as_deref() != Some(release.commit.as_str()) {
                let when = if auto && !asked { format!("It is installed the next time {name} starts, or from {name}'s settings.") } else { format!("Install it from {name}'s settings.") };
                tell(&format!("An update to {name} is available"), &format!("{} is out on the {} channel. {when}", capitalised(&release.label()), channel.key()));
                self.set_note(app, "told", &release.commit);
            }
            return Ok(Status::Available(release));
        }
        let Some(_lock) = Lock::take(&self.state.join(format!("{app}.lock"))) else { return Ok(Status::Available(release)) };
        progress(Status::Installing(release.clone()));
        install(&release, app, &self.exe)?;
        self.set_note(app, "installed", &release.commit);
        tell(&format!("{name} was updated"), &format!("{} from the {} channel is installed, and is used from the next time {name} opens.", capitalised(&release.label()), channel.key()));
        Ok(Status::Installed(release))
    }

    /// A note kept between runs, such as which release the user was told of.
    fn note(&self, app: &str, what: &str) -> Option<String> {
        std::fs::read_to_string(self.state.join(format!("{app}.{what}"))).ok().map(|s| s.trim().to_owned())
    }

    fn set_note(&self, app: &str, what: &str, value: &str) {
        let _ = std::fs::create_dir_all(&self.state);
        let _ = std::fs::write(self.state.join(format!("{app}.{what}")), value);
    }
}

fn tell(title: &str, body: &str) {
    // With NeoShell not running, the app's settings still say so.
    let _ = Notification::new(title, body).send();
}

/// Keeps two copies of one app from installing at once.
struct Lock(PathBuf);

impl Lock {
    fn take(path: &Path) -> Option<Self> {
        let _ = path.parent().map(std::fs::create_dir_all);
        // One left by a copy that died in the middle is not waited on for ever.
        if crate::config::modified(path).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(30 * 60)) {
            let _ = std::fs::remove_file(path);
        }
        std::fs::OpenOptions::new().write(true).create_new(true).open(path).ok().map(|_| Self(path.to_owned()))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// On Windows the program an update replaced is left beside it, as it was
/// running: gone by the next start.
fn clean_up_after_windows() {
    if cfg!(windows)
        && let Ok(exe) = std::env::current_exe()
        && let Some(name) = exe.file_name()
    {
        let _ = std::fs::remove_file(exe.with_file_name(format!("{}.old", name.to_string_lossy())));
    }
}

/// Starts this app again, as the new program, and ends this one.
pub fn restart() -> ! {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).args(std::env::args_os().skip(1)).stdin(Stdio::null()).spawn();
    }
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const MANIFEST: &str = r#"
channel = "nightly"
version = "0.2.0"
commit = "1a2b3c4d5e6f"
date = "2026-12-16T03:12:00Z"

[[assets]]
app = "neo-files"
name = "Files"
platform = "linux-x86_64"
file = "neo-files-linux-x86_64.gz"
sha256 = "ABCDEF"
size = 12

[[assets]]
app = "neo-files"
platform = "macos-aarch64"
file = "neo-files-macos-aarch64.gz"
sha256 = "00"
"#;

    fn build(channel: Option<Channel>, version: &'static str, commit: &'static str, date: &'static str) -> Build {
        Build { channel, version, commit, date }
    }

    #[test]
    fn a_manifest_is_read() {
        let r = Release::parse(MANIFEST).unwrap();
        assert_eq!((r.channel, r.version.as_str(), r.assets.len()), (Channel::Nightly, "0.2.0", 2));
        let a = r.asset("neo-files", "linux-x86_64").unwrap();
        assert_eq!((a.name.as_str(), a.sha256.as_str(), a.size), ("Files", "abcdef", 12));
        assert_eq!(r.asset("neo-files", "macos-aarch64").unwrap().name, "neo-files", "the program's name stands in for a missing one");
        assert!(r.asset("neo-files", "windows-x86_64").is_none() && r.asset("neo-code", "linux-x86_64").is_none());
        assert_eq!(r.label(), "nightly of 2026-12-16 (1a2b3c4)");
        assert!(Release::parse("channel = \"weekly\"\nversion = \"1\"\ncommit = \"a\"\ndate = \"d\"").is_err());
        assert!(Release::parse("channel = \"stable\"").unwrap_err().contains("no version"));
        assert!(Release::parse("channel = = 1").is_err());
    }

    #[test]
    fn what_counts_as_newer() {
        let mut stable = Release::parse(MANIFEST).unwrap();
        stable.channel = Channel::Stable;
        let on = |c, v, d| build(Some(c), v, "0000", d);
        // Stable goes by version.
        assert!(stable.is_newer_than(&on(Channel::Stable, "0.1.9", ""), Channel::Stable));
        assert!(!stable.is_newer_than(&on(Channel::Stable, "0.2.0", ""), Channel::Stable));
        assert!(!stable.is_newer_than(&on(Channel::Stable, "0.10.0", ""), Channel::Stable));
        // Nightly goes by the night.
        let nightly = Release::parse(MANIFEST).unwrap();
        assert!(nightly.is_newer_than(&on(Channel::Nightly, "0.2.0", "2026-12-15T03:00:00Z"), Channel::Nightly));
        assert!(!nightly.is_newer_than(&on(Channel::Nightly, "0.2.0", "2026-12-17T03:00:00Z"), Channel::Nightly));
        // The very build it is, never.
        assert!(!nightly.is_newer_than(&build(Some(Channel::Nightly), "0.2.0", "1a2b3c4d5e6f", "2020"), Channel::Nightly));
        // Changing channel takes whatever is on the new one, older or not.
        assert!(stable.is_newer_than(&on(Channel::Nightly, "0.3.0", "2027"), Channel::Stable));
        assert!(nightly.is_newer_than(&on(Channel::Stable, "0.9.0", "2027"), Channel::Nightly));
        // A release from a channel other than the one followed, never.
        assert!(!nightly.is_newer_than(&on(Channel::Stable, "0.1.0", ""), Channel::Stable));
        assert_eq!((version_key("v1.2.3-rc.1"), version_key("1.10")), (vec![1, 2, 3], vec![1, 10]));
    }

    #[test]
    fn channels_are_written_and_read() {
        for c in Channel::ALL {
            assert_eq!(Channel::parse(c.key()), Some(c));
        }
        assert_eq!((Channel::parse(" Nightly "), Channel::parse("beta"), Channel::default()), (Some(Channel::Nightly), None, Channel::Stable));
        assert_eq!(label(Some(Channel::Stable), "0.3.1", "abc", "2026"), "0.3.1");
    }

    /// Publishes a release of one app, `neo-demo`, in `dir/nightly`, as
    /// the release workflow does.
    fn publish(dir: &Path, commit: &str, date: &str, program: &[u8]) -> Release {
        let releases = dir.join("nightly");
        std::fs::create_dir_all(&releases).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(program).unwrap();
        let packed = gz.finish().unwrap();
        let file = format!("neo-demo-{}.gz", platform());
        std::fs::write(releases.join(&file), &packed).unwrap();
        let manifest = format!(
            "channel = \"nightly\"\nversion = \"0.2.0\"\ncommit = \"{commit}\"\ndate = \"{date}\"\n\n[[assets]]\napp = \"neo-demo\"\nname = \"Demo\"\nplatform = \"{}\"\nfile = \"{file}\"\nsha256 = \"{}\"\nsize = {}\n",
            platform(),
            sha256_hex(&packed),
            packed.len()
        );
        std::fs::write(releases.join("manifest.toml"), &manifest).unwrap();
        Release::parse(&manifest).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn an_app_is_told_of_updates_and_installs_them_checked() {
        let dir = std::env::temp_dir().join(format!("neo-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let release = publish(&dir.join("releases"), "abc", "2026-12-16T03:12:00Z", b"#!/bin/sh\necho new\n");
        // SAFETY: the only test here that reads or sets the variable.
        unsafe { std::env::set_var("NEO_UPDATE_URL", format!("file://{}", dir.join("releases").display())) };
        let exe = dir.join("bin").join("neo-demo");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"old").unwrap();
        let here = Here { build: build(Some(Channel::Nightly), "0.2.0", "old", "2026-12-15T03:00:00Z"), exe: exe.clone(), state: dir.join("state") };
        let steps = std::cell::RefCell::new(vec![]);
        let progress = |s: Status| steps.borrow_mut().push(s);

        // Looked at while running: told, once, and nothing is changed.
        assert_eq!(here.run("neo-demo", Channel::Nightly, false, true, false, &progress), Ok(Status::Available(release.clone())));
        assert_eq!(here.note("neo-demo", "told").as_deref(), Some("abc"));
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        // On stable, there is nothing there: a channel with no release is a failure, said.
        assert!(here.run("neo-demo", Channel::Stable, false, true, false, &progress).unwrap_err().contains("could not fetch"));

        // At startup it is installed, and noted, so another window does not do it again.
        assert_eq!(here.run("neo-demo", Channel::Nightly, true, true, false, &progress), Ok(Status::Installed(release.clone())));
        assert_eq!(std::fs::read(&exe).unwrap(), b"#!/bin/sh\necho new\n");
        assert_eq!(steps.borrow().as_slice(), [Status::Installing(release.clone())]);
        assert_eq!(std::fs::read_dir(exe.parent().unwrap()).unwrap().count(), 1, "nothing is left beside it");
        assert!(!dir.join("state/neo-demo.lock").exists());
        std::fs::write(&exe, b"old").unwrap();
        assert_eq!(here.run("neo-demo", Channel::Nightly, true, true, false, &progress), Ok(Status::Installed(release.clone())));
        assert_eq!(std::fs::read(&exe).unwrap(), b"old", "already installed");

        // The build that is running is that release: up to date.
        let current = Here { build: build(Some(Channel::Nightly), "0.2.0", "abc", "2026-12-16T03:12:00Z"), ..here };
        assert_eq!(current.run("neo-demo", Channel::Nightly, true, true, false, &progress), Ok(Status::UpToDate));

        // One that is not what the release lists is not put in place.
        let mut tampered = release.clone();
        tampered.assets[0].sha256 = "00".repeat(32);
        assert!(install(&tampered, "neo-demo", &exe).unwrap_err().contains("SHA-256"));
        assert!(install(&release, "neo-other", &exe).unwrap_err().contains("no neo-other"));
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        unsafe { std::env::remove_var("NEO_UPDATE_URL") };
        std::fs::remove_dir_all(dir).unwrap();
    }
}
