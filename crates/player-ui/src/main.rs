//! Native desktop entry point for Clef.

mod icons;
mod library;
mod lists;
mod media;
mod playback;
mod tray;
mod view;

#[cfg(test)]
mod tests;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use audio_engine::{AudioCommand, AudioEngine, AudioError};
use iced::{
    Application, Point, Program, Subscription, Task, Theme, event,
    keyboard::{self, Key, key::Named},
    widget::operation,
    window,
};
use player_core::{
    CoreError, EqPreset, PersistedState, PlaybackState, Playlist, PlaylistPathMode, QueueManager,
    TrackMetadata,
};
use thiserror::Error;

use library::{CachedCover, ExternalOpen, Library, Listing};
use playback::Audio;

const TITLE: &str = "Clef";
const FILTER: &str = "filter";
const TRACKS: &str = "tracks";

fn main() -> iced::Result {
    let launch_path = std::env::args_os().nth(1).map(PathBuf::from);
    application_with(launch_path).run()
}

#[cfg(test)]
fn application() -> Application<impl Program<State = Player, Message = Message, Theme = Theme>> {
    application_with(None)
}

fn application_with(
    launch_path: Option<PathBuf>,
) -> Application<impl Program<State = Player, Message = Message, Theme = Theme>> {
    iced::application(
        move || Player::boot_with(launch_path.clone()),
        Player::update,
        view::view,
    )
    .title(TITLE)
    .theme(Theme::Dark)
    .subscription(Player::subscription)
    .window(window::Settings {
        size: iced::Size::new(1060.0, 680.0),
        min_size: Some(iced::Size::new(800.0, 490.0)),
        icon: icons::app_icon(),
        exit_on_close_request: false,
        ..Default::default()
    })
    .centered()
}

#[derive(Debug, Error)]
enum UiError {
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error(transparent)]
    Audio(#[from] AudioError),
    #[error("The metadata worker stopped unexpectedly.")]
    Metadata,
    #[error("Media controls are unavailable. {0}")]
    Media(String),
}

impl From<souvlaki::Error> for UiError {
    fn from(error: souvlaki::Error) -> Self {
        Self::Media(error.to_string())
    }
}

fn worker<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, UiError> + Send + 'static,
    done: impl FnOnce(Result<T, String>) -> Message + Send + 'static,
) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(job)
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())
        },
        done,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrackNav {
    Current,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, PartialEq)]
struct TrackMenu {
    path: PathBuf,
    position: Point,
}

#[derive(Clone)]
enum Message {
    Restored(Result<PersistedState, String>),
    Output(Result<Arc<dyn Audio>, String>),
    Open,
    Picked(Option<PathBuf>),
    OpenPlaylist,
    PickedPlaylist(Option<PathBuf>),
    SavePlaylist,
    PickedSavePlaylist(Option<PathBuf>),
    PlaylistSaved(Result<PathBuf, String>),
    ExternalDrop(PathBuf),
    ExternalHover(bool),
    ExternalOpened(u64, Result<ExternalOpen, String>),
    Listed(u64, Result<Arc<Listing>, String>),
    Folder(PathBuf),
    Collapse(PathBuf),
    Tags(
        u64,
        std::ops::Range<usize>,
        Result<Arc<[TrackMetadata]>, String>,
    ),
    Cover(
        PathBuf,
        Result<(TrackMetadata, Option<CachedCover>), String>,
    ),
    FocusFilter,
    Filter(String),
    SortBy(library::SortColumn),
    Select(PathBuf),
    NavigateList(TrackNav),
    OpenTrackMenu(PathBuf, Point),
    CloseTrackMenu,
    PlayNext(PathBuf),
    RevealTrack(PathBuf),
    RevealDone(Result<(), String>),
    CopyPath(PathBuf),
    Activate,
    PlayFrom(PathBuf),
    Previous,
    Toggle,
    Play,
    Pause,
    Stop,
    Next,
    Shuffle(bool),
    Repeat,
    CycleReplayGain,
    Preview(f32),
    Release,
    Seek(Duration),
    Skip(bool, Duration),
    Volume(f32),
    VolumeStep(f32),
    ToggleMute,
    ToggleEq,
    ToggleQueue,
    QueuePlay(usize),
    QueueRemove(usize),
    QueueMove(usize, usize),
    QueueClear,
    EqEnabled(bool),
    EqPreset(EqPreset),
    EqPreamp(f32),
    EqBand(usize, f32),
    EqCommit,
    EqFlush,
    EqReset,
    Reconnect,
    Tick,
    Opened(window::Id),
    Attach(Option<isize>),
    MediaClosed(Result<(), String>),
    Tray(tray::Action),
    TrayClosed,
    WindowClose,
    Raise,
    Dismiss,
    Saved(Result<(), String>),
    TagCacheSaved(Result<(), String>),
    Close,
    AudioClosed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaveState {
    Idle,
    Writing,
    Dirty,
}

struct Closing {
    audio: bool,
    media: bool,
    tray: bool,
}

struct Player {
    library: Library,
    state: PersistedState,
    queue: QueueManager,
    engine: Option<Arc<dyn Audio>>,
    playback: PlaybackState,
    engine_duration: Option<Duration>,
    starting: bool,
    preload: playback::Preload,
    preview: Option<Duration>,
    media: Option<media::Bridge>,
    tray: Option<tray::Bridge>,
    hidden: bool,
    window: Option<window::Id>,
    error: Option<String>,
    restored: bool,
    saving: SaveState,
    tag_cache_dirty: bool,
    tag_cache_saving: SaveState,
    opening_audio: bool,
    closing: Option<Closing>,
    eq_open: bool,
    queue_open: bool,
    eq_dirty: bool,
    eq_generation: u64,
    eq_seen_generation: u64,
    unmute_volume: f32,
    applied_replay_gain: f32,
    output_failed: bool,
    pending_open: Option<PathBuf>,
    pending_play: Option<PathBuf>,
    drag_hover: bool,
    context_menu: Option<TrackMenu>,
    pos_label: (u64, String),
    dur_label: (u64, String),
}

impl Default for Player {
    fn default() -> Self {
        Self {
            library: Library::default(),
            state: PersistedState::default(),
            queue: QueueManager::new(Vec::new()),
            engine: None,
            playback: PlaybackState::Stopped,
            engine_duration: None,
            starting: false,
            preload: playback::Preload::default(),
            preview: None,
            media: None,
            tray: None,
            hidden: false,
            window: None,
            error: None,
            restored: false,
            saving: SaveState::Idle,
            tag_cache_dirty: false,
            tag_cache_saving: SaveState::Idle,
            opening_audio: false,
            closing: None,
            eq_open: false,
            queue_open: false,
            eq_dirty: false,
            eq_generation: 0,
            eq_seen_generation: 0,
            unmute_volume: 1.0,
            applied_replay_gain: 1.0,
            output_failed: false,
            pending_open: None,
            pending_play: None,
            drag_hover: false,
            context_menu: None,
            pos_label: (0, "0:00".to_owned()),
            dur_label: (0, "0:00".to_owned()),
        }
    }
}

fn reset_scroll() -> Task<Message> {
    operation::scroll_to(TRACKS, operation::AbsoluteOffset::<f32>::default())
}

fn reveal_track_in_os(path: &Path) -> Result<(), UiError> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let clean = media::normalize_windows_path(path);
        if clean.contains('"') {
            return Err(UiError::Core(CoreError::Io {
                path: path.to_owned(),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "path contains quotes",
                ),
            }));
        }
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{clean}\""))
            .spawn()
            .map(|_| ())
            .map_err(|source| {
                UiError::Core(CoreError::Io {
                    path: path.to_owned(),
                    source,
                })
            })
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|source| {
                UiError::Core(CoreError::Io {
                    path: path.to_owned(),
                    source,
                })
            })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = path.parent().unwrap_or(path);
        std::process::Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map(|_| ())
            .map_err(|source| {
                UiError::Core(CoreError::Io {
                    path: path.to_owned(),
                    source,
                })
            })
    }
}

fn shortcut(event: iced::Event, status: event::Status, _: window::Id) -> Option<Message> {
    match event {
        iced::Event::Window(window::Event::FileHovered(_)) => Some(Message::ExternalHover(true)),
        iced::Event::Window(window::Event::FilesHoveredLeft) => Some(Message::ExternalHover(false)),
        iced::Event::Window(window::Event::FileDropped(path)) => Some(Message::ExternalDrop(path)),
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modifiers,
            repeat,
            ..
        }) => {
            if modifiers.command() && !modifiers.alt() && !modifiers.shift() && !repeat {
                return match key.as_ref() {
                    Key::Character(c) if c.eq_ignore_ascii_case("o") => Some(Message::Open),
                    Key::Character(c) if c.eq_ignore_ascii_case("f") => Some(Message::FocusFilter),
                    Key::Character(c) if c.eq_ignore_ascii_case("j") => {
                        Some(Message::NavigateList(TrackNav::Current))
                    }
                    Key::Character(c) if c.eq_ignore_ascii_case("e") => Some(Message::ToggleEq),
                    Key::Character(c) if c.eq_ignore_ascii_case("u") => Some(Message::ToggleQueue),
                    _ => None,
                };
            }
            // Text input captures spaces, cursor movement, Home, and End while focused.
            if status == event::Status::Captured || !modifiers.is_empty() {
                return None;
            }
            match key.as_ref() {
                Key::Named(Named::Space) | Key::Character(" ") if !repeat => Some(Message::Toggle),
                Key::Named(Named::Enter) if !repeat => Some(Message::Activate),
                Key::Named(Named::ArrowLeft) => Some(Message::Skip(false, Duration::from_secs(5))),
                Key::Named(Named::ArrowRight) => Some(Message::Skip(true, Duration::from_secs(5))),
                Key::Named(Named::ArrowUp) => Some(Message::VolumeStep(0.05)),
                Key::Named(Named::ArrowDown) => Some(Message::VolumeStep(-0.05)),
                Key::Named(Named::Home) if !repeat => Some(Message::NavigateList(TrackNav::Home)),
                Key::Named(Named::End) if !repeat => Some(Message::NavigateList(TrackNav::End)),
                Key::Named(Named::PageUp) => Some(Message::NavigateList(TrackNav::PageUp)),
                Key::Named(Named::PageDown) => Some(Message::NavigateList(TrackNav::PageDown)),
                Key::Character(c) if c.eq_ignore_ascii_case("m") && !repeat => {
                    Some(Message::ToggleMute)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

impl Player {
    #[cfg(test)]
    fn boot() -> (Self, Task<Message>) {
        Self::boot_with(None)
    }

    fn boot_with(launch_path: Option<PathBuf>) -> (Self, Task<Message>) {
        let mut library = Library::default();
        library.tag_cache_dir = player_core::app_data_dir().ok();
        (
            Self {
                library,
                opening_audio: true,
                pending_open: launch_path,
                ..Self::default()
            },
            Task::batch([
                worker(|| Ok(PersistedState::load()?), Message::Restored),
                worker(
                    || Ok(Arc::new(AudioEngine::new()?) as Arc<dyn Audio>),
                    Message::Output,
                ),
            ]),
        )
    }

    fn subscription(&self) -> Subscription<Message> {
        let clock = if self.playback == PlaybackState::Playing && self.closing.is_none() {
            iced::time::every(Duration::from_millis(125)).map(|_| Message::Tick)
        } else {
            Subscription::none()
        };
        let eq_flush = if self.eq_dirty && self.closing.is_none() {
            iced::time::every(Duration::from_millis(400)).map(|_| Message::EqFlush)
        } else {
            Subscription::none()
        };
        Subscription::batch([
            clock,
            eq_flush,
            event::listen_with(shortcut),
            window::open_events().map(Message::Opened),
            window::close_requests().map(|_| Message::WindowClose),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        if self.closing.is_some()
            && !matches!(
                message,
                Message::Output(_)
                    | Message::AudioClosed
                    | Message::MediaClosed(_)
                    | Message::TrayClosed
                    | Message::Saved(_)
                    | Message::TagCacheSaved(_)
            )
        {
            return Task::none();
        }
        // Skip state cloning and audio polling on pure UI interactions.
        if self.closing.is_none() {
            match message {
                Message::ToggleEq => {
                    self.eq_open = !self.eq_open;
                    return Task::none();
                }
                Message::ToggleQueue => {
                    self.queue_open = !self.queue_open;
                    return Task::none();
                }
                Message::ExternalHover(hovering) => {
                    self.drag_hover = hovering;
                    return Task::none();
                }
                Message::OpenTrackMenu(path, position) => {
                    self.library.selected = Some(path.clone());
                    self.context_menu = Some(TrackMenu { path, position });
                    return Task::none();
                }
                Message::CloseTrackMenu => {
                    self.context_menu = None;
                    return Task::none();
                }
                Message::NavigateList(nav) => {
                    self.context_menu = None;
                    return self.navigate_list(nav);
                }
                Message::Collapse(path) => {
                    if !self.library.expanded.remove(&path) {
                        self.library.expanded.insert(path);
                    }
                    self.library.rebuild_visible_folders();
                    return Task::none();
                }
                Message::EqFlush => {
                    if !self.eq_dirty {
                        return Task::none();
                    }
                    if self.eq_seen_generation != self.eq_generation {
                        self.eq_seen_generation = self.eq_generation;
                        return Task::none();
                    }
                    self.eq_dirty = false;
                    return if self.restored {
                        self.save()
                    } else {
                        Task::none()
                    };
                }
                Message::FocusFilter => return operation::focus(FILTER),
                Message::Dismiss => {
                    self.error = None;
                    return Task::none();
                }
                Message::Tick => {
                    let prev_playback = self.playback;
                    let prev_secs = self.state.position.as_secs();
                    let (task, track_changed) = self.poll();
                    self.sync_time_labels();
                    let transition = prev_playback != self.playback || track_changed;
                    if transition || prev_secs != self.state.position.as_secs() {
                        self.publish_media();
                    }
                    if transition && self.tray.is_some() {
                        let tooltip = self.tray_tooltip();
                        if let Some(tray) = &mut self.tray {
                            tray.sync(
                                self.playback == PlaybackState::Playing,
                                self.hidden,
                                &tooltip,
                            );
                        }
                    }
                    return if self.restored && transition {
                        Task::batch([task, self.save()])
                    } else {
                        task
                    };
                }
                _ => {}
            }
        }
        let before = self.state.clone();
        let playback = self.playback;
        let before_hidden = self.hidden;
        let restore = matches!(message, Message::Restored(_));
        let drag = matches!(message, Message::EqBand(..) | Message::EqPreamp(..));
        let commit = matches!(message, Message::EqCommit);
        let refresh = matches!(
            message,
            Message::Cover(..) | Message::Attach(_) | Message::Seek(_) | Message::Release
        );
        let tray_refresh = matches!(
            message,
            Message::Cover(..) | Message::Tags(..) | Message::Restored(_) | Message::Opened(_)
        );
        // A paused decoder can still report failed seeks or preloads. Drain
        // events on interaction so the bounded channel cannot strand Resume.
        let (task, poll_track_changed) = if playback != PlaybackState::Playing
            && self.closing.is_none()
            && self.engine.is_some()
            && !matches!(message, Message::Close | Message::WindowClose)
        {
            let (polled, changed) = self.poll();
            (Task::batch([polled, self.handle(message)]), changed)
        } else {
            (self.handle(message), false)
        };

        let transition =
            playback != self.playback || poll_track_changed || before.track != self.state.track;
        let changed = before != self.state || transition;
        self.sync_time_labels();
        let media_changed = before.track != self.state.track
            || before.position != self.state.position
            || before.volume != self.state.volume
            || before.shuffle != self.state.shuffle
            || transition;
        if refresh || transition || media_changed {
            self.publish_media();
        }
        if self.tray.is_some() && (transition || before_hidden != self.hidden || tray_refresh) {
            let tooltip = self.tray_tooltip();
            if let Some(tray) = &mut self.tray {
                tray.sync(
                    self.playback == PlaybackState::Playing,
                    self.hidden,
                    &tooltip,
                );
            }
        }
        if let Some(closing) = &self.closing {
            if self.saving == SaveState::Idle
                && self.tag_cache_saving == SaveState::Idle
                && !closing.audio
                && !closing.media
                && !closing.tray
            {
                return iced::exit();
            }
            return task;
        }
        if self.restored
            && !restore
            && (transition || (changed && !drag) || (commit && self.eq_dirty))
        {
            self.eq_dirty = false;
            self.eq_seen_generation = self.eq_generation;
            Task::batch([task, self.save()])
        } else {
            task
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "Keep the Elm message dispatch exhaustive in one match"
    )]
    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Restored(result) => {
                self.restored = true;
                match result {
                    Ok(state) => {
                        if state.volume > 0.0 {
                            self.unmute_volume = state.volume;
                        }
                        self.state = state;
                        if self.engine.is_some() {
                            self.send(AudioCommand::SetVolume(self.state.volume));
                            self.apply_eq();
                            self.sync_replay_gain();
                        }
                        if let Some(launch) = self.pending_open.take() {
                            return self.library.open_external(launch, self.state.tag_cache);
                        }
                        if let Some(root) = self.state.root_folder.clone() {
                            return self.library.scan(
                                root,
                                self.state.selected_folder.clone(),
                                self.state.tag_cache,
                            );
                        }
                    }
                    Err(error) => {
                        self.error = Some(error);
                        if let Some(launch) = self.pending_open.take() {
                            return self.library.open_external(launch, self.state.tag_cache);
                        }
                    }
                }
            }
            Message::Output(result) => {
                self.opening_audio = false;
                if let Some(closing) = &mut self.closing {
                    if let Ok(engine) = result {
                        return Self::release_audio(engine);
                    }
                    closing.audio = false;
                } else {
                    match result {
                        Ok(engine) => {
                            self.output_failed = false;
                            self.applied_replay_gain = 1.0;
                            engine.set_eq(&self.state.eq);
                            self.engine = Some(engine);
                            self.send(AudioCommand::SetVolume(self.state.volume));
                            self.sync_replay_gain();
                            if let Some(track) = self.pending_play.take() {
                                return self.play_from(track);
                            }
                        }
                        Err(error) => {
                            self.pending_play = None;
                            self.output_failed = true;
                            self.error = Some(error);
                        }
                    }
                }
            }
            Message::Open if self.restored && !self.library.picking && !self.library.scanning => {
                self.context_menu = None;
                self.library.picking = true;
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Open music folder")
                            .pick_folder()
                            .await
                            .map(|file| file.path().to_owned())
                    },
                    Message::Picked,
                );
            }
            Message::Open => {}
            Message::Picked(path) => {
                self.context_menu = None;
                self.library.picking = false;
                if let Some(path) = path {
                    return self.library.scan(path, None, self.state.tag_cache);
                }
            }
            Message::OpenPlaylist
                if self.restored && !self.library.picking && !self.library.scanning =>
            {
                self.context_menu = None;
                self.library.picking = true;
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Open playlist")
                            .add_filter("Playlists", &["m3u8", "m3u"])
                            .pick_file()
                            .await
                            .map(|file| file.path().to_owned())
                    },
                    Message::PickedPlaylist,
                );
            }
            Message::OpenPlaylist => {}
            Message::PickedPlaylist(path) => {
                self.context_menu = None;
                self.library.picking = false;
                if let Some(path) = path {
                    return self.library.open_playlist(path, self.state.tag_cache);
                }
            }
            Message::SavePlaylist
                if self.restored
                    && !self.library.picking
                    && !self.library.scanning
                    && !self.library.rows.is_empty() =>
            {
                self.context_menu = None;
                self.library.picking = true;
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Save playlist")
                            .set_file_name("playlist.m3u8")
                            .add_filter("M3U8 Playlist", &["m3u8"])
                            .add_filter("M3U Playlist", &["m3u"])
                            .save_file()
                            .await
                            .map(|file| file.path().to_owned())
                    },
                    Message::PickedSavePlaylist,
                );
            }
            Message::SavePlaylist => {}
            Message::PickedSavePlaylist(dest) => {
                self.context_menu = None;
                self.library.picking = false;
                if let Some(dest) = dest {
                    let entries: Vec<PathBuf> = self.visible_tracks().cloned().collect();
                    return worker(
                        move || {
                            Playlist::save(&dest, &entries, PlaylistPathMode::Relative)?;
                            Ok(dest)
                        },
                        Message::PlaylistSaved,
                    );
                }
            }
            Message::PlaylistSaved(result) => {
                if let Err(error) = result {
                    self.error = Some(error);
                }
            }
            Message::ExternalDrop(path) => {
                self.drag_hover = false;
                self.context_menu = None;
                if self.queue.index_of(&path).is_some() {
                    return self.play_from(path);
                }
                if player_core::is_playable_path(&path) {
                    if self.library.tracks.iter().any(|track| track.path == path) {
                        self.library.clear_filter();
                        self.refilter();
                        self.library.selected = Some(path.clone());
                        if self.engine.is_some() {
                            let play = self.play_from(path.clone());
                            let reveal = if self.state.track.as_deref() == Some(path.as_path()) {
                                self.navigate_list(TrackNav::Current)
                            } else {
                                reset_scroll()
                            };
                            return Task::batch([play, reveal]);
                        }
                        if self.opening_audio {
                            self.pending_play = Some(path);
                        }
                        return reset_scroll();
                    }
                    if let Some(folder) = self.library.folder_for_track(&path) {
                        return self.library.select_folder_for_track(
                            folder,
                            path,
                            self.state.tag_cache,
                        );
                    }
                }
                return self.library.open_external(path, self.state.tag_cache);
            }
            Message::ExternalOpened(request, result) => {
                if request != self.library.request {
                    return Task::none();
                }
                match result {
                    Ok(ExternalOpen::Folder(listing) | ExternalOpen::Playlist(listing)) => {
                        return self.install(request, Ok(listing));
                    }
                    Ok(ExternalOpen::Track { listing, track }) => {
                        let task = self.install(request, Ok(listing));
                        self.library.selected = Some(track.clone());
                        if self.engine.is_some() {
                            return Task::batch([task, self.play_from(track)]);
                        }
                        if self.opening_audio {
                            self.pending_play = Some(track);
                        }
                        return task;
                    }
                    Err(error) => {
                        self.library.scanning = false;
                        self.error = Some(error);
                    }
                }
            }
            Message::Listed(request, result) => return self.install(request, result),
            Message::Folder(path) => {
                self.context_menu = None;
                return self.library.select_folder(path, self.state.tag_cache);
            }
            Message::Tags(generation, batch, result) => {
                let task = self.accept_tags(generation, batch, result);
                self.sync_replay_gain();
                self.preload();
                return task;
            }
            Message::Cover(path, result) => {
                self.library.loading_cover = false;
                if self.state.track.as_ref() != Some(&path) {
                    return self.load_cover();
                }
                match result {
                    Ok((info, cover)) => {
                        let tags_changed = self.library.tags.get(&path) != Some(&info);
                        if tags_changed {
                            self.library.tags.insert(path.clone(), info);
                            self.library.list_revision = self.library.list_revision.wrapping_add(1);
                        }
                        self.library.covers.put(path, cover);
                        if tags_changed {
                            self.sync_replay_gain();
                            self.preload();
                            if !self.library.filter_query.is_empty()
                                || self.library.sort != library::TrackSort::Default
                            {
                                self.refilter();
                            }
                        } else if self.preload.needs_retry() {
                            self.preload();
                        }
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            Message::Filter(query) => {
                self.context_menu = None;
                self.library.set_filter(query);
                self.library.selected = None;
                self.refilter();
                return reset_scroll();
            }
            Message::SortBy(column) => {
                self.context_menu = None;
                self.library.sort = self.library.sort.toggle(column);
                self.refilter();
                return reset_scroll();
            }
            Message::Select(path) => self.library.selected = Some(path),
            Message::PlayNext(path) => {
                self.context_menu = None;
                if player_core::is_playable_path(&path) {
                    self.queue.enqueue_next(path);
                    self.preload();
                }
            }
            Message::QueuePlay(index) => {
                if let Some(path) = self.queue.peek_upcoming(index).map(Path::to_owned) {
                    self.sync_replay_gain_for(&path);
                    if self.send(AudioCommand::Play(path.clone())) {
                        self.queue.jump_to_upcoming(index);
                        self.library.selected = Some(path.clone());
                        return self.started(path, Duration::ZERO);
                    }
                }
            }
            Message::QueueRemove(index) => {
                if self.queue.remove_upcoming(index).is_some() {
                    self.preload();
                }
            }
            Message::QueueMove(from, to) => {
                if self.queue.move_upcoming(from, to) {
                    self.preload();
                }
            }
            Message::QueueClear => {
                if self.queue.clear_upcoming() {
                    self.preload();
                }
            }
            Message::RevealTrack(path) => {
                self.context_menu = None;
                return worker(move || reveal_track_in_os(&path), Message::RevealDone);
            }
            Message::RevealDone(result) => {
                if let Err(error) = result {
                    self.error = Some(error);
                }
            }
            Message::CopyPath(path) => {
                self.context_menu = None;
                return iced::clipboard::write(path.to_string_lossy().into_owned());
            }
            Message::Activate => {
                let selected = self
                    .visible_tracks()
                    .find(|path| Some(*path) == self.library.selected.as_ref())
                    .or_else(|| {
                        self.visible_tracks()
                            .find(|p| player_core::is_playable_path(p))
                    })
                    .cloned();
                if let Some(path) = selected {
                    return self.play_from(path);
                }
            }
            Message::PlayFrom(path) => {
                self.context_menu = None;
                return self.play_from(path);
            }
            Message::Previous => return self.navigate(false),
            Message::Next => return self.navigate(true),
            Message::Toggle if self.playback == PlaybackState::Playing => self.pause(),
            Message::Toggle | Message::Play => return self.play(),
            Message::Pause => self.pause(),
            Message::Stop => {
                if self.send(AudioCommand::Stop) {
                    self.stopped();
                }
            }
            Message::Shuffle(enabled) => {
                self.state.shuffle = enabled;
                self.queue.set_shuffle(enabled);
                self.preload();
            }
            Message::Repeat => self.cycle_repeat(),
            Message::CycleReplayGain => {
                self.state.replay_gain = self.state.replay_gain.next();
                self.sync_replay_gain();
                self.preload();
            }
            Message::Preview(seconds) => {
                self.preview = Duration::try_from_secs_f32(seconds).ok();
            }
            Message::Release => {
                if let Some(position) = self.preview {
                    self.seek(position);
                }
            }
            Message::Seek(position) => self.seek(position),
            Message::Skip(forward, delta) => {
                self.seek(if forward {
                    self.state.position.saturating_add(delta)
                } else {
                    self.state.position.saturating_sub(delta)
                });
            }
            Message::Volume(gain) => self.set_volume(gain),
            Message::VolumeStep(delta) => {
                let target = ((self.state.volume + delta) * 100.0).round() / 100.0;
                self.set_volume(target);
            }
            Message::ToggleMute => {
                if self.state.volume > 0.0 {
                    self.set_volume(0.0);
                } else {
                    let restore = if self.unmute_volume > 0.0 {
                        self.unmute_volume
                    } else {
                        1.0
                    };
                    self.set_volume(restore);
                }
            }
            Message::EqEnabled(enabled) => {
                self.state.eq.enabled = enabled;
                self.eq_dirty = false;
                self.eq_seen_generation = self.eq_generation;
                self.apply_eq();
            }
            Message::EqPreset(preset) => {
                self.state.eq.apply_preset(preset);
                self.eq_dirty = false;
                self.eq_seen_generation = self.eq_generation;
                self.apply_eq();
            }
            Message::EqPreamp(db) => {
                if self.state.eq.set_preamp(db) {
                    self.mark_eq_dirty();
                    self.apply_eq();
                }
            }
            Message::EqBand(band, db) => {
                if self.state.eq.set_band(band, db) {
                    self.mark_eq_dirty();
                    self.apply_eq();
                }
            }
            Message::EqCommit | Message::EqFlush => {}
            Message::EqReset => {
                self.state.eq.reset();
                self.eq_dirty = false;
                self.eq_seen_generation = self.eq_generation;
                self.apply_eq();
            }
            Message::Reconnect => {
                if self.engine.is_none() {
                    if !self.opening_audio {
                        self.opening_audio = true;
                        self.error = None;
                        return worker(
                            || Ok(Arc::new(AudioEngine::new()?) as Arc<dyn Audio>),
                            Message::Output,
                        );
                    }
                } else if self.send(AudioCommand::Reconnect) {
                    self.error = None;
                    self.output_failed = false;
                }
            }
            Message::Tick => return self.poll().0,
            Message::Opened(id) => {
                self.window = Some(id);
                let mut tasks = vec![window::run(id, media::window_handle)];
                if self.tray.is_none() {
                    let (tray, tray_task) = tray::Bridge::start();
                    self.tray = tray;
                    tasks.push(tray_task);
                }
                return Task::batch(tasks);
            }
            Message::Attach(hwnd) => {
                let (bridge, task) = media::Bridge::attach(hwnd);
                self.media = Some(bridge);
                return task;
            }
            Message::MediaClosed(result) => {
                self.media = None;
                if let Some(closing) = &mut self.closing {
                    closing.media = false;
                }
                if let Err(error) = result {
                    self.error.get_or_insert(error);
                }
            }
            Message::Tray(action) => match action {
                tray::Action::Show => return self.show_window(),
                tray::Action::ToggleWindow => {
                    return if self.hidden {
                        self.show_window()
                    } else {
                        self.hide_window()
                    };
                }
                tray::Action::TogglePlayback if self.playback == PlaybackState::Playing => {
                    self.pause();
                }
                tray::Action::TogglePlayback => return self.play(),
                tray::Action::Previous => return self.navigate(false),
                tray::Action::Next => return self.navigate(true),
                tray::Action::Quit => return self.close(),
            },
            Message::TrayClosed => {
                if let Some(closing) = &mut self.closing {
                    closing.tray = false;
                }
            }
            Message::WindowClose => {
                self.context_menu = None;
                if self.tray.is_some() && self.window.is_some() {
                    return self.hide_window();
                }
                return self.close();
            }
            Message::Raise => return self.show_window(),
            Message::Saved(result) => {
                let pending = self.saving == SaveState::Dirty;
                self.saving = SaveState::Idle;
                if let Err(error) = result {
                    self.error = Some(error);
                }
                if pending {
                    return self.save();
                }
            }
            Message::TagCacheSaved(_result) => {
                let pending = self.tag_cache_saving == SaveState::Dirty;
                self.tag_cache_saving = SaveState::Idle;
                if pending && self.state.tag_cache {
                    return self.save_tag_cache();
                }
            }
            Message::Close => return self.close(),
            Message::AudioClosed => {
                if let Some(closing) = &mut self.closing {
                    closing.audio = false;
                }
            }
            Message::ToggleEq
            | Message::ToggleQueue
            | Message::Collapse(_)
            | Message::FocusFilter
            | Message::Dismiss
            | Message::ExternalHover(_)
            | Message::OpenTrackMenu(..)
            | Message::CloseTrackMenu
            | Message::NavigateList(_) => {}
        }
        Task::none()
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "Row indices fit cleanly inside f32 scroll offsets"
    )]
    fn navigate_list(&mut self, nav: TrackNav) -> Task<Message> {
        const PAGE_ROWS: usize = 10;
        let len = self.library.rows.len();
        if len == 0 {
            return Task::none();
        }
        let current = || {
            let target = self
                .library
                .selected
                .as_ref()
                .or(self.state.track.as_ref())?;
            self.visible_tracks().position(|path| path == target)
        };
        let target = match nav {
            TrackNav::Current => {
                let Some(row) = self.current_track_row() else {
                    return Task::none();
                };
                row
            }
            TrackNav::Home => 0,
            TrackNav::End => len - 1,
            TrackNav::PageUp => current().unwrap_or(0).saturating_sub(PAGE_ROWS),
            TrackNav::PageDown => {
                current().map_or(PAGE_ROWS.min(len - 1), |i| (i + PAGE_ROWS).min(len - 1))
            }
        };
        let path = self.library.tracks[self.library.rows[target]].path.clone();
        self.library.selected = Some(path);
        match nav {
            TrackNav::Home => operation::snap_to(TRACKS, operation::RelativeOffset::START),
            TrackNav::End => operation::snap_to_end(TRACKS),
            TrackNav::Current | TrackNav::PageUp | TrackNav::PageDown => operation::scroll_to(
                TRACKS,
                operation::AbsoluteOffset {
                    x: None,
                    y: Some(target as f32 * lists::ROW),
                },
            ),
        }
    }

    fn apply_eq(&self) {
        if let Some(engine) = &self.engine {
            engine.set_eq(&self.state.eq);
        }
    }

    fn set_volume(&mut self, gain: f32) {
        if !gain.is_finite() {
            return;
        }
        let volume = gain.clamp(0.0, 1.0);
        if self.engine.is_none() || self.send(AudioCommand::SetVolume(volume)) {
            if volume > 0.0 {
                self.unmute_volume = volume;
            } else if self.state.volume > 0.0 {
                self.unmute_volume = self.state.volume;
            }
            self.state.volume = volume;
        }
    }

    fn mark_eq_dirty(&mut self) {
        let was_dirty = self.eq_dirty;
        self.eq_dirty = true;
        self.eq_generation = self.eq_generation.wrapping_add(1);
        if !was_dirty {
            self.eq_seen_generation = self.eq_generation;
        }
    }

    fn sync_time_labels(&mut self) {
        let pos = self.preview.unwrap_or(self.state.position);
        let pos_secs = pos.as_secs();
        if self.pos_label.0 != pos_secs {
            self.pos_label.0 = pos_secs;
            self.pos_label.1.clear();
            view::write_time(&mut self.pos_label.1, pos);
        }
        let dur = self.duration().unwrap_or_default();
        let dur_secs = dur.as_secs();
        if self.dur_label.0 != dur_secs {
            self.dur_label.0 = dur_secs;
            self.dur_label.1.clear();
            view::write_time(&mut self.dur_label.1, dur);
        }
    }

    fn publish_media(&mut self) {
        if let Some(media) = &mut self.media {
            let track = self.state.track.as_deref();
            let tags = track.and_then(|path| self.library.tags.get(path));
            let duration = self
                .engine_duration
                .or_else(|| tags.and_then(|tag| tag.duration));
            let cover = track
                .and_then(|path| self.library.covers.peek(path))
                .and_then(Option::as_ref)
                .map(|cached| (cached.hash, &cached.png));
            media.publish(&media::Snapshot {
                track,
                tags,
                duration,
                cover,
                playback: self.playback,
                position: self.state.position,
                #[cfg(target_os = "linux")]
                volume: f64::from(self.state.volume),
                #[cfg(target_os = "macos")]
                shuffle: self.state.shuffle,
            });
        }
    }

    fn tray_tooltip(&self) -> String {
        let title = self
            .state
            .track
            .as_deref()
            .map(|path| library::display_title(path, self.library.tags.get(path)));
        tray::format_tooltip(self.playback, title.as_deref())
    }

    // Only one atomic replacement runs at a time. Coalesce changes made during
    // a write and flush the latest position before allowing the window to exit.
    fn save(&mut self) -> Task<Message> {
        if self.saving != SaveState::Idle {
            self.saving = SaveState::Dirty;
            return Task::none();
        }
        self.saving = SaveState::Writing;
        let state = self.state.clone();
        worker(move || Ok(state.save()?), Message::Saved)
    }

    pub(crate) fn save_tag_cache(&mut self) -> Task<Message> {
        let Some(dir) = self.library.tag_cache_dir.clone() else {
            self.tag_cache_dirty = false;
            return Task::none();
        };
        if self.tag_cache_saving != SaveState::Idle {
            self.tag_cache_saving = SaveState::Dirty;
            return Task::none();
        }
        self.tag_cache_dirty = false;
        self.tag_cache_saving = SaveState::Writing;
        let slot = Arc::clone(&self.library.tag_cache);
        worker(
            move || {
                if let Ok(guard) = slot.lock()
                    && let Some(cache) = guard.as_ref()
                {
                    cache.save_to(&dir)?;
                }
                Ok(())
            },
            Message::TagCacheSaved,
        )
    }

    fn release_audio(engine: Arc<dyn Audio>) -> Task<Message> {
        // The last handle disconnects the channels and joins the decoder.
        Task::perform(
            async move {
                let _ = tokio::task::spawn_blocking(move || drop(engine)).await;
            },
            |()| Message::AudioClosed,
        )
    }

    fn show_window(&mut self) -> Task<Message> {
        self.hidden = false;
        if let Some(id) = self.window {
            return Task::batch([
                window::set_mode(id, window::Mode::Windowed),
                window::minimize(id, false),
                window::gain_focus(id),
            ]);
        }
        Task::none()
    }

    fn hide_window(&mut self) -> Task<Message> {
        self.hidden = true;
        let mut tasks = Vec::new();
        if let Some(id) = self.window {
            tasks.push(window::set_mode(id, window::Mode::Hidden));
        }
        if self.restored && self.eq_dirty {
            self.eq_dirty = false;
            tasks.push(self.save());
        }
        Task::batch(tasks)
    }

    fn close(&mut self) -> Task<Message> {
        self.context_menu = None;
        self.library
            .active_generation
            .store(u64::MAX, std::sync::atomic::Ordering::Release);
        let tray = self.tray.take();
        self.closing = Some(Closing {
            audio: self.opening_audio || self.engine.is_some(),
            media: self.media.take().is_some(),
            tray: tray.is_some(),
        });
        let mut tasks = Vec::new();
        if let Some(engine) = self.engine.take() {
            tasks.push(Self::release_audio(engine));
        }
        if let Some(tray) = tray {
            tasks.push(Task::perform(
                async move {
                    let _ = tokio::task::spawn_blocking(move || drop(tray)).await;
                },
                |()| Message::TrayClosed,
            ));
        }
        if self.restored {
            tasks.push(self.save());
            if self.tag_cache_dirty && self.state.tag_cache && self.library.tag_cache_dir.is_some()
            {
                tasks.push(self.save_tag_cache());
            }
        }
        Task::batch(tasks)
    }
}
