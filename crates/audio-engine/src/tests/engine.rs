use std::time::Duration;

use player_core::PlaybackState;

use super::{fixtures::wav, wait_for_event};
use crate::{AudioCommand, AudioEngine, AudioError, AudioEvent, engine::StreamOpener};
#[test]
fn engine_commands_cross_the_worker_and_errors_do_not_kill_it() -> Result<(), AudioError> {
    let (engine, mut output) = AudioEngine::spawn(8000)?;
    assert_eq!(engine.snapshot().state, PlaybackState::Stopped);
    let mut samples = vec![0_i16; 40];
    samples.extend([8192, -8192]);
    let file = wav(8000, 1, &samples);
    engine.send(AudioCommand::Play(
        file.path().with_extension("missing.mp3"),
    ))?;
    wait_for_event(&engine, |e| {
        matches!(e, AudioEvent::Error(AudioError::Open { .. }))
    });
    engine.send(AudioCommand::Play(file.path().to_owned()))?;
    engine.send(AudioCommand::SetVolume(0.5))?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.volume.to_bits() == 0.5f32.to_bits()),
    );
    assert_eq!(engine.snapshot().track.as_deref(), Some(file.path()));
    let mut buffer = vec![1.0f32; 86];
    output.render(&mut buffer, 2);
    assert_eq!(&buffer[80..], &[0.125, 0.125, -0.125, -0.125, 0.0, 0.0]);
    wait_for_event(&engine, |e| matches!(e, AudioEvent::EndOfTrack));
    assert_eq!(engine.snapshot().state, PlaybackState::Stopped);
    Ok(())
}

#[test]
fn stream_fault_preserves_position_and_recovers_at_new_sample_rate() -> Result<(), AudioError> {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    struct MockStream;
    impl cpal::traits::StreamTrait for MockStream {
        fn play(&self) -> Result<(), cpal::Error> {
            Ok(())
        }
        fn pause(&self) -> Result<(), cpal::Error> {
            Ok(())
        }
        fn buffer_size(&self) -> Result<cpal::FrameCount, cpal::Error> {
            Ok(256)
        }
        fn now(&self) -> cpal::StreamInstant {
            cpal::StreamInstant::ZERO
        }
    }

    let samples = vec![8192_i16; 1600]; // 200 ms at 8 kHz
    let file = wav(8000, 1, &samples);
    let fail_next = Arc::new(AtomicBool::new(true));
    let attempts = Arc::new(AtomicUsize::new(0));
    let rebuilt_output = Arc::new(std::sync::Mutex::new(None));

    let opener_fail = fail_next.clone();
    let opener_attempts = attempts.clone();
    let opener_out = rebuilt_output.clone();
    let opener: StreamOpener = Box::new(move |pipeline| {
        opener_attempts.fetch_add(1, Ordering::SeqCst);
        if opener_fail.swap(false, Ordering::SeqCst) {
            return Err(AudioError::NoOutputDevice);
        }
        let out = pipeline.rebuild(16_000, 4000)?;
        *opener_out.lock().unwrap() = Some(out);
        Ok(Box::new(MockStream))
    });

    let (engine, mut initial_out) =
        AudioEngine::spawn_recoverable(8000, Box::new(MockStream), opener)?;
    engine.set_eq(&player_core::EqSettings {
        enabled: true,
        bands_db: [6.0; player_core::EQ_BANDS],
        ..player_core::EqSettings::default()
    });
    engine.send(AudioCommand::Play(file.path().to_owned()))?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.state == PlaybackState::Playing),
    );
    // Consume 400 frames (50 ms at 8 kHz), waiting for the decoder thread to fill them.
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while initial_out.clock.consumed() < 400 {
        let need = usize::try_from(400 - initial_out.clock.consumed()).unwrap();
        let mut rendered = vec![0.0_f32; need * 2];
        initial_out.render(&mut rendered, 2);
        if initial_out.clock.consumed() < 400 {
            assert!(
                std::time::Instant::now() < deadline,
                "decoder did not fill 400 frames"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert_eq!(engine.snapshot().position, Duration::from_millis(50));

    // Trigger disconnect: must emit StreamFailed, keep track & position, and not spin.
    initial_out
        .clock
        .report_error(cpal::ErrorKind::DeviceNotAvailable);
    wait_for_event(&engine, |e| {
        matches!(e, AudioEvent::Error(AudioError::StreamFailed))
    });
    let snap = engine.snapshot();
    assert_eq!(snap.state, PlaybackState::Stopped);
    assert_eq!(snap.track.as_deref(), Some(file.path()));
    assert_eq!(snap.position, Duration::from_millis(50));

    // Non-playback command must not trigger auto-reconnect.
    engine.send(AudioCommand::SetVolume(0.5))?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.volume.to_bits() == 0.5_f32.to_bits()),
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 0);

    // Explicit Reconnect fails once without killing the worker.
    engine.send(AudioCommand::Reconnect)?;
    wait_for_event(&engine, |e| {
        matches!(e, AudioEvent::Error(AudioError::NoOutputDevice))
    });
    assert_eq!(attempts.load(Ordering::SeqCst), 1);

    // Second explicit Reconnect succeeds at 16 kHz, updating Status and Equalizer rates.
    engine.send(AudioCommand::Reconnect)?;
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while engine.sample_rate() != 16_000 {
        assert!(
            std::time::Instant::now() < deadline,
            "sample rate did not update"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(engine.snapshot().position, Duration::from_millis(50));
    assert_eq!(engine.snapshot().volume, 0.5);

    engine.send(AudioCommand::Resume)?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.state == PlaybackState::Playing),
    );
    let mut new_out = rebuilt_output.lock().unwrap().take().unwrap();
    let mut buf = vec![0.0_f32; 320]; // 160 frames = 10 ms at 16 kHz
    new_out.render(&mut buf, 2);
    assert_eq!(engine.snapshot().position, Duration::from_millis(60));
    assert!(buf[200].abs() > 0.05 && buf[200].is_finite());
    Ok(())
}

#[test]
fn bounded_queues_report_pressure_and_drop_even_when_events_are_full() -> Result<(), AudioError> {
    let (engine, _output) = AudioEngine::spawn(8000)?;
    for _ in 0..128 {
        match engine.send(AudioCommand::SetVolume(-0.5)) {
            Ok(()) => {}
            Err(AudioError::QueueFull) => return Ok(()),
            Err(error) => return Err(error),
        }
    }
    panic!("The decoder accepted more errors than both queues can hold");
}

#[test]
fn restarting_paused_does_not_feed_pcm_until_resume() -> Result<(), AudioError> {
    let mut samples = vec![8192_i16];
    samples.extend(vec![-16384_i16; 41]);
    let file = wav(8000, 1, &samples);
    let (engine, mut output) = AudioEngine::spawn(8000)?;
    engine.play_at(file.path().to_owned(), Duration::from_micros(125), true)?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.state == PlaybackState::Paused),
    );
    let mut buffer = [1.0_f32; 2];
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.0; 2]);
    assert_eq!(engine.snapshot().position, Duration::from_micros(125));
    engine.send(AudioCommand::Resume)?;
    engine.send(AudioCommand::SetVolume(0.5))?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.volume.to_bits() == 0.5_f32.to_bits()),
    );
    let mut resumed = vec![0.0_f32; 82];
    output.render(&mut resumed, 2);
    assert!(
        resumed[0] < 0.0 && resumed[0] > -0.02,
        "expected resume fade-in, got {}",
        resumed[0]
    );
    assert_eq!(&resumed[80..], &[-0.25; 2]);
    Ok(())
}

#[test]
fn rapid_replays_do_not_deliver_errors_from_superseded_requests() -> Result<(), AudioError> {
    let (engine, _output) = AudioEngine::spawn(8000)?;
    let file = wav(8000, 1, &[8192; 16]);
    for _ in 0..10 {
        engine.send(AudioCommand::Play(
            file.path().with_extension("missing.mp3"),
        ))?;
        engine.send(AudioCommand::Play(file.path().to_owned()))?;
    }
    let first = wait_for_event(&engine, |_| true);
    assert!(
        matches!(first, AudioEvent::Snapshot(ref s) if s.track.as_deref() == Some(file.path())),
        "{first:?}"
    );
    Ok(())
}

enum FailedReconnectCommand {
    Play,
    Restart,
    Resume,
}

fn assert_failed_auto_reconnect_keeps_generation_in_sync(
    kind: FailedReconnectCommand,
) -> Result<(), AudioError> {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };

    struct MockStream;
    impl cpal::traits::StreamTrait for MockStream {
        fn play(&self) -> Result<(), cpal::Error> {
            Ok(())
        }
        fn pause(&self) -> Result<(), cpal::Error> {
            Ok(())
        }
        fn buffer_size(&self) -> Result<cpal::FrameCount, cpal::Error> {
            Ok(256)
        }
        fn now(&self) -> cpal::StreamInstant {
            cpal::StreamInstant::ZERO
        }
    }

    let track1 = wav(8000, 1, &vec![8192_i16; 1600]);
    let track2 = wav(8000, 1, &vec![4096_i16; 400]);
    let fail_open = Arc::new(AtomicBool::new(false));
    let rebuilt_output = Arc::new(Mutex::new(None));

    let opener_fail = fail_open.clone();
    let opener_out = rebuilt_output.clone();
    let opener: StreamOpener = Box::new(move |pipeline| {
        if opener_fail.load(Ordering::SeqCst) {
            return Err(AudioError::NoOutputDevice);
        }
        let out = pipeline.rebuild(8000, 4000)?;
        *opener_out.lock().unwrap() = Some(out);
        Ok(Box::new(MockStream))
    });

    let (engine, initial_out) = AudioEngine::spawn_recoverable(8000, Box::new(MockStream), opener)?;
    engine.send(AudioCommand::Play(track1.path().to_owned()))?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.state == PlaybackState::Playing),
    );

    initial_out
        .clock
        .report_error(cpal::ErrorKind::DeviceNotAvailable);
    wait_for_event(&engine, |e| {
        matches!(e, AudioEvent::Error(AudioError::StreamFailed))
    });

    fail_open.store(true, Ordering::SeqCst);
    match kind {
        FailedReconnectCommand::Play => {
            engine.send(AudioCommand::Play(track1.path().to_owned()))?;
        }
        FailedReconnectCommand::Restart => {
            engine.play_at(track1.path().to_owned(), Duration::from_millis(10), false)?;
        }
        FailedReconnectCommand::Resume => {
            engine.send(AudioCommand::Resume)?;
        }
    }
    wait_for_event(&engine, |e| {
        matches!(e, AudioEvent::Error(AudioError::NoOutputDevice))
    });

    fail_open.store(false, Ordering::SeqCst);
    engine.send(AudioCommand::Reconnect)?;
    engine.send(AudioCommand::Play(track1.path().to_owned()))?;
    engine.send(AudioCommand::PreloadNext {
        path: track2.path().to_owned(),
        replay_gain: 1.0,
    })?;
    engine.send(AudioCommand::SetVolume(0.75))?;
    wait_for_event(&engine, |e| {
        matches!(
            e,
            AudioEvent::Snapshot(s)
                if s.state == PlaybackState::Playing
                    && s.track.as_deref() == Some(track1.path())
                    && s.volume.to_bits() == 0.75_f32.to_bits()
        )
    });

    let mut new_out = rebuilt_output.lock().unwrap().take().unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut saw_track_changed = false;
    let mut saw_end_of_track = false;
    let mut buf = [0.0_f32; 256];
    while !(saw_track_changed && saw_end_of_track) {
        assert!(
            std::time::Instant::now() < deadline,
            "missing events: track_changed={saw_track_changed}, end_of_track={saw_end_of_track}"
        );
        let before = new_out.clock.consumed();
        new_out.render(&mut buf, 2);
        while let Some(event) = engine.try_event()? {
            match event {
                AudioEvent::TrackChanged(path) if path == track2.path() => {
                    saw_track_changed = true;
                }
                AudioEvent::EndOfTrack => {
                    saw_end_of_track = true;
                }
                _ => {}
            }
        }
        if new_out.clock.consumed() == before {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(saw_track_changed && saw_end_of_track);
    Ok(())
}

#[test]
fn failed_auto_reconnect_on_play_keeps_generation_in_sync() -> Result<(), AudioError> {
    assert_failed_auto_reconnect_keeps_generation_in_sync(FailedReconnectCommand::Play)
}

#[test]
fn failed_auto_reconnect_on_play_at_keeps_generation_in_sync() -> Result<(), AudioError> {
    assert_failed_auto_reconnect_keeps_generation_in_sync(FailedReconnectCommand::Restart)
}

#[test]
fn failed_auto_reconnect_on_resume_keeps_generation_in_sync() -> Result<(), AudioError> {
    assert_failed_auto_reconnect_keeps_generation_in_sync(FailedReconnectCommand::Resume)
}

struct NoopMockStream;
impl cpal::traits::StreamTrait for NoopMockStream {
    fn play(&self) -> Result<(), cpal::Error> {
        Ok(())
    }
    fn pause(&self) -> Result<(), cpal::Error> {
        Ok(())
    }
    fn buffer_size(&self) -> Result<cpal::FrameCount, cpal::Error> {
        Ok(256)
    }
    fn now(&self) -> cpal::StreamInstant {
        cpal::StreamInstant::ZERO
    }
}

fn copy_m4a(dir: &std::path::Path, name: &str, frames: usize) -> std::path::PathBuf {
    let chunk = vec![8192_i16; frames];
    let temp = super::fixtures::m4a_alac(8000, &[&chunk]);
    let dest = dir.join(name);
    std::fs::copy(temp.path(), &dest).unwrap();
    dest
}

fn consume_frames(output: &mut crate::output::Output, target: u64) {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while output.clock.consumed() < target {
        let need = usize::try_from(target - output.clock.consumed()).unwrap();
        let mut rendered = vec![0.0_f32; need * 2];
        output.render(&mut rendered, 2);
        if output.clock.consumed() < target {
            assert!(
                std::time::Instant::now() < deadline,
                "decoder did not fill {target} frames"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn assert_play_after_reconnect_works(
    engine: &AudioEngine,
    output: &mut crate::output::Output,
    valid: &std::path::Path,
) -> Result<(), AudioError> {
    engine.send(AudioCommand::Play(valid.to_owned()))?;
    wait_for_event(
        engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.state == PlaybackState::Playing && s.track.as_deref() == Some(valid)),
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut peak = 0.0_f32;
    let mut saw_eof = false;
    let mut buf = [0.0_f32; 512];
    while !saw_eof {
        assert!(
            std::time::Instant::now() < deadline,
            "valid track did not play to EOF after reconnect"
        );
        output.render(&mut buf, 2);
        for &s in &buf {
            peak = peak.max(s.abs());
        }
        while let Some(event) = engine.try_event()? {
            if matches!(event, AudioEvent::EndOfTrack) {
                saw_eof = true;
            }
        }
        if !saw_eof {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(peak > 0.05, "expected non-zero PCM, peak={peak}");
    Ok(())
}

#[test]
fn reconnect_and_auto_reconnect_recover_when_current_track_was_deleted() -> Result<(), AudioError> {
    use std::sync::{Arc, Mutex};

    for mode in ["reconnect", "play", "play_at"] {
        let dir = tempfile::tempdir().unwrap();
        let current = copy_m4a(dir.path(), "current.m4a", 400);
        let valid = wav(8000, 1, &vec![8192_i16; 600]);
        let rebuilt_output = Arc::new(Mutex::new(None));
        let opener_out = rebuilt_output.clone();
        let opener: StreamOpener = Box::new(move |pipeline| {
            let out = pipeline.rebuild(16_000, 4000)?;
            *opener_out.lock().unwrap() = Some(out);
            Ok(Box::new(NoopMockStream))
        });

        let (engine, mut initial_out) =
            AudioEngine::spawn_recoverable(8000, Box::new(NoopMockStream), opener)?;
        engine.send(AudioCommand::Play(current.clone()))?;
        engine.send(AudioCommand::SetVolume(0.75))?;
        wait_for_event(
            &engine,
            |e| matches!(e, AudioEvent::Snapshot(s) if s.state == PlaybackState::Playing && s.volume.to_bits() == 0.75_f32.to_bits()),
        );
        consume_frames(&mut initial_out, 80);
        std::fs::remove_file(&current).unwrap();

        initial_out
            .clock
            .report_error(cpal::ErrorKind::DeviceNotAvailable);
        wait_for_event(&engine, |e| {
            matches!(e, AudioEvent::Error(AudioError::StreamFailed))
        });

        match mode {
            "reconnect" => engine.send(AudioCommand::Reconnect)?,
            "play" => engine.send(AudioCommand::Play(valid.path().to_owned()))?,
            "play_at" => {
                engine.play_at(valid.path().to_owned(), Duration::ZERO, false)?;
            }
            _ => unreachable!(),
        }

        if mode == "reconnect" {
            wait_for_event(
                &engine,
                |e| matches!(e, AudioEvent::Error(AudioError::Open { path, .. }) if path == &current),
            );
            assert_eq!(engine.sample_rate(), 16_000, "mode={mode}");
            let mut new_out = rebuilt_output.lock().unwrap().take().unwrap();
            let snap = engine.snapshot();
            assert_eq!(snap.state, PlaybackState::Stopped);
            assert_eq!(snap.track, None);
            assert_eq!(snap.position, Duration::ZERO);
            assert_play_after_reconnect_works(&engine, &mut new_out, valid.path())?;
        } else {
            // Play/play_at advance generation before rebuild runs, so the old
            // current track's Open error is filtered as superseded while the
            // rebuilt stream switches to 16 kHz and plays the new track cleanly.
            wait_for_event(
                &engine,
                |e| matches!(e, AudioEvent::Snapshot(s) if s.state == PlaybackState::Playing && s.track.as_deref() == Some(valid.path())),
            );
            assert_eq!(engine.sample_rate(), 16_000, "mode={mode}");
            let mut new_out = rebuilt_output.lock().unwrap().take().unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            let mut peak = 0.0_f32;
            let mut saw_eof = false;
            let mut buf = [0.0_f32; 512];
            while !saw_eof {
                assert!(
                    std::time::Instant::now() < deadline,
                    "mode={mode} did not play valid track to EOF"
                );
                new_out.render(&mut buf, 2);
                for &s in &buf {
                    peak = peak.max(s.abs());
                }
                while let Some(event) = engine.try_event()? {
                    if matches!(event, AudioEvent::EndOfTrack) {
                        saw_eof = true;
                    }
                }
                if !saw_eof {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            assert!(
                peak > 0.05,
                "mode={mode} expected non-zero PCM, peak={peak}"
            );
        }
    }
    Ok(())
}

#[test]
fn reconnect_recovers_when_preloaded_next_track_was_deleted() -> Result<(), AudioError> {
    use std::sync::{Arc, Mutex};

    let dir = tempfile::tempdir().unwrap();
    let current = wav(8000, 1, &vec![8192_i16; 600]);
    let next = copy_m4a(dir.path(), "next.m4a", 200);
    let valid = wav(8000, 1, &vec![4096_i16; 600]);
    let rebuilt_output = Arc::new(Mutex::new(None));
    let opener_out = rebuilt_output.clone();
    let opener: StreamOpener = Box::new(move |pipeline| {
        let out = pipeline.rebuild(16_000, 4000)?;
        *opener_out.lock().unwrap() = Some(out);
        Ok(Box::new(NoopMockStream))
    });

    let (engine, mut initial_out) =
        AudioEngine::spawn_recoverable(8000, Box::new(NoopMockStream), opener)?;
    engine.send(AudioCommand::Play(current.path().to_owned()))?;
    engine.send(AudioCommand::PreloadNext {
        path: next.clone(),
        replay_gain: 1.0,
    })?;
    engine.send(AudioCommand::SetVolume(0.75))?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.state == PlaybackState::Playing && s.volume.to_bits() == 0.75_f32.to_bits()),
    );
    consume_frames(&mut initial_out, 80); // 10 ms at 8 kHz
    std::fs::remove_file(&next).unwrap();

    initial_out
        .clock
        .report_error(cpal::ErrorKind::DeviceNotAvailable);
    wait_for_event(&engine, |e| {
        matches!(e, AudioEvent::Error(AudioError::StreamFailed))
    });

    engine.send(AudioCommand::Reconnect)?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Error(AudioError::Open { path, .. }) if path == &next),
    );
    assert_eq!(engine.sample_rate(), 16_000);
    let snap = engine.snapshot();
    assert_eq!(snap.track.as_deref(), Some(current.path()));
    assert_eq!(snap.position, Duration::from_millis(10));

    let mut new_out = rebuilt_output.lock().unwrap().take().unwrap();
    engine.send(AudioCommand::Resume)?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.state == PlaybackState::Playing),
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut saw_eof = false;
    let mut buf = [0.0_f32; 512];
    while !saw_eof {
        assert!(
            std::time::Instant::now() < deadline,
            "current did not reach EOF"
        );
        new_out.render(&mut buf, 2);
        while let Some(event) = engine.try_event()? {
            assert!(
                !matches!(event, AudioEvent::TrackChanged(_)),
                "deleted next track should not play: {event:?}"
            );
            if matches!(event, AudioEvent::EndOfTrack) {
                saw_eof = true;
            }
        }
        if !saw_eof {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    assert_play_after_reconnect_works(&engine, &mut new_out, valid.path())?;
    Ok(())
}
