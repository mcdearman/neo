//! Releases: building the apps for a channel, packing them for a release,
//! and installing them from one.
//!
//! ```sh
//! cargo xtask package --channel nightly --out dist/release
//! cargo xtask manifest --channel nightly --out dist/release
//! cargo xtask install --from stable
//! ```
//!
//! A release is published on GitHub (see `.github/workflows/release.yml`)
//! with each app's program, gzipped, for each platform, and a
//! `manifest.toml` that lists them with their SHA-256. `package` builds
//! and packs this computer's programs, and writes what it packed to
//! `assets-<platform>.toml`; `manifest` puts those lists from every
//! platform together under what the release is. The apps read the manifest
//! to update themselves: see `neo_desktop::update`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use neo_desktop::update::{self, Channel};

use crate::apps;

/// What a build is stamped with, so that it knows what it is when it
/// comes to update itself.
pub struct Stamp {
    pub channel: Channel,
    pub commit: String,
    pub date: String,
}

impl Stamp {
    /// For `channel`, from this checkout, now: or from `NEO_COMMIT` and
    /// `NEO_BUILD_DATE`, so that every platform's build of one release
    /// says the same.
    pub fn new(channel: Channel) -> Self {
        let commit = std::env::var("NEO_COMMIT").ok().filter(|c| !c.is_empty()).or_else(head).unwrap_or_default();
        let date = std::env::var("NEO_BUILD_DATE").ok().filter(|d| !d.is_empty()).unwrap_or_else(now);
        Self { channel, commit, date }
    }

    /// Sets the variables `neo_desktop::update` reads when it is compiled.
    pub fn apply(&self, cmd: &mut Command) {
        cmd.env("NEO_CHANNEL", self.channel.key()).env("NEO_COMMIT", &self.commit).env("NEO_BUILD_DATE", &self.date).env("NEO_REPOSITORY", crate::project().repository);
    }
}

/// The commit checked out, in full.
fn head() -> Option<String> {
    let out = Command::new("git").args(["rev-parse", "HEAD"]).current_dir(crate::root()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Now, as `2026-12-16T03:12:00Z`.
pub fn now() -> String {
    rfc3339(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

fn rfc3339(secs: u64) -> String {
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Howard Hinnant's days-to-civil.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Packs this computer's builds of every app into `out`, one gzipped
/// program each, and lists them in `assets-<platform>.toml`.
pub fn package(out: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let platform = update::platform();
    let mut list = String::new();
    for app in apps() {
        let program = std::fs::read(crate::built(app.bin)).map_err(|e| format!("{}: {e}", crate::built(app.bin).display()))?;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(&program).map_err(|e| e.to_string())?;
        let packed = gz.finish().map_err(|e| e.to_string())?;
        let file = format!("{}-{platform}.gz", app.bin);
        std::fs::write(out.join(&file), &packed).map_err(|e| format!("{file}: {e}"))?;
        list.push_str(&format!(
            "[[assets]]\napp = {}\nname = {}\nplatform = {}\nfile = {}\nsha256 = {}\nsize = {}\n\n",
            quote(app.bin),
            quote(app.name),
            quote(&platform),
            quote(&file),
            quote(&sha256_hex(&packed)),
            packed.len()
        ));
        println!("packed {file} ({:.1} MB)", packed.len() as f64 / 1e6);
    }
    let listed = out.join(format!("assets-{platform}.toml"));
    std::fs::write(&listed, list).map_err(|e| format!("{}: {e}", listed.display()))?;
    println!("listed them in {}", listed.display());
    Ok(())
}

/// Writes `manifest.toml` in `dir`: what the release is, and every
/// platform's `assets-*.toml` in it.
pub fn manifest(dir: &Path, stamp: &Stamp) -> Result<(), String> {
    let mut lists: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("assets-") && n.ends_with(".toml")))
        .collect();
    if lists.is_empty() {
        return Err(format!("there are no assets-*.toml in {} to put in the manifest", dir.display()));
    }
    lists.sort();
    let mut text = format!(
        "# Neo {} release. The apps read this to update themselves.\nchannel = {}\nversion = {}\ncommit = {}\ndate = {}\n\n",
        stamp.channel.key(),
        quote(stamp.channel.key()),
        quote(env!("CARGO_PKG_VERSION")),
        quote(&stamp.commit),
        quote(&stamp.date)
    );
    for list in &lists {
        text.push_str(&std::fs::read_to_string(list).map_err(|e| format!("{}: {e}", list.display()))?);
    }
    // What the apps will read, read back first.
    let release = update::Release::parse(&text)?;
    let path = dir.join("manifest.toml");
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    let platforms: std::collections::BTreeSet<&str> = release.assets.iter().map(|a| a.platform.as_str()).collect();
    println!("wrote {}: {} for {}", path.display(), release.label(), platforms.into_iter().collect::<Vec<_>>().join(", "));
    Ok(())
}

/// Fetches the newest release on `channel` into a folder of programs,
/// ready to install from, and says where.
pub fn fetch(channel: Channel) -> Result<PathBuf, String> {
    let release = update::latest(channel)?;
    println!("fetching {} from the {} channel", release.label(), channel.key());
    let dir = crate::target_dir().join("neo-release").join(channel.key());
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for app in apps() {
        let program = dir.join(format!("{}{}", app.bin, std::env::consts::EXE_SUFFIX));
        update::install(&release, app.bin, &program)?;
        println!("fetched {}", app.name);
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_as_rfc3339() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339(1_797_390_720), "2026-12-16T03:12:00Z");
    }
}
