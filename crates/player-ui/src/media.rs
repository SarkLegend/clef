use std::{sync::mpsc, time::Duration};

use iced::{Task, futures::channel, window};
use player_core::PlaybackState;
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};

use crate::{Message, Player, TITLE, library::name, worker};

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

#[derive(PartialEq)]
struct Details {
    title: String,
    artist: String,
    album: String,
    duration: Option<Duration>,
}

struct Status {
    details: Option<Details>,
    playback: MediaPlayback,
    #[cfg(target_os = "linux")]
    volume: f64,
    #[cfg(target_os = "macos")]
    shuffle: bool,
}

pub struct Bridge(mpsc::Sender<Status>);

impl Bridge {
    // All platform calls, including D-Bus connection and detach, run off the UI
    // thread. Incoming media keys wake the app even while playback is idle.
    pub fn attach(hwnd: Option<isize>) -> (Self, Task<Message>) {
        let (sender, receiver) = mpsc::channel::<Status>();
        let (events, stream) = channel::mpsc::unbounded();
        let service = worker(
            move || {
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
                let mut last = None;
                while let Ok(status) = receiver.recv() {
                    if status.details != last {
                        if let Some(info) = &status.details {
                            controls.set_metadata(MediaMetadata {
                                title: Some(&info.title),
                                artist: Some(&info.artist),
                                album: Some(&info.album),
                                duration: info.duration,
                                cover_url: None,
                            })?;
                        }
                        last = status.details;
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
            Self(sender),
            Task::batch([service, Task::run(stream, std::convert::identity)]),
        )
    }

    pub fn publish(&self, player: &Player) {
        let details = player.state.track.as_ref().map(|path| {
            let tags = player.library.tags.get(path);
            Details {
                title: tags
                    .and_then(|m| m.title.clone())
                    .unwrap_or_else(|| name(path)),
                artist: tags.and_then(|m| m.artist.clone()).unwrap_or_default(),
                album: tags.and_then(|m| m.album.clone()).unwrap_or_default(),
                duration: player.duration(),
            }
        });
        let progress = Some(MediaPosition(player.state.position));
        let playback = match player.playback {
            PlaybackState::Playing => MediaPlayback::Playing { progress },
            PlaybackState::Paused => MediaPlayback::Paused { progress },
            PlaybackState::Stopped => MediaPlayback::Stopped,
        };
        let _ = self.0.send(Status {
            details,
            playback,
            #[cfg(target_os = "linux")]
            volume: f64::from(player.state.volume),
            #[cfg(target_os = "macos")]
            shuffle: player.state.shuffle,
        });
    }
}
