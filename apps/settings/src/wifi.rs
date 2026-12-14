//! Wi-Fi: whether it is on, the networks in range, and joining one.
//!
//! Windows is asked through its WLAN interface and Linux through
//! `nmcli`. macOS is asked through `networksetup`, which lists the
//! networks it remembers but not those in range.

/// What it takes to join a network.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Security {
    #[default]
    Open,
    /// Open to anyone, with what each one sends still kept from the others.
    Enhanced,
    Wpa,
    Wpa2,
    Wpa3,
    /// An account, as at a workplace or a university.
    Enterprise,
    /// Something old or unknown, such as WEP.
    Other,
}

impl Security {
    pub fn needs_password(self) -> bool {
        matches!(self, Security::Wpa | Security::Wpa2 | Security::Wpa3)
    }

    /// Whether it can be joined from here for the first time.
    pub fn joinable(self) -> bool {
        !matches!(self, Security::Enterprise | Security::Other)
    }

    pub fn words(self) -> &'static str {
        match self {
            Security::Open | Security::Enhanced => "Open",
            Security::Wpa | Security::Wpa2 | Security::Wpa3 => "Password",
            Security::Enterprise => "Asks for an account",
            Security::Other => "Old kind of security",
        }
    }
}

fn is_key(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether `password` is of a length this kind of network can have.
pub fn long_enough(security: Security, password: &str) -> bool {
    match security {
        Security::Wpa | Security::Wpa2 => (8..=63).contains(&password.len()) || is_key(password),
        Security::Wpa3 => !password.is_empty(),
        Security::Open | Security::Enhanced => true,
        Security::Enterprise | Security::Other => false,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Network {
    pub name: String,
    /// How strong, out of 100, where it is in range and the system says.
    pub signal: Option<u8>,
    pub security: Security,
    pub connected: bool,
    /// The name the system remembers it under, if it does.
    pub profile: Option<String>,
}

/// How strong a signal is, from 0 (weak) to 3.
fn bars(signal: u8) -> u8 {
    match signal {
        75.. => 3,
        50.. => 2,
        25.. => 1,
        _ => 0,
    }
}

pub fn strength(signal: u8) -> &'static str {
    ["Weak signal", "Fair signal", "Good signal", "Strong signal"][usize::from(bars(signal))]
}

/// What the list of networks is a list of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Listing {
    #[default]
    InRange,
    /// Only those remembered: the system tells apps no more.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Remembered,
    /// None, until apps are let know where the computer is: the networks
    /// around it would tell.
    #[cfg_attr(not(windows), allow(dead_code))]
    NeedsLocation,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wifi {
    /// Whether this computer has a Wi-Fi adapter at all.
    pub adapter: bool,
    pub on: Option<bool>,
    pub listing: Listing,
    pub networks: Vec<Network>,
}

/// Whether one can leave a network and stay with Wi-Fi on.
pub const CAN_LEAVE: bool = !cfg!(target_os = "macos");

/// One entry for each name, with the one joined first, then those
/// remembered, then by how strong they are. A network heard from more
/// than one place is listed by the system more than once.
pub fn tidy(found: Vec<Network>) -> Vec<Network> {
    let mut out: Vec<Network> = vec![];
    for n in found {
        // One that hides its name cannot be chosen by it.
        if n.name.is_empty() {
            continue;
        }
        match out.iter_mut().find(|o| o.name == n.name) {
            Some(o) => {
                o.signal = o.signal.max(n.signal);
                o.connected |= n.connected;
                o.profile = o.profile.take().or(n.profile);
            }
            None => out.push(n),
        }
    }
    // By bars rather than the number, so that the list does not reorder at every look.
    out.sort_by_cached_key(|n| (!n.connected, n.profile.is_none(), std::cmp::Reverse(n.signal.map(bars)), n.name.to_lowercase()));
    out
}

/// What Windows is told of a network to remember it by.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn profile_xml(name: &str, security: Security, password: &str) -> Option<String> {
    let escape = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;");
    let (authentication, encryption) = match security {
        Security::Open => ("open", "none"),
        Security::Enhanced => ("OWE", "AES"),
        Security::Wpa => ("WPAPSK", "TKIP"),
        Security::Wpa2 => ("WPA2PSK", "AES"),
        Security::Wpa3 => ("WPA3SAE", "AES"),
        Security::Enterprise | Security::Other => return None,
    };
    let key = if security.needs_password() {
        let kind = if security != Security::Wpa3 && is_key(password) { "networkKey" } else { "passPhrase" };
        format!("<sharedKey><keyType>{kind}</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", escape(password))
    } else {
        String::new()
    };
    let hex: String = name.bytes().map(|b| format!("{b:02X}")).collect();
    let name = escape(name);
    Some(format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID><hex>{hex}</hex><name>{name}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{authentication}</authentication><encryption>{encryption}</encryption><useOneX>false</useOneX></authEncryption>{key}</security></MSM></WLANProfile>"
    ))
}

/// The fields of a line of `nmcli -t`, which puts a backslash before a
/// colon that is part of one.
#[cfg_attr(windows, allow(dead_code))]
fn fields(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.last_mut().into_iter().for_each(|f| f.extend(chars.next())),
            ':' => out.push(String::new()),
            c => out.last_mut().into_iter().for_each(|f| f.push(c)),
        }
    }
    out
}

/// Reads `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY device wifi list`,
/// with the names of the connections NetworkManager keeps.
#[cfg_attr(windows, allow(dead_code))]
pub fn parse_nmcli(list: &str, kept: &[String]) -> Vec<Network> {
    list.lines()
        .filter_map(|line| {
            let [used, name, signal, security] = <[String; 4]>::try_from(fields(line)).ok()?;
            let has = |what: &str| security.contains(what);
            let security = if has("802.1X") {
                Security::Enterprise
            } else if has("WPA2") {
                Security::Wpa2
            } else if has("WPA3") {
                Security::Wpa3
            } else if has("WPA") {
                Security::Wpa
            } else if has("OWE") {
                Security::Enhanced
            } else if matches!(security.trim(), "" | "--") {
                Security::Open
            } else {
                Security::Other
            };
            Some(Network { signal: signal.parse().ok(), security, connected: used == "*", profile: kept.contains(&name).then(|| name.clone()), name })
        })
        .collect()
}

/// The names of the Wi-Fi connections in `nmcli -t -f NAME,TYPE connection show`.
#[cfg_attr(windows, allow(dead_code))]
pub fn parse_kept(list: &str) -> Vec<String> {
    list.lines().filter_map(|line| <[String; 2]>::try_from(fields(line)).ok()).filter(|[_, kind]| kind == "802-11-wireless").map(|[name, _]| name).collect()
}

/// The networks a Mac remembers, from `networksetup
/// -listpreferredwirelessnetworks`, and the one it is on, from
/// `-getairportnetwork`.
#[cfg_attr(windows, allow(dead_code))]
pub fn parse_preferred(list: &str, current: &str) -> Vec<Network> {
    let current = current.trim().split_once("Network: ").map(|(_, name)| name);
    list.lines()
        .filter(|l| l.starts_with(['\t', ' ']))
        .map(str::trim)
        .map(|name| Network { name: name.to_owned(), signal: None, security: Security::Wpa2, connected: current == Some(name), profile: Some(name.to_owned()) })
        .collect()
}

/// Reads `networksetup -getairportpower <device>`: `Wi-Fi Power (en0): On`.
#[cfg_attr(windows, allow(dead_code))]
pub fn parse_power(text: &str) -> Option<bool> {
    match text.trim().rsplit_once(": ")? {
        (_, "On") => Some(true),
        (_, "Off") => Some(false),
        _ => None,
    }
}

#[cfg(not(windows))]
fn run(program: &str, args: &[&str]) -> Option<String> {
    crate::network::run(program, args)
}

#[cfg(not(windows))]
const NETWORKSETUP: &str = "/usr/sbin/networksetup";

/// The device Linux or a Mac has Wi-Fi on.
#[cfg(not(windows))]
fn device() -> Option<String> {
    if cfg!(target_os = "macos") {
        crate::network::wifi_port(&run(NETWORKSETUP, &["-listallhardwareports"])?)
    } else {
        run("nmcli", &["-t", "-f", "DEVICE,TYPE", "device"])?.lines().find_map(|l| l.strip_suffix(":wifi").map(str::to_owned))
    }
}

/// Asks the system about Wi-Fi. It can take some seconds: to be called
/// off the main thread.
pub fn read() -> Wifi {
    #[cfg(windows)]
    return windows_system::read();
    #[cfg(not(windows))]
    {
        let Some(device) = device() else { return Wifi::default() };
        if cfg!(target_os = "macos") {
            let ask = |flag: &str| run(NETWORKSETUP, &[flag, &device]).unwrap_or_default();
            let networks = tidy(parse_preferred(&ask("-listpreferredwirelessnetworks"), &ask("-getairportnetwork")));
            return Wifi { adapter: true, on: parse_power(&ask("-getairportpower")), listing: Listing::Remembered, networks };
        }
        let on = run("nmcli", &["radio", "wifi"]).map(|t| t.trim() == "enabled");
        let kept = parse_kept(&run("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"]).unwrap_or_default());
        let list = run("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list"]).unwrap_or_default();
        Wifi { adapter: true, on, listing: Listing::InRange, networks: tidy(parse_nmcli(&list, &kept)) }
    }
}

/// Turns Wi-Fi on or off.
pub fn set_power(on: bool) -> bool {
    #[cfg(windows)]
    return crate::radio::set(crate::radio::RadioKind::WiFi, on);
    #[cfg(not(windows))]
    {
        let to = if on { "on" } else { "off" };
        if cfg!(target_os = "macos") { device().and_then(|d| run(NETWORKSETUP, &["-setairportpower", &d, to])).is_some() } else { run("nmcli", &["radio", "wifi", to]).is_some() }
    }
}

/// Joins a network, with its password if it has not been joined before.
/// It waits to see whether that worked: to be called off the main thread.
pub fn join(network: &Network, password: &str) -> Result<(), String> {
    let failed = || if password.is_empty() { format!("Could not join {}.", network.name) } else { format!("Could not join {}. Check the password.", network.name) };
    #[cfg(windows)]
    return windows_system::join(network, password).ok_or_else(failed);
    #[cfg(not(windows))]
    {
        let done = if cfg!(target_os = "macos") {
            // It says nothing when it works, and succeeds even when it does not.
            let mut args = vec!["-setairportnetwork"];
            let device = device().ok_or_else(failed)?;
            args.extend([device.as_str(), network.name.as_str()]);
            if !password.is_empty() {
                args.push(password);
            }
            run(NETWORKSETUP, &args).is_some_and(|said| said.trim().is_empty())
        } else if let Some(profile) = &network.profile {
            run("nmcli", &["connection", "up", "id", profile]).is_some()
        } else {
            let done = nmcli_join(&network.name, password);
            if !done {
                // It keeps what it was given even when that did not work.
                run("nmcli", &["connection", "delete", "id", &network.name]);
            }
            done
        };
        if done { Ok(()) } else { Err(failed()) }
    }
}

/// Joins a network for the first time. The password goes in on the
/// input, as what is on the command line others can read.
#[cfg(not(windows))]
fn nmcli_join(name: &str, password: &str) -> bool {
    use std::io::Write;
    use std::process::Stdio;
    let mut command = neo_desktop::command("nmcli");
    if !password.is_empty() {
        command.arg("--ask");
    }
    let Ok(mut child) = command.args(["--wait", "30", "device", "wifi", "connect", name]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    if let Some(mut input) = child.stdin.take() {
        let _ = writeln!(input, "{password}");
    }
    child.wait().is_ok_and(|status| status.success())
}

/// Leaves the network joined.
pub fn leave() -> bool {
    #[cfg(windows)]
    return windows_system::leave();
    #[cfg(not(windows))]
    {
        CAN_LEAVE && device().and_then(|d| run("nmcli", &["device", "disconnect", &d])).is_some()
    }
}

/// Has the system forget a network, and its password.
pub fn forget(profile: &str) -> bool {
    #[cfg(windows)]
    return windows_system::forget(profile);
    #[cfg(not(windows))]
    {
        if cfg!(target_os = "macos") {
            device().and_then(|d| run(NETWORKSETUP, &["-removepreferredwirelessnetwork", &d, profile])).is_some_and(|said| said.starts_with("Removed"))
        } else {
            run("nmcli", &["connection", "delete", "id", profile]).is_some()
        }
    }
}

#[cfg(windows)]
mod windows_system {
    use super::*;
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE};
    use windows_sys::Win32::NetworkManagement::WiFi::*;

    /// How long joining is waited on before it is taken not to have worked.
    const JOINING: Duration = Duration::from_secs(20);

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn text_of(wide: &[u16]) -> String {
        String::from_utf16_lossy(&wide[..wide.iter().position(|c| *c == 0).unwrap_or(wide.len())])
    }

    /// The kind of security, from Windows' numbers for how one proves who
    /// one is and how what is sent is hidden.
    pub(super) fn security_of(authentication: i32, cipher: i32) -> Security {
        match authentication {
            DOT11_AUTH_ALGO_80211_OPEN if cipher == DOT11_CIPHER_ALGO_NONE => Security::Open,
            DOT11_AUTH_ALGO_WPA_PSK => Security::Wpa,
            DOT11_AUTH_ALGO_RSNA_PSK => Security::Wpa2,
            DOT11_AUTH_ALGO_WPA3_SAE => Security::Wpa3,
            DOT11_AUTH_ALGO_OWE => Security::Enhanced,
            // WPA, WPA2 and WPA3 with an account.
            DOT11_AUTH_ALGO_WPA | DOT11_AUTH_ALGO_RSNA | DOT11_AUTH_ALGO_WPA3 | DOT11_AUTH_ALGO_WPA3_ENT => Security::Enterprise,
            _ => Security::Other,
        }
    }

    /// A conversation with the service that runs Wi-Fi, about the first
    /// adapter there is.
    struct Wlan {
        handle: HANDLE,
        adapter: GUID,
    }

    impl Drop for Wlan {
        fn drop(&mut self) {
            // SAFETY: opened by `open`, and closed only here.
            unsafe { WlanCloseHandle(self.handle, null()) };
        }
    }

    impl Wlan {
        /// `None` where there is no adapter, or no service to ask.
        fn open() -> Option<Self> {
            let (mut handle, mut version) = (null_mut(), 0);
            // SAFETY: the places to write to are ours; the list is read
            // within its count and given back.
            unsafe {
                if WlanOpenHandle(2, null(), &mut version, &mut handle) != 0 {
                    return None;
                }
                let mut wlan = Self { handle, adapter: std::mem::zeroed() };
                let mut list: *mut WLAN_INTERFACE_INFO_LIST = null_mut();
                if WlanEnumInterfaces(handle, null(), &mut list) != 0 {
                    return None;
                }
                let any = (*list).dwNumberOfItems > 0;
                if any {
                    wlan.adapter = (*list).InterfaceInfo[0].InterfaceGuid;
                }
                WlanFreeMemory(list.cast());
                any.then_some(wlan)
            }
        }

        /// The networks heard lately, or Windows' error.
        fn networks(&self) -> Result<Vec<Network>, u32> {
            let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = null_mut();
            // SAFETY: the list holds as many entries as it says, one after
            // another from `Network`, and is given back once read.
            unsafe {
                let code = WlanGetAvailableNetworkList(self.handle, &self.adapter, 0, null(), &mut list);
                if code != 0 {
                    return Err(code);
                }
                let first = std::ptr::addr_of!((*list).Network).cast::<WLAN_AVAILABLE_NETWORK>();
                let found = std::slice::from_raw_parts(first, (*list).dwNumberOfItems as usize)
                    .iter()
                    .map(|n| Network {
                        name: String::from_utf8_lossy(&n.dot11Ssid.ucSSID[..(n.dot11Ssid.uSSIDLength as usize).min(32)]).into_owned(),
                        signal: Some(n.wlanSignalQuality.min(100) as u8),
                        security: security_of(n.dot11DefaultAuthAlgorithm, n.dot11DefaultCipherAlgorithm),
                        connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                        profile: (n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0).then(|| text_of(&n.strProfileName)),
                    })
                    .collect();
                WlanFreeMemory(list.cast());
                Ok(found)
            }
        }

        /// Has it listen again, for the next look to find what it hears.
        fn scan(&self) {
            // SAFETY: a plain call.
            unsafe { WlanScan(self.handle, &self.adapter, null(), null(), null()) };
        }

        /// The profile of the network joined, once one is.
        fn joined(&self) -> Option<String> {
            let (mut size, mut data, mut kind) = (0, null_mut(), 0);
            // SAFETY: what comes back is read only if it is large enough
            // to be what was asked for, and is given back.
            unsafe {
                if WlanQueryInterface(self.handle, &self.adapter, wlan_intf_opcode_current_connection, null(), &mut size, &mut data, &mut kind) != 0 {
                    return None;
                }
                let found = (size as usize >= size_of::<WLAN_CONNECTION_ATTRIBUTES>()).then(|| &*data.cast::<WLAN_CONNECTION_ATTRIBUTES>()).filter(|c| c.isState == wlan_interface_state_connected).map(|c| text_of(&c.strProfileName));
                WlanFreeMemory(data);
                found
            }
        }

        /// Remembers a network for this user, which needs no administrator.
        fn remember(&self, xml: &str) -> bool {
            let (xml, mut reason) = (wide(xml), 0);
            // SAFETY: the text ends with a zero and outlives the call.
            unsafe { WlanSetProfile(self.handle, &self.adapter, WLAN_PROFILE_USER, xml.as_ptr(), null(), 1, null(), &mut reason) == 0 }
        }

        fn connect(&self, profile: &str) -> bool {
            let name = wide(profile);
            let how = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: name.as_ptr(), pDot11Ssid: null_mut(), pDesiredBssidList: null_mut(), dot11BssType: dot11_BSS_type_infrastructure, dwFlags: 0 };
            // SAFETY: the name ends with a zero and outlives the call.
            unsafe { WlanConnect(self.handle, &self.adapter, &how, null()) == 0 }
        }

        fn forget(&self, profile: &str) -> bool {
            let name = wide(profile);
            // SAFETY: the name ends with a zero and outlives the call.
            unsafe { WlanDeleteProfile(self.handle, &self.adapter, name.as_ptr(), null()) == 0 }
        }
    }

    pub fn read() -> Wifi {
        let Some(wlan) = Wlan::open() else { return Wifi::default() };
        let mut wifi = Wifi { adapter: true, on: crate::radio::is_on(crate::radio::RadioKind::WiFi), ..Wifi::default() };
        match wlan.networks() {
            Ok(found) => wifi.networks = tidy(found),
            Err(ERROR_ACCESS_DENIED) => wifi.listing = Listing::NeedsLocation,
            Err(_) => {}
        }
        wlan.scan();
        wifi
    }

    pub fn join(network: &Network, password: &str) -> Option<()> {
        let wlan = Wlan::open()?;
        let (profile, new) = match &network.profile {
            Some(profile) => (profile.clone(), false),
            None => {
                if !wlan.remember(&profile_xml(&network.name, network.security, password)?) {
                    return None;
                }
                (network.name.clone(), true)
            }
        };
        if wlan.connect(&profile) {
            let since = Instant::now();
            while since.elapsed() < JOINING {
                std::thread::sleep(Duration::from_millis(500));
                if wlan.joined().as_deref() == Some(profile.as_str()) {
                    return Some(());
                }
            }
        }
        // A password that did not work is not kept.
        if new {
            wlan.forget(&profile);
        }
        None
    }

    pub fn leave() -> bool {
        // SAFETY: a plain call.
        Wlan::open().is_some_and(|w| unsafe { WlanDisconnect(w.handle, &w.adapter, null()) } == 0)
    }

    pub fn forget(profile: &str) -> bool {
        Wlan::open().is_some_and(|w| w.forget(profile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(name: &str, signal: u8, connected: bool, profile: Option<&str>) -> Network {
        Network { name: name.into(), signal: Some(signal), security: Security::Wpa2, connected, profile: profile.map(str::to_owned) }
    }

    #[test]
    fn each_network_is_listed_once_with_the_one_joined_first() {
        let found = tidy(vec![net("Cafe", 90, false, None), net("", 99, false, None), net("Home", 40, false, Some("Home")), net("Library", 30, false, None), net("Home", 80, true, None), net("Neighbour", 20, false, Some("Neighbour"))]);
        assert_eq!(found.iter().map(|n| (n.name.as_str(), n.signal)).collect::<Vec<_>>(), [("Home", Some(80)), ("Neighbour", Some(20)), ("Cafe", Some(90)), ("Library", Some(30))]);
        assert!(found[0].connected && found[0].profile.as_deref() == Some("Home"));
        assert_eq!((strength(10), strength(30), strength(60), strength(90)), ("Weak signal", "Fair signal", "Good signal", "Strong signal"));
    }

    #[test]
    fn passwords_are_of_the_lengths_networks_have() {
        assert!(!long_enough(Security::Wpa2, "seven77") && long_enough(Security::Wpa2, "eight888") && !long_enough(Security::Wpa2, &"x".repeat(64)) && long_enough(Security::Wpa2, &"a".repeat(64)));
        assert!(long_enough(Security::Wpa3, "x") && !long_enough(Security::Wpa3, ""));
        assert!(long_enough(Security::Open, "") && !long_enough(Security::Enterprise, "anything at all"));
    }

    #[test]
    fn a_network_to_remember_is_written_as_windows_reads_it() {
        let xml = profile_xml("Bed & Breakfast", Security::Wpa2, "p<ss\"word").unwrap();
        assert!(xml.contains("<name>Bed &amp; Breakfast</name>"));
        assert!(xml.contains("<hex>426564202620427265616B66617374</hex>"), "{xml}");
        assert!(xml.contains("<authentication>WPA2PSK</authentication><encryption>AES</encryption>"));
        assert!(xml.contains("<keyType>passPhrase</keyType>") && xml.contains("<keyMaterial>p&lt;ss&quot;word</keyMaterial>"));
        assert!(profile_xml("Home", Security::Wpa2, &"0f".repeat(32)).unwrap().contains("<keyType>networkKey</keyType>"));
        let open = profile_xml("Cafe", Security::Open, "").unwrap();
        assert!(open.contains("<authentication>open</authentication>") && !open.contains("sharedKey"));
        assert!(profile_xml("Work", Security::Enterprise, "x").is_none());
    }

    #[test]
    fn what_linux_and_a_mac_say_is_read() {
        let kept = parse_kept("Home:802-11-wireless\nWired connection 1:802-3-ethernet\nCafe\\: upstairs:802-11-wireless\n");
        assert_eq!(kept, ["Home", "Cafe: upstairs"]);
        let found = parse_nmcli("*:Home:82:WPA2\n :Cafe\\: upstairs:44:\n :Work:60:WPA2 802.1X\n :New:50:WPA3\n :Old:20:WEP\n", &kept);
        assert_eq!(found.iter().map(|n| (n.name.as_str(), n.signal, n.security, n.connected, n.profile.is_some())).collect::<Vec<_>>(), [("Home", Some(82), Security::Wpa2, true, true), ("Cafe: upstairs", Some(44), Security::Open, false, true), ("Work", Some(60), Security::Enterprise, false, false), ("New", Some(50), Security::Wpa3, false, false), ("Old", Some(20), Security::Other, false, false)]);

        let mac = parse_preferred("Preferred networks on en0:\n\tHome\n\tThe Cafe\n", "Current Wi-Fi Network: The Cafe\n");
        assert_eq!(mac.iter().map(|n| (n.name.as_str(), n.connected)).collect::<Vec<_>>(), [("Home", false), ("The Cafe", true)]);
        assert!(parse_preferred("Preferred networks on en0:\n", "You are not associated with an AirPort network.\n").is_empty());
        assert_eq!((parse_power("Wi-Fi Power (en0): On\n"), parse_power("Wi-Fi Power (en0): Off"), parse_power("en4 is not a Wi-Fi interface.")), (Some(true), Some(false), None));
    }

    #[cfg(windows)]
    #[test]
    fn windows_numbers_for_security_are_read() {
        use windows_sys::Win32::NetworkManagement::WiFi::*;
        let of = windows_system::security_of;
        assert_eq!((of(DOT11_AUTH_ALGO_80211_OPEN, DOT11_CIPHER_ALGO_NONE), of(DOT11_AUTH_ALGO_80211_OPEN, DOT11_CIPHER_ALGO_WEP)), (Security::Open, Security::Other));
        assert_eq!((of(DOT11_AUTH_ALGO_RSNA_PSK, DOT11_CIPHER_ALGO_CCMP), of(DOT11_AUTH_ALGO_WPA3_SAE, DOT11_CIPHER_ALGO_CCMP), of(DOT11_AUTH_ALGO_RSNA, DOT11_CIPHER_ALGO_CCMP)), (Security::Wpa2, Security::Wpa3, Security::Enterprise));
    }

    #[cfg(windows)]
    #[test]
    fn this_computer_says_its_wifi() {
        let wifi = read();
        assert!(wifi.adapter || wifi == Wifi::default(), "{wifi:?}");
        if std::env::var_os("NEO_SHOW_WIFI").is_some() {
            println!("adapter {}, on {:?}, {:?}", wifi.adapter, wifi.on, wifi.listing);
            for n in &wifi.networks {
                println!("{} | {:?} | {:?} | connected {} | known {}", n.name, n.signal, n.security, n.connected, n.profile.is_some());
            }
        }
    }
}
