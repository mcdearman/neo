//! Bluetooth: on or off, and the devices this computer knows.
//!
//! macOS says what it knows through `system_profiler`; turning Bluetooth
//! on and off goes through the same calls its own settings use. Linux is
//! asked through BlueZ's `bluetoothctl`. Windows is asked through its
//! radio and device enumeration interfaces, as its own settings are.

use std::process::Stdio;

/// A device this computer has been paired with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    /// What kind of thing it is, where it says: "Headphones", "Keyboard".
    pub kind: String,
    pub connected: bool,
    /// How full its battery is, where it says: "80%".
    pub battery: Option<String>,
}

/// The state of Bluetooth.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bluetooth {
    /// Whether it is turned on. `None` where the computer has none, or
    /// does not say.
    pub on: Option<bool>,
    /// Connected ones first, then by name.
    pub devices: Vec<Device>,
}

/// Reads `system_profiler SPBluetoothDataType -json`.
pub fn parse_profiler(text: &str) -> Bluetooth {
    let Ok(all) = serde_json::from_str::<serde_json::Value>(text) else { return Bluetooth::default() };
    let Some(here) = all["SPBluetoothDataType"].get(0) else { return Bluetooth::default() };
    let on = here["controller_properties"]["controller_state"].as_str().map(|s| s == "attrib_on");
    let mut devices = vec![];
    for (key, connected) in [("device_connected", true), ("device_not_connected", false)] {
        // A list of objects, each with one device under its name.
        for entry in here[key].as_array().into_iter().flatten() {
            for (name, about) in entry.as_object().into_iter().flatten() {
                // The fullest account of its battery that there is: one figure, or each earbud's and the case's.
                let battery = ["device_batteryLevelMain", "device_batteryLevel"].iter().find_map(|k| about[*k].as_str()).map(str::to_owned).or_else(|| {
                    let parts: Vec<String> = [("device_batteryLevelLeft", "left"), ("device_batteryLevelRight", "right"), ("device_batteryLevelCase", "case")].iter().filter_map(|(k, what)| about[*k].as_str().map(|v| format!("{what} {v}"))).collect();
                    (!parts.is_empty()).then(|| parts.join(", "))
                });
                devices.push(Device { name: name.clone(), kind: about["device_minorType"].as_str().unwrap_or_default().to_owned(), connected, battery });
            }
        }
    }
    devices.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Bluetooth { on, devices }
}

/// Reads `bluetoothctl devices`: `Device AA:BB:CC:DD:EE:FF Name of It`.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
pub fn parse_bluetoothctl(devices: &str, connected: &str) -> Vec<Device> {
    let named = |text: &str| -> Vec<(String, String)> { text.lines().filter_map(|l| l.strip_prefix("Device ")).filter_map(|l| l.split_once(' ')).map(|(address, name)| (address.to_owned(), name.trim().to_owned())).collect() };
    let on: Vec<String> = named(connected).into_iter().map(|(address, _)| address).collect();
    let mut out: Vec<Device> = named(devices).into_iter().map(|(address, name)| Device { name, kind: String::new(), connected: on.contains(&address), battery: None }).collect();
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// A paired device as Windows lists it.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, Default)]
pub struct Paired {
    /// Its hardware address, as twelve hexadecimal digits.
    pub address: String,
    pub name: String,
    pub kind: String,
    pub connected: bool,
}

/// What a classic device says it is, from its class of device.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn kind_of_class(class: u32) -> &'static str {
    let (major, minor) = ((class >> 8) & 0x1f, (class >> 2) & 0x3f);
    match (major, minor) {
        (1, _) => "Computer",
        (2, _) => "Phone",
        (4, 1 | 2) => "Headset",
        (4, 4) => "Microphone",
        (4, 5) => "Speaker",
        (4, 6) => "Headphones",
        (4, _) => "Audio device",
        // Two bits say whether it types, points or both.
        (5, m) if m & 0x30 == 0x10 => "Keyboard",
        (5, m) if m & 0x30 == 0x20 => "Mouse",
        (5, m) if m & 0x30 == 0x30 => "Keyboard and mouse",
        (5, m) if matches!(m & 0x0f, 1 | 2) => "Game controller",
        (7, _) => "Wearable",
        _ => "",
    }
}

/// What a low-energy device says it is, from its appearance.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn kind_of_appearance(appearance: u16) -> &'static str {
    match (appearance >> 6, appearance & 0x3f) {
        (1, _) => "Phone",
        (2, _) => "Computer",
        (3, _) => "Watch",
        (15, 1) => "Keyboard",
        (15, 2) => "Mouse",
        (15, 3 | 4) => "Game controller",
        _ => "",
    }
}

/// Puts together what Windows says. A device paired again, with a second
/// adapter say, is listed by it twice and is one device here. Batteries
/// are told of by the parts of a device, each named with its address.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn from_paired(paired: &[Paired], batteries: &[(String, u8)]) -> Vec<Device> {
    let mut found: Vec<Paired> = vec![];
    for p in paired {
        match found.iter_mut().find(|f| f.address == p.address) {
            Some(same) => {
                same.connected |= p.connected;
                if same.kind.is_empty() {
                    same.kind.clone_from(&p.kind);
                }
            }
            None => found.push(p.clone()),
        }
    }
    let mut out: Vec<Device> = found
        .into_iter()
        .map(|d| {
            // A battery last heard of says nothing of one not connected.
            let battery = d.connected.then(|| batteries.iter().find(|(part, _)| !d.address.is_empty() && part.to_ascii_uppercase().contains(&d.address))).flatten().map(|(_, level)| format!("{level}%"));
            Device { name: d.name, kind: d.kind, connected: d.connected, battery }
        })
        .collect();
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

#[cfg(windows)]
mod windows_system {
    use super::*;
    use crate::radio::{self, RadioKind};
    use windows::core::{Interface, Result, HSTRING};
    use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
    use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
    use windows::Foundation::IPropertyValue;

    /// The property Windows keeps a device's battery in, in percent.
    const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

    fn paired() -> Result<Vec<Paired>> {
        let mut out = vec![];
        let selector = BluetoothDevice::GetDeviceSelectorFromPairingState(true)?;
        for info in DeviceInformation::FindAllAsyncAqsFilter(&selector)?.join()? {
            // One that cannot be opened is left out rather than all of them.
            let Ok(device) = info.Id().and_then(|id| BluetoothDevice::FromIdAsync(&id)?.join()) else { continue };
            out.push(Paired {
                address: format!("{:012X}", device.BluetoothAddress()?),
                name: info.Name()?.to_string(),
                kind: device.ClassOfDevice().and_then(|c| c.RawValue()).map_or("", kind_of_class).to_owned(),
                connected: device.ConnectionStatus() == Ok(BluetoothConnectionStatus::Connected),
            });
        }
        let selector = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?;
        for info in DeviceInformation::FindAllAsyncAqsFilter(&selector)?.join()? {
            let Ok(device) = info.Id().and_then(|id| BluetoothLEDevice::FromIdAsync(&id)?.join()) else { continue };
            out.push(Paired {
                address: format!("{:012X}", device.BluetoothAddress()?),
                name: info.Name()?.to_string(),
                kind: device.Appearance().and_then(|a| a.RawValue()).map_or("", kind_of_appearance).to_owned(),
                connected: device.ConnectionStatus() == Ok(BluetoothConnectionStatus::Connected),
            });
        }
        Ok(out)
    }

    /// The battery levels Bluetooth devices' parts tell of, with each part's name.
    fn batteries() -> Result<Vec<(String, u8)>> {
        let wanted = windows_collections::IIterable::<HSTRING>::from(vec![HSTRING::from(BATTERY), HSTRING::from("System.Devices.DeviceInstanceId")]);
        let only = HSTRING::from("System.Devices.DeviceInstanceId:~<\"BTH\"");
        let found = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&only, &wanted, DeviceInformationKind::Device)?.join()?;
        Ok(found
            .into_iter()
            .filter_map(|part| {
                let properties = part.Properties().ok()?;
                let level = properties.Lookup(&HSTRING::from(BATTERY)).ok()?.cast::<IPropertyValue>().ok()?.GetUInt8().ok()?;
                let name = properties.Lookup(&HSTRING::from("System.Devices.DeviceInstanceId")).ok()?.cast::<IPropertyValue>().ok()?.GetString().ok()?;
                Some((name.to_string(), level))
            })
            .collect())
    }

    pub fn read() -> Bluetooth {
        let Some(on) = radio::is_on(RadioKind::Bluetooth) else { return Bluetooth::default() };
        Bluetooth { on: Some(on), devices: from_paired(&paired().unwrap_or_default(), &batteries().unwrap_or_default()) }
    }

    pub fn set_power(on: bool) -> bool {
        radio::set(RadioKind::Bluetooth, on)
    }
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = neo_desktop::command(neo_desktop::fs::tool(program)).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Asks the system about Bluetooth. It takes a second or two: to be
/// called off the main thread.
pub fn read() -> Bluetooth {
    if cfg!(target_os = "macos") {
        return run("/usr/sbin/system_profiler", &["SPBluetoothDataType", "-json"]).map(|t| parse_profiler(&t)).unwrap_or_default();
    }
    if cfg!(unix) {
        let Some(shown) = run("bluetoothctl", &["show"]) else { return Bluetooth::default() };
        let on = shown.lines().find_map(|l| l.trim().strip_prefix("Powered: ")).map(|v| v.trim() == "yes");
        let devices = parse_bluetoothctl(&run("bluetoothctl", &["devices"]).unwrap_or_default(), &run("bluetoothctl", &["devices", "Connected"]).unwrap_or_default());
        return Bluetooth { on, devices };
    }
    #[cfg(windows)]
    return windows_system::read();
    #[cfg(not(windows))]
    Bluetooth::default()
}

/// Turns Bluetooth on or off. False if it could not be asked.
pub fn set_power(on: bool) -> bool {
    imp::set_power(on)
}

#[cfg(target_os = "macos")]
mod imp {
    unsafe extern "C" {
        fn neo_bluetooth_power() -> std::ffi::c_int;
        fn neo_bluetooth_set_power(on: std::ffi::c_int);
    }

    pub fn set_power(on: bool) -> bool {
        // SAFETY: plain calls with a number. The system takes a moment to do
        // as it is told, so what it then says is not waited on here.
        unsafe { neo_bluetooth_set_power(i32::from(on)) };
        true
    }

    /// Whether Bluetooth is on, asked of the system directly.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn power() -> bool {
        // SAFETY: a plain call.
        unsafe { neo_bluetooth_power() != 0 }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    pub fn set_power(on: bool) -> bool {
        super::run("bluetoothctl", &["power", if on { "on" } else { "off" }]).is_some()
    }
}

#[cfg(windows)]
mod imp {
    pub fn set_power(on: bool) -> bool {
        super::windows_system::set_power(on)
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    pub fn set_power(_on: bool) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_system_knows_of_bluetooth_is_read() {
        let text = r#"{"SPBluetoothDataType":[{"controller_properties":{"controller_state":"attrib_on","controller_address":"AA:BB"},
            "device_connected":[{"Magic Keyboard":{"device_address":"1","device_minorType":"Keyboard","device_batteryLevelMain":"80%"}},{"AirPods Pro":{"device_minorType":"Headphones","device_batteryLevelLeft":"90%","device_batteryLevelRight":"85%","device_batteryLevelCase":"40%"}}],
            "device_not_connected":[{"Zed Speaker":{"device_address":"3"}},{"an old mouse":{"device_minorType":"Mouse"}}]}]}"#;
        let found = parse_profiler(text);
        assert_eq!(found.on, Some(true));
        assert_eq!(found.devices.iter().map(|d| (d.name.as_str(), d.connected)).collect::<Vec<_>>(), [("AirPods Pro", true), ("Magic Keyboard", true), ("an old mouse", false), ("Zed Speaker", false)], "connected first, then by name");
        assert_eq!((found.devices[0].battery.as_deref(), found.devices[1].battery.as_deref(), found.devices[1].kind.as_str(), found.devices[3].kind.as_str()), (Some("left 90%, right 85%, case 40%"), Some("80%"), "Keyboard", ""));
        // Off, with nothing known; and a computer with none.
        assert_eq!(parse_profiler(r#"{"SPBluetoothDataType":[{"controller_properties":{"controller_state":"attrib_off"}}]}"#), Bluetooth { on: Some(false), devices: vec![] });
        assert_eq!((parse_profiler(r#"{"SPBluetoothDataType":[]}"#), parse_profiler("not json")), (Bluetooth::default(), Bluetooth::default()));
        let linux = parse_bluetoothctl("Device AA:BB:CC:DD:EE:01 Sony WH-1000XM4\nDevice AA:BB:CC:DD:EE:02 Keychron K2\n", "Device AA:BB:CC:DD:EE:02 Keychron K2\n");
        assert_eq!(linux.iter().map(|d| (d.name.as_str(), d.connected)).collect::<Vec<_>>(), [("Keychron K2", true), ("Sony WH-1000XM4", false)]);
    }

    #[test]
    fn what_windows_knows_of_its_devices_is_put_together() {
        let paired = |address: &str, name: &str, kind: &str, connected| Paired { address: address.into(), name: name.into(), kind: kind.into(), connected };
        let found = from_paired(
            &[
                // Paired once with an adapter since replaced, and again with this one.
                paired("88C9E813C2FF", "WH-1000XM5", "", false),
                paired("88C9E813C2FF", "WH-1000XM5", "Headphones", true),
                paired("CDA88B53B24B", "G603", "Mouse", false),
                paired("001122334455", "A speaker", "Speaker", true),
            ],
            &[("BTHENUM\\{0000111E}_VID&0002054C\\7&a0d&0&88c9e813c2ff_C00000000".into(), 80), ("BTHLE\\DEV_CDA88B53B24B\\7".into(), 55)],
        );
        assert_eq!(found.iter().map(|d| (d.name.as_str(), d.kind.as_str(), d.connected, d.battery.as_deref())).collect::<Vec<_>>(), [
            ("A speaker", "Speaker", true, None),
            ("WH-1000XM5", "Headphones", true, Some("80%")),
            // Not connected, so its battery as last heard is not shown.
            ("G603", "Mouse", false, None),
        ]);
        // Classes as devices send them: headphones, a headset, a keyboard, a mouse, a phone.
        assert_eq!([0x240418, 0x240404, 0x000540, 0x000580, 0x5a020c].map(kind_of_class), ["Headphones", "Headset", "Keyboard", "Mouse", "Phone"]);
        assert_eq!([0x03c1, 0x03c2, 0x03c4, 0x00c0, 0].map(kind_of_appearance), ["Keyboard", "Mouse", "Game controller", "Watch", ""]);
    }

    #[cfg(windows)]
    #[test]
    fn this_computer_says_what_its_bluetooth_is() {
        let found = read();
        if std::env::var_os("NEO_SHOW_BLUETOOTH").is_some() {
            println!("on: {:?}", found.on);
            for d in &found.devices {
                println!("{} | {} | connected {} | battery {:?}", d.name, d.kind, d.connected, d.battery);
            }
        }
        // Set to what it already is, which changes nothing, to see that it may be set.
        if found.on == Some(true) && std::env::var_os("NEO_SET_BLUETOOTH").is_some() {
            assert!(set_power(true));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn this_mac_says_whether_bluetooth_is_on_both_ways_alike() {
        // What the system's own report says and what it says when asked directly agree;
        // and setting it to what it is changes nothing.
        let reported = read();
        let asked = imp::power();
        if let Some(on) = reported.on {
            assert_eq!(on, asked);
            assert!(set_power(asked));
            assert_eq!(imp::power(), asked);
        }
    }
}
