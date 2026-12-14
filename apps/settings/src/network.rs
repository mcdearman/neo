//! The network: what this computer is connected by.
//!
//! macOS is asked through `networksetup` and Linux through
//! NetworkManager's `nmcli`. Windows is asked for its adapters
//! directly. Wi-Fi is `wifi`'s, and what is passing over the network
//! is System Monitor's to show.

use std::net::IpAddr;
use std::process::Stdio;

/// One way this computer can be on a network: Wi-Fi, Ethernet, a bridge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Connection {
    /// What the system calls it: "Wi-Fi", "Ethernet Adapter (en4)".
    pub name: String,
    /// The interface under it: "en0".
    pub device: String,
    pub mac: String,
    /// Its address, if it is connected.
    pub address: Option<String>,
    pub router: Option<String>,
    /// Whether the address was given by the network (DHCP) or set by hand.
    pub automatic: bool,
    /// The name servers set for it by hand, none meaning the network's
    /// own; on Windows, those it is using.
    pub dns: Vec<String>,
    pub wifi: bool,
}

impl Connection {
    pub fn connected(&self) -> bool {
        self.address.is_some()
    }
}

/// The state of the network, as far as it is told.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Network {
    pub connections: Vec<Connection>,
}

/// Reads `networksetup -listallhardwareports`: each port's name, its
/// interface and its hardware address.
pub fn parse_ports(text: &str) -> Vec<Connection> {
    let mut out = vec![];
    let mut now: Option<Connection> = None;
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("Hardware Port: ") {
            out.extend(now.take());
            now = Some(Connection { name: name.trim().to_owned(), wifi: name.contains("Wi-Fi") || name.contains("AirPort"), ..Connection::default() });
        } else if let (Some(c), Some(device)) = (&mut now, line.strip_prefix("Device: ")) {
            c.device = device.trim().to_owned();
        } else if let (Some(c), Some(mac)) = (&mut now, line.strip_prefix("Ethernet Address: ")) {
            c.mac = mac.trim().to_owned();
        }
    }
    out.extend(now);
    out.retain(|c| !c.device.is_empty());
    out
}

/// Reads `networksetup -getinfo <port>` into a connection: its address,
/// its router, and whether the network gave them.
pub fn read_info(c: &mut Connection, text: &str) {
    let field = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)).map(str::trim).filter(|v| !v.is_empty() && *v != "none").map(str::to_owned);
    c.address = field("IP address: ");
    c.router = field("Router: ");
    c.automatic = text.lines().next().is_some_and(|l| l.contains("DHCP") || l.contains("BOOTP"));
}

/// Reads `networksetup -getdnsservers <port>`: the servers, one a line,
/// or a sentence saying there are none.
pub fn parse_dns(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':')).map(str::to_owned).collect()
}

/// Reads `nmcli -t -f DEVICE,TYPE,STATE,CONNECTION device`: each device
/// with its kind, its state and the network it is on.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
pub fn parse_nmcli(text: &str) -> Vec<Connection> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.splitn(4, ':').collect();
            let [device, kind, state, name] = fields.as_slice() else { return None };
            if !matches!(*kind, "wifi" | "ethernet") {
                return None;
            }
            let label = if *kind == "wifi" { "Wi-Fi" } else { "Ethernet" };
            Some(Connection { name: if name.is_empty() || *state != "connected" { label.to_owned() } else { format!("{label}: {name}") }, device: (*device).to_owned(), wifi: *kind == "wifi", automatic: true, ..Connection::default() })
        })
        .collect()
}

/// An adapter as Windows describes it.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, Default)]
pub struct Adapter {
    /// What the user knows it by: "Ethernet", "Wi-Fi".
    pub name: String,
    /// The hardware or driver: "Intel(R) Ethernet Controller I225-V".
    pub description: String,
    pub mac: Vec<u8>,
    /// The kind of interface, by the number the internet registry gives it.
    pub kind: u32,
    pub up: bool,
    /// A real port or radio, and not one made up by a VPN or a virtual machine.
    pub hardware: bool,
    pub dhcp: bool,
    pub addresses: Vec<IpAddr>,
    pub gateways: Vec<IpAddr>,
    pub dns: Vec<IpAddr>,
}

/// Interface kinds: a loop back to this computer, and Wi-Fi.
const LOOPBACK: u32 = 24;
const IEEE80211: u32 = 71;

/// Whether an address says there is a network: not one the computer gave
/// itself for want of any, nor one good only on the wire it is on.
fn reaches(address: &IpAddr) -> bool {
    match address {
        IpAddr::V4(a) => !(a.is_link_local() || a.is_loopback() || a.is_unspecified()),
        IpAddr::V6(a) => !((a.segments()[0] & 0xffc0) == 0xfe80 || a.is_loopback() || a.is_unspecified()),
    }
}

/// The adapters worth showing. Windows has many that are not how this
/// computer is connected: VPNs not in use, WSL's and Hyper-V's own,
/// Bluetooth's. Shown are those with an address that are either real
/// hardware or have a router, and Wi-Fi whether or not it is connected.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn from_adapters(adapters: &[Adapter]) -> Vec<Connection> {
    let mut out: Vec<(bool, Connection)> = adapters
        .iter()
        .filter(|a| a.kind != LOOPBACK)
        .filter_map(|a| {
            // The usual sort of address first, where there are both.
            let address = a.up.then(|| a.addresses.iter().filter(|x| reaches(x)).min_by_key(|x| x.is_ipv6())).flatten();
            let router = a.gateways.iter().filter(|x| !x.is_unspecified()).min_by_key(|x| x.is_ipv6());
            let wifi = a.kind == IEEE80211;
            let shown = (address.is_some() && (a.hardware || router.is_some())) || (wifi && a.hardware);
            shown.then(|| {
                let connection = Connection {
                    name: a.name.clone(),
                    device: a.description.clone(),
                    mac: a.mac.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":"),
                    address: address.map(IpAddr::to_string),
                    router: address.and(router).map(IpAddr::to_string),
                    automatic: a.dhcp,
                    // Not the placeholders Windows lists where a network names none for IPv6.
                    dns: a.dns.iter().filter(|x| address.is_some() && !matches!(x, IpAddr::V6(v) if v.segments()[0] == 0xfec0)).map(IpAddr::to_string).collect(),
                    wifi,
                };
                (a.hardware, connection)
            })
        })
        .collect();
    out.sort_by_key(|(hardware, c)| (!c.connected(), !hardware, !c.wifi, c.name.clone()));
    out.into_iter().map(|(_, c)| c).collect()
}

/// Asks Windows for its adapters.
#[cfg(windows)]
fn adapters() -> Vec<Adapter> {
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GetIfEntry2, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_DHCP_ENABLED, MIB_IF_ROW2};
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS};

    /// SAFETY: `at` is one of the addresses Windows filled in.
    unsafe fn address(at: &SOCKET_ADDRESS) -> Option<IpAddr> {
        unsafe {
            let family = at.lpSockaddr.as_ref()?.sa_family;
            if family == AF_INET {
                let four = &*at.lpSockaddr.cast::<SOCKADDR_IN>();
                // Kept in the order the network sends it.
                Some(IpAddr::from(four.sin_addr.S_un.S_addr.to_ne_bytes()))
            } else if family == AF_INET6 {
                Some(IpAddr::from((*at.lpSockaddr.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte))
            } else {
                None
            }
        }
    }

    /// SAFETY: `at` is null or a string Windows ended with a zero.
    unsafe fn wide(at: *const u16) -> String {
        if at.is_null() {
            return String::new();
        }
        unsafe {
            let length = (0..).take_while(|i| *at.add(*i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(at, length))
        }
    }

    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let mut size: u32 = 32 * 1024;
    // Held in eight-byte words, as what is written into it needs.
    let mut buffer: Vec<u64> = vec![];
    let mut result = ERROR_BUFFER_OVERFLOW;
    // Asked again if adapters came between being measured and being listed.
    for _ in 0..3 {
        buffer.resize((size as usize).div_ceil(8), 0);
        // SAFETY: the buffer is at least `size` bytes.
        result = unsafe { GetAdaptersAddresses(u32::from(AF_UNSPEC), flags, std::ptr::null(), buffer.as_mut_ptr().cast(), &mut size) };
        if result != ERROR_BUFFER_OVERFLOW {
            break;
        }
    }
    if result != NO_ERROR {
        return vec![];
    }
    let mut found = vec![];
    // SAFETY: on success the buffer holds a list linked through `Next`, and
    // every pointer in it points within the buffer, which outlives the walk.
    unsafe {
        let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while let Some(a) = next.as_ref() {
            let mut row: MIB_IF_ROW2 = std::mem::zeroed();
            row.InterfaceLuid = a.Luid;
            // The first of the row's flags says it is hardware.
            let hardware = GetIfEntry2(&mut row) == NO_ERROR && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
            let mut adapter = Adapter {
                name: wide(a.FriendlyName),
                description: wide(a.Description),
                mac: a.PhysicalAddress[..(a.PhysicalAddressLength as usize).min(a.PhysicalAddress.len())].to_vec(),
                kind: a.IfType,
                up: a.OperStatus == IfOperStatusUp,
                hardware,
                dhcp: a.Anonymous2.Flags & IP_ADAPTER_DHCP_ENABLED != 0,
                ..Default::default()
            };
            let mut at = a.FirstUnicastAddress;
            while let Some(x) = at.as_ref() {
                adapter.addresses.extend(address(&x.Address));
                at = x.Next;
            }
            let mut at = a.FirstGatewayAddress;
            while let Some(x) = at.as_ref() {
                adapter.gateways.extend(address(&x.Address));
                at = x.Next;
            }
            let mut at = a.FirstDnsServerAddress;
            while let Some(x) = at.as_ref() {
                adapter.dns.extend(address(&x.Address));
                at = x.Next;
            }
            found.push(adapter);
            next = a.Next;
        }
    }
    found
}

pub(crate) fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = neo_desktop::command(neo_desktop::fs::tool(program)).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The device a Mac has Wi-Fi on, from what it says of its ports.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn wifi_port(ports: &str) -> Option<String> {
    parse_ports(ports).into_iter().find(|c| c.wifi).map(|c| c.device)
}

/// Asks the system how this computer is connected. It takes a moment:
/// to be called off the main thread.
pub fn read() -> Network {
    if cfg!(target_os = "macos") {
        let mut connections = run("/usr/sbin/networksetup", &["-listallhardwareports"]).map(|t| parse_ports(&t)).unwrap_or_default();
        for c in &mut connections {
            if let Some(info) = run("/usr/sbin/networksetup", &["-getinfo", &c.name]) {
                read_info(c, &info);
            }
            if c.connected() {
                c.dns = run("/usr/sbin/networksetup", &["-getdnsservers", &c.name]).map(|t| parse_dns(&t)).unwrap_or_default();
            }
        }
        // What is connected, and Wi-Fi whether or not it is; a Mac lists a dozen ports it has nothing on.
        connections.retain(|c| c.connected() || c.wifi);
        connections.sort_by_key(|c| (!c.connected(), !c.wifi));
        return Network { connections };
    }
    if cfg!(unix) {
        let mut connections = run("nmcli", &["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"]).map(|t| parse_nmcli(&t)).unwrap_or_default();
        for c in &mut connections {
            // "IP4.ADDRESS[1]:192.168.1.20/24", "IP4.GATEWAY:192.168.1.1", "IP4.DNS[1]:…".
            let Some(shown) = run("nmcli", &["-t", "-f", "GENERAL.HWADDR,IP4.ADDRESS,IP4.GATEWAY,IP4.DNS", "device", "show", &c.device]) else { continue };
            let value = |key: &str| shown.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_owned()).filter(|v| !v.is_empty() && v != "--");
            c.mac = value("GENERAL.HWADDR").unwrap_or_default().replace("\\:", ":");
            c.address = value("IP4.ADDRESS").map(|a| a.split('/').next().unwrap_or(&a).to_owned());
            c.router = value("IP4.GATEWAY");
        }
        return Network { connections };
    }
    #[cfg(windows)]
    return Network { connections: from_adapters(&adapters()) };
    #[cfg(not(windows))]
    Network::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_system_says_of_its_ports_is_read() {
        let ports = "\nHardware Port: Ethernet Adapter (en4)\nDevice: en4\nEthernet Address: 1e:b2:a0:c0:d8:b2\n\nHardware Port: Thunderbolt Bridge\nDevice: bridge0\nEthernet Address: 36:aa:bb:cc:dd:ee\n\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: 7a:41:64:30:df:45\n\nVLAN Configurations\n===================\n";
        let mut found = parse_ports(ports);
        assert_eq!(found.iter().map(|c| (c.name.as_str(), c.device.as_str(), c.wifi)).collect::<Vec<_>>(), [("Ethernet Adapter (en4)", "en4", false), ("Thunderbolt Bridge", "bridge0", false), ("Wi-Fi", "en0", true)]);
        assert_eq!(found[2].mac, "7a:41:64:30:df:45");
        read_info(&mut found[2], "DHCP Configuration\nIP address: 192.168.200.139\nSubnet mask: 255.255.255.0\nRouter: 192.168.200.1\nClient ID: \nIPv6: Automatic\nIPv6 IP address: none\nIPv6 Router: none\nWi-Fi ID: 7a:41:64:30:df:45\n");
        assert_eq!((found[2].address.as_deref(), found[2].router.as_deref(), found[2].automatic, found[2].connected()), (Some("192.168.200.139"), Some("192.168.200.1"), true, true));
        read_info(&mut found[0], "Manual Configuration\nIP address: \nSubnet mask: \nRouter: \nEthernet Address: 1e:b2:a0:c0:d8:b2\n");
        assert_eq!((found[0].address.clone(), found[0].automatic, found[0].connected()), (None, false, false));
        assert_eq!(parse_ports(""), vec![]);
    }

    #[test]
    fn name_servers_and_connections_are_read() {
        assert_eq!(parse_dns("1.1.1.1\n2606:4700:4700::1111\n"), ["1.1.1.1", "2606:4700:4700::1111"]);
        assert_eq!(parse_dns("There aren't any DNS Servers set on Wi-Fi.\n"), Vec::<String>::new());
        let found = parse_nmcli("wlp3s0:wifi:connected:Home Network\nenp2s0:ethernet:unavailable:\nlo:loopback:unmanaged:\ndocker0:bridge:unmanaged:\n");
        assert_eq!(found.iter().map(|c| (c.name.as_str(), c.device.as_str(), c.wifi)).collect::<Vec<_>>(), [("Wi-Fi: Home Network", "wlp3s0", true), ("Ethernet", "enp2s0", false)]);
    }

    #[test]
    fn of_windows_many_adapters_those_that_connect_are_shown() {
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        let adapter = |name: &str, kind, up, hardware, addresses: &[&str], gateway: Option<&str>| Adapter { name: name.into(), description: format!("{name} adapter"), mac: vec![0xa1, 2, 3, 4, 5, 0x0f], kind, up, hardware, dhcp: true, addresses: addresses.iter().map(|a| ip(a)).collect(), gateways: gateway.into_iter().map(ip).collect(), dns: vec![ip("10.0.0.1"), ip("fec0:0:0:ffff::1")] };
        let found = from_adapters(&[
            // Not in use: no address but the one it gave itself.
            adapter("VPN tap", 53, false, false, &["169.254.52.238"], None),
            // WSL's own: an address, but no way out by it.
            adapter("vEthernet (WSL)", 6, true, false, &["172.26.112.1"], None),
            adapter("Loopback", LOOPBACK, true, false, &["127.0.0.1"], None),
            // A virtual switch that does carry the connection.
            adapter("vEthernet (External)", 6, true, false, &["192.168.1.9"], Some("192.168.1.1")),
            adapter("Ethernet", 6, true, true, &["fe80::1", "2001:db8::5", "10.0.0.5"], Some("10.0.0.1")),
            // Wi-Fi is listed though it is on nothing.
            adapter("Wi-Fi", IEEE80211, false, true, &["169.254.1.2"], None),
            // A cable that is not plugged in is not.
            adapter("Ethernet 2", 6, false, true, &[], None),
        ]);
        assert_eq!(found.iter().map(|c| (c.name.as_str(), c.connected())).collect::<Vec<_>>(), [("Ethernet", true), ("vEthernet (External)", true), ("Wi-Fi", false)]);
        let wired = &found[0];
        assert_eq!((wired.address.as_deref(), wired.router.as_deref(), wired.automatic, wired.mac.as_str()), (Some("10.0.0.5"), Some("10.0.0.1"), true, "a1:02:03:04:05:0f"));
        assert_eq!((wired.dns.as_slice(), wired.device.as_str(), wired.wifi), (&["10.0.0.1".to_owned()][..], "Ethernet adapter", false));
        assert!(found[2].wifi && found[2].dns.is_empty() && found[2].router.is_none());
        assert!(from_adapters(&[]).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn this_computer_says_how_it_is_connected() {
        let all = adapters();
        // Every Windows computer has at least the loop back to itself.
        assert!(all.iter().any(|a| a.kind == LOOPBACK && a.addresses.contains(&"127.0.0.1".parse().unwrap())), "{all:?}");
        let net = read();
        assert!(net.connections.iter().all(|c| c.connected() || c.wifi), "{net:?}");
        if std::env::var_os("NEO_SHOW_NETWORK").is_some() {
            for c in &net.connections {
                println!("{} ({}): {:?} via {:?}, dhcp {}, dns {:?}", c.name, c.device, c.address, c.router, c.automatic, c.dns);
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn this_mac_says_how_it_is_connected() {
        let net = read();
        // Wi-Fi is listed where there is any, connected or not, and nothing unconnected besides.
        assert!(net.connections.iter().all(|c| c.connected() || c.wifi), "{net:?}");
        assert!(net.connections.iter().all(|c| !c.device.is_empty()));
    }
}
