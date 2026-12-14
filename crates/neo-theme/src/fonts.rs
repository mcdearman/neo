//! Bundled typefaces. All are licensed under the SIL Open Font License 1.1
//! (Manrope, JetBrains Mono) or ISC (Lucide); licence texts live in `assets/`.

/// Family name of the interface typeface, as the bundled files give it:
/// every weight of them, cut from the variable font, kept the name of its
/// lightest. Asked for as "Manrope" it is not found, and the system's own
/// typeface is drawn in its place.
pub const SANS: &str = "Manrope ExtraLight";
/// Family name of the monospace typeface, used for numbers and code.
pub const MONO: &str = "JetBrains Mono";
/// Family name of the icon font.
pub const ICONS: &str = "lucide";

/// Every bundled font file, ready to hand to a font database.
pub const ALL: &[&[u8]] = &[
    include_bytes!("../assets/manrope-400.ttf"),
    include_bytes!("../assets/manrope-500.ttf"),
    include_bytes!("../assets/manrope-600.ttf"),
    include_bytes!("../assets/manrope-700.ttf"),
    include_bytes!("../assets/manrope-800.ttf"),
    include_bytes!("../assets/jetbrains-mono-400.ttf"),
    include_bytes!("../assets/jetbrains-mono-500.ttf"),
    include_bytes!("../assets/lucide.ttf"),
];

/// The bundled typefaces, for [`armature_render::Renderer::new`].
pub fn bundled() -> armature_render::Fonts {
    armature_render::Fonts {
        data: ALL.iter().map(|d| std::borrow::Cow::Borrowed(*d)).collect(),
        sans: SANS.into(),
        mono: MONO.into(),
        icons: ICONS.into(),
    }
}
