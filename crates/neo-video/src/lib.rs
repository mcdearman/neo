//! Video playback behind one interface, with two ways of doing it. Used by
//! Videos, and by NeoCap to play back what it has recorded.
//!
//! - The system's player, on macOS: AVFoundation, through `mac_player.m`.
//!   It decodes with hardware help, plays the sound, and seeks exactly,
//!   but reads only the kinds of file Apple's software does.
//! - `ffmpeg`, everywhere: it decodes frames into a pipe. The sound is
//!   decoded by it too and played here on Windows, and by `ffplay`
//!   elsewhere. Pausing and seeking start again at the new position. It
//!   reads everything. A Neo session would use PipeWire and GStreamer
//!   instead.
//!
//! On macOS a file the system reads is played by the system, and
//! anything else, or anything the system turns out not to manage, by
//! `ffmpeg`. Elsewhere it is always `ffmpeg`.

use std::path::{Path, PathBuf};

use neo::{Color, Cx, CursorIcon, DrawCx, Event, EventCx, Image, Length, Limits, PointerButton, Rect, Size, Status as Handled, Widget};

/// Frames wider than this are scaled down as they are decoded.
const MAX_WIDTH: i32 = 1920;

/// Whether the file is ready to play.
// ffmpeg reports problems when the file is opened, so only the system's
// player loads later.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Loading,
    Ready,
    Failed(String),
}

/// Lets a headless run make progress. Windowed apps never need it.
pub fn pump(seconds: f64) {
    #[cfg(target_os = "macos")]
    system::pump(seconds);
    #[cfg(not(target_os = "macos"))]
    std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
}

/// The kinds of file the system's own player reads. Anything else goes
/// straight to ffmpeg, without waiting for the system to give up on it.
#[cfg(target_os = "macos")]
const SYSTEM_READS: &[&str] = &["mov", "mp4", "m4v", "3gp", "3g2", "qt"];

enum Backend {
    #[cfg(target_os = "macos")]
    System(system::Player),
    Ffmpeg(ff::Player),
}

/// An open video, played by whichever of the two can. Use it from the
/// main thread only.
pub struct Player {
    /// Kept for handing the file to the other player.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    path: PathBuf,
    backend: Backend,
}

/// Does the same thing with whichever player is behind it.
macro_rules! either {
    ($self:expr, $p:ident => $body:expr) => {
        match &mut $self.backend {
            #[cfg(target_os = "macos")]
            Backend::System($p) => $body,
            Backend::Ffmpeg($p) => $body,
        }
    };
}

/// The same, for what only looks.
macro_rules! either_ref {
    ($self:expr, $p:ident => $body:expr) => {
        match &$self.backend {
            #[cfg(target_os = "macos")]
            Backend::System($p) => $body,
            Backend::Ffmpeg($p) => $body,
        }
    };
}

impl Player {
    pub fn open(path: &Path) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        if neo_desktop::fs::has_extension(path, SYSTEM_READS) {
            return system::Player::open(path).map(|p| Self { path: path.to_path_buf(), backend: Backend::System(p) });
        }
        ff::Player::open(path).map(|p| Self { path: path.to_path_buf(), backend: Backend::Ffmpeg(p) })
    }

    /// Which of the two is playing it, for saying so.
    pub fn by_ffmpeg(&self) -> bool {
        matches!(self.backend, Backend::Ffmpeg(_))
    }

    /// Whether the file is ready. A file the system's player gives up on
    /// is handed to ffmpeg, which reads more, before it is called a failure.
    pub fn status(&mut self) -> Status {
        let status = either_ref!(self, p => p.status());
        #[cfg(target_os = "macos")]
        if let (Status::Failed(why), Backend::System(_)) = (&status, &self.backend) {
            return match ff::Player::open(&self.path) {
                Ok(p) => {
                    self.backend = Backend::Ffmpeg(p);
                    Status::Ready
                }
                // What the system said is the more telling of the two.
                Err(_) => Status::Failed(why.clone()),
            };
        }
        status
    }

    pub fn set_playing(&mut self, playing: bool) {
        either!(self, p => p.set_playing(playing))
    }

    pub fn playing(&self) -> bool {
        either_ref!(self, p => p.playing())
    }

    pub fn seek(&mut self, seconds: f64) {
        either!(self, p => p.seek(seconds))
    }

    pub fn position(&self) -> f64 {
        either_ref!(self, p => p.position())
    }

    pub fn duration(&self) -> Option<f64> {
        either_ref!(self, p => p.duration())
    }

    pub fn set_volume(&mut self, volume: f32) {
        either!(self, p => p.set_volume(volume))
    }

    /// Quarter turns clockwise to draw frames with, for video recorded sideways.
    pub fn turns(&self) -> u8 {
        either_ref!(self, p => p.turns())
    }

    /// The frame for this moment, if it differs from the last one given.
    /// Pass the previous frame so its texture is reused.
    pub fn frame(&mut self, previous: Option<&Image>) -> Option<Image> {
        either!(self, p => p.frame(previous))
    }
}

/// Where a frame of `image` size is drawn in `bounds`: as large as fits, centred.
pub fn fit(image: Size, bounds: Rect) -> Rect {
    if image.w <= 0.0 || image.h <= 0.0 {
        return bounds;
    }
    let scale = (bounds.w / image.w).min(bounds.h / image.h);
    let (w, h) = (image.w * scale, image.h * scale);
    Rect::new(bounds.x + (bounds.w - w) * 0.5, bounds.y + (bounds.h - h) * 0.5, w, h)
}

/// The picture: the current frame on black, filling what room it is given.
pub struct Screen<M> {
    frame: Option<Image>,
    turns: u8,
    /// Said when it is clicked: to play or pause.
    click: M,
}

impl<M> Screen<M> {
    pub fn new(frame: Option<Image>, turns: u8, click: M) -> Self {
        Self { frame, turns, click }
    }
}

impl<M: Clone> Widget<M> for Screen<M> {
    fn width(&self) -> Length {
        Length::Fill
    }

    fn height(&self) -> Length {
        Length::Fill
    }

    fn layout(&mut self, _cx: &mut Cx, limits: Limits) -> Size {
        limits.max
    }

    fn draw(&self, cx: &mut DrawCx) {
        let b = cx.bounds();
        cx.scene.fill(b, 0.0, Color::BLACK, None);
        if let Some(frame) = &self.frame {
            let (w, h) = (frame.width() as f32, frame.height() as f32);
            // Turned on its side, the frame's height becomes its width.
            let shown = if self.turns % 2 == 1 { Size::new(h, w) } else { Size::new(w, h) };
            cx.scene.push_clip(b);
            cx.scene.image_turned(frame, fit(shown, b), self.turns);
            cx.scene.pop_clip();
        }
        cx.scene.push_layer();
    }

    fn event(&mut self, cx: &mut EventCx<M>, event: &Event) -> Handled {
        let b = cx.bounds();
        match event {
            Event::PointerMoved { pos } if b.contains(*pos) => {
                cx.set_cursor(CursorIcon::Pointer);
                Handled::Ignored
            }
            Event::PointerPressed { pos, button: PointerButton::Primary } if b.contains(*pos) => {
                cx.emit(self.click.clone());
                Handled::Captured
            }
            _ => Handled::Ignored,
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::*;
    use std::ffi::{c_char, c_int, c_void, CString};

    unsafe extern "C" {
        fn neo_player_open(path: *const c_char, max_width: c_int) -> *mut c_void;
        fn neo_player_close(handle: *mut c_void);
        fn neo_player_status(handle: *mut c_void) -> c_int;
        fn neo_player_error(handle: *mut c_void, out: *mut c_char, len: c_int);
        fn neo_player_set_playing(handle: *mut c_void, playing: c_int);
        fn neo_player_playing(handle: *mut c_void) -> c_int;
        fn neo_player_seek(handle: *mut c_void, seconds: f64);
        fn neo_player_time(handle: *mut c_void) -> f64;
        fn neo_player_duration(handle: *mut c_void) -> f64;
        fn neo_player_set_volume(handle: *mut c_void, volume: f32);
        fn neo_player_turns(handle: *mut c_void) -> c_int;
        fn neo_player_next_frame(handle: *mut c_void, width: *mut c_int, height: *mut c_int) -> c_int;
        fn neo_player_copy_frame(handle: *mut c_void, rgba: *mut u8);
        fn neo_player_pump(seconds: f64);
    }

    /// Lets the system player make progress when no window is running the
    /// main loop, as in headless screenshots.
    pub fn pump(seconds: f64) {
        // SAFETY: runs the main run loop from the main thread.
        unsafe { neo_player_pump(seconds) }
    }

    /// An open video. Use it from the main thread only.
    pub struct Player(*mut c_void);

    // SAFETY (all calls below): the handle came from neo_player_open, is
    // closed only in Drop, and is used from the thread that owns the Player.
    impl Player {
        pub fn open(path: &Path) -> Result<Self, String> {
            let c = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| "The file's name cannot be used.".to_string())?;
            let handle = unsafe { neo_player_open(c.as_ptr(), MAX_WIDTH) };
            if handle.is_null() { Err("The video could not be opened.".into()) } else { Ok(Self(handle)) }
        }

        pub fn status(&self) -> Status {
            match unsafe { neo_player_status(self.0) } {
                1 => Status::Ready,
                2 => {
                    let mut buf = [0u8; 512];
                    unsafe { neo_player_error(self.0, buf.as_mut_ptr().cast(), buf.len() as c_int) };
                    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
                    Status::Failed(String::from_utf8_lossy(&buf[..end]).into_owned())
                }
                _ => Status::Loading,
            }
        }

        pub fn set_playing(&mut self, playing: bool) {
            unsafe { neo_player_set_playing(self.0, playing as c_int) }
        }

        pub fn playing(&self) -> bool {
            unsafe { neo_player_playing(self.0) != 0 }
        }

        pub fn seek(&mut self, seconds: f64) {
            unsafe { neo_player_seek(self.0, seconds.max(0.0)) }
        }

        pub fn position(&self) -> f64 {
            unsafe { neo_player_time(self.0) }
        }

        pub fn duration(&self) -> Option<f64> {
            let d = unsafe { neo_player_duration(self.0) };
            (d > 0.0).then_some(d)
        }

        pub fn set_volume(&mut self, volume: f32) {
            unsafe { neo_player_set_volume(self.0, volume.clamp(0.0, 1.0)) }
        }

        /// Quarter turns clockwise to draw frames with, for video recorded sideways.
        pub fn turns(&self) -> u8 {
            (unsafe { neo_player_turns(self.0) }).rem_euclid(4) as u8
        }

        /// The frame for this moment, if it differs from the last one given.
        /// Pass the previous frame so its texture is reused.
        pub fn frame(&mut self, previous: Option<&Image>) -> Option<Image> {
            let (mut w, mut h) = (0, 0);
            if unsafe { neo_player_next_frame(self.0, &mut w, &mut h) } == 0 || w <= 0 || h <= 0 {
                return None;
            }
            let mut pixels = vec![0u8; w as usize * h as usize * 4];
            unsafe { neo_player_copy_frame(self.0, pixels.as_mut_ptr()) };
            Some(match previous {
                Some(p) => p.next_frame(w as u32, h as u32, pixels),
                None => Image::frame(w as u32, h as u32, pixels),
            })
        }
    }

    impl Drop for Player {
        fn drop(&mut self) {
            unsafe { neo_player_close(self.0) }
        }
    }
}

mod ff {
    use super::*;
    use std::io::Read;
    use std::process::{Child, Stdio};
    use std::sync::mpsc::{Receiver, TryRecvError};
    use std::time::Instant;

    /// Pictures a second at most: what a screen recording has, and what a
    /// screen shows.
    const MAX_FPS: f64 = 60.0;
    /// Pictures decoded ahead of the one on the screen. Each is several
    /// megabytes, and ffmpeg waits when there is no room for another.
    const AHEAD: usize = 4;

    /// What `ffprobe` says about the file.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub(super) struct Info {
        pub width: u32,
        pub height: u32,
        pub fps: f64,
        pub duration: f64,
        /// Quarter turns clockwise stored by the camera.
        pub turns: u8,
    }

    /// Parses `key=value` lines from `ffprobe -of default=noprint_wrappers=1`.
    pub(super) fn parse_info(text: &str) -> Option<Info> {
        let mut info = Info { fps: 30.0, ..Default::default() };
        for line in text.lines() {
            let Some((key, value)) = line.trim().split_once('=') else { continue };
            match key {
                "width" => info.width = value.parse().ok()?,
                "height" => info.height = value.parse().ok()?,
                "r_frame_rate" => {
                    // A fraction such as 30000/1001.
                    let (n, d) = value.split_once('/').unwrap_or((value, "1"));
                    let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
                    if n > 0.0 && d > 0.0 {
                        info.fps = (n / d).clamp(1.0, 120.0);
                    }
                }
                "duration" => info.duration = value.parse().unwrap_or(0.0),
                // The rotation that shows the video upright, anticlockwise.
                "rotation" => info.turns = (-(value.parse::<f64>().unwrap_or(0.0)) / 90.0).round().rem_euclid(4.0) as u8,
                _ => {}
            }
        }
        (info.width > 0 && info.height > 0).then_some(info)
    }

    /// The names of the sound tracks, from `ffprobe -of compact=p=0`: a
    /// line to each, empty where a track has no name.
    pub(super) fn parse_tracks(text: &str) -> Vec<String> {
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|line| {
                let tag = |name: &str| line.trim().split('|').find_map(|f| f.strip_prefix(name)).map(str::to_owned);
                // A Matroska track's name is its title; an MPEG-4 one's, its handler's.
                tag("tag:title=").or_else(|| tag("tag:handler_name=")).unwrap_or_default()
            })
            .collect()
    }

    /// Which of the sound tracks are played, by their place among them.
    /// NeoCap records the computer's sound and the microphone each on its
    /// own, after a first track with both together: that one is all there
    /// is to play. Where there is no such track the two are mixed here, so
    /// that both are heard. Anything else, such as a film in two
    /// languages, has its first track played.
    pub(super) fn heard(tracks: &[String]) -> Vec<usize> {
        if tracks.is_empty() {
            return vec![];
        }
        if let Some(i) = tracks.iter().position(|n| n == "Everything") {
            return vec![i];
        }
        if tracks.len() > 1 && tracks.iter().all(|n| n == "Computer sound" || n == "Microphone") {
            return (0..tracks.len()).collect();
        }
        vec![0]
    }

    /// What tells ffmpeg to give out those tracks as one sound.
    pub(super) fn sound_mapping(heard: &[usize]) -> Vec<String> {
        match heard {
            [] => vec![],
            [one] => vec!["-map".into(), format!("0:a:{one}")],
            several => {
                let inputs: String = several.iter().map(|i| format!("[0:a:{i}]")).collect();
                vec!["-filter_complex".into(), format!("{inputs}amix=inputs={}:duration=longest:normalize=0[sound]", several.len()), "-map".into(), "[sound]".into()]
            }
        }
    }

    /// The size frames are decoded at: no wider than the limit, and even.
    pub(super) fn output_size(info: &Info) -> (u32, u32) {
        let w = info.width.min(MAX_WIDTH as u32);
        let h = (info.height as f64 * w as f64 / info.width as f64).round() as u32;
        ((w & !1).max(2), (h & !1).max(2))
    }

    fn missing(e: std::io::Error, tool: &str) -> String {
        if e.kind() == std::io::ErrorKind::NotFound { format!("Playing video needs {tool}, which is not installed.") } else { format!("Could not run {tool}: {e}") }
    }

    fn probe(path: &Path, args: &[&str]) -> Result<String, String> {
        let out = neo_desktop::command(neo_desktop::fs::tool("ffprobe")).args(["-v", "error"]).args(args).arg(path).output().map_err(|e| missing(e, "ffmpeg"))?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn end(mut child: Child) {
        let _ = child.kill();
        let _ = child.wait();
    }

    /// `ffmpeg` decoding pictures from some point on, and the pictures it
    /// has ready, each with the moment it is for.
    struct Pictures {
        child: Option<Child>,
        ready: Receiver<(f64, Vec<u8>)>,
        /// One taken from `ready` whose moment has not come.
        next: Option<(f64, Vec<u8>)>,
        /// Nothing more is coming.
        over: bool,
    }

    impl Drop for Pictures {
        fn drop(&mut self) {
            if let Some(child) = self.child.take() {
                end(child);
            }
        }
    }

    pub struct Player {
        path: PathBuf,
        info: Info,
        size: (u32, u32),
        /// The sound tracks played: see [`heard`].
        heard: Vec<usize>,
        /// Where playback last started or stopped, in seconds.
        base: f64,
        playing: bool,
        /// When the clock started, where there is no sound to keep time
        /// by: when the first picture came.
        since: Option<Instant>,
        video: Option<Pictures>,
        audio: Option<audio::Audio>,
        volume: f32,
    }

    impl Player {
        pub fn open(path: &Path) -> Result<Self, String> {
            let video = probe(path, &["-select_streams", "v:0", "-show_entries", "stream=width,height,r_frame_rate:stream_side_data=rotation:format=duration", "-of", "default=noprint_wrappers=1"])?;
            let info = parse_info(&video).ok_or_else(|| "This file has no video that ffmpeg can read.".to_string())?;
            let tracks = parse_tracks(&probe(path, &["-select_streams", "a", "-show_entries", "stream=index:stream_tags=title,handler_name", "-of", "compact=p=0"])?);
            let mut player = Self { path: path.to_path_buf(), info, size: output_size(&info), heard: heard(&tracks), base: 0.0, playing: false, since: None, video: None, audio: None, volume: 1.0 };
            // Show the first frame before anything is played.
            player.decode_from(0.0, false);
            Ok(player)
        }

        fn stop_children(&mut self) {
            self.video = None;
            self.audio = None;
            self.since = None;
        }

        /// The pictures a second that are decoded.
        fn rate(&self) -> f64 {
            self.info.fps.min(MAX_FPS)
        }

        /// Starts `ffmpeg` writing frames from `at`: all of them when
        /// playing, as fast as they are taken, and otherwise one.
        fn decode_from(&mut self, at: f64, playing: bool) {
            let (w, h) = self.size;
            let fps = self.rate();
            let mut cmd = neo_desktop::command(neo_desktop::fs::tool("ffmpeg"));
            cmd.args(["-loglevel", "error", "-noautorotate"]).arg("-ss").arg(format!("{at:.3}")).arg("-i").arg(&self.path).args(["-map", "0:v:0", "-an", "-vf"]);
            // A steady rate, whatever the file's, so that each picture's moment is known.
            cmd.arg(if playing { format!("fps={fps},scale={w}:{h}") } else { format!("scale={w}:{h}") });
            if !playing {
                cmd.args(["-frames:v", "1"]);
            }
            cmd.args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
            let Ok(mut child) = cmd.spawn() else { return };
            let (send, ready) = std::sync::mpsc::sync_channel(AHEAD);
            if let Some(mut stdout) = child.stdout.take() {
                let frame_len = w as usize * h as usize * 4;
                std::thread::spawn(move || {
                    // The pipe closes when ffmpeg ends or is stopped, and the
                    // other end of `send` when these pictures are not wanted.
                    for n in 0u64.. {
                        let mut buf = vec![0u8; frame_len];
                        if stdout.read_exact(&mut buf).is_err() || send.send((at + n as f64 / fps, buf)).is_err() {
                            break;
                        }
                    }
                });
            }
            self.video = Some(Pictures { child: Some(child), ready, next: None, over: false });
        }

        fn sound_from(&self, at: f64) -> Option<audio::Audio> {
            if self.heard.is_empty() { None } else { audio::Audio::start(&self.path, at, &sound_mapping(&self.heard), self.volume) }
        }

        fn play_from(&mut self, at: f64) {
            self.decode_from(at, true);
            self.audio = self.sound_from(at);
        }

        pub fn status(&self) -> Status {
            Status::Ready
        }

        pub fn set_playing(&mut self, playing: bool) {
            if playing == self.playing {
                return;
            }
            let at = self.position();
            self.stop_children();
            self.base = at;
            self.playing = playing;
            if playing {
                self.play_from(at);
            }
        }

        pub fn playing(&self) -> bool {
            self.playing
        }

        pub fn seek(&mut self, seconds: f64) {
            let at = seconds.clamp(0.0, self.info.duration.max(0.0));
            self.stop_children();
            self.base = at;
            if self.playing {
                self.play_from(at);
            } else {
                self.decode_from(at, false);
            }
        }

        /// How far the clock has gone since playback last started.
        fn gone(&self) -> f64 {
            if !self.playing {
                return 0.0;
            }
            // The sound is the clock where it says how much has been heard:
            // the picture waits for it to start and follows it from then on.
            match self.audio.as_ref().and_then(audio::Audio::played) {
                Some(heard) => heard,
                None => self.since.map_or(0.0, |s| s.elapsed().as_secs_f64()),
            }
        }

        pub fn position(&self) -> f64 {
            let at = self.base + self.gone();
            if self.info.duration > 0.0 { at.min(self.info.duration) } else { at }
        }

        pub fn duration(&self) -> Option<f64> {
            (self.info.duration > 0.0).then_some(self.info.duration)
        }

        pub fn set_volume(&mut self, volume: f32) {
            let volume = volume.clamp(0.0, 1.0);
            if (volume - self.volume).abs() < 0.005 {
                return;
            }
            self.volume = volume;
            // A player that takes its volume only when it starts is started again.
            if self.audio.as_ref().is_some_and(|a| !a.set_volume(volume)) {
                self.audio = None;
                self.audio = self.sound_from(self.position());
            }
        }

        pub fn turns(&self) -> u8 {
            self.info.turns
        }

        pub fn frame(&mut self, previous: Option<&Image>) -> Option<Image> {
            // Reaching the end stops the clock.
            if self.playing && self.info.duration > 0.0 && self.position() >= self.info.duration - 0.02 {
                self.stop_children();
                self.base = self.info.duration;
                self.playing = false;
            }
            // Half a picture early counts as on time.
            let due = self.position() + 0.5 / self.rate();
            let playing = self.playing;
            let video = self.video.as_mut()?;
            let mut latest = None;
            // Everything whose moment has come is taken, and the last of it shown.
            loop {
                let next = video.next.take().or_else(|| match video.ready.try_recv() {
                    Ok(next) => Some(next),
                    Err(TryRecvError::Disconnected) => {
                        video.over = true;
                        None
                    }
                    Err(TryRecvError::Empty) => None,
                });
                let Some((at, pixels)) = next else { break };
                // The one picture of a paused video is wanted whenever it comes.
                if playing && at > due {
                    video.next = Some((at, pixels));
                    break;
                }
                latest = Some(pixels);
            }
            let over = video.over && video.next.is_none();
            // The first picture is here, or none is coming: the sound may begin.
            if playing
                && (latest.is_some() || over)
                && let Some(audio) = &self.audio
            {
                audio.go();
            }
            // Without sound to keep time by, the clock starts with the first picture.
            if playing && self.audio.as_ref().and_then(audio::Audio::played).is_none() {
                if latest.is_some() && self.since.is_none() {
                    self.since = Some(Instant::now());
                }
                // A file that says it lasts longer than its pictures do ends with them.
                if over && latest.is_none() && self.audio.is_none() && self.since.is_some() {
                    self.stop_children();
                    self.base = self.info.duration;
                    self.playing = false;
                }
            }
            let pixels = latest?;
            let (w, h) = self.size;
            Some(match previous {
                Some(p) => p.next_frame(w, h, pixels),
                None => Image::frame(w, h, pixels),
            })
        }
    }

    /// The sound, on Windows: `ffmpeg` decodes it and it is played here,
    /// so that how much has been heard is known to the sample. (`ffplay`,
    /// used elsewhere, took seconds to come and go on Windows, and said
    /// nothing of where it was.)
    #[cfg(windows)]
    mod audio {
        use super::*;
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        use std::collections::VecDeque;
        use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
        use std::sync::{Arc, Mutex};

        struct Shared {
            /// Samples decoded and not yet played, channel after channel.
            queue: Mutex<VecDeque<f32>>,
            /// How many moments of sound have been played.
            played: AtomicU64,
            /// ffmpeg has nothing more.
            ended: AtomicBool,
            stop: AtomicBool,
            volume: AtomicU32,
            /// Nothing is played until this: the picture takes longer to
            /// begin than the sound, and is waited for.
            go: AtomicBool,
        }

        pub struct Audio {
            _stream: cpal::Stream,
            child: Option<Child>,
            shared: Arc<Shared>,
            rate: u32,
        }

        impl Drop for Audio {
            fn drop(&mut self) {
                self.shared.stop.store(true, Ordering::Relaxed);
                if let Some(child) = self.child.take() {
                    end(child);
                }
            }
        }

        /// Fills `out` from what is decoded. Silence until the first of it
        /// comes, which is not counted; and silence once it is all played,
        /// which is, so the clock runs on to the end of the picture.
        fn fill<T: Copy>(shared: &Shared, out: &mut [T], channels: usize, from: impl Fn(f32) -> T) {
            let volume = f32::from_bits(shared.volume.load(Ordering::Relaxed));
            if !shared.go.load(Ordering::Relaxed) {
                out.iter_mut().for_each(|sample| *sample = from(0.0));
                return;
            }
            let ended = shared.ended.load(Ordering::Relaxed);
            let mut queue = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            let mut moments = 0;
            for moment in out.chunks_mut(channels) {
                let have = queue.len() >= channels;
                for sample in moment {
                    *sample = from(if have { queue.pop_front().unwrap_or(0.0) * volume } else { 0.0 });
                }
                moments += u64::from(have || ended);
            }
            shared.played.fetch_add(moments, Ordering::Relaxed);
        }

        impl Audio {
            pub fn start(path: &Path, at: f64, mapping: &[String], volume: f32) -> Option<Self> {
                let device = cpal::default_host().default_output_device()?;
                let config = device.default_output_config().ok()?;
                let (rate, channels) = (config.sample_rate().0, config.channels().max(1));
                let shared = Arc::new(Shared { queue: Default::default(), played: AtomicU64::new(0), ended: AtomicBool::new(false), stop: AtomicBool::new(false), volume: AtomicU32::new(volume.to_bits()), go: AtomicBool::new(false) });
                let (on, wide) = (shared.clone(), channels as usize);
                let stream = match config.sample_format() {
                    cpal::SampleFormat::F32 => device.build_output_stream(&config.config(), move |out: &mut [f32], _: &cpal::OutputCallbackInfo| fill(&on, out, wide, |s| s), |_| {}, None),
                    cpal::SampleFormat::I16 => device.build_output_stream(&config.config(), move |out: &mut [i16], _: &cpal::OutputCallbackInfo| fill(&on, out, wide, |s| (s.clamp(-1.0, 1.0) * 32767.0) as i16), |_| {}, None),
                    _ => return None,
                }
                .ok()?;
                let mut child = neo_desktop::command(neo_desktop::fs::tool("ffmpeg"))
                    .args(["-loglevel", "error", "-ss", &format!("{at:.3}"), "-i"])
                    .arg(path)
                    .args(mapping)
                    .args(["-vn", "-f", "f32le", "-ac", &channels.to_string(), "-ar", &rate.to_string(), "-"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()?;
                let mut stdout = child.stdout.take()?;
                let audio = Self { _stream: stream, child: Some(child), shared: shared.clone(), rate };
                // Half a second ahead is plenty.
                let most = rate as usize * channels as usize / 2;
                std::thread::spawn(move || {
                    let mut bytes = [0u8; 16 * 1024];
                    let mut held = 0;
                    while !shared.stop.load(Ordering::Relaxed) {
                        if shared.queue.lock().unwrap_or_else(|e| e.into_inner()).len() >= most {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                            continue;
                        }
                        let read = match stdout.read(&mut bytes[held..]) {
                            Ok(0) | Err(_) => break,
                            Ok(read) => held + read,
                        };
                        let whole = read / 4 * 4;
                        shared.queue.lock().unwrap_or_else(|e| e.into_inner()).extend(bytes[..whole].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
                        // A sample cut in two by the pipe is finished next time.
                        bytes.copy_within(whole..read, 0);
                        held = read - whole;
                    }
                    shared.ended.store(true, Ordering::Relaxed);
                });
                audio._stream.play().ok()?;
                Some(audio)
            }

            /// Lets it be heard.
            pub fn go(&self) {
                self.shared.go.store(true, Ordering::Relaxed);
            }

            /// How many seconds have been heard.
            pub fn played(&self) -> Option<f64> {
                Some(self.shared.played.load(Ordering::Relaxed) as f64 / self.rate as f64)
            }

            /// Taken up at once.
            pub fn set_volume(&self, volume: f32) -> bool {
                self.shared.volume.store(volume.to_bits(), Ordering::Relaxed);
                true
            }
        }
    }

    /// The sound elsewhere: `ffplay`, fed by `ffmpeg` where tracks have to be mixed.
    #[cfg(not(windows))]
    mod audio {
        use super::*;

        pub struct Audio {
            children: Vec<Child>,
        }

        impl Drop for Audio {
            fn drop(&mut self) {
                for child in self.children.drain(..) {
                    end(child);
                }
            }
        }

        impl Audio {
            pub fn start(path: &Path, at: f64, mapping: &[String], volume: f32) -> Option<Self> {
                let mut play = neo_desktop::command(neo_desktop::fs::tool("ffplay"));
                play.args(["-nodisp", "-autoexit", "-loglevel", "quiet", "-vn", "-volume", &((volume * 100.0).round() as u32).to_string()]);
                play.stdout(Stdio::null()).stderr(Stdio::null());
                let mut audio = Self { children: vec![] };
                match mapping {
                    // One track, which ffplay can be told of itself.
                    [flag, track] if flag == "-map" => {
                        play.args(["-ast", &format!("a:{}", track.rsplit(':').next()?), "-ss", &format!("{at:.3}")]).arg(path).stdin(Stdio::null());
                    }
                    _ => {
                        let mut mix = neo_desktop::command(neo_desktop::fs::tool("ffmpeg"))
                            .args(["-loglevel", "error", "-ss", &format!("{at:.3}"), "-i"])
                            .arg(path)
                            .args(mapping)
                            .args(["-vn", "-f", "wav", "-"])
                            .stdin(Stdio::null())
                            .stdout(Stdio::piped())
                            .stderr(Stdio::null())
                            .spawn()
                            .ok()?;
                        play.args(["-i", "-"]).stdin(Stdio::from(mix.stdout.take()?));
                        audio.children.push(mix);
                    }
                }
                audio.children.push(play.spawn().ok()?);
                Some(audio)
            }

            /// `ffplay` begins when it is ready.
            pub fn go(&self) {}

            /// It does not say where it is: the picture keeps its own time.
            pub fn played(&self) -> Option<f64> {
                None
            }

            pub fn set_volume(&self, _volume: f32) -> bool {
                false
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_ffprobe_output() {
            let info = parse_info("width=3840\nheight=2160\nr_frame_rate=30000/1001\nrotation=-90\nduration=12.512000\n").unwrap();
            assert_eq!((info.width, info.height, info.turns), (3840, 2160, 1));
            assert!((info.fps - 29.97).abs() < 0.01 && (info.duration - 12.512).abs() < 1e-6);
            assert_eq!(output_size(&info), (1920, 1080), "4K is decoded at 1080p");
            assert_eq!(output_size(&Info { width: 853, height: 481, ..info }), (852, 480), "sizes are made even");
            assert!(parse_info("duration=3.0\n").is_none(), "no video stream");
        }

        #[test]
        fn both_sounds_of_a_recording_are_heard_and_neither_twice() {
            // As NeoCap records both: the two together, then each alone.
            let three = parse_tracks("index=1|tag:handler_name=Everything\nindex=2|tag:handler_name=Computer sound\nindex=3|tag:handler_name=Microphone\n");
            assert_eq!(three, ["Everything", "Computer sound", "Microphone"]);
            assert_eq!(heard(&three), [0]);
            // The two with nothing putting them together are mixed here.
            let two = parse_tracks("index=1|tag:handler_name=Computer sound\r\nindex=2|tag:handler_name=Microphone\r\n");
            assert_eq!(heard(&two), [0, 1]);
            assert_eq!(sound_mapping(&heard(&two)), ["-filter_complex", "[0:a:0][0:a:1]amix=inputs=2:duration=longest:normalize=0[sound]", "-map", "[sound]"]);
            // A film's two languages are not to be talked over each other.
            assert_eq!(heard(&parse_tracks("index=1|tag:title=English\nindex=2|tag:title=French\n")), [0]);
            assert_eq!(heard(&parse_tracks("index=1\n")), [0]);
            assert!(heard(&[]).is_empty() && sound_mapping(&[]).is_empty());
            assert_eq!(sound_mapping(&[2]), ["-map", "0:a:2"]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A second of test pattern in a container of the kind named, made
    /// with ffmpeg itself. `None` where there is no ffmpeg to make it.
    fn clip(name: &str) -> Option<PathBuf> {
        let path = std::env::temp_dir().join(format!("neo-video-{}-{name}", std::process::id()));
        let made = neo_desktop::command(neo_desktop::fs::tool("ffmpeg")).args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=2:size=320x240:rate=24", "-pix_fmt", "yuv420p"]).arg(&path).status().is_ok_and(|s| s.success());
        made.then_some(path)
    }

    /// Waits for the player to have a frame to show.
    fn first_frame(player: &mut Player) -> Option<Image> {
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            pump(0.05);
            if let Status::Failed(why) = player.status() {
                panic!("it would not play: {why}");
            }
            if let Some(frame) = player.frame(None) {
                return Some(frame);
            }
        }
        None
    }

    #[test]
    fn a_kind_the_system_cannot_read_is_played_by_ffmpeg() {
        let Some(path) = clip("pattern.mkv") else { return };
        let mut player = Player::open(&path).expect("ffmpeg reads Matroska");
        assert!(player.by_ffmpeg(), "not the system's player, which does not");
        assert!(first_frame(&mut player).is_some(), "a picture before anything is played");
        assert!(player.duration().is_some_and(|d| (1.5..2.5).contains(&d)), "{:?}", player.duration());
        assert!(!player.playing() && player.position() == 0.0);
        // Playing moves the clock, and brings new frames.
        player.set_playing(true);
        let until = Instant::now() + Duration::from_secs(10);
        let mut frames = 0;
        while Instant::now() < until && (player.position() < 0.5 || frames < 2) {
            pump(0.03);
            frames += player.frame(None).is_some() as u32;
        }
        assert!(player.playing() && player.position() >= 0.5 && frames >= 2, "position {}, frames {frames}", player.position());
        // Pausing holds it; seeking goes where asked.
        player.set_playing(false);
        let held = player.position();
        pump(0.2);
        assert_eq!(player.position(), held);
        player.seek(1.0);
        assert!((player.position() - 1.0).abs() < 0.01);
        drop(player);
        let _ = std::fs::remove_file(path);
    }

    // The system's player answers on the main thread's run loop, which a
    // test does not have: `neo-videos --snapshot DIR VIDEO` checks this.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn a_kind_the_system_reads_is_played_by_the_system() {
        let Some(path) = clip("pattern.mp4") else { return };
        let mut player = Player::open(&path).expect("the system reads MPEG-4");
        assert!(!player.by_ffmpeg());
        assert!(first_frame(&mut player).is_some());
        drop(player);
        let _ = std::fs::remove_file(path);
    }

    // The system's player answers on the main thread's run loop, which a
    // test does not have: `neo-videos --snapshot DIR VIDEO` checks this.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn what_the_system_gives_up_on_is_handed_to_ffmpeg() {
        // Matroska inside, whatever the name says: the system starts on
        // it, fails, and ffmpeg takes over without the app being told.
        let Some(made) = clip("really.mkv") else { return };
        let path = made.with_extension("mov");
        std::fs::rename(&made, &path).unwrap();
        let mut player = Player::open(&path).expect("opened by the system, to begin with");
        assert!(!player.by_ffmpeg());
        assert!(first_frame(&mut player).is_some(), "a picture all the same");
        assert!(player.by_ffmpeg(), "by ffmpeg, in the end");
        drop(player);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn fits_the_frame_in_the_screen() {
        let screen = Rect::new(0.0, 0.0, 1000.0, 500.0);
        // 16:9 in a wider screen: full height, bars left and right.
        let r = fit(Size::new(1920.0, 1080.0), screen);
        assert!((r.w - 888.889).abs() < 0.01 && (r.x - 55.556).abs() < 0.01 && r.h == 500.0 && r.y == 0.0, "{r:?}");
        // A small clip is scaled up to fill what it can.
        assert_eq!(fit(Size::new(100.0, 100.0), screen), Rect::new(250.0, 0.0, 500.0, 500.0));
    }

    #[test]
    fn a_file_nothing_can_read_says_so() {
        let path = std::env::temp_dir().join(format!("neo-video-{}-notes.mkv", std::process::id()));
        std::fs::write(&path, "not a video at all").unwrap();
        assert!(Player::open(&path).is_err());
        let _ = std::fs::remove_file(path);
    }
}
