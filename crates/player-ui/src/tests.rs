use std::{
    collections::VecDeque,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use audio_engine::AudioEvent;
use iced::keyboard::{Location, Modifiers, key};
use player_core::{Folder, PlaybackSnapshot, RepeatMode};
use souvlaki::{MediaControlEvent, MediaPosition, SeekDirection};

use super::*;

struct Output {
    capacity: AtomicUsize,
    commands: Mutex<Vec<AudioCommand>>,
    events: Mutex<VecDeque<AudioEvent>>,
    snapshot: Mutex<PlaybackSnapshot>,
    eq_updates: Mutex<Vec<player_core::EqSettings>>,
}

impl Output {
    fn take(&self) -> Vec<AudioCommand> {
        std::mem::take(&mut *self.commands.lock().unwrap())
    }

    fn playing(&self, path: &str, seconds: u64) {
        let snapshot = PlaybackSnapshot {
            state: PlaybackState::Playing,
            track: Some(path.into()),
            duration: Some(Duration::from_secs(60)),
            position: Duration::from_secs(seconds),
            volume: 1.0,
        };
        *self.snapshot.lock().unwrap() = snapshot.clone();
        self.event(AudioEvent::Snapshot(snapshot));
    }

    fn event(&self, event: AudioEvent) {
        self.events.lock().unwrap().push_back(event);
    }
}

impl Audio for Output {
    fn send(&self, command: AudioCommand) -> Result<(), AudioError> {
        let mut commands = self.commands.lock().unwrap();
        if commands.len() >= self.capacity.load(Ordering::Relaxed) {
            return Err(AudioError::QueueFull);
        }
        commands.push(command);
        Ok(())
    }

    fn play_at(&self, path: PathBuf, position: Duration, paused: bool) -> Result<(), AudioError> {
        self.send(AudioCommand::Play(path))?;
        let mut commands = self.commands.lock().unwrap();
        if !position.is_zero() {
            commands.push(AudioCommand::Seek(position));
        }
        if paused {
            commands.push(AudioCommand::Pause);
        }
        Ok(())
    }

    fn snapshot(&self) -> PlaybackSnapshot {
        self.snapshot.lock().unwrap().clone()
    }

    fn try_event(&self) -> Result<Option<AudioEvent>, AudioError> {
        Ok(self.events.lock().unwrap().pop_front())
    }

    fn set_eq(&self, settings: &player_core::EqSettings) {
        self.eq_updates.lock().unwrap().push(settings.clone());
    }
}

fn root() -> Arc<Folder> {
    Arc::new(Folder {
        path: "music".into(),
        track_count: 5,
        tracks: ["music/a.FLAC", "music/b.ogg", "music/c.mp3", "music/d.mp3"]
            .map(PathBuf::from)
            .into(),
        children: vec![Folder {
            path: "music/live".into(),
            track_count: 1,
            tracks: vec!["music/live/e.mp3".into()],
            children: Vec::new(),
        }],
    })
}

fn send(player: &mut Player, message: Message) {
    // Drop the returned tasks. Tests supply their results without an Iced runtime.
    drop(player.update(message));
}

// Exercise the real blocking worker without starting a GUI or running
// unrelated tasks such as persistence, cover loading, or widget operations.
fn worker_result(task: Task<Message>) -> Message {
    use iced::futures::StreamExt;
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            while let Some(action) = stream.next().await {
                if let iced_runtime::Action::Output(message) = action {
                    return message;
                }
            }
            panic!("The worker did not return a message.");
        })
}

fn listed(player: &mut Player, root: Arc<Folder>) {
    let selected = player.state.selected_folder.as_deref();
    let result = Listing::new(root, selected);
    send(
        player,
        Message::Listed(player.library.request, Ok(Arc::new(result))),
    );
}

fn player() -> (Player, Arc<Output>) {
    let output = Arc::new(Output {
        capacity: usize::MAX.into(),
        commands: Mutex::default(),
        events: Mutex::default(),
        snapshot: Mutex::new(PlaybackSnapshot {
            state: PlaybackState::Stopped,
            track: None,
            position: Duration::ZERO,
            duration: None,
            volume: 1.0,
        }),
        eq_updates: Mutex::default(),
    });
    let mut player = Player {
        engine: Some(output.clone()),
        ..Player::default()
    };
    send(&mut player, Message::Picked(Some("music".into())));
    listed(&mut player, root());
    (player, output)
}

fn tags(path: &str) -> TrackMetadata {
    TrackMetadata {
        path: path.into(),
        title: Some("Atlantic".into()),
        artist: Some("North Line".into()),
        album: None,
        track_number: None,
        duration: Some(Duration::from_secs(60)),
        codec: Some("MP3".into()),
        sample_rate_hz: Some(44100),
    }
}

#[test]
fn rejected_skips_keep_queue_selection_and_audio_in_sync() {
    let (mut player, output) = player();
    send(&mut player, Message::Play);
    output.capacity.store(0, Ordering::Relaxed);
    for action in [Message::Next, Message::PlayFrom("music/d.mp3".into())] {
        send(&mut player, action);
        assert_eq!(player.queue.current(), Some(Path::new("music/a.FLAC")));
        assert_eq!(player.state.track.as_deref(), player.queue.current());
        assert_eq!(player.library.selected, player.state.track);
        assert_eq!(player.error, Some(AudioError::QueueFull.to_string()));
    }
}

#[test]
fn rejected_volume_does_not_change_the_displayed_gain() {
    let (mut player, output) = player();
    output.capacity.store(0, Ordering::Relaxed);
    send(&mut player, Message::Volume(0.0));
    assert_eq!(player.state.volume.to_bits(), 1.0_f32.to_bits());
    assert_eq!(player.error, Some(AudioError::QueueFull.to_string()));
}

#[test]
fn paused_controls_drain_errors_without_a_position_timer() {
    let (mut player, output) = player();
    let idle = player.subscription().units();
    send(&mut player, Message::Play);
    send(&mut player, Message::Pause);
    output.event(AudioEvent::Error(AudioError::Open {
        path: "music/c.mp3".into(),
        source: std::io::ErrorKind::NotFound.into(),
    }));
    send(&mut player, Message::Volume(0.3));
    assert!(player.error.is_some());
    assert_eq!(player.playback, PlaybackState::Paused);
    assert_eq!(player.subscription().units(), idle);
}

#[test]
fn preload_retries_after_command_pressure_but_not_after_a_file_error() {
    let (mut player, output) = player();
    output.capacity.store(1, Ordering::Relaxed);
    send(&mut player, Message::Play);
    assert_eq!(output.take(), [AudioCommand::Play("music/a.FLAC".into())]);
    output.playing("music/a.FLAC", 1);
    send(&mut player, Message::Tick);
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext("music/c.mp3".into())]
    );
    assert!(player.error.is_none());
    output.event(AudioEvent::Error(AudioError::Open {
        path: "music/c.mp3".into(),
        source: std::io::ErrorKind::NotFound.into(),
    }));
    send(&mut player, Message::Tick);
    send(&mut player, Message::Tick);
    assert_eq!(output.take(), []);
    assert!(player.error.is_some());
}

#[test]
fn short_track_can_advance_if_it_ends_before_the_preload_retry() {
    let (mut player, output) = player();
    output.capacity.store(1, Ordering::Relaxed);
    send(&mut player, Message::Play);
    output.take();
    output.event(AudioEvent::EndOfTrack);
    send(&mut player, Message::Tick);
    assert_eq!(output.take(), [AudioCommand::Play("music/c.mp3".into())]);
    assert_eq!(player.state.track.as_deref(), player.queue.current());
    assert_eq!(player.playback, PlaybackState::Playing);
}

#[test]
fn close_during_startup_waits_for_worker_to_release_late_audio() {
    let (mut app, boot) = Player::boot();
    drop(boot);
    let (_, output) = player();
    let closing = app.update(Message::Close);
    assert_eq!(
        closing.units(),
        0,
        "cannot exit before output initialization finishes"
    );
    let task = app.update(Message::Output(Ok(output.clone())));
    assert!(app.engine.is_none());
    assert_eq!(
        Arc::strong_count(&output),
        2,
        "worker owns the audio handle"
    );
    drop(task);
    assert_eq!(app.update(Message::AudioClosed).units(), 1);
}

#[test]
fn empty_folder_and_a_missing_restored_track_are_idle() {
    let (mut player, output) = player();
    let idle = player.subscription().units();
    player.state.track = Some("music/gone.mp3".into());
    player.state.position = Duration::from_secs(8);
    let empty = Folder {
        path: "music".into(),
        ..Folder::default()
    };
    send(&mut player, Message::Picked(Some("music".into())));
    listed(&mut player, Arc::new(empty));
    for action in [
        Message::Activate,
        Message::Play,
        Message::Next,
        Message::Previous,
    ] {
        send(&mut player, action);
    }
    assert_eq!(player.visible_tracks().count(), 0);
    assert_eq!(player.state.track, None);
    assert_eq!(player.state.position, Duration::ZERO);
    assert_eq!(player.subscription().units(), idle);
    assert_eq!(output.take(), []);
    drop(view::view(&player));
}

#[test]
fn rapid_skips_schedule_only_the_latest_cover_after_the_current_job() {
    let (mut player, _) = player();
    let first = player.update(Message::Play);
    assert_eq!(first.units(), 1);
    assert_eq!(player.update(Message::Next).units(), 0);
    assert_eq!(player.update(Message::Next).units(), 0);
    let latest = player.update(Message::Cover(
        "music/a.FLAC".into(),
        Err("obsolete".into()),
    ));
    assert_eq!(latest.units(), 1);
    assert_eq!(
        player.state.track.as_deref(),
        Some(Path::new("music/d.mp3"))
    );
    assert!(player.error.is_none());
}

#[test]
fn end_before_first_snapshot_disables_the_timer() {
    let (mut player, output) = player();
    let idle = player.subscription().units();
    send(&mut player, Message::PlayFrom("music/d.mp3".into()));
    output.event(AudioEvent::EndOfTrack);
    send(&mut player, Message::Tick);
    assert_eq!(player.subscription().units(), idle);
    assert_eq!(player.playback, PlaybackState::Stopped);
}

#[test]
fn enormous_image_dimensions_are_rejected_before_thumbnailing() {
    let image = image::RgbaImage::new(8193, 1);
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    assert!(library::decode_cover(bytes.get_ref()).is_none());
}

#[test]
fn initial_window_has_the_player_title_and_dark_theme() {
    let app = application();
    let window = window::Id::unique();
    let player = Player::default();
    let settings = Program::window(&app).unwrap();
    assert!(settings.icon.is_some());
    assert_eq!(Program::title(&app, &player, window), "Clef");
    assert_eq!(Program::theme(&app, &player, window), Some(Theme::Dark));
}

#[test]
fn app_icon_renders_the_clef_mark_with_transparent_corners() {
    let (rgba, size) = icons::app_icon().unwrap().into_raw();
    assert_eq!(size, iced::Size::new(64, 64));
    assert_eq!(rgba.len(), 64 * 64 * 4);
    let pixel = |x: usize, y: usize| {
        let index = (y * 64 + x) * 4;
        &rgba[index..index + 4]
    };
    assert_eq!(pixel(0, 0), [0, 0, 0, 0]);
    assert_eq!(pixel(32, 8), [33, 60, 56, 255]);
    assert_eq!(pixel(15, 32), [131, 226, 198, 255]);
    assert_eq!(pixel(48, 32), [33, 60, 56, 255]);
    assert_eq!(pixel(32, 32), [241, 243, 246, 255]);
    drop(view::view(&Player::default()));
}

#[test]
fn restore_rebuilds_queue_and_waits_for_explicit_play() {
    let (mut player, output) = player();
    let saved = PersistedState {
        root_folder: Some("music".into()),
        selected_folder: Some("music".into()),
        track: Some("music/live/e.mp3".into()),
        position: Duration::from_secs(17),
        volume: 0.4,
        repeat: RepeatMode::All,
        shuffle: false,
        eq: player_core::EqSettings::default(),
    };
    send(&mut player, Message::Restored(Ok(saved.clone())));
    listed(&mut player, root());
    assert_eq!(player.state, saved);
    assert_eq!(player.playback, PlaybackState::Stopped);
    assert_eq!(player.queue.current_index(), Some(3));
    assert_eq!(output.take(), [AudioCommand::SetVolume(0.4)]);
    send(&mut player, Message::Play);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play("music/live/e.mp3".into()),
            AudioCommand::Seek(Duration::from_secs(17)),
            AudioCommand::PreloadNext("music/a.FLAC".into())
        ]
    );
}

#[test]
fn enter_starts_selected_track_and_only_playing_adds_a_timer() {
    let (mut player, output) = player();
    let idle = player.subscription().units();
    send(&mut player, Message::Select("music/c.mp3".into()));
    assert_eq!(output.take(), []);
    send(&mut player, Message::Activate);
    assert_eq!(player.subscription().units(), idle + 1);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play("music/c.mp3".into()),
            AudioCommand::PreloadNext("music/d.mp3".into()),
        ]
    );
    send(&mut player, Message::Tick);
    assert_eq!(
        player.playback,
        PlaybackState::Playing,
        "Play is not acknowledged yet"
    );
    send(&mut player, Message::Toggle);
    assert_eq!(player.subscription().units(), idle);
    assert_eq!(player.playback, PlaybackState::Paused);
    send(&mut player, Message::Toggle);
    assert_eq!(player.subscription().units(), idle + 1);
    send(&mut player, Message::Stop);
    assert_eq!(player.subscription().units(), idle);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Pause,
            AudioCommand::Resume,
            AudioCommand::Stop
        ]
    );
}

#[test]
fn track_changed_advances_once_and_preloads_without_restarting() {
    let (mut player, output) = player();
    send(&mut player, Message::PlayFrom("music/a.FLAC".into()));
    assert_eq!(player.queue.current_index(), Some(0));
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play("music/a.FLAC".into()),
            AudioCommand::PreloadNext("music/c.mp3".into())
        ]
    );
    output.playing("music/a.FLAC", 58);
    output.event(AudioEvent::TrackChanged("music/c.mp3".into()));
    output.playing("music/c.mp3", 1);
    send(&mut player, Message::Tick);
    send(&mut player, Message::Tick);
    assert_eq!(player.queue.current_index(), Some(1));
    assert_eq!(player.state.track.as_deref(), player.queue.current());
    assert_eq!(player.state.position, Duration::from_secs(1));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext("music/d.mp3".into())]
    );
    output.event(AudioEvent::TrackChanged("music/d.mp3".into()));
    output.playing("music/d.mp3", 0);
    send(&mut player, Message::Tick);
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext("music/live/e.mp3".into())]
    );
    output.event(AudioEvent::TrackChanged("music/live/e.mp3".into()));
    output.playing("music/live/e.mp3", 0);
    output.event(AudioEvent::EndOfTrack);
    send(&mut player, Message::Tick);
    assert_eq!(player.playback, PlaybackState::Stopped);
    assert_eq!(player.queue.current_index(), Some(3));
    assert_eq!(output.take(), []);
}

#[test]
fn filtering_and_folder_changes_replace_the_successor_without_interrupting_playback() {
    let (mut player, output) = player();
    send(&mut player, Message::Filter("north line".into()));
    assert_eq!(player.visible_tracks().count(), 0);
    send(
        &mut player,
        Message::Tags(1, 0..4, Ok(Arc::from([tags("music/c.mp3")]))),
    );
    assert_eq!(player.visible_tracks().count(), 1);
    for query in ["ATLANTIC", " c.Mp3 "] {
        send(&mut player, Message::Filter(query.into()));
        assert_eq!(player.visible_tracks().count(), 1);
    }
    send(&mut player, Message::Activate);
    assert_eq!(player.queue.current(), Some(Path::new("music/c.mp3")));
    assert_eq!(output.take(), [AudioCommand::Play("music/c.mp3".into())]);
    send(&mut player, Message::Filter(String::new()));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext("music/d.mp3".into())]
    );
    let result = worker_result(player.update(Message::Folder("music/live".into())));
    send(&mut player, result);
    assert_eq!(player.visible_tracks().count(), 1);
    assert_eq!(player.library.filter, "");
    send(
        &mut player,
        Message::Tags(1, 4..5, Ok(Arc::from([tags("music/a.FLAC")]))),
    );
    assert!(!player.library.tags.contains_key(Path::new("music/a.FLAC")));
    assert_eq!(
        player.state.track.as_deref(),
        Some(Path::new("music/c.mp3"))
    );
    assert_eq!(player.queue.current(), None);
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext("music/live/e.mp3".into())]
    );
    send(&mut player, Message::Next);
    assert_eq!(
        output.take(),
        [AudioCommand::Play("music/live/e.mp3".into())]
    );
    assert_eq!(player.queue.peek_previous(), None);
    let result = worker_result(player.update(Message::Folder("music".into())));
    send(&mut player, result);
    send(&mut player, Message::Previous);
    assert_eq!(player.queue.current(), Some(Path::new("music/d.mp3")));
}

#[test]
fn root_and_sidebar_workers_list_the_latest_subtree_and_filter_relative_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let artist = root.join("Artist 2");
    let album = artist.join("Album 10");
    let empty = artist.join("Empty");
    std::fs::create_dir_all(&album).unwrap();
    std::fs::create_dir(&empty).unwrap();
    let files = [
        artist.join("intro.wav"),
        album.join("2.mp3"),
        album.join("10.flac"),
        root.join("Artist 10/1.mp3"),
    ];
    std::fs::create_dir(root.join("Artist 10")).unwrap();
    for path in &files {
        std::fs::write(path, []).unwrap();
    }

    let (mut player, output) = player();
    let result = worker_result(player.update(Message::Picked(Some(root.into()))));
    let tags = worker_result(player.update(result));
    assert!(player.visible_tracks().eq(files.iter()));
    assert_eq!(player.queue.peek_next(), Some(files[1].as_path()));
    send(&mut player, tags);
    send(&mut player, Message::Filter("artist 2/ALBUM 10".into()));
    assert!(player.visible_tracks().eq(files[1..3].iter()));
    drop(view::view(&player));
    send(&mut player, Message::Play);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play(files[1].clone()),
            AudioCommand::PreloadNext(files[2].clone())
        ]
    );

    let late = player.update(Message::Folder(empty.clone()));
    let latest = player.update(Message::Folder(artist.clone()));
    send(&mut player, worker_result(latest));
    send(&mut player, worker_result(late));
    assert_eq!(player.state.selected_folder, Some(artist));
    assert!(player.visible_tracks().eq(files[..3].iter()));
    assert_eq!(
        player.library.tracks[1].relative_folder.as_ref(),
        "Album 10"
    );
    assert_eq!(output.take(), []);
    let result = worker_result(player.update(Message::Folder(empty)));
    send(&mut player, result);
    assert_eq!(player.visible_tracks().count(), 0);
    assert_eq!(player.queue.peek_next(), None);
    assert!(player.preload.sent.is_none());
    assert_eq!(output.take(), [AudioCommand::Play(files[1].clone())]);
    let result = worker_result(player.update(Message::Folder(root.into())));
    send(&mut player, result);
    assert!(player.visible_tracks().eq(files.iter()));
    assert_eq!(output.take(), [AudioCommand::PreloadNext(files[2].clone())]);
}

#[test]
fn filtering_to_no_playable_tracks_retries_preload_cancellation_while_paused() {
    let (mut player, output) = player();
    send(&mut player, Message::Play);
    output.playing("music/a.FLAC", 12);
    send(&mut player, Message::Tick);
    send(&mut player, Message::Pause);
    output.take();
    output.capacity.store(0, Ordering::Relaxed);
    send(&mut player, Message::Filter(".ogg".into()));
    assert_eq!(player.visible_tracks().count(), 1);
    assert_eq!(player.queue.peek_next(), None);
    assert!(player.preload.sent.is_some());
    output.capacity.store(1, Ordering::Relaxed);
    send(&mut player, Message::Next);
    assert_eq!(player.playback, PlaybackState::Paused);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play("music/a.FLAC".into()),
            AudioCommand::Seek(Duration::from_secs(12)),
            AudioCommand::Pause,
        ]
    );
    assert!(player.preload.sent.is_none());
    assert!(player.error.is_none());
}

#[test]
fn metadata_orders_complete_albums_and_updates_the_filtered_preload() {
    let (mut player, output) = player();
    let numbered = |path, number| TrackMetadata {
        track_number: Some(number),
        ..tags(path)
    };
    send(&mut player, Message::Filter(".mp3".into()));
    send(&mut player, Message::Play);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play("music/c.mp3".into()),
            AudioCommand::PreloadNext("music/d.mp3".into())
        ]
    );
    send(
        &mut player,
        Message::Tags(
            1,
            0..3,
            Ok(Arc::from([
                numbered("music/a.FLAC", 1),
                numbered("music/c.mp3", 3),
            ])),
        ),
    );
    assert_eq!(output.take(), []);
    send(
        &mut player,
        Message::Tags(
            1,
            3..5,
            Ok(Arc::from([
                numbered("music/d.mp3", 2),
                numbered("music/live/e.mp3", 1),
            ])),
        ),
    );
    let expected = ["music/d.mp3", "music/c.mp3", "music/live/e.mp3"].map(PathBuf::from);
    assert!(player.visible_tracks().eq(expected.iter()));
    assert_eq!(player.queue.current_index(), Some(1));
    assert_eq!(player.queue.peek_next(), Some(expected[2].as_path()));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext(expected[2].clone())]
    );
}

#[test]
fn slider_preview_survives_polling_and_seeks_once_on_release() {
    let (mut player, output) = player();
    send(&mut player, Message::Play);
    output.take();
    output.playing("music/a.FLAC", 9);
    send(&mut player, Message::Preview(15.0));
    send(&mut player, Message::Preview(58.0));
    send(&mut player, Message::Tick);
    assert_eq!(player.preview, Some(Duration::from_secs(58)));
    assert_eq!(player.state.position, Duration::from_secs(9));
    assert_eq!(output.take(), []);
    send(&mut player, Message::Release);
    assert_eq!(output.take(), [AudioCommand::Seek(Duration::from_secs(58))]);
    assert!(player.preview.is_none());
    send(&mut player, Message::Skip(true, Duration::from_secs(5)));
    send(&mut player, Message::Skip(false, Duration::from_secs(90)));
    assert_eq!(
        output.take(),
        [
            AudioCommand::Seek(Duration::from_secs(60)),
            AudioCommand::Seek(Duration::ZERO)
        ]
    );
}

#[test]
fn shuffle_and_repeat_refresh_the_non_consuming_preload() {
    let (mut player, output) = player();
    send(&mut player, Message::Play);
    send(&mut player, Message::Shuffle(true));
    assert!(player.queue.shuffle());
    assert_eq!(player.queue.current(), Some(Path::new("music/a.FLAC")));
    assert_eq!(player.queue.peek_next(), player.preload.sent.as_deref());
    send(&mut player, Message::Repeat);
    send(&mut player, Message::Repeat);
    assert_eq!(player.queue.repeat(), RepeatMode::One);
    assert_eq!(player.queue.current(), player.queue.peek_next());
    assert_eq!(
        output.take().last(),
        Some(&AudioCommand::PreloadNext("music/a.FLAC".into()))
    );
    send(&mut player, Message::Repeat);
    assert_eq!(player.state.repeat, RepeatMode::Off);
}

#[test]
fn failed_play_stops_polling_and_unsupported_rows_never_reach_the_decoder() {
    let (mut player, output) = player();
    send(&mut player, Message::PlayFrom("music/b.ogg".into()));
    assert_eq!(output.take(), []);
    assert!(player.error.is_some());
    send(&mut player, Message::Play);
    output.event(AudioEvent::Error(AudioError::StreamFailed));
    send(&mut player, Message::Tick);
    assert_eq!(player.playback, PlaybackState::Stopped);
    assert_eq!(player.error, Some(AudioError::StreamFailed.to_string()));
}

#[test]
fn saves_coalesce_and_exit_waits_for_the_latest_settings_and_audio() {
    let (mut player, _) = player();
    player.restored = true;
    send(&mut player, Message::Volume(0.2));
    assert!(player.saving == SaveState::Writing);
    send(&mut player, Message::Volume(0.3));
    assert!(player.saving == SaveState::Dirty);
    send(&mut player, Message::Close);
    assert!(player.closing.as_ref().unwrap().audio && player.engine.is_none());
    send(&mut player, Message::Saved(Ok(())));
    assert!(player.saving == SaveState::Writing);
    send(&mut player, Message::AudioClosed);
    assert!(player.saving == SaveState::Writing && !player.closing.as_ref().unwrap().audio);
    send(&mut player, Message::Saved(Ok(())));
    assert!(player.saving == SaveState::Idle);
    assert_eq!(player.state.volume, 0.3);
}

#[test]
fn captured_filter_keys_never_toggle_or_seek() {
    let event = |named, status| {
        let key = Key::Named(named);
        shortcut(
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
                location: Location::Standard,
                modifiers: Modifiers::empty(),
                text: None,
                repeat: false,
            }),
            status,
            window::Id::unique(),
        )
    };
    for key in [Named::Space, Named::ArrowLeft, Named::ArrowRight] {
        assert!(event(key, event::Status::Captured).is_none());
    }
    assert!(matches!(
        event(Named::Space, event::Status::Ignored),
        Some(Message::Toggle)
    ));
    assert!(
        matches!(event(Named::ArrowLeft, event::Status::Ignored), Some(Message::Skip(false, d)) if d == Duration::from_secs(5))
    );
}

#[test]
fn media_commands_use_the_same_state_transitions_and_survive_detach() {
    let (mut player, output) = player();
    for event in [
        MediaControlEvent::Play,
        MediaControlEvent::SetPosition(MediaPosition(Duration::from_secs(10))),
        MediaControlEvent::Seek(SeekDirection::Backward),
        MediaControlEvent::SetVolume(2.0),
        MediaControlEvent::Pause,
    ] {
        send(&mut player, media::command(&event).unwrap());
    }
    send(
        &mut player,
        Message::MediaClosed(Err("Service unavailable".into())),
    );
    assert_eq!(player.playback, PlaybackState::Paused);
    assert_eq!(player.state.position, Duration::from_secs(5));
    assert_eq!(player.state.volume, 1.0);
    assert_eq!(output.take().last(), Some(&AudioCommand::Pause));
    send(&mut player, Message::Toggle);
    assert_eq!(output.take(), [AudioCommand::Resume]);
}

#[test]
fn artwork_is_bounded_and_stale_loads_cannot_replace_the_header() {
    let (mut player, _) = player();
    let capacity = player.library.covers.cap().get();
    let handle = Handle::from_rgba(1, 1, vec![0; 4]);
    for index in 0..=capacity {
        let path = format!("music/{index}.mp3");
        player.state.track = Some(path.clone().into());
        send(
            &mut player,
            Message::Cover(path.clone().into(), Ok((tags(&path), Some(handle.clone())))),
        );
    }
    assert_eq!(player.library.covers.len(), capacity);
    assert!(!player.library.covers.contains(Path::new("music/0.mp3")));
    send(
        &mut player,
        Message::Cover("old.mp3".into(), Err("stale".into())),
    );
    assert!(player.error.is_none());
    let current = player.state.track.as_ref().unwrap();
    assert_eq!(
        player
            .library
            .covers
            .peek(current)
            .unwrap()
            .as_ref()
            .unwrap()
            .id(),
        handle.id()
    );
}

#[test]
fn decoding_crops_and_rounds_the_cached_pixels() {
    let source = image::RgbaImage::from_pixel(320, 220, image::Rgba([8, 24, 42, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    source
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let Some(Handle::Rgba {
        width,
        height,
        pixels,
        ..
    }) = library::decode_cover(bytes.get_ref())
    else {
        panic!("Cover was not decoded to RGBA");
    };
    assert_eq!((width, height), (192, 192));
    assert_eq!(pixels.len(), 192 * 192 * 4);
    assert_eq!(pixels[3], 0);
    assert_eq!(pixels[pixels.len() - 1], 0);
    let center = (96 * 192 + 96) * 4;
    assert_eq!(&pixels[center..center + 4], &[8, 24, 42, 255]);
    assert!(library::decode_cover(b"broken").is_none());
}

#[test]
fn a_failed_preload_does_not_stop_playback() {
    let (mut player, output) = player();
    send(&mut player, Message::Play);
    output.playing("music/a.FLAC", 3);
    output.event(AudioEvent::Error(AudioError::Open {
        path: "music/c.mp3".into(),
        source: std::io::ErrorKind::NotFound.into(),
    }));
    send(&mut player, Message::Tick);
    assert!(player.error.is_some());
    assert!(player.preload.sent.is_none());
    assert_eq!(player.playback, PlaybackState::Playing);
    assert_eq!(player.state.position, Duration::from_secs(3));
}

#[test]
fn a_late_error_from_a_replaced_track_does_not_stop_the_new_selection() {
    let (mut player, output) = player();
    send(&mut player, Message::Play);
    send(&mut player, Message::PlayFrom("music/c.mp3".into()));
    output.event(AudioEvent::Error(AudioError::Open {
        path: "music/a.FLAC".into(),
        source: std::io::ErrorKind::NotFound.into(),
    }));
    output.playing("music/c.mp3", 1);
    send(&mut player, Message::Tick);
    assert!(player.error.is_none());
    assert_eq!(player.playback, PlaybackState::Playing);
    assert_eq!(
        player.state.track.as_deref(),
        Some(Path::new("music/c.mp3"))
    );
}

#[test]
fn turning_repeat_off_on_last_track_clears_the_preload_and_preserves_pause() {
    let (mut player, output) = player();
    send(&mut player, Message::Repeat);
    send(&mut player, Message::PlayFrom("music/live/e.mp3".into()));
    output.playing("music/live/e.mp3", 8);
    send(&mut player, Message::Tick);
    send(&mut player, Message::Pause);
    send(&mut player, Message::Repeat);
    output.take();
    output.capacity.store(1, Ordering::Relaxed);
    send(&mut player, Message::Repeat);
    assert!(player.preload.sent.is_none());
    assert_eq!(player.playback, PlaybackState::Paused);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play("music/live/e.mp3".into()),
            AudioCommand::Seek(Duration::from_secs(8)),
            AudioCommand::Pause,
        ]
    );
}

#[test]
fn eq_slider_drag_updates_engine_immediately_and_saves_on_commit() {
    let (mut player, output) = player();
    player.restored = true;
    send(&mut player, Message::EqBand(5, 6.5));
    assert_eq!(player.saving, SaveState::Idle);
    assert!(player.eq_dirty);
    assert_eq!(player.state.eq.preset, EqPreset::Custom);
    assert_eq!(player.state.eq.bands_db[5], 6.5);

    send(&mut player, Message::EqPreamp(-2.0));
    assert_eq!(player.saving, SaveState::Idle);
    assert_eq!(output.eq_updates.lock().unwrap().len(), 2);
    assert_eq!(output.eq_updates.lock().unwrap()[1].preamp_db, -2.0);

    send(&mut player, Message::EqCommit);
    assert_eq!(player.saving, SaveState::Writing);
    assert!(!player.eq_dirty);
}

#[test]
fn eq_presets_toggle_reset_and_restore_sync_with_engine() {
    let (mut player, output) = player();
    player.restored = true;
    send(&mut player, Message::ToggleEq);
    assert!(player.eq_open);
    drop(view::view(&player));

    send(&mut player, Message::EqEnabled(true));
    assert_eq!(player.saving, SaveState::Writing);
    send(&mut player, Message::Saved(Ok(())));
    send(&mut player, Message::EqPreset(EqPreset::Rock));
    assert_eq!(player.state.eq.preset, EqPreset::Rock);
    assert_eq!(player.state.eq.bands_db, EqPreset::Rock.gains_db().unwrap());
    drop(view::view(&player));

    send(&mut player, Message::Saved(Ok(())));
    send(&mut player, Message::EqReset);
    assert!(player.state.eq.enabled);
    assert_eq!(player.state.eq.preset, EqPreset::Flat);
    assert_eq!(player.state.eq.bands_db, [0.0; 10]);

    let saved = PersistedState {
        eq: player_core::EqSettings {
            enabled: true,
            preset: EqPreset::Vocal,
            preamp_db: -1.0,
            bands_db: EqPreset::Vocal.gains_db().unwrap(),
        },
        ..PersistedState::default()
    };
    send(&mut player, Message::Restored(Ok(saved.clone())));
    assert_eq!(output.eq_updates.lock().unwrap().last(), Some(&saved.eq));
}

#[test]
fn window_close_hides_when_tray_is_active_and_quits_when_absent() {
    let (mut with_tray, _) = player();
    with_tray.window = Some(window::Id::unique());
    with_tray.tray = Some(tray::Bridge::mock());
    send(&mut with_tray, Message::WindowClose);
    assert!(with_tray.hidden);
    assert!(with_tray.closing.is_none());

    let (mut without_tray, _) = player();
    without_tray.window = Some(window::Id::unique());
    send(&mut without_tray, Message::WindowClose);
    assert!(without_tray.closing.is_some());
}

#[test]
fn tray_actions_control_visibility_playback_and_quit() {
    let (mut player, output) = player();
    player.window = Some(window::Id::unique());
    player.tray = Some(tray::Bridge::mock());

    send(&mut player, Message::Tray(tray::Action::ToggleWindow));
    assert!(player.hidden);
    send(&mut player, Message::Tray(tray::Action::Show));
    assert!(!player.hidden);

    send(&mut player, Message::Tray(tray::Action::TogglePlayback));
    assert_eq!(player.playback, PlaybackState::Playing);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play("music/a.FLAC".into()),
            AudioCommand::PreloadNext("music/c.mp3".into())
        ]
    );
    send(&mut player, Message::Tray(tray::Action::Next));
    assert_eq!(
        player.state.track.as_deref(),
        Some(Path::new("music/c.mp3"))
    );
    send(&mut player, Message::Tray(tray::Action::Previous));
    assert_eq!(
        player.state.track.as_deref(),
        Some(Path::new("music/a.FLAC"))
    );
    send(&mut player, Message::Tray(tray::Action::TogglePlayback));
    assert_eq!(player.playback, PlaybackState::Paused);

    send(&mut player, Message::Tray(tray::Action::Quit));
    assert!(player.closing.is_some());
}

#[test]
fn large_library_filter_and_virtualized_view_handle_5000_tracks() {
    let mut children = Vec::new();
    for album in 0..50 {
        let tracks = (0..100)
            .map(|track| PathBuf::from(format!("lib/Album {album:02}/Track {track:03}.mp3")))
            .collect();
        children.push(Folder {
            path: format!("lib/Album {album:02}").into(),
            track_count: 100,
            tracks,
            children: Vec::new(),
        });
    }
    let big = Arc::new(Folder {
        path: "lib".into(),
        track_count: 5000,
        tracks: Vec::new(),
        children,
    });
    let (mut player, _) = player();
    listed(&mut player, big);
    assert_eq!(player.visible_tracks().count(), 5000);

    for row in [0, 2500, 4990] {
        send(&mut player, Message::Scroll(row));
        drop(view::view(&player));
    }

    send(&mut player, Message::Filter("ALBUM 12".into()));
    assert_eq!(player.visible_tracks().count(), 100);
    send(&mut player, Message::Filter("track 042".into()));
    assert_eq!(player.visible_tracks().count(), 50);
}

#[test]
fn oversized_cover_downscales_to_bounded_thumbnail() {
    let source = image::RgbaImage::from_pixel(2048, 1536, image::Rgba([20, 40, 60, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    source
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let Some(Handle::Rgba {
        width,
        height,
        pixels,
        ..
    }) = library::decode_cover(bytes.get_ref())
    else {
        panic!("Cover was not decoded to RGBA");
    };
    assert_eq!((width, height), (192, 192));
    assert_eq!(pixels.len(), 192 * 192 * 4);
}
