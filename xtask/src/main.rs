//! Project tasks.
//!
//!     cargo xtask install      # build the apps and add them to this computer's app launcher
//!     cargo xtask install --from nightly   # or install them from a release instead
//!     cargo xtask uninstall    # remove them again
//!     cargo xtask icons        # redraw dist/icons
//!     cargo xtask package --channel nightly --out DIR    # build and pack the apps for a release
//!     cargo xtask manifest --channel nightly --out DIR   # list every platform's packs in DIR's manifest.toml
//!
//! An installed app updates itself from the channel it was built for:
//! `install` builds for stable unless told `--channel nightly`, or
//! `--channel none` for a build that leaves itself alone. See
//! `neo_desktop::update`.
//!
//! Where things go:
//!
//! - macOS: `~/Applications/Files.app` and so on, which Launchpad,
//!   Spotlight and the Dock pick up.
//! - Linux: binaries in `~/.local/bin`, menu entries in
//!   `~/.local/share/applications` and icons in `~/.local/share/icons`.
//!   Set `PREFIX` to install elsewhere, such as `/usr/local`.
//! - Windows: `%LOCALAPPDATA%\Programs\Neo`, with shortcuts in the
//!   Start menu's Neo folder.

mod deps;
mod apps;
mod icons;
mod platform;
mod release;

use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::OnceLock;

use apps::APPS;
use neo_desktop::update::Channel;

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in the workspace").to_path_buf()
}

pub fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("target"))
}

/// Where the programs to install are, when not the ones built here.
static PROGRAMS: OnceLock<PathBuf> = OnceLock::new();

/// Path of a release binary, with `.exe` on Windows.
pub fn built(bin: &str) -> PathBuf {
    PROGRAMS.get().cloned().unwrap_or_else(|| target_dir().join("release")).join(format!("{bin}{}", std::env::consts::EXE_SUFFIX))
}

/// Builds every app, stamped with the channel it is to update from, if any.
fn build(stamp: Option<&release::Stamp>) -> Result<(), String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.arg("build").arg("--release").current_dir(root());
    for app in APPS {
        cmd.args(["-p", app.bin]);
    }
    match stamp {
        Some(stamp) => {
            println!("building for the {} channel", stamp.channel.key());
            stamp.apply(&mut cmd);
        }
        // A build of one's own: nothing left over from the environment says otherwise.
        None => {
            cmd.env_remove("NEO_CHANNEL");
        }
    }
    let status = cmd.status().map_err(|e| format!("could not run cargo: {e}"))?;
    if status.success() { Ok(()) } else { Err("the build failed".into()) }
}

fn usage() -> ExitCode {
    eprintln!("usage: cargo xtask <install [--no-build] [--no-deps] [--channel stable|nightly|none] [--from stable|nightly] | deps [--install] | uninstall | icons | package --channel C --out DIR [--no-build] | manifest --channel C --out DIR>");
    ExitCode::from(2)
}

/// The value after `--name`, if it is there.
fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

/// The channel named after `--name`: `Ok(None)` for `none`.
fn channel_option(args: &[String], name: &str, default: Option<Channel>) -> Result<Option<Channel>, String> {
    match option(args, name) {
        None => Ok(default),
        Some("none") => Ok(None),
        Some(c) => Channel::parse(c).map(Some).ok_or_else(|| format!("{name} is stable, nightly or none, not {c}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("install") => {
            let skip_build = args.iter().any(|a| a == "--no-build");
            // What Neo needs from outside itself comes first, unless told
            // not to: an install without it is an install that half works.
            let deps = if args.iter().any(|a| a == "--no-deps") { deps::ensure(false) } else { deps::ensure(true) };
            let programs = match channel_option(&args, "--from", None) {
                // From a release: nothing is built here.
                Ok(Some(channel)) => deps.and_then(|()| release::fetch(channel)).map(|dir| {
                    let _ = PROGRAMS.set(dir);
                }),
                Ok(None) if skip_build => deps,
                Ok(None) => deps.and_then(|()| channel_option(&args, "--channel", Some(Channel::Stable))).and_then(|c| build(c.map(release::Stamp::new).as_ref())),
                Err(e) => Err(e),
            };
            programs.and_then(|()| platform::install())
        }
        Some("package") => (|| {
            let channel = channel_option(&args, "--channel", None)?.ok_or("package needs --channel stable or nightly")?;
            let out = PathBuf::from(option(&args, "--out").ok_or("package needs --out DIR")?);
            if !args.iter().any(|a| a == "--no-build") {
                build(Some(&release::Stamp::new(channel)))?;
            }
            release::package(&out)
        })(),
        Some("manifest") => (|| {
            let channel = channel_option(&args, "--channel", None)?.ok_or("manifest needs --channel stable or nightly")?;
            let out = PathBuf::from(option(&args, "--out").ok_or("manifest needs --out DIR")?);
            release::manifest(&out, &release::Stamp::new(channel))
        })(),
        Some("deps") => deps::ensure(args.iter().any(|a| a == "--install")),
        Some("uninstall") => platform::uninstall(),
        Some("icons") => icons::render_all(&root().join("dist/icons")),
        _ => return usage(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::FAILURE
        }
    }
}
