//! Compressing files into an archive, and taking them out again.
//!
//! Everything is done here, with no program of the system's: the
//! same formats on every platform. Archives are made as ZIP, 7z or a tar
//! file compressed with gzip, xz or zstd; they are read in those and as a
//! plain tar, tar.bz2, and a single file compressed by gzip, bzip2, xz or
//! zstd.
//!
//! Neither is left half done in sight: an archive is written under a
//! hidden name and given its own when it is finished, and an archive is
//! extracted into a hidden folder first, so a failure leaves nothing.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

/// What an archive is made as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Zip,
    SevenZ,
    TarGz,
    TarXz,
    TarZst,
}

impl Format {
    pub const ALL: [Format; 5] = [Format::Zip, Format::SevenZ, Format::TarGz, Format::TarXz, Format::TarZst];

    /// The extension an archive of this kind is given, with its dot.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Zip => ".zip",
            Format::SevenZ => ".7z",
            Format::TarGz => ".tar.gz",
            Format::TarXz => ".tar.xz",
            Format::TarZst => ".tar.zst",
        }
    }

    /// What it is called in the window.
    pub fn label(self) -> &'static str {
        match self {
            Format::Zip => "ZIP",
            Format::SevenZ => "7z",
            Format::TarGz => "tar.gz",
            Format::TarXz => "tar.xz",
            Format::TarZst => "tar.zst",
        }
    }

    /// A line on what it is good for.
    pub fn about(self) -> &'static str {
        match self {
            Format::Zip => "Opens anywhere, with nothing to install.",
            Format::SevenZ => "Smaller, and slower to make. Windows 11 opens it; elsewhere it may need an app.",
            Format::TarGz => "The usual on Linux and for source code.",
            Format::TarXz => "Smaller than tar.gz, and slower to make.",
            Format::TarZst => "Quick to make and to open, and nearly as small as tar.xz.",
        }
    }
}

/// How a tar file is compressed, if at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Squeeze {
    None,
    Gz,
    Bz2,
    Xz,
    Zst,
}

/// What kind of archive a file is, by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Zip,
    SevenZ,
    Tar(Squeeze),
    /// One file compressed on its own, as `notes.txt.gz`.
    Single(Squeeze),
}

/// The kind of archive `path` is named as, and its name without the
/// archive's extension: what is extracted from it is called that.
fn kind(path: &Path) -> Option<(Kind, String)> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let lower = name.to_lowercase();
    const ENDINGS: [(&str, Kind); 16] = [
        (".tar.gz", Kind::Tar(Squeeze::Gz)),
        (".tgz", Kind::Tar(Squeeze::Gz)),
        (".tar.bz2", Kind::Tar(Squeeze::Bz2)),
        (".tbz2", Kind::Tar(Squeeze::Bz2)),
        (".tbz", Kind::Tar(Squeeze::Bz2)),
        (".tar.xz", Kind::Tar(Squeeze::Xz)),
        (".txz", Kind::Tar(Squeeze::Xz)),
        (".tar.zst", Kind::Tar(Squeeze::Zst)),
        (".tzst", Kind::Tar(Squeeze::Zst)),
        (".tar", Kind::Tar(Squeeze::None)),
        (".zip", Kind::Zip),
        (".7z", Kind::SevenZ),
        (".gz", Kind::Single(Squeeze::Gz)),
        (".bz2", Kind::Single(Squeeze::Bz2)),
        (".xz", Kind::Single(Squeeze::Xz)),
        (".zst", Kind::Single(Squeeze::Zst)),
    ];
    let (ending, kind) = ENDINGS.iter().find(|(ending, _)| lower.ends_with(ending) && lower.len() > ending.len())?;
    Some((*kind, name[..name.len() - ending.len()].to_owned()))
}

/// Whether Files can take things out of `path`.
pub fn can_extract(path: &Path) -> bool {
    path.is_file() && kind(path).is_some()
}

/// The name an archive of `sources` is offered under, before its
/// extension: the one thing's name, or "Archive" for several.
pub fn suggested_name(sources: &[PathBuf]) -> String {
    match sources {
        [one] => {
            let name = one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            // A file's own extension goes: "report.pdf" makes "report.zip".
            match one.is_dir() {
                true => name,
                false => one.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(name),
            }
        }
        _ => "Archive".to_owned(),
    }
}

/// `base` followed by `ext` in `dir`, or failing that "base 2", "base 3"
/// and so on: a name nothing has yet.
fn free(dir: &Path, base: &str, ext: &str) -> PathBuf {
    (1..).map(|n| dir.join(if n == 1 { format!("{base}{ext}") } else { format!("{base} {n}{ext}") })).find(|p| p.symlink_metadata().is_err()).expect("some number is free")
}

/// A hidden name beside `beside`, for work not yet finished.
fn unfinished(dir: &Path, name: &str) -> PathBuf {
    free(dir, &format!(".{name}.unfinished-{}", std::process::id()), "")
}

/// Makes an archive of `sources` in `dir`, named `name` with the format's
/// extension (or another name if that is taken), and gives its path.
/// Each source goes in at the top of the archive, a folder with all it holds.
pub fn compress(sources: &[PathBuf], dir: &Path, name: &str, format: Format) -> io::Result<PathBuf> {
    let name = name.trim();
    if name.is_empty() || name.contains(['/', '\\', '\0']) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "The archive needs a name, with no slash in it."));
    }
    if sources.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "There is nothing to compress."));
    }
    let out = free(dir, name, format.extension());
    let work = unfinished(dir, &format!("{name}{}", format.extension()));
    let made = match format {
        Format::Zip => zip_up(sources, &work),
        Format::SevenZ => seven_up(sources, &work),
        Format::TarGz | Format::TarXz | Format::TarZst => tar_up(sources, &work, format),
    };
    match made.and_then(|()| std::fs::rename(&work, &out)) {
        Ok(()) => Ok(out),
        Err(e) => {
            let _ = std::fs::remove_file(&work);
            Err(e)
        }
    }
}

/// Every file, folder and link under `source`, with its name in the archive,
/// `/` between the parts, parents before what they hold.
fn walk(source: &Path) -> io::Result<Vec<(PathBuf, String)>> {
    let top = source.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{} has no name to put it under", source.display())))?;
    let mut out = vec![];
    let mut stack = vec![(source.to_path_buf(), top)];
    while let Some((path, name)) = stack.pop() {
        let meta = path.symlink_metadata()?;
        out.push((path.clone(), name.clone()));
        if meta.is_dir() {
            let mut inner: Vec<_> = std::fs::read_dir(&path)?.collect::<io::Result<Vec<_>>>()?;
            // Backwards, so they come off the stack in order.
            inner.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
            for e in inner {
                stack.push((e.path(), format!("{name}/{}", e.file_name().to_string_lossy())));
            }
        }
    }
    Ok(out)
}

fn zip_up(sources: &[PathBuf], to: &Path) -> io::Result<()> {
    use zip::write::SimpleFileOptions;
    let mut zip = zip::ZipWriter::new(BufWriter::new(File::create(to)?)).set_auto_large_file();
    for source in sources {
        for (path, name) in walk(source)? {
            let meta = path.symlink_metadata()?;
            let mut options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            if let Some(when) = meta.modified().ok().and_then(zip_time) {
                options = options.last_modified_time(when);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                options = options.unix_permissions(meta.permissions().mode() & 0o7777);
            }
            if meta.is_symlink() {
                zip.add_symlink(name, std::fs::read_link(&path)?.to_string_lossy(), options)?;
            } else if meta.is_dir() {
                zip.add_directory(format!("{name}/"), options)?;
            } else {
                // Already compressed: stored as it is, which is as small and far quicker.
                if already_squeezed(&path) {
                    options = options.compression_method(zip::CompressionMethod::Stored);
                }
                zip.start_file(name, options.large_file(meta.len() > u32::MAX as u64))?;
                io::copy(&mut File::open(&path)?, &mut zip)?;
            }
        }
    }
    zip.finish()?.flush()
}

/// A file's time as a ZIP file holds it: the local time on the clock, to two seconds.
fn zip_time(t: std::time::SystemTime) -> Option<zip::DateTime> {
    zip::DateTime::try_from(chrono::DateTime::<chrono::Local>::from(t).naive_local()).ok()
}

/// Whether a file is of a kind that compressing again would not shrink.
fn already_squeezed(path: &Path) -> bool {
    const KINDS: &[&str] = &["zip", "7z", "gz", "tgz", "xz", "txz", "bz2", "zst", "rar", "jpg", "jpeg", "png", "gif", "webp", "heic", "avif", "mp4", "mov", "mkv", "webm", "avi", "mp3", "m4a", "aac", "ogg", "opus", "flac", "docx", "xlsx", "pptx", "jar", "apk", "dmg", "iso"];
    path.extension().is_some_and(|e| KINDS.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

fn seven_up(sources: &[PathBuf], to: &Path) -> io::Result<()> {
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter};
    let seven = |e: sevenz_rust2::Error| io::Error::other(e.to_string());
    let mut archive = ArchiveWriter::new(File::create(to)?).map_err(seven)?;
    for source in sources {
        let (mut entries, mut files) = (vec![], vec![]);
        for (path, name) in walk(source)? {
            let meta = path.symlink_metadata()?;
            // 7z keeps no links of its own; what one points to is left out.
            if meta.is_symlink() {
                continue;
            }
            let entry = ArchiveEntry::from_path(&path, name);
            if meta.is_dir() {
                archive.push_archive_entry::<&[u8]>(entry, None).map_err(seven)?;
            } else {
                entries.push(entry);
                files.push(sevenz_rust2::SourceReader::from(Later::Closed(path)));
            }
        }
        // The files of each source compressed as one, which makes 7z small.
        if !entries.is_empty() {
            archive.push_archive_entries(entries, files).map_err(seven)?;
        }
    }
    archive.finish()?.flush()
}

/// A file opened only when it is first read, and closed when it has all
/// been, so a folder of many thousands is not all open at once.
enum Later {
    Closed(PathBuf),
    Open(BufReader<File>),
    Done,
}

impl Read for Later {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self {
                Later::Closed(path) => *self = Later::Open(BufReader::new(File::open(&*path)?)),
                Later::Open(file) => {
                    let n = file.read(buf)?;
                    if n == 0 && !buf.is_empty() {
                        *self = Later::Done;
                    }
                    return Ok(n);
                }
                Later::Done => return Ok(0),
            }
        }
    }
}

fn tar_up(sources: &[PathBuf], to: &Path, format: Format) -> io::Result<()> {
    let file = BufWriter::new(File::create(to)?);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
    let squeezed: Box<dyn Finish> = match format {
        Format::TarGz => Box::new(flate2::write::GzEncoder::new(file, flate2::Compression::default())),
        Format::TarXz => {
            // Shared out between threads a block at a time, of the size the
            // xz program uses at this setting: three times its dictionary.
            let mut options = lzma_rust2::XzOptions::with_preset(6);
            options.set_block_size(std::num::NonZeroU64::new(24 << 20));
            Box::new(lzma_rust2::XzWriterMt::new(file, options, threads)?)
        }
        Format::TarZst => {
            let mut z = zstd::stream::write::Encoder::new(file, 0)?;
            z.multithread(threads)?;
            Box::new(z)
        }
        Format::Zip | Format::SevenZ => unreachable!("not a tar file"),
    };
    let mut tar = tar::Builder::new(squeezed);
    // Links go in as links, not as copies of what they point to.
    tar.follow_symlinks(false);
    for source in sources {
        let name = source.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{} has no name to put it under", source.display())))?;
        if source.symlink_metadata()?.is_dir() {
            tar.append_dir_all(name, source)?;
        } else {
            tar.append_path_with_name(source, name)?;
        }
    }
    tar.into_inner()?.finish()
}

/// A compressing writer that is finished by being told so.
trait Finish: Write {
    fn finish(self: Box<Self>) -> io::Result<()>;
}

impl<W: Write> Finish for flate2::write::GzEncoder<W> {
    fn finish(self: Box<Self>) -> io::Result<()> {
        (*self).finish()?.flush()
    }
}

impl<W: Write> Finish for lzma_rust2::XzWriterMt<W> {
    fn finish(self: Box<Self>) -> io::Result<()> {
        (*self).finish()?.flush()
    }
}

impl<W: Write> Finish for zstd::stream::write::Encoder<'static, W> {
    fn finish(self: Box<Self>) -> io::Result<()> {
        (*self).finish()?.flush()
    }
}

/// Takes everything out of the archive `path` into `dir`, and gives the
/// path of what came out. One thing at the top of the archive comes out as
/// it is; several go in a folder named after the archive, so they do not
/// spill over what is already there. Taken names are not overwritten.
pub fn extract(path: &Path, dir: &Path) -> io::Result<PathBuf> {
    let (kind, stem) = kind(path).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "This is not a kind of archive Files can open."))?;
    let work = unfinished(dir, &stem);
    std::fs::create_dir(&work)?;
    let result = unpack(path, kind, &stem, &work).and_then(|()| {
        let inside: Vec<_> = std::fs::read_dir(&work)?.collect::<io::Result<Vec<_>>>()?;
        match inside.as_slice() {
            [one] => {
                let name = one.file_name().to_string_lossy().into_owned();
                // "name 2.txt", not "name.txt 2", for a file.
                let to = match (one.path().is_dir(), name.rfind('.').filter(|&i| i > 0)) {
                    (false, Some(dot)) => free(dir, &name[..dot], &name[dot..]),
                    _ => free(dir, &name, ""),
                };
                std::fs::rename(one.path(), &to)?;
                std::fs::remove_dir(&work)?;
                Ok(to)
            }
            [] => Err(io::Error::new(io::ErrorKind::InvalidData, "The archive is empty.")),
            _ => {
                let to = free(dir, &stem, "");
                std::fs::rename(&work, &to)?;
                Ok(to)
            }
        }
    });
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&work);
    }
    result
}

fn unpack(path: &Path, kind: Kind, stem: &str, into: &Path) -> io::Result<()> {
    match kind {
        Kind::Zip => {
            let mut zip = zip::ZipArchive::new(BufReader::new(File::open(path)?))?;
            // Names that would reach outside `into` are refused by the crate.
            zip.extract(into)?;
            Ok(())
        }
        Kind::SevenZ => sevenz_rust2::decompress_file(path, into).map_err(|e| io::Error::other(e.to_string())),
        Kind::Tar(squeeze) => {
            let mut tar = tar::Archive::new(unsqueeze(File::open(path)?, squeeze)?);
            tar.set_preserve_mtime(true);
            // `unpack` skips any name that would reach outside `into`.
            tar.unpack(into)
        }
        Kind::Single(squeeze) => {
            let mut out = BufWriter::new(File::create(into.join(stem))?);
            io::copy(&mut unsqueeze(File::open(path)?, squeeze)?, &mut out)?;
            out.flush()
        }
    }
}

/// `file` as it was before it was compressed.
fn unsqueeze(file: File, squeeze: Squeeze) -> io::Result<Box<dyn Read>> {
    let file = BufReader::new(file);
    Ok(match squeeze {
        Squeeze::None => Box::new(file),
        // Several gzip streams one after another are one file, as gunzip reads them.
        Squeeze::Gz => Box::new(flate2::bufread::MultiGzDecoder::new(file)),
        Squeeze::Bz2 => Box::new(bzip2::bufread::MultiBzDecoder::new(file)),
        Squeeze::Xz => Box::new(lzma_rust2::XzReader::new(file, true)),
        Squeeze::Zst => Box::new(zstd::stream::read::Decoder::with_buffer(file)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("neo-files-archive-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A folder with a file at the top, one further in and an empty folder,
    /// and a file beside it.
    fn things(dir: &Path) -> Vec<PathBuf> {
        let folder = dir.join("Photos");
        std::fs::create_dir_all(folder.join("Summer")).unwrap();
        std::fs::create_dir_all(folder.join("Empty")).unwrap();
        std::fs::write(folder.join("list.txt"), "one\ntwo\n").unwrap();
        std::fs::write(folder.join("Summer").join("beach.txt"), "sand ".repeat(1000)).unwrap();
        std::fs::write(dir.join("notes.md"), "# Notes\n").unwrap();
        vec![folder, dir.join("notes.md")]
    }

    #[test]
    fn every_format_comes_back_as_it_went_in() {
        for format in Format::ALL {
            let dir = scratch(format.label());
            let sources = things(&dir);
            let made = compress(&sources, &dir, "Archive", format).unwrap();
            assert_eq!(made, dir.join(format!("Archive{}", format.extension())));
            let out = dir.join("out");
            std::fs::create_dir(&out).unwrap();
            // Two things at the top, so they come out in a folder of the archive's name.
            let got = extract(&made, &out).unwrap();
            assert_eq!(got, out.join("Archive"), "{format:?}");
            assert_eq!(std::fs::read_to_string(got.join("Photos/Summer/beach.txt")).unwrap(), "sand ".repeat(1000), "{format:?}");
            assert_eq!(std::fs::read_to_string(got.join("Photos/list.txt")).unwrap(), "one\ntwo\n", "{format:?}");
            assert_eq!(std::fs::read_to_string(got.join("notes.md")).unwrap(), "# Notes\n", "{format:?}");
            assert!(got.join("Photos/Empty").is_dir(), "{format:?}: an empty folder is kept");
            // Nothing unfinished is left lying about.
            let hidden: Vec<_> = std::fs::read_dir(&dir).unwrap().chain(std::fs::read_dir(&out).unwrap()).flatten().filter(|e| e.file_name().to_string_lossy().starts_with('.')).collect();
            assert!(hidden.is_empty(), "{format:?}: {hidden:?}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn one_thing_comes_out_as_itself_beside_what_is_there() {
        let dir = scratch("one");
        let sources = things(&dir);
        let made = compress(&sources[..1], &dir, &suggested_name(&sources[..1]), Format::Zip).unwrap();
        assert_eq!(made, dir.join("Photos.zip"));
        // The folder is still there, so what comes out is given another name.
        assert_eq!(extract(&made, &dir).unwrap(), dir.join("Photos 2"));
        assert!(dir.join("Photos 2/Summer/beach.txt").is_file());
        // A second archive of the same is not written over the first.
        assert_eq!(compress(&sources[..1], &dir, "Photos", Format::Zip).unwrap(), dir.join("Photos 2.zip"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_compressed_on_its_own_comes_back() {
        let dir = scratch("single");
        let text = "line\n".repeat(500);
        for (ext, squeezed) in [
            ("gz", {
                let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
                e.write_all(text.as_bytes()).unwrap();
                e.finish().unwrap()
            }),
            ("zst", zstd::encode_all(text.as_bytes(), 0).unwrap()),
            ("bz2", {
                let mut e = bzip2::write::BzEncoder::new(vec![], bzip2::Compression::default());
                e.write_all(text.as_bytes()).unwrap();
                e.finish().unwrap()
            }),
        ] {
            let path = dir.join(format!("log.txt.{ext}"));
            std::fs::write(&path, squeezed).unwrap();
            assert!(can_extract(&path));
            let got = extract(&path, &dir).unwrap();
            assert_eq!(std::fs::read_to_string(&got).unwrap(), text, "{ext}");
            std::fs::remove_file(got).unwrap();
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn archives_are_known_by_their_names() {
        assert_eq!(kind(Path::new("a/src.tar.gz")), Some((Kind::Tar(Squeeze::Gz), "src".into())));
        assert_eq!(kind(Path::new("Backup.TGZ")), Some((Kind::Tar(Squeeze::Gz), "Backup".into())));
        assert_eq!(kind(Path::new("photos.7z")), Some((Kind::SevenZ, "photos".into())));
        assert_eq!(kind(Path::new("log.txt.zst")), Some((Kind::Single(Squeeze::Zst), "log.txt".into())));
        assert_eq!(kind(Path::new(".zip")), None, "a name that is only the extension");
        assert_eq!(kind(Path::new("notes.txt")), None);
        assert_eq!(suggested_name(&[PathBuf::from("/x/report.pdf")]), "report");
        assert_eq!(suggested_name(&[PathBuf::from("/x/a"), PathBuf::from("/x/b")]), "Archive");
    }

    #[test]
    fn a_broken_archive_leaves_nothing_behind() {
        let dir = scratch("broken");
        let path = dir.join("bad.zip");
        std::fs::write(&path, b"PK\x03\x04 not really").unwrap();
        assert!(extract(&path, &dir).is_err());
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from("bad.zip")]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
