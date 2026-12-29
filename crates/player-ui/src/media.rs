use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::Duration,
};

use iced::{Task, futures::channel, window};
use player_core::{PlaybackState, TrackMetadata};
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};

use crate::{
    Message, TITLE,
    library::{display_title, non_empty},
    worker,
};

pub fn window_handle(window: &dyn window::Window) -> Message {
    #[cfg(windows)]
    {
        use window::raw_window_handle::RawWindowHandle;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(win) = handle.as_raw()
        {
            return Message::Attach(Some(win.hwnd.get()));
        }
        // Souvlaki requires a valid HWND on Windows.
        Message::MediaClosed(Err("Media controls require a Windows window handle.".into()))
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        Message::Attach(None)
    }
}

pub fn command(event: &MediaControlEvent) -> Option<Message> {
    use MediaControlEvent as Event;
    Some(match *event {
        Event::Play => Message::Play,
        Event::Pause => Message::Pause,
        Event::Stop => Message::Stop,
        Event::Toggle => Message::Toggle,
        Event::Next => Message::Next,
        Event::Previous => Message::Previous,
        Event::Seek(dir) => Message::Skip(dir == SeekDirection::Forward, Duration::from_secs(5)),
        Event::SeekBy(dir, delta) => Message::Skip(dir == SeekDirection::Forward, delta),
        Event::SetPosition(pos) => Message::Seek(pos.0),
        #[allow(
            clippy::cast_possible_truncation,
            reason = "The engine uses f32 linear gain"
        )]
        Event::SetVolume(gain) => Message::Volume(gain as f32),
        Event::SetShuffle(enabled) => Message::Shuffle(enabled),
        Event::Raise => Message::Raise,
        Event::Quit => Message::Close,
        _ => return None,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Details {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<Duration>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MetadataUpdate {
    Unchanged,
    Cleared,
    Set(Details),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CoverUpdate {
    Unchanged,
    Cleared,
    Set(Arc<[u8]>),
}

pub(crate) struct Snapshot<'a> {
    pub track: Option<&'a Path>,
    pub tags: Option<&'a TrackMetadata>,
    pub duration: Option<Duration>,
    pub cover: Option<(u64, &'a Arc<[u8]>)>,
    pub playback: PlaybackState,
    pub position: Duration,
    #[cfg(target_os = "linux")]
    pub volume: f64,
    #[cfg(target_os = "macos")]
    pub shuffle: bool,
}

struct Status {
    metadata: MetadataUpdate,
    cover: CoverUpdate,
    playback: MediaPlayback,
    #[cfg(target_os = "linux")]
    volume: f64,
    #[cfg(target_os = "macos")]
    shuffle: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CoverFileState {
    Absent,
    Published,
    PendingDelete,
}

pub(crate) struct CoverTempFile {
    path: PathBuf,
    state: CoverFileState,
}

impl CoverTempFile {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            state: CoverFileState::Absent,
        }
    }

    pub(crate) fn default_path() -> PathBuf {
        std::env::temp_dir().join(format!("clef-cover-{}.png", std::process::id()))
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) {
        if fs::write(&self.path, bytes).is_ok() {
            self.state = CoverFileState::Published;
        } else {
            // Never keep publishing the previous track's artwork after a failed rewrite.
            self.clear();
        }
    }

    pub(crate) fn clear(&mut self) {
        match self.state {
            CoverFileState::Absent => {}
            CoverFileState::Published | CoverFileState::PendingDelete => {
                self.state = match fs::remove_file(&self.path) {
                    Ok(()) => CoverFileState::Absent,
                    Err(err) if err.kind() == io::ErrorKind::NotFound => CoverFileState::Absent,
                    Err(_) => CoverFileState::PendingDelete,
                };
            }
        }
    }

    pub(crate) fn active_url(&self) -> Option<String> {
        (self.state == CoverFileState::Published).then(|| cover_file_url(&self.path))
    }
}

impl Drop for CoverTempFile {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Converts a path to the raw Win32 form that Explorer and `StorageFile` accept.
#[cfg(any(windows, test))]
pub(crate) fn normalize_windows_path(path: &Path) -> String {
    let mut out = String::new();
    push_normalized_windows_path(path, &mut out);
    out
}

#[cfg(any(windows, test))]
fn push_normalized_windows_path(path: &Path, out: &mut String) {
    use std::borrow::Cow;

    let raw = path.to_string_lossy();
    let replaced: Cow<'_, str> = if raw.contains('/') {
        Cow::Owned(raw.replace('/', "\\"))
    } else {
        Cow::Borrowed(raw.as_ref())
    };
    let (is_unc, rest) = if let Some(after) = replaced.strip_prefix(r"\\?\") {
        if after
            .as_bytes()
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(br"UNC\"))
        {
            (true, &after[4..])
        } else {
            (false, after)
        }
    } else if let Some(after) = replaced.strip_prefix(r"\\") {
        (true, after)
    } else {
        (false, replaced.as_ref())
    };

    let (drive, tail, rooted) = if !is_unc {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let after_drive = &rest[2..];
            let has_root = after_drive.starts_with('\\');
            (Some(&rest[..2]), after_drive, has_root)
        } else {
            (None, rest, rest.starts_with('\\'))
        }
    } else {
        (None, rest, false)
    };

    let protected = if is_unc { 2 } else { 0 };
    let mut parts: Vec<&str> = Vec::new();
    for segment in tail.split('\\') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            if parts.len() > protected {
                parts.pop();
            } else if !is_unc && drive.is_none() && !rooted {
                parts.push(segment);
            }
            continue;
        }
        parts.push(segment);
    }

    out.reserve(replaced.len() + 2);
    if is_unc {
        out.push_str(r"\\");
    } else if let Some(drive) = drive {
        out.push_str(drive);
        if rooted {
            out.push('\\');
        }
    } else if rooted {
        out.push('\\');
    }
    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            out.push('\\');
        }
        out.push_str(part);
    }
}

#[cfg(any(windows, test))]
pub(crate) fn windows_cover_url(path: &Path) -> String {
    // souvlaki 0.9.3 on Windows strips `file://` and calls
    // `StorageFile::GetFileFromPathAsync` directly, which requires a raw Win32
    // backslash path without `\\?\`, `/`, duplicate separators, `.`, `..`, or
    // percent-encoding.
    let mut out = String::from("file://");
    push_normalized_windows_path(path, &mut out);
    out
}

#[cfg(any(not(windows), test))]
pub(crate) fn unix_cover_url(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut out = String::with_capacity("file://".len() + raw.len());
    out.push_str("file://");
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

pub(crate) fn cover_file_url(path: &Path) -> String {
    #[cfg(windows)]
    {
        windows_cover_url(path)
    }
    #[cfg(not(windows))]
    {
        unix_cover_url(path)
    }
}

pub(crate) fn diff_cover(
    last_hash: &mut Option<u64>,
    cover: Option<(u64, &Arc<[u8]>)>,
) -> CoverUpdate {
    match cover {
        Some((hash, bytes)) => {
            if *last_hash == Some(hash) {
                CoverUpdate::Unchanged
            } else {
                *last_hash = Some(hash);
                CoverUpdate::Set(Arc::clone(bytes))
            }
        }
        None => {
            if last_hash.take().is_some() {
                CoverUpdate::Cleared
            } else {
                CoverUpdate::Unchanged
            }
        }
    }
}

pub(crate) fn diff_details(
    last: &mut Option<Details>,
    track: Option<&Path>,
    tags: Option<&TrackMetadata>,
    duration: Option<Duration>,
) -> MetadataUpdate {
    let Some(path) = track else {
        return if last.take().is_some() {
            MetadataUpdate::Cleared
        } else {
            MetadataUpdate::Unchanged
        };
    };
    let title = display_title(path, tags);
    let artist = non_empty(tags.and_then(|m| m.artist.as_deref())).unwrap_or("");
    let album = non_empty(tags.and_then(|m| m.album.as_deref())).unwrap_or("");

    if let Some(prev) = last.as_ref()
        && prev.title == title.as_ref()
        && prev.artist == artist
        && prev.album == album
        && prev.duration == duration
    {
        return MetadataUpdate::Unchanged;
    }

    let details = Details {
        title: title.into_owned(),
        artist: artist.to_owned(),
        album: album.to_owned(),
        duration,
    };
    let sent = Details {
        title: details.title.clone(),
        artist: details.artist.clone(),
        album: details.album.clone(),
        duration: details.duration,
    };
    *last = Some(details);
    MetadataUpdate::Set(sent)
}

pub struct Bridge {
    sender: mpsc::Sender<Status>,
    last_details: Option<Details>,
    last_cover_hash: Option<u64>,
}

impl Bridge {
    // All platform calls, including D-Bus connection and detach, run off the UI
    // thread. Incoming media keys wake the app even while playback is idle.
    pub fn attach(hwnd: Option<isize>) -> (Self, Task<Message>) {
        let (sender, receiver) = mpsc::channel::<Status>();
        let (events, stream) = channel::mpsc::unbounded();
        let service = worker(
            move || {
                let mut cover_file = CoverTempFile::new(CoverTempFile::default_path());
                let mut controls = MediaControls::new(PlatformConfig {
                    dbus_name: "clef",
                    display_name: TITLE,
                    hwnd: hwnd.map(|handle| handle as *mut _),
                })?;
                controls.attach(move |event| {
                    if let Some(message) = command(&event) {
                        let _ = events.unbounded_send(message);
                    }
                })?;
                while let Ok(status) = receiver.recv() {
                    match &status.cover {
                        CoverUpdate::Set(bytes) => cover_file.write(bytes),
                        CoverUpdate::Cleared => cover_file.clear(),
                        CoverUpdate::Unchanged => {}
                    }
                    if matches!(status.metadata, MetadataUpdate::Cleared) {
                        cover_file.clear();
                    }
                    if let MetadataUpdate::Set(info) = &status.metadata {
                        let url = cover_file.active_url();
                        let res = controls.set_metadata(MediaMetadata {
                            title: Some(&info.title),
                            artist: Some(&info.artist),
                            album: Some(&info.album),
                            duration: info.duration,
                            cover_url: url.as_deref(),
                        });
                        if res.is_err() && url.is_some() {
                            controls.set_metadata(MediaMetadata {
                                title: Some(&info.title),
                                artist: Some(&info.artist),
                                album: Some(&info.album),
                                duration: info.duration,
                                cover_url: None,
                            })?;
                        } else {
                            res?;
                        }
                    }
                    controls.set_playback(status.playback)?;
                    #[cfg(target_os = "linux")]
                    controls.set_volume(status.volume)?;
                    #[cfg(target_os = "macos")]
                    controls.set_shuffle(Some(status.shuffle))?;
                }
                Ok(())
            },
            Message::MediaClosed,
        );
        (
            Self {
                sender,
                last_details: None,
                last_cover_hash: None,
            },
            Task::batch([service, Task::run(stream, std::convert::identity)]),
        )
    }

    pub fn publish(&mut self, snap: &Snapshot<'_>) {
        let mut metadata =
            diff_details(&mut self.last_details, snap.track, snap.tags, snap.duration);
        let cover = diff_cover(&mut self.last_cover_hash, snap.cover);
        // If cover arrived/changed after initial track metadata, re-emit metadata
        // so OS media controls refresh the thumbnail.
        if matches!(metadata, MetadataUpdate::Unchanged)
            && !matches!(cover, CoverUpdate::Unchanged)
            && let Some(prev) = self.last_details.as_ref()
        {
            metadata = MetadataUpdate::Set(Details {
                title: prev.title.clone(),
                artist: prev.artist.clone(),
                album: prev.album.clone(),
                duration: prev.duration,
            });
        }
        let progress = Some(MediaPosition(snap.position));
        let playback = match snap.playback {
            PlaybackState::Playing => MediaPlayback::Playing { progress },
            PlaybackState::Paused => MediaPlayback::Paused { progress },
            PlaybackState::Stopped => MediaPlayback::Stopped,
        };
        let _ = self.sender.send(Status {
            metadata,
            cover,
            playback,
            #[cfg(target_os = "linux")]
            volume: snap.volume,
            #[cfg(target_os = "macos")]
            shuffle: snap.shuffle,
        });
    }
}
