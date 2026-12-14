//! How the computer is: its connection, its sound and its battery, as
//! Linux tells them. Nothing here is asked from the window's thread.

use std::path::Path;
use std::process::Stdio;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Wired,
    Wireless,
}

/// The connection in use.
#[derive(Clone, Debug, PartialEq)]
pub struct Net {
    pub link: Link,
    /// What the system calls it: the Wi-Fi network's name, say.
    pub name: Option<String>,
    /// How strong the Wi-Fi is, from 0 to 1.
    pub signal: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub level: f32,
    pub muted: bool,
}

/// All of it, as last looked at. `None` is what is not there, or will not say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub net: Option<Net>,
    pub battery: Option<Battery>,
    pub volume: Option<Volume>,
}

fn word(path: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|t| t.trim().to_owned())
}

/// The connection in use, from `/sys/class/net` and `/proc/net/wireless`:
/// a wired one before Wi-Fi, as the system itself prefers. Only real
/// hardware counts, not the bridges and tunnels programs make. Given with
/// the device's name.
pub fn net(devices: &Path, wireless: &str) -> Option<(String, Net)> {
    let mut found: Vec<(String, Net)> = std::fs::read_dir(devices)
        .ok()?
        .flatten()
        .filter(|d| d.path().join("device").exists() && word(d.path().join("operstate")).as_deref() == Some("up"))
        .map(|d| {
            let device = d.file_name().to_string_lossy().into_owned();
            let link = if d.path().join("wireless").exists() { Link::Wireless } else { Link::Wired };
            let signal = (link == Link::Wireless).then(|| strength(wireless, &device)).flatten();
            (device, Net { link, name: None, signal })
        })
        .collect();
    found.sort_by_key(|(device, n)| (n.link == Link::Wireless, device.clone()));
    found.into_iter().next()
}

/// Reads a device's line of `/proc/net/wireless`:
/// ` wlan0: 0000   56.  -54.  -256        0 ...`, the link out of 70.
fn strength(wireless: &str, device: &str) -> Option<f32> {
    let line = wireless.lines().find_map(|l| l.trim().strip_prefix(device)?.strip_prefix(':'))?;
    let link: f32 = line.split_whitespace().nth(1)?.trim_end_matches('.').parse().ok()?;
    Some((link / 70.0).clamp(0.0, 1.0))
}

/// The name of the connection on `device`, from
/// `nmcli -t -f DEVICE,NAME connection show --active`.
pub fn connection_name(said: &str, device: &str) -> Option<String> {
    let name = said.lines().find_map(|l| l.strip_prefix(device)?.strip_prefix(':'))?;
    // nmcli puts a backslash before a colon or a backslash in a name.
    let (mut out, mut chars) = (String::new(), name.chars());
    while let Some(c) = chars.next() {
        out.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    (!out.is_empty()).then_some(out)
}

/// The battery, from `/sys/class/power_supply`: the computer's own, not a
/// mouse's or a headset's. With two, their charge is taken together.
pub fn battery(supplies: &Path) -> Option<Battery> {
    let mut all = vec![];
    for s in std::fs::read_dir(supplies).ok()?.flatten() {
        let at = |name: &str| word(s.path().join(name));
        if at("type").as_deref() != Some("Battery") || at("scope").as_deref() == Some("Device") {
            continue;
        }
        if let Some(percent) = at("capacity").and_then(|c| c.parse::<u32>().ok()) {
            all.push((percent.min(100), at("status").as_deref() == Some("Charging")));
        }
    }
    let count = u32::try_from(all.len()).ok().filter(|n| *n > 0)?;
    Some(Battery { percent: (all.iter().map(|(p, _)| p).sum::<u32>() / count) as u8, charging: all.iter().any(|(_, c)| *c) })
}

/// Reads `wpctl get-volume @DEFAULT_AUDIO_SINK@`: `Volume: 0.40 [MUTED]`.
pub fn volume(said: &str) -> Option<Volume> {
    let rest = said.trim().strip_prefix("Volume:")?;
    Some(Volume { level: rest.split_whitespace().next()?.parse::<f32>().ok()?.clamp(0.0, 1.0), muted: rest.contains("[MUTED]") })
}

/// What a program says, or `None` if it is not there or it failed.
fn ask(program: &str, args: &[&str]) -> Option<String> {
    let out = neo_desktop::command(program).args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Looks at all of it. `named` is the last connection whose name was asked
/// for: it is asked again only when that has changed.
pub fn read(named: &mut Option<(String, Option<String>)>) -> Reading {
    let net = net(Path::new("/sys/class/net"), &std::fs::read_to_string("/proc/net/wireless").unwrap_or_default()).map(|(device, mut net)| {
        if named.as_ref().is_none_or(|(d, name)| *d != device || name.is_none()) {
            let name = ask("nmcli", &["-t", "-f", "DEVICE,NAME", "connection", "show", "--active"]).and_then(|t| connection_name(&t, &device));
            *named = Some((device, name));
        }
        net.name = named.as_ref().and_then(|(_, name)| name.clone());
        net
    });
    if net.is_none() {
        *named = None;
    }
    Reading { net, battery: battery(Path::new("/sys/class/power_supply")), volume: read_volume() }
}

pub fn read_volume() -> Option<Volume> {
    ask("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]).and_then(|t| volume(&t))
}

pub fn set_volume(v: Volume) -> bool {
    let level = format!("{:.2}", v.level.clamp(0.0, 1.0));
    ask("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &level]).is_some() && ask("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", if v.muted { "1" } else { "0" }]).is_some()
}

/// Has the system restart or shut down, and says why if it will not.
pub fn leave(verb: &str) -> Result<(), String> {
    let out = neo_desktop::command("systemctl").arg(verb).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("systemctl did not say why").to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("neo-bar-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        root
    }

    const WIRELESS: &str = "Inter-| sta-|   Quality        |\n face | tus | link level noise |\n wlan0: 0000   35.  -54.  -256        0      0\n";

    #[test]
    fn the_connection_is_real_hardware_and_wired_first() {
        let root = tree("net", &[("docker0/operstate", "up\n"), ("wlan0/operstate", "up\n"), ("wlan0/device/x", ""), ("wlan0/wireless/x", ""), ("eth0/operstate", "down\n"), ("eth0/device/x", "")]);
        let (device, net_now) = net(&root, WIRELESS).unwrap();
        assert_eq!((device.as_str(), net_now), ("wlan0", Net { link: Link::Wireless, name: None, signal: Some(0.5) }));
        std::fs::write(root.join("eth0/operstate"), "up\n").unwrap();
        assert_eq!(net(&root, WIRELESS).unwrap().1.link, Link::Wired);
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(connection_name("lo:lo\nwlan0:Caf\u{e9} \\: up\n", "wlan0").as_deref(), Some("Caf\u{e9} : up"));
        assert_eq!(connection_name("wlan01:Other\n", "wlan0"), None);
    }

    #[test]
    fn the_battery_is_the_computers_own() {
        let root = tree("power", &[("AC/type", "Mains\n"), ("mouse/type", "Battery\n"), ("mouse/scope", "Device\n"), ("mouse/capacity", "5\n")]);
        assert_eq!(battery(&root), None, "a desktop has none, whatever its mouse has");
        for (name, percent, status) in [("BAT0", "80\n", "Charging\n"), ("BAT1", "60\n", "Unknown\n")] {
            std::fs::create_dir_all(root.join(name)).unwrap();
            std::fs::write(root.join(name).join("type"), "Battery\n").unwrap();
            std::fs::write(root.join(name).join("capacity"), percent).unwrap();
            std::fs::write(root.join(name).join("status"), status).unwrap();
        }
        assert_eq!(battery(&root), Some(Battery { percent: 70, charging: true }));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_volume_is_read() {
        assert_eq!(volume("Volume: 0.40 [MUTED]\n"), Some(Volume { level: 0.4, muted: true }));
        assert_eq!(volume("Volume: 1.30\n"), Some(Volume { level: 1.0, muted: false }));
        assert_eq!(volume("Could not connect"), None);
    }
}
