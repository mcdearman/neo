//! Project tasks for the Neo apps in this repository: see `neo_xtask`.
//!
//!     cargo xtask install      # build the apps and add them to this computer's app launcher
//!     cargo xtask install --from nightly   # or install them from a release instead
//!     cargo xtask uninstall    # remove them again
//!     cargo xtask icons        # redraw dist/icons
//!     cargo xtask package --channel nightly --out DIR    # build and pack the apps for a release
//!     cargo xtask manifest --channel nightly --out DIR   # list every platform's packs in DIR's manifest.toml

use std::process::ExitCode;

use neo_theme::{Color, icons};
use neo_xtask::{AppInfo, Project};

pub const APPS: &[AppInfo] = &[
    AppInfo { bin: "neo-files", id: "org.neo.Files", name: "Files", former: "Neo Files", glyph: icons::FOLDER, top: Color::hex(0x6E88EC), bottom: Color::hex(0x3F5BC4), ink: Color::WHITE, background: false },
    AppInfo { bin: "neo-terminal", id: "org.neo.Terminal", name: "NeoTerm", former: "Neo Terminal", glyph: icons::SQUARE_TERMINAL, top: Color::hex(0x3A383B), bottom: Color::hex(0x161516), ink: Color::hex(0xA9DC76), background: false },
    AppInfo { bin: "neo-settings", id: "org.neo.Settings", name: "Settings", former: "Neo Settings", glyph: icons::SETTINGS, top: Color::hex(0x9AA3B2), bottom: Color::hex(0x5C6576), ink: Color::WHITE, background: false },
    AppInfo { bin: "neo-monitor", id: "org.neo.Monitor", name: "System Monitor", former: "Neo System Monitor", glyph: icons::ACTIVITY, top: Color::hex(0x35B3A2), bottom: Color::hex(0x16706A), ink: Color::WHITE, background: false },
    AppInfo { bin: "neo-calculator", id: "org.neo.Calculator", name: "NeoCal", former: "Neo Calculator", glyph: icons::CALCULATOR, top: Color::hex(0xF79A6C), bottom: Color::hex(0xC0533B), ink: Color::WHITE, background: false },
    AppInfo { bin: "neo-photos", id: "org.neo.Photos", name: "Photos", former: "Neo Photos", glyph: icons::IMAGE, top: Color::hex(0xFFD866), bottom: Color::hex(0xE08A2E), ink: Color::WHITE, background: false },
    AppInfo { bin: "neo-videos", id: "org.neo.Videos", name: "Videos", former: "Neo Videos", glyph: icons::CLAPPERBOARD, top: Color::hex(0xAB9DF2), bottom: Color::hex(0x6A55C9), ink: Color::WHITE, background: false },
    AppInfo { bin: "neo-recorder", id: "org.neo.Recorder", name: "NeoCap", former: "Neo Recorder", glyph: icons::VIDEO, top: Color::hex(0xFF7A9C), bottom: Color::hex(0xC0443A), ink: Color::WHITE, background: true },
    AppInfo { bin: "neo-launcher", id: "org.neo.Launcher", name: "Launcher", former: "Neo Launcher", glyph: icons::SEARCH, top: Color::hex(0x5B78E6), bottom: Color::hex(0x2B3A8C), ink: Color::WHITE, background: true },
    AppInfo { bin: "neo-shell", id: "org.neo.Shell", name: "NeoShell", former: "NeoShell", glyph: icons::PANEL_TOP, top: Color::hex(0x4A5568), bottom: Color::hex(0x1F2733), ink: Color::WHITE, background: true },
    AppInfo { bin: "neo-disk", id: "org.neo.Disk", name: "NeoDisk", former: "NeoDisk", glyph: icons::HARD_DRIVE, top: Color::hex(0x7BC96F), bottom: Color::hex(0x2E7D4F), ink: Color::WHITE, background: false },
    AppInfo { bin: "neo-apollo", id: "org.neo.Apollo", name: "Apollo", former: "Apollo", glyph: icons::SPARKLES, top: Color::hex(0xFFC857), bottom: Color::hex(0xE0731D), ink: Color::WHITE, background: true },
    AppInfo { bin: "neo-code", id: "org.neo.Code", name: "NeoCode", former: "Neo Code", glyph: icons::CODE, top: Color::hex(0x2F3542), bottom: Color::hex(0x14171C), ink: Color::hex(0x889FEC), background: false },
];

fn main() -> ExitCode {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in the workspace").to_path_buf();
    neo_xtask::main(Project { root, apps: APPS, repository: env!("CARGO_PKG_REPOSITORY") })
}
