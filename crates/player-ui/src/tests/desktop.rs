use std::{path::Path, sync::Arc, time::Duration};

use audio_engine::AudioCommand;
use iced::{
    Program, Theme, event,
    keyboard::{
        self, Key, Location, Modifiers,
        key::{self, Named},
    },
    window,
};
use player_core::{PersistedState, PlaybackState};
use souvlaki::{MediaControlEvent, MediaPosition, SeekDirection};

use super::{player, send, tags};
use crate::{
    ExternalOpen, Message, Player, SaveState, application, icons, library, media, shortcut, tray,
    view,
};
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
            AudioCommand::PreloadNext {
                path: "music/c.mp3".into(),
                replay_gain: 1.0,
            }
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
fn shortcuts_cover_eq_mute_and_volume_stepping_and_respect_focus() {
    let key_event = |key: Key, modifiers: Modifiers, status: event::Status| {
        shortcut(
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
                location: Location::Standard,
                modifiers,
                text: None,
                repeat: false,
            }),
            status,
            window::Id::unique(),
        )
    };
    assert!(matches!(
        key_event(
            Key::Character("j".into()),
            Modifiers::COMMAND,
            event::Status::Captured
        ),
        Some(Message::NavigateList(crate::TrackNav::Current))
    ));
    assert!(matches!(
        key_event(
            Key::Character("e".into()),
            Modifiers::CTRL,
            event::Status::Captured
        ),
        Some(Message::ToggleEq)
    ));
    assert!(matches!(
        key_event(
            Key::Character("E".into()),
            Modifiers::CTRL,
            event::Status::Ignored
        ),
        Some(Message::ToggleEq)
    ));
    assert!(
        key_event(
            Key::Character("m".into()),
            Modifiers::empty(),
            event::Status::Captured
        )
        .is_none()
    );
    assert!(matches!(
        key_event(
            Key::Character("m".into()),
            Modifiers::empty(),
            event::Status::Ignored
        ),
        Some(Message::ToggleMute)
    ));
    assert!(
        key_event(
            Key::Named(Named::ArrowUp),
            Modifiers::empty(),
            event::Status::Captured
        )
        .is_none()
    );
    assert!(
        key_event(
            Key::Named(Named::ArrowDown),
            Modifiers::empty(),
            event::Status::Captured
        )
        .is_none()
    );
    assert!(matches!(
        key_event(Key::Named(Named::ArrowUp), Modifiers::empty(), event::Status::Ignored),
        Some(Message::VolumeStep(delta)) if (delta - 0.05).abs() < 1e-6
    ));
    assert!(matches!(
        key_event(Key::Named(Named::ArrowDown), Modifiers::empty(), event::Status::Ignored),
        Some(Message::VolumeStep(delta)) if (delta + 0.05).abs() < 1e-6
    ));

    let (mut player, output) = player();
    send(&mut player, Message::Volume(0.42));
    send(&mut player, Message::ToggleMute);
    assert_eq!(player.state.volume, 0.0);
    send(&mut player, Message::ToggleMute);
    assert!((player.state.volume - 0.42).abs() < 1e-6);

    // Dragging slider to 0.0 still lets ToggleMute restore previous non-zero volume.
    send(&mut player, Message::Volume(0.0));
    send(&mut player, Message::ToggleMute);
    assert!((player.state.volume - 0.42).abs() < 1e-6);

    // Starting at 0.0 falls back to 1.0 on unmute.
    let (mut zero_player, _) = self::player();
    zero_player.state.volume = 0.0;
    zero_player.unmute_volume = 0.0;
    send(&mut zero_player, Message::ToggleMute);
    assert_eq!(zero_player.state.volume, 1.0);

    // Stepping clamps cleanly to 0.0..=1.0.
    send(&mut player, Message::Volume(0.98));
    send(&mut player, Message::VolumeStep(0.05));
    assert_eq!(player.state.volume, 1.0);
    send(&mut player, Message::Volume(0.03));
    send(&mut player, Message::VolumeStep(-0.05));
    assert_eq!(player.state.volume, 0.0);
    assert!(!output.take().is_empty());
}

#[test]
fn tray_tooltip_updates_with_playback_and_truncates_utf16_safely() {
    let (mut player, _) = player();
    player.tray = Some(tray::Bridge::mock());
    send(&mut player, Message::Play);
    send(
        &mut player,
        Message::Cover("music/a.FLAC".into(), Ok((tags("music/a.FLAC"), None))),
    );
    send(&mut player, Message::Pause);
    send(&mut player, Message::Stop);
    let updates = &player.tray.as_ref().unwrap().tooltip_updates;
    assert_eq!(
        updates,
        &["Clef \u{2014} a.FLAC", "Clef \u{2014} Atlantic", "Clef",]
    );

    let ascii_long = format!("Clef \u{2014} {}", "a".repeat(200));
    let encoded_ascii = tray::encode_tip_utf16(&ascii_long);
    assert_eq!(encoded_ascii[127], 0);
    assert_eq!(encoded_ascii[126], 0x2026);
    assert!(String::from_utf16(&encoded_ascii[..127]).is_ok());

    // Place a 2-unit emoji right across the 126-unit boundary so truncation cannot split it.
    let emoji_edge = format!("{}🎵!", "x".repeat(125));
    let encoded_emoji = tray::encode_tip_utf16(&emoji_edge);
    assert_eq!(encoded_emoji[127], 0);
    let len = encoded_emoji.iter().position(|&u| u == 0).unwrap();
    assert!(len <= 127);
    let decoded = String::from_utf16(&encoded_emoji[..len]).unwrap();
    assert!(decoded.ends_with('\u{2026}'));
    assert!(!decoded.contains('🎵'));
}

#[test]
fn view_label_helpers_match_expected_formatting() {
    use std::borrow::Cow;

    assert!(matches!(view::db_label(0.0), Cow::Borrowed("0.0")));
    assert!(matches!(view::db_label(-0.01), Cow::Borrowed("0.0")));
    assert!(matches!(view::db_label(3.5), Cow::Borrowed("+3.5")));
    assert!(matches!(view::db_label(-12.0), Cow::Borrowed("-12.0")));
    assert!(matches!(view::db_label(12.0), Cow::Borrowed("+12.0")));
    assert_eq!(view::db_label(1.25).as_ref(), "+1.2");

    assert_eq!(view::percent_label(0.0), "0%");
    assert_eq!(view::percent_label(0.42), "42%");
    assert_eq!(view::percent_label(1.0), "100%");
    assert_eq!(view::percent_label(f32::NAN), "0%");

    let mut buf = String::new();
    view::write_time(&mut buf, Duration::from_secs(65));
    assert_eq!(buf, "1:05");
    buf.clear();
    view::write_time(&mut buf, Duration::from_secs(3661));
    assert_eq!(buf, "1:01:01");
}

#[test]
fn media_diff_details_skips_clones_on_unchanged_ticks() {
    let mut last = None;
    let path = Path::new("music/track.flac");
    let first = media::diff_details(&mut last, Some(path), None, Some(Duration::from_secs(120)));
    assert!(matches!(
        first,
        media::MetadataUpdate::Set(ref d) if d.title == "track.flac" && d.duration == Some(Duration::from_secs(120))
    ));

    // Repeated ticks with identical metadata return Unchanged.
    assert_eq!(
        media::diff_details(&mut last, Some(path), None, Some(Duration::from_secs(120))),
        media::MetadataUpdate::Unchanged
    );

    // Updating tags sends Set with the new details.
    let meta = tags("music/track.flac");
    let updated = media::diff_details(
        &mut last,
        Some(path),
        Some(&meta),
        Some(Duration::from_secs(60)),
    );
    assert!(matches!(
        updated,
        media::MetadataUpdate::Set(ref d) if d.title == "Atlantic" && d.artist == "North Line"
    ));

    // Clearing the track emits Cleared once, then Unchanged.
    assert_eq!(
        media::diff_details(&mut last, None, None, None),
        media::MetadataUpdate::Cleared
    );
    assert_eq!(
        media::diff_details(&mut last, None, None, None),
        media::MetadataUpdate::Unchanged
    );
}

#[test]
fn cli_launch_and_drag_drop_open_folders_and_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let track = dir.path().join("01 Song.flac");
    std::fs::write(&track, []).unwrap();
    let unsupported = dir.path().join("notes.txt");
    std::fs::write(&unsupported, []).unwrap();

    // Folder open via open_external_path.
    let folder_open = library::open_external_path(dir.path().to_owned()).unwrap();
    assert!(matches!(folder_open, ExternalOpen::Folder(_)));

    // Track open scans parent folder and returns track.
    let track_open = library::open_external_path(track.clone()).unwrap();
    assert!(matches!(track_open, ExternalOpen::Track { track: ref t, .. } if t == &track));

    // Unsupported file returns error.
    assert!(library::open_external_path(unsupported).is_err());

    // Hover / drop events from window subscription.
    let hover = shortcut(
        iced::Event::Window(window::Event::FileHovered(track.clone())),
        event::Status::Ignored,
        window::Id::unique(),
    );
    assert!(matches!(hover, Some(Message::ExternalHover(true))));
    let left = shortcut(
        iced::Event::Window(window::Event::FilesHoveredLeft),
        event::Status::Ignored,
        window::Id::unique(),
    );
    assert!(matches!(left, Some(Message::ExternalHover(false))));
    let dropped = shortcut(
        iced::Event::Window(window::Event::FileDropped(track.clone())),
        event::Status::Ignored,
        window::Id::unique(),
    );
    assert!(matches!(dropped, Some(Message::ExternalDrop(p)) if p == track));

    // Pending play waits for audio engine startup when track arrives first.
    let mut p = Player {
        opening_audio: true,
        pending_open: Some(track.clone()),
        ..Player::default()
    };
    send(&mut p, Message::Restored(Ok(PersistedState::default())));
    assert!(p.pending_open.is_none());
    let req = p.library.request;
    send(&mut p, Message::ExternalOpened(req, Ok(track_open)));
    assert_eq!(p.pending_play.as_deref(), Some(track.as_path()));
    assert_eq!(p.library.selected.as_deref(), Some(track.as_path()));
    let (_, mock) = player();
    send(&mut p, Message::Output(Ok(mock.clone())));
    assert!(p.pending_play.is_none());
    assert!(mock.take().contains(&AudioCommand::Play(track)));

    // Drag hover overlay builds cleanly.
    p.drag_hover = true;
    drop(view::view(&p));
}

#[test]
fn media_cover_diff_and_temp_file_lifecycle() {
    let mut last_hash = None;
    let png_a: Arc<[u8]> = Arc::from([1_u8, 2, 3, 4]);
    let png_b: Arc<[u8]> = Arc::from([5_u8, 6, 7, 8]);

    assert_eq!(
        media::diff_cover(&mut last_hash, None),
        media::CoverUpdate::Unchanged
    );
    assert_eq!(
        media::diff_cover(&mut last_hash, Some((10, &png_a))),
        media::CoverUpdate::Set(Arc::clone(&png_a))
    );
    assert_eq!(
        media::diff_cover(&mut last_hash, Some((10, &png_a))),
        media::CoverUpdate::Unchanged
    );
    assert_eq!(
        media::diff_cover(&mut last_hash, Some((20, &png_b))),
        media::CoverUpdate::Set(Arc::clone(&png_b))
    );
    assert_eq!(
        media::diff_cover(&mut last_hash, None),
        media::CoverUpdate::Cleared
    );

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cover test.png");
    let url = media::cover_file_url(&path);
    assert!(url.starts_with("file://"));
    #[cfg(not(windows))]
    assert!(url.contains("%20"));

    {
        let mut temp = media::CoverTempFile::new(path.clone());
        assert!(temp.active_url().is_none());
        temp.write(&png_a);
        assert!(path.exists());
        assert!(temp.active_url().is_some());
        assert_eq!(std::fs::read(&path).unwrap(), &*png_a);
        temp.write(&png_b);
        assert_eq!(std::fs::read(&path).unwrap(), &*png_b);
    }
    assert!(!path.exists());
}

#[test]
fn external_drop_preserves_active_root_for_visible_filtered_and_subfolder_tracks() {
    use super::worker_result;

    let write_wav = |path: &Path| {
        let mut bytes = Vec::with_capacity(46);
        bytes.extend_from_slice(b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0");
        bytes.extend_from_slice(&8000_u32.to_le_bytes());
        bytes.extend_from_slice(&16000_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data\x02\0\0\0\0\0");
        std::fs::write(path, bytes).unwrap();
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let album_a = root.join("Album A");
    let album_b = root.join("Album B");
    let outside = dir.path().join("outside");
    let cache_dir = dir.path().join("cache");
    std::fs::create_dir_all(&album_a).unwrap();
    std::fs::create_dir_all(&album_b).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(&cache_dir).unwrap();

    let a = album_a.join("a.wav");
    let b = album_a.join("b.wav");
    let c = album_b.join("c.wav");
    let d = outside.join("d.wav");
    for path in [&a, &b, &c, &d] {
        write_wav(path);
    }

    let (mut player, output) = player();
    player.library.tag_cache_dir = Some(cache_dir);
    let listed_msg = worker_result(player.update(Message::Picked(Some(root.clone()))));
    send(&mut player, listed_msg);
    for path in [&a, &b, &c] {
        player
            .library
            .tags
            .insert(path.clone(), tags(&path.to_string_lossy()));
    }
    let original_root = Arc::clone(player.library.root.as_ref().unwrap());
    let _ = output.take();

    // (a) Visible track drop uses the fast play_from path.
    send(&mut player, Message::ExternalDrop(a.clone()));
    assert!(Arc::ptr_eq(
        player.library.root.as_ref().unwrap(),
        &original_root
    ));
    assert_eq!(player.library.filter, "");
    assert_eq!(player.library.tags.len(), 3);
    assert!(output.take().contains(&AudioCommand::Play(a)));

    // (b) Filtered-out track in current listing clears the filter and keeps the root.
    send(&mut player, Message::Filter("Album B".into()));
    assert!(player.queue.index_of(&b).is_none());
    let _ = output.take();
    send(&mut player, Message::ExternalDrop(b.clone()));
    assert!(Arc::ptr_eq(
        player.library.root.as_ref().unwrap(),
        &original_root
    ));
    assert_eq!(
        player.state.selected_folder.as_deref(),
        Some(root.as_path())
    );
    assert_eq!(player.library.filter, "");
    assert_eq!(player.library.tags.len(), 3);
    assert_eq!(player.library.selected.as_deref(), Some(b.as_path()));
    assert!(output.take().contains(&AudioCommand::Play(b)));

    // (c) Track in another subfolder selects that folder while preserving root and tags.
    let sub_msg = worker_result(player.update(Message::Folder(album_a)));
    send(&mut player, sub_msg);
    send(&mut player, Message::Filter("nope".into()));
    let _ = output.take();
    let drop_task = player.update(Message::ExternalDrop(c.clone()));
    assert_eq!(drop_task.units(), 1);
    let opened = worker_result(drop_task);
    send(&mut player, opened);
    assert!(Arc::ptr_eq(
        player.library.root.as_ref().unwrap(),
        &original_root
    ));
    assert_eq!(
        player.state.selected_folder.as_deref(),
        Some(album_b.as_path())
    );
    assert_eq!(player.library.filter, "");
    assert_eq!(player.library.tags.len(), 3);
    assert_eq!(player.load_batch(0).units(), 0);
    assert_eq!(player.library.selected.as_deref(), Some(c.as_path()));
    assert!(output.take().contains(&AudioCommand::Play(c)));

    // Outside track still replaces the library root via open_external.
    let _ = output.take();
    let outside_msg = worker_result(player.update(Message::ExternalDrop(d.clone())));
    send(&mut player, outside_msg);
    assert!(!Arc::ptr_eq(
        player.library.root.as_ref().unwrap(),
        &original_root
    ));
    assert_eq!(player.state.root_folder.as_deref(), Some(outside.as_path()));
    assert!(output.take().contains(&AudioCommand::Play(d)));
}
