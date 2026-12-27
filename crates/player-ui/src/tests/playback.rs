use std::{path::Path, sync::atomic::Ordering, time::Duration};

use audio_engine::{AudioCommand, AudioError, AudioEvent};
use player_core::{PersistedState, PlaybackState, RepeatMode};

use super::{listed, player, root, send, tags};
use crate::{Message, view};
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
        [AudioCommand::PreloadNext {
            path: "music/c.mp3".into(),
            replay_gain: 1.0,
        }]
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
        replay_gain: player_core::ReplayGainMode::Off,
        tag_cache: true,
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
            AudioCommand::PreloadNext {
                path: "music/a.FLAC".into(),
                replay_gain: 1.0,
            }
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
            AudioCommand::PreloadNext {
                path: "music/d.mp3".into(),
                replay_gain: 1.0,
            },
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
            AudioCommand::PreloadNext {
                path: "music/c.mp3".into(),
                replay_gain: 1.0,
            }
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
        [AudioCommand::PreloadNext {
            path: "music/d.mp3".into(),
            replay_gain: 1.0,
        }]
    );
    output.event(AudioEvent::TrackChanged("music/d.mp3".into()));
    output.playing("music/d.mp3", 0);
    send(&mut player, Message::Tick);
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext {
            path: "music/live/e.mp3".into(),
            replay_gain: 1.0,
        }]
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
        Some(&AudioCommand::PreloadNext {
            path: "music/a.FLAC".into(),
            replay_gain: 1.0,
        })
    );
    send(&mut player, Message::Repeat);
    assert_eq!(player.state.repeat, RepeatMode::Off);
}

#[test]
fn failed_play_stops_polling_and_unsupported_rows_never_reach_the_decoder() {
    let (mut player, output) = player();
    send(&mut player, Message::PlayFrom("music/b.opus".into()));
    assert_eq!(output.take(), []);
    assert!(
        player
            .error
            .as_deref()
            .is_some_and(|e| e.contains("Opus") && e.contains("M4A"))
    );
    send(&mut player, Message::Play);
    output.playing("music/a.FLAC", 14);
    output.event(AudioEvent::Error(AudioError::StreamFailed));
    send(&mut player, Message::Tick);
    assert_eq!(player.playback, PlaybackState::Stopped);
    assert_eq!(player.state.position, Duration::from_secs(14));
    assert!(player.output_failed);
    assert_eq!(player.error, Some(AudioError::StreamFailed.to_string()));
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
    assert_eq!(output.take(), [AudioCommand::CancelPreload]);
}

#[test]
fn reconnect_action_and_play_retry_recover_after_stream_failure() {
    let (mut player, output) = player();
    send(&mut player, Message::Play);
    output.playing("music/a.FLAC", 19);
    output.event(AudioEvent::Error(AudioError::StreamFailed));
    send(&mut player, Message::Tick);
    assert!(player.output_failed);
    assert_eq!(player.playback, PlaybackState::Stopped);
    assert_eq!(player.state.position, Duration::from_secs(19));
    drop(view::view(&player));

    output.take();
    send(&mut player, Message::Reconnect);
    assert!(!player.output_failed);
    assert!(player.error.is_none());
    assert_eq!(output.take(), [AudioCommand::Reconnect]);

    send(&mut player, Message::Play);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play("music/a.FLAC".into()),
            AudioCommand::Seek(Duration::from_secs(19)),
            AudioCommand::PreloadNext {
                path: "music/c.mp3".into(),
                replay_gain: 1.0,
            }
        ]
    );
}

#[test]
fn replay_gain_mode_cycles_and_syncs_engine_gain() {
    use player_core::{ReplayGain, ReplayGainMode};

    let (mut player, output) = player();
    let mut track_meta = tags("music/a.FLAC");
    track_meta.replay_gain = ReplayGain {
        track_gain_db: Some(-6.0),
        track_peak: Some(1.0),
        album_gain_db: Some(-3.0),
        album_peak: Some(1.0),
    };
    player
        .library
        .tags
        .insert("music/a.FLAC".into(), track_meta);

    send(&mut player, Message::Play);
    assert_eq!(player.state.replay_gain, ReplayGainMode::Off);
    let _ = output.take();

    send(&mut player, Message::CycleReplayGain);
    assert_eq!(player.state.replay_gain, ReplayGainMode::Track);
    let expected_track = 10_f32.powf(-6.0 / 20.0);
    assert!(matches!(
        output.take().as_slice(),
        [AudioCommand::SetReplayGain(g)] if (*g - expected_track).abs() < 1e-5
    ));

    send(&mut player, Message::CycleReplayGain);
    assert_eq!(player.state.replay_gain, ReplayGainMode::Album);
    let expected_album = 10_f32.powf(-3.0 / 20.0);
    assert!(matches!(
        output.take().as_slice(),
        [AudioCommand::SetReplayGain(g)] if (*g - expected_album).abs() < 1e-5
    ));

    send(&mut player, Message::CycleReplayGain);
    assert_eq!(player.state.replay_gain, ReplayGainMode::Off);
    assert_eq!(output.take(), [AudioCommand::SetReplayGain(1.0)]);

    drop(view::view(&player));
}

#[test]
fn replay_gain_cycle_and_preload_propagate_next_track_gain() {
    use player_core::{ReplayGain, ReplayGainMode};

    let (mut player, output) = player();
    let with_rg = |path, track_db, album_db| {
        let mut meta = tags(path);
        meta.replay_gain = ReplayGain {
            track_gain_db: Some(track_db),
            track_peak: Some(1.0),
            album_gain_db: Some(album_db),
            album_peak: Some(1.0),
        };
        meta
    };
    player
        .library
        .tags
        .insert("music/a.FLAC".into(), with_rg("music/a.FLAC", -6.0, -3.0));
    player
        .library
        .tags
        .insert("music/c.mp3".into(), with_rg("music/c.mp3", -9.0, -4.0));
    player
        .library
        .tags
        .insert("music/d.mp3".into(), with_rg("music/d.mp3", -12.0, -2.0));

    let a_track = 10_f32.powf(-6.0 / 20.0);
    let a_album = 10_f32.powf(-3.0 / 20.0);
    let c_track = 10_f32.powf(-9.0 / 20.0);
    let c_album = 10_f32.powf(-4.0 / 20.0);
    let d_album = 10_f32.powf(-2.0 / 20.0);
    let new_d_album = 10_f32.powf(-5.0 / 20.0);

    // Off mode preloads with unity gain.
    send(&mut player, Message::Play);
    assert_eq!(player.state.replay_gain, ReplayGainMode::Off);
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

    // Track mode syncs current track gain and re-sends preloaded next track gain.
    send(&mut player, Message::CycleReplayGain);
    assert_eq!(player.state.replay_gain, ReplayGainMode::Track);
    let cmds = output.take();
    assert_eq!(cmds.len(), 2);
    assert!(matches!(
        cmds[0],
        AudioCommand::SetReplayGain(g) if (g - a_track).abs() < 1e-5
    ));
    assert!(matches!(
        &cmds[1],
        AudioCommand::PreloadNext { path, replay_gain }
            if path == Path::new("music/c.mp3") && (*replay_gain - c_track).abs() < 1e-5
    ));

    // Album mode syncs both current and preloaded next track album gains.
    send(&mut player, Message::CycleReplayGain);
    assert_eq!(player.state.replay_gain, ReplayGainMode::Album);
    let cmds = output.take();
    assert_eq!(cmds.len(), 2);
    assert!(matches!(
        cmds[0],
        AudioCommand::SetReplayGain(g) if (g - a_album).abs() < 1e-5
    ));
    assert!(matches!(
        &cmds[1],
        AudioCommand::PreloadNext { path, replay_gain }
            if path == Path::new("music/c.mp3") && (*replay_gain - c_album).abs() < 1e-5
    ));

    // Gapless transition relies on the preloaded gain for c.mp3 (no redundant SetReplayGain)
    // and preloads d.mp3 with its album gain.
    output.event(AudioEvent::TrackChanged("music/c.mp3".into()));
    output.playing("music/c.mp3", 0);
    send(&mut player, Message::Tick);
    let cmds = output.take();
    assert_eq!(cmds.len(), 1);
    assert!(matches!(
        &cmds[0],
        AudioCommand::PreloadNext { path, replay_gain }
            if path == Path::new("music/d.mp3") && (*replay_gain - d_album).abs() < 1e-5
    ));

    // Late tag arrival for preloaded d.mp3 refreshes its preloaded ReplayGain.
    let generation = player.library.request;
    send(
        &mut player,
        Message::Tags(
            generation,
            0..4,
            Ok(std::sync::Arc::from([with_rg("music/d.mp3", -12.0, -5.0)])),
        ),
    );
    let cmds = output.take();
    assert_eq!(cmds.len(), 1);
    assert!(matches!(
        &cmds[0],
        AudioCommand::PreloadNext { path, replay_gain }
            if path == Path::new("music/d.mp3") && (*replay_gain - new_d_album).abs() < 1e-5
    ));

    // Cycling back to Off resets both active and preloaded gains to 1.0.
    send(&mut player, Message::CycleReplayGain);
    assert_eq!(player.state.replay_gain, ReplayGainMode::Off);
    assert_eq!(
        output.take(),
        [
            AudioCommand::SetReplayGain(1.0),
            AudioCommand::PreloadNext {
                path: "music/d.mp3".into(),
                replay_gain: 1.0,
            }
        ]
    );
}
