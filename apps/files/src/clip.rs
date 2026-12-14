//! Files on the clipboard: cut or copied here and pasted here or in another
//! file manager, and the other way round.
//!
//! The clipboard holds a list of files the way each system's file managers
//! expect it: `CF_HDROP` on Windows, file URLs on macOS and Linux. Whether
//! they were cut is said the way Explorer says it, by a "Preferred
//! DropEffect" beside the list. macOS and Linux have no common way to say
//! so, so there a cut is remembered by Files itself, and only Files moves
//! what it cut. Anything else that pastes the files copies them.

use std::path::{Path, PathBuf};

use neo_desktop::fs::{copy_all, free_name};

/// Files to paste, and whether they were cut: to be moved, not copied.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

/// What a paste did, and where each thing ended up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pasted {
    pub moved: usize,
    pub copied: usize,
    pub made: Vec<PathBuf>,
}

/// Puts `paths` on the clipboard, cut or copied.
pub fn put(paths: &[PathBuf], cut: bool) -> Result<(), String> {
    #[cfg(windows)]
    return windows::put(paths, cut);
    #[cfg(not(windows))]
    {
        let _ = cut;
        arboard::Clipboard::new().and_then(|mut c| c.set().file_list(paths)).map_err(|_| "Could not reach the clipboard.".to_string())
    }
}

/// What is on the clipboard to paste, if anything: a list of files, or text
/// that is nothing but the paths of things that are there, a line each, as
/// Copy Path leaves it.
pub fn read() -> Option<Clip> {
    let mut board = arboard::Clipboard::new().ok()?;
    if let Ok(paths) = board.get().file_list()
        && !paths.is_empty()
    {
        #[cfg(windows)]
        let cut = windows::cut_said();
        #[cfg(not(windows))]
        let cut = false;
        return Some(Clip { paths, cut });
    }
    let text = board.get_text().ok()?;
    paths_in(&text).map(|paths| Clip { paths, cut: false })
}

/// Empties the clipboard, as Explorer does once what was cut has been moved.
pub fn clear() {
    if let Ok(mut c) = arboard::Clipboard::new() {
        let _ = c.clear();
    }
}

/// The paths in text, if every line of it is one to something that is
/// there. Quotes round a line, as Windows' Copy as Path puts them, are
/// let go.
pub fn paths_in(text: &str) -> Option<Vec<PathBuf>> {
    // Not a list of paths, and not worth looking through.
    if text.len() > 256 * 1024 {
        return None;
    }
    let paths: Vec<PathBuf> = text.lines().map(|l| l.trim().trim_matches('"')).filter(|l| !l.is_empty()).map(PathBuf::from).collect();
    (!paths.is_empty() && paths.iter().all(|p| p.is_absolute() && p.symlink_metadata().is_ok())).then_some(paths)
}

/// Puts `sources` in the folder `target`: moved if they were cut, copied if
/// not. A copy into the folder a thing is already in is named as a copy
/// ("notes copy.txt"), as Duplicate does.
///
/// Everything is looked at before anything is done, so a paste that cannot
/// be done does nothing at all: a folder put inside itself, something that
/// has gone, or a move onto a name that is taken (nothing is written over).
pub fn paste(sources: &[PathBuf], target: &Path, cut: bool) -> Result<Pasted, String> {
    let there = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| target.display().to_string());
    for src in sources {
        let Some(name) = src.file_name() else { return Err(format!("{} cannot be pasted.", src.display())) };
        let name = name.to_string_lossy();
        if src.symlink_metadata().is_err() {
            return Err(format!("{name} is no longer there."));
        }
        if target.starts_with(src) {
            return Err(format!("{name} cannot go inside itself."));
        }
        if cut && src.parent() != Some(target) && target.join(&*name).symlink_metadata().is_ok() {
            return Err(format!("There is already a {name} in {there}."));
        }
    }
    let mut done = Pasted::default();
    for src in sources {
        let name = src.file_name().expect("looked at above").to_string_lossy();
        if cut {
            // Already where it is to go.
            if src.parent() == Some(target) {
                continue;
            }
            let dest = target.join(&*name);
            move_one(src, &dest).map_err(|e| format!("{name} could not be moved: {e}"))?;
            done.moved += 1;
            done.made.push(dest);
        } else {
            let dest = free_name(target, &name);
            copy_all(src, &dest).map_err(|e| format!("{name} could not be copied: {e}"))?;
            done.copied += 1;
            done.made.push(dest);
        }
    }
    Ok(done)
}

/// Moves a file or folder. To another drive it cannot simply be renamed,
/// so it is copied and the original taken away once the copy is whole.
fn move_one(src: &Path, dest: &Path) -> std::io::Result<()> {
    // ERROR_NOT_SAME_DEVICE on Windows, EXDEV elsewhere.
    const OTHER_DRIVE: i32 = if cfg!(windows) { 17 } else { 18 };
    match std::fs::rename(src, dest) {
        Err(e) if e.raw_os_error() == Some(OTHER_DRIVE) => {
            if let Err(e) = copy_all(src, dest) {
                // Half a copy is no use to anyone; the original is still whole.
                let _ = remove(dest);
                return Err(e);
            }
            remove(src)
        }
        other => other,
    }
}

fn remove(path: &Path) -> std::io::Result<()> {
    if path.symlink_metadata()?.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) }
}

#[cfg(windows)]
mod windows {
    use std::path::PathBuf;

    use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL, POINT};
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_HDROP;
    use windows_sys::Win32::UI::Shell::DROPFILES;

    /// What Explorer reads to tell a cut from a copy.
    const COPY: u32 = 1;
    const MOVE: u32 = 2;

    fn drop_effect() -> u32 {
        let name: Vec<u16> = "Preferred DropEffect".encode_utf16().chain([0]).collect();
        unsafe { RegisterClipboardFormatW(name.as_ptr()) }
    }

    /// Opens the clipboard, waiting a little if another program has it open.
    fn open() -> bool {
        for _ in 0..10 {
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    /// A block of memory for the clipboard, filled by `fill`.
    fn block(len: usize, fill: impl FnOnce(*mut u8)) -> Option<HGLOBAL> {
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, len);
            if h.is_null() {
                return None;
            }
            let p = GlobalLock(h) as *mut u8;
            if p.is_null() {
                GlobalFree(h);
                return None;
            }
            fill(p);
            GlobalUnlock(h);
            Some(h)
        }
    }

    pub fn put(paths: &[PathBuf], cut: bool) -> Result<(), String> {
        // DROPFILES, then each path in UTF-16 ending in a nul, then one more nul.
        let mut names: Vec<u16> = Vec::new();
        for p in paths {
            let s = p.to_string_lossy();
            names.extend(s.strip_prefix(r"\\?\").unwrap_or(&s).encode_utf16());
            names.push(0);
        }
        names.push(0);
        let header = std::mem::size_of::<DROPFILES>();
        let files = block(header + names.len() * 2, |p| unsafe {
            (p as *mut DROPFILES).write_unaligned(DROPFILES { pFiles: header as u32, pt: POINT { x: 0, y: 0 }, fNC: 0, fWide: 1 });
            std::ptr::copy_nonoverlapping(names.as_ptr(), p.add(header) as *mut u16, names.len());
        })
        .ok_or("Out of memory for the clipboard.")?;
        let effect = block(4, |p| unsafe { (p as *mut u32).write_unaligned(if cut { MOVE } else { COPY }) });
        if !open() {
            unsafe {
                GlobalFree(files);
                if let Some(e) = effect {
                    GlobalFree(e);
                }
            }
            return Err("Another program is holding the clipboard. Try again.".into());
        }
        // Once set, the memory is the clipboard's; only what it refused is freed.
        let placed = unsafe {
            EmptyClipboard();
            let placed = !SetClipboardData(CF_HDROP as u32, files).is_null();
            if !placed {
                GlobalFree(files);
            }
            if let Some(e) = effect
                && SetClipboardData(drop_effect(), e).is_null()
            {
                GlobalFree(e);
            }
            CloseClipboard();
            placed
        };
        if placed { Ok(()) } else { Err("Could not put the files on the clipboard.".into()) }
    }

    /// Whether the files on the clipboard were cut, by Files or by Explorer.
    pub fn cut_said() -> bool {
        if !open() {
            return false;
        }
        unsafe {
            let mut cut = false;
            let h = GetClipboardData(drop_effect());
            if !h.is_null() {
                let p = GlobalLock(h) as *const u32;
                if !p.is_null() {
                    let effect = p.read_unaligned();
                    cut = effect & MOVE != 0 && effect & COPY == 0;
                    GlobalUnlock(h);
                }
            }
            CloseClipboard();
            cut
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("neo-files-clip-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("into/deeper")).unwrap();
        std::fs::write(d.join("notes.txt"), "hi").unwrap();
        d
    }

    #[test]
    fn a_copy_lands_beside_the_original_as_a_copy_and_elsewhere_under_its_name() {
        let d = folder("copy");
        let done = paste(&[d.join("notes.txt")], &d, false).unwrap();
        assert_eq!(done, Pasted { moved: 0, copied: 1, made: vec![d.join("notes copy.txt")] });
        let done = paste(&[d.join("notes.txt")], &d.join("into"), false).unwrap();
        assert_eq!(done.made, [d.join("into/notes.txt")]);
        assert!(d.join("notes.txt").exists(), "a copy leaves the original");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_cut_is_moved_and_one_that_cannot_be_done_does_nothing() {
        let d = folder("cut");
        std::fs::write(d.join("other.txt"), "o").unwrap();
        // A folder into what is inside it: refused, and the file with it is not moved either.
        let err = paste(&[d.join("other.txt"), d.join("into")], &d.join("into/deeper"), true).unwrap_err();
        assert_eq!(err, "into cannot go inside itself.");
        assert!(d.join("other.txt").exists());
        // Onto a name that is taken: nothing is written over.
        std::fs::write(d.join("into/notes.txt"), "older").unwrap();
        assert_eq!(paste(&[d.join("notes.txt")], &d.join("into"), true).unwrap_err(), "There is already a notes.txt in into.");
        std::fs::remove_file(d.join("into/notes.txt")).unwrap();
        let done = paste(&[d.join("notes.txt"), d.join("other.txt")], &d.join("into"), true).unwrap();
        assert_eq!((done.moved, done.copied), (2, 0));
        assert!(!d.join("notes.txt").exists() && d.join("into/notes.txt").exists());
        // Cut and pasted where it already is: nothing happens.
        assert_eq!(paste(&[d.join("into/notes.txt")], &d.join("into"), true).unwrap(), Pasted::default());
        // Gone since it was cut.
        assert_eq!(paste(&[d.join("notes.txt")], &d, true).unwrap_err(), "notes.txt is no longer there.");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn text_is_pasted_only_if_every_line_is_a_path_to_something_there() {
        let d = folder("text");
        let notes = d.join("notes.txt");
        assert_eq!(paths_in(&format!("\"{}\"\r\n{}\n", notes.display(), d.join("into").display())), Some(vec![notes.clone(), d.join("into")]));
        assert_eq!(paths_in(&format!("{}\nhello", notes.display())), None);
        assert_eq!(paths_in("notes.txt"), None, "a name alone is not a path");
        assert_eq!(paths_in(""), None);
        std::fs::remove_dir_all(d).unwrap();
    }
}
