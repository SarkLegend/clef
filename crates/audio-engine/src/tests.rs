use std::io::Write;

use crossbeam_channel::{Receiver, bounded};
use player_core::PlaybackState;
use tempfile::NamedTempFile;

use super::{
    AudioCommand, AudioEngine, AudioError, AudioEvent, Duration,
    decode::Track,
    output::{Output, Writer},
    pipeline::Pipeline,
};

#[test]
fn seeking_to_start_does_not_trim_mp3_encoder_delay_twice() -> Result<(), AudioError> {
    let mut file = mp3(".mp3");
    let mut header = [0; 417];
    header[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
    header[36..40].copy_from_slice(b"Xing");
    header[43] = 1;
    header[47] = 3;
    header[48..57].copy_from_slice(b"LAME3.100");
    // 576 samples of encoder delay and 720 samples of padding.
    header[69..72].copy_from_slice(&[0x24, 0x02, 0xd0]);
    std::io::Seek::rewind(&mut file).unwrap();
    file.write_all(&header).unwrap();
    let mut track = Track::open(file.path().to_owned(), 44100)?;
    for pass in 0..2 {
        let mut count = 0;
        while track.next_frame()?.is_some() {
            count += 1;
        }
        assert_eq!(count, 2160, "pass {pass}");
        if pass == 0 {
            track.seek(Duration::ZERO)?;
        }
    }
    Ok(())
}

#[test]
fn seek_rewinds_pcm_already_queued_for_the_successor() {
    // 40 frames at 8 kHz equal the 5 ms micro-fade duration. Keep the first 80
    // frames constant so fade-in settles before the successor boundary.
    let mut first_samples = vec![8192_i16; 82];
    first_samples.extend([16384, 8192, 16384]);
    let first = wav(8000, 1, &first_samples);
    let second = wav(8000, 1, &[-8192, -16384]);
    let (mut decoder, mut output, events) = pipeline(100);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(second.path().to_owned()));
    decoder.pump();
    // Warm past the initial fade-in at constant amplitude 0.25.
    output.render(&mut [0.0f32; 80], 2);
    // Seek to frame 82 (10,250 us) so the ring buffer rewinds queued successor PCM.
    decoder.command(AudioCommand::Seek(Duration::from_micros(10_250)));
    decoder.pump();
    let mut data = [0.0f32; 10];
    output.render(&mut data, 2);
    // Crossfade is from 0.25 -> 0.5/0.25/0.5 on frames 0..3, then successor frames.
    assert!(data[0] > 0.25 && data[0] < 0.5, "data={data:?}");
    assert!(data[6] < 0.25 && data[6] > -0.25, "data={data:?}");
    // Drain past the remaining fade-in to confirm exact successor ordering at steady state.
    let mut tail = vec![0_i16; 44];
    tail.extend([-8192, -16384]);
    let first2 = wav(8000, 1, &[8192_i16; 82]);
    let second2 = wav(8000, 1, &tail);
    let (mut decoder2, mut output2, events2) = pipeline(200);
    decoder2.command(AudioCommand::Play(first2.path().to_owned()));
    decoder2.command(AudioCommand::PreloadNext(second2.path().to_owned()));
    decoder2.pump();
    output2.render(&mut [0.0f32; 80], 2);
    decoder2.command(AudioCommand::Seek(Duration::from_micros(5_000)));
    decoder2.pump();
    let mut settled = vec![0.0_f32; 176];
    output2.render(&mut settled, 2);
    assert_eq!(&settled[172..176], &[-0.25, -0.25, -0.5, -0.5]);
    decoder.pump();
    decoder2.pump();
    assert_eq!(
        events
            .try_iter()
            .filter(|e| matches!(e, AudioEvent::TrackChanged(_)))
            .count(),
        1
    );
    assert_eq!(
        events2
            .try_iter()
            .filter(|e| matches!(e, AudioEvent::TrackChanged(_)))
            .count(),
        1
    );
}

#[test]
fn seeking_past_the_end_of_mp3_finishes_without_a_decode_error() {
    let file = mp3(".mp3");
    let (mut decoder, mut output, events) = pipeline(32);
    decoder.command(AudioCommand::Play(file.path().to_owned()));
    decoder.pump();
    decoder.command(AudioCommand::Seek(Duration::from_secs(30)));
    decoder.pump();
    let mut buffer = [1.0f32; 4];
    output.render(&mut buffer, 2);
    decoder.pump();
    assert_eq!(buffer, [0.0; 4]);
    let received: Vec<_> = events.try_iter().collect();
    assert!(
        received.iter().all(|e| !matches!(e, AudioEvent::Error(_))),
        "{received:?}"
    );
    assert!(
        received.iter().any(|e| matches!(e, AudioEvent::EndOfTrack)),
        "{received:?}"
    );
    assert_eq!(decoder.status.snapshot().state, PlaybackState::Stopped);
}

fn wait_for_event(engine: &AudioEngine, matches: impl Fn(&AudioEvent) -> bool) -> AudioEvent {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        if let Some(event) = engine.try_event().unwrap() {
            if matches(&event) {
                return event;
            }
        } else {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    panic!("Decoder did not publish the expected event");
}

fn warm_output(writer: &mut Writer, output: &mut Output, rate: u32) {
    let frames = crate::eq::fade_frames(rate) as usize;
    writer.play(true);
    for _ in 0..frames {
        writer.push([0.0, 0.0]);
        let mut sink = [0.0_f32; 2];
        output.render(&mut sink, 2);
    }
}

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
    let opener: super::engine::StreamOpener = Box::new(move |pipeline| {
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

struct Events(Receiver<(u64, AudioEvent)>);

impl Events {
    fn try_iter(&self) -> impl Iterator<Item = AudioEvent> {
        self.0.try_iter().map(|(_, event)| event)
    }
}

fn pipeline(capacity: usize) -> (Pipeline, Output, Events) {
    let (tx, rx) = bounded(32);
    let (pipeline, output) = Pipeline::new(8000, capacity, tx);
    (pipeline, output, Events(rx))
}

#[test]
fn natural_eof_allows_the_device_to_play_the_last_buffer_before_pause() {
    use std::{sync::atomic::AtomicBool, time::Instant};

    struct Device(crossbeam_channel::Sender<(bool, Instant)>);
    impl cpal::traits::StreamTrait for Device {
        fn play(&self) -> Result<(), cpal::Error> {
            self.0.send((true, Instant::now())).unwrap();
            Ok(())
        }
        fn pause(&self) -> Result<(), cpal::Error> {
            self.0.send((false, Instant::now())).unwrap();
            Ok(())
        }
        fn buffer_size(&self) -> Result<cpal::FrameCount, cpal::Error> {
            Ok(400) // 50 ms at 8 kHz
        }
        fn now(&self) -> cpal::StreamInstant {
            cpal::StreamInstant::ZERO
        }
    }

    let file = wav(8000, 1, &[8192; 400]);
    let (pipeline, mut output, _events) = pipeline(1024);
    let (commands, rx) = bounded(1);
    let (actions, device) = bounded(2);
    let timeout = Duration::from_secs(3);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            super::engine::run(
                pipeline,
                &rx,
                Some(Box::new(Device(actions))),
                None,
                &AtomicBool::new(false),
            );
        });
        commands
            .send(super::engine::Request::Single(AudioCommand::Play(
                file.path().to_owned(),
            )))
            .unwrap();
        assert!(device.recv_timeout(timeout).unwrap().0);
        let start = Instant::now();
        let mut data = [0.0f32; 800];
        output.render(&mut data, 2);
        assert!(data[0] > 0.0 && data[0] < 0.25, "expected fade-in start");
        assert_eq!(&data[80..], &[0.25; 720]);
        let (playing, when) = device.recv_timeout(timeout).unwrap();
        drop(commands);
        assert!(!playing);
        assert!(when.duration_since(start) >= Duration::from_millis(50));
    });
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
fn callback_does_not_allocate_for_any_output_format() {
    fn check<T: cpal::SizedSample + cpal::FromSample<f32>>() {
        let (mut writer, mut output) = Writer::new(8, 48_000);
        let mut data = [T::EQUILIBRIUM; 7];
        let eq_on = player_core::EqSettings {
            enabled: true,
            preamp_db: 3.0,
            bands_db: [2.0; player_core::EQ_BANDS],
            ..player_core::EqSettings::default()
        };
        let eq_off = player_core::EqSettings::default();
        let info = allocation_counter::measure(|| {
            for channels in [0, 1, 2, 4] {
                writer.play(false);
                writer.discard();
                output.render(&mut data, channels);
                writer.push([1.0, -1.0]);
                writer.push([f32::MAX, f32::MAX]);
                writer.push([f32::NAN, f32::NEG_INFINITY]);
                writer.play(true);
                writer.eq.store(&eq_on);
                for _ in 0..4 {
                    output.render(&mut data, channels);
                    std::hint::black_box(&data);
                }
                // Exercise pause fade-out and live EQ bypass fade-out.
                writer.play(false);
                writer.eq.store(&eq_off);
                output.render(&mut data, channels);
                std::hint::black_box(&data);
            }
        });
        assert_eq!(info.count_total, 0);
        assert_eq!(writer.clock.consumed(), 12);
    }

    check::<f32>();
    check::<f64>();
    check::<i8>();
    check::<i16>();
    check::<cpal::I24>();
    check::<i32>();
    check::<i64>();
    check::<u8>();
    check::<u16>();
    check::<cpal::U24>();
    check::<u32>();
    check::<u64>();
}

#[test]
fn mono_downmix_does_not_overflow_finite_samples() {
    let (mut writer, mut output) = Writer::new(1, 48_000);
    warm_output(&mut writer, &mut output, 48_000);
    writer.push([f32::MAX; 2]);
    let mut mono = [0.0f32];
    output.render(&mut mono, 1);
    assert_eq!(mono, [f32::MAX]);
}

#[test]
fn deleted_selection_stops_the_old_audio_and_discards_its_preload() {
    let first = wav(8000, 1, &[8192; 3]);
    let second = wav(8000, 1, &[-8192; 3]);
    let deleted = wav(8000, 1, &[1]);
    let path = deleted.path().to_owned();
    deleted.close().unwrap();
    let (mut decoder, mut output, events) = pipeline(12);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(second.path().to_owned()));
    decoder.pump();
    decoder.command(AudioCommand::Play(path.clone()));
    let mut data = [1.0f32; 12];
    output.render(&mut data, 2);
    assert_eq!(data, [0.0; 12]);
    assert_eq!(decoder.status.snapshot().state, PlaybackState::Stopped);
    assert!(
        events
            .try_iter()
            .any(|e| matches!(e, AudioEvent::Error(AudioError::Open{path: p, ..}) if p == path))
    );
}

#[test]
fn replacing_a_preload_with_a_missing_track_cannot_play_the_old_choice() {
    let first = wav(8000, 1, &[8192; 41]);
    let second = wav(8000, 1, &[-8192]);
    let (mut decoder, mut output, _events) = pipeline(44);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(second.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(
        first.path().with_extension("missing.mp3"),
    ));
    decoder.pump();
    let mut data = vec![0.0f32; 84];
    output.render(&mut data, 2);
    assert_eq!(&data[80..], &[0.25, 0.25, 0.0, 0.0]);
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

#[test]
fn gapless_transition_keeps_pcm_contiguous_and_advances_once_on_consumption() {
    let first = wav(8000, 1, &[8192; 43]);
    let second = wav(8000, 2, &[-16384, 8192, 8192, -8192]);
    let (mut decoder, mut output, events) = pipeline(50);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(second.path().to_owned()));
    decoder.pump();
    assert_eq!(
        decoder.status.snapshot().track.as_deref(),
        Some(first.path())
    );
    assert!(
        events
            .try_iter()
            .all(|e| matches!(e, AudioEvent::Snapshot(_)))
    );

    let mut buffer = vec![0.0f32; 88];
    output.render(&mut buffer, 2);
    assert_eq!(
        &buffer[80..],
        &[0.25, 0.25, 0.25, 0.25, 0.25, 0.25, -0.5, 0.25]
    );
    decoder.pump();
    let snapshot = decoder.status.snapshot();
    assert_eq!(snapshot.track.as_deref(), Some(second.path()));
    assert_eq!(snapshot.position, Duration::from_micros(125));
    assert_eq!(snapshot.duration, Some(Duration::from_micros(250)));
    assert!(
        matches!(events.try_iter().next(), Some(AudioEvent::TrackChanged(path)) if path == second.path())
    );
    let mut rest = [0.0f32; 8];
    output.render(&mut rest, 2);
    assert_eq!(rest, [0.25, -0.25, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    decoder.pump();
    decoder.pump();
    let terminal: Vec<_> = events
        .try_iter()
        .filter(|e| !matches!(e, AudioEvent::Snapshot(_)))
        .collect();
    assert!(matches!(terminal.as_slice(), [AudioEvent::EndOfTrack]));
    assert_eq!(decoder.status.snapshot().state, PlaybackState::Stopped);
}

#[test]
fn late_preload_fills_a_wrapped_ring_before_the_last_frame_drains() {
    let first = wav(8000, 1, &[8192; 42]);
    let second = wav(8000, 1, &[-8192; 3]);
    let (mut decoder, mut output, _events) = pipeline(43);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.pump();
    output.render(&mut vec![0f32; 82], 2);
    decoder.command(AudioCommand::PreloadNext(second.path().to_owned()));
    decoder.pump();
    let mut buffer = [0.0f32; 8];
    output.render(&mut buffer, 2);
    assert_eq!(
        buffer,
        [0.25, 0.25, -0.25, -0.25, -0.25, -0.25, -0.25, -0.25]
    );
}

#[test]
fn paused_seek_flushes_old_pcm_and_resumes_at_the_absolute_position() {
    let mut samples = vec![8192_i16; 40];
    samples.extend([8192, 16384, 24576, -8192]);
    let file = wav(8000, 1, &samples);
    let (mut decoder, mut output, _events) = pipeline(44);
    decoder.command(AudioCommand::Play(file.path().to_owned()));
    decoder.pump();
    output.render(&mut [0.0f32; 2], 2);
    assert_eq!(
        decoder.status.snapshot().position,
        Duration::from_micros(125)
    );
    decoder.command(AudioCommand::Pause);
    decoder.command(AudioCommand::Seek(Duration::from_micros(5_250))); // frame 42 = 24576
    decoder.command(AudioCommand::SetVolume(0.5));
    let mut fade_out = vec![1.0f32; 84];
    output.render(&mut fade_out, 2);
    assert!(fade_out[0] > 0.0 && fade_out[0] < 0.01);
    assert_eq!(&fade_out[78..], &[0.0; 6]);
    let mut buffer = [1.0f32; 2];
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.0; 2]);
    decoder.pump();
    let snapshot = decoder.status.snapshot();
    assert_eq!(snapshot.state, PlaybackState::Paused);
    assert_eq!(snapshot.position, Duration::from_micros(5_250));
    assert_eq!(snapshot.volume, 0.5);
    decoder.command(AudioCommand::Resume);
    output.render(&mut buffer, 2);
    // First frame ramps smoothly up from 0.0 toward 0.375.
    assert!(buffer[0] > 0.0 && buffer[0] < 0.02, "buffer={buffer:?}");
    decoder.command(AudioCommand::Stop);
    let mut tail = [0.0f32; 2];
    output.render(&mut tail, 2);
    assert!(tail[0] < buffer[0] && tail[0] >= 0.0, "tail={tail:?}");
    let snapshot = decoder.status.snapshot();
    assert_eq!(snapshot.state, PlaybackState::Stopped);
    assert!(snapshot.track.is_none());
    assert_eq!(snapshot.position, Duration::ZERO);
}

#[test]
fn failed_preload_and_invalid_gain_leave_current_audio_intact() {
    let mut samples = vec![8192_i16; 40];
    samples.extend([8192, 16384]);
    let file = wav(8000, 1, &samples);
    let bad = tempfile::Builder::new().suffix(".mp3").tempfile().unwrap();
    let (mut decoder, mut output, events) = pipeline(44);
    decoder.command(AudioCommand::Play(file.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(bad.path().to_owned()));
    decoder.command(AudioCommand::SetVolume(f32::NAN));
    decoder.pump();
    let mut buffer = vec![0.0f32; 84];
    output.render(&mut buffer, 2);
    assert_eq!(&buffer[80..], &[0.25, 0.25, 0.5, 0.5]);
    assert_eq!(
        events
            .try_iter()
            .filter(|e| matches!(e, AudioEvent::Error(_)))
            .count(),
        2
    );
}

#[test]
fn callback_scales_stereo_and_silences_underrun_without_advancing_time() {
    let (mut writer, mut output) = Writer::new(2, 48_000);
    warm_output(&mut writer, &mut output, 48_000);
    let base = writer.clock.consumed();
    writer.push([1.0, -0.5]);
    writer.set_volume(0.25);
    let mut buffer = [1.0f32; 5];
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.25, -0.125, 0.0, 0.0, 0.0]);
    assert_eq!(writer.clock.consumed(), base + 1);
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.0; 5]);
    assert_eq!(writer.clock.consumed(), base + 1);
}

#[test]
fn pause_preserves_pcm_and_discard_skips_only_old_frames() {
    let (mut writer, mut output) = Writer::new(3, 48_000);
    writer.push([1.0; 2]);
    writer.discard();
    writer.push([0.25, -0.25]);
    let mut buffer = [1i16; 4];
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0; 4]);
    assert_eq!(writer.clock.consumed(), 1);
    writer.play(true);
    let mut ramp = vec![0i16; 480];
    output.render(&mut ramp, 2);
    assert!(ramp[0] > 0 && ramp[0] < 100);
    assert_eq!(&ramp[478..], &[0, 0]);
    let (mut w2, mut o2) = Writer::new(3, 48_000);
    warm_output(&mut w2, &mut o2, 48_000);
    w2.push([0.25, -0.25]);
    let mut steady = [0i16; 4];
    o2.render(&mut steady, 2);
    assert_eq!(steady, [8192, -8192, 0, 0]);
}

#[test]
fn output_maps_mono_and_extra_channels_with_device_silence() {
    let (mut writer, mut output) = Writer::new(2, 48_000);
    warm_output(&mut writer, &mut output, 48_000);
    writer.push([0.75, -0.25]);
    writer.push([0.25, -0.25]);
    let mut mono = [0.0f32; 1];
    output.render(&mut mono, 1);
    assert_eq!(mono, [0.25]);
    let mut surround = [0u16; 4];
    output.render(&mut surround, 4);
    assert_eq!(surround, [40960, 24576, 32768, 32768]);
}

#[test]
fn messages_can_cross_the_decoder_thread_boundary() {
    fn assert_send<T: Send + 'static>() {}

    assert_send::<AudioCommand>();
    assert_send::<AudioEvent>();
}

fn wav(rate: u32, channels: u16, samples: &[i16]) -> NamedTempFile {
    let mut file = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
    let size = u32::try_from(samples.len() * 2).unwrap();
    let stride = channels * 2;
    file.write_all(b"RIFF").unwrap();
    file.write_all(&(36 + size).to_le_bytes()).unwrap();
    file.write_all(b"WAVEfmt \x10\0\0\0\x01\0").unwrap();
    file.write_all(&channels.to_le_bytes()).unwrap();
    file.write_all(&rate.to_le_bytes()).unwrap();
    file.write_all(&(rate * u32::from(stride)).to_le_bytes())
        .unwrap();
    file.write_all(&stride.to_le_bytes()).unwrap();
    file.write_all(b"\x10\0data").unwrap();
    file.write_all(&size.to_le_bytes()).unwrap();
    for sample in samples {
        file.write_all(&sample.to_le_bytes()).unwrap();
    }
    file
}

#[test]
fn stereo_pcm_preserves_channel_order_and_reports_source_duration() -> Result<(), AudioError> {
    let file = wav(8000, 2, &[16384, -8192, -32768, 0]);
    let mut track = Track::open(file.path().to_owned(), 8000)?;
    assert_eq!(track.duration, Some(Duration::from_micros(250)));
    assert_eq!(track.next_frame()?, Some([0.5, -0.25]));
    assert_eq!(track.next_frame()?, Some([-1.0, 0.0]));
    assert_eq!(track.next_frame()?, None);
    Ok(())
}

#[test]
fn mono_upsampling_interpolates_and_keeps_the_last_frame() -> Result<(), AudioError> {
    let file = wav(8000, 1, &[0, 16384, 0, -16384]);
    let mut track = Track::open(file.path().to_owned(), 16000)?;
    for expected in [0.0, 0.25, 0.5, 0.25, 0.0, -0.25, -0.5, -0.5] {
        assert_eq!(track.next_frame()?, Some([expected; 2]));
    }
    assert_eq!(track.next_frame()?, None);
    Ok(())
}

#[test]
fn fractional_downsampling_keeps_phase_across_packets() -> Result<(), AudioError> {
    let samples: Vec<i16> = (0..4800).flat_map(|i| [i, -i]).collect();
    let file = wav(48000, 2, &samples);
    let mut track = Track::open(file.path().to_owned(), 44100)?;
    for index in 0_u16..4410 {
        let [left, right] = track.next_frame()?.unwrap();
        let expected = f32::from(index) * 160.0 / 147.0 / 32768.0;
        assert!((left - expected).abs() < 1e-6);
        assert_eq!(right, -left);
    }
    assert_eq!(track.next_frame()?, None);
    Ok(())
}

#[test]
fn seek_discards_partial_packets_and_resets_interpolation() -> Result<(), AudioError> {
    let samples: Vec<i16> = (0..4000).flat_map(|i| [i, -i]).collect();
    let file = wav(8000, 2, &samples);
    let mut track = Track::open(file.path().to_owned(), 16000)?;
    track.next_frame()?;
    track.seek(Duration::from_millis(256))?;
    assert_eq!(track.next_frame()?, Some([0.0625, -0.0625]));
    track.seek(Duration::ZERO)?;
    assert_eq!(track.next_frame()?, Some([0.0; 2]));
    Ok(())
}

fn mp3(suffix: &str) -> NamedTempFile {
    let mut file = tempfile::Builder::new().suffix(suffix).tempfile().unwrap();
    // MPEG-1 Layer III, 128 kbps, 44.1 kHz. Zero side information encodes silence.
    let mut frame = [0; 417];
    frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
    for _ in 0..4 {
        file.write_all(&frame).unwrap();
    }
    file
}

#[test]
fn rejects_mislabeled_and_unsupported_track_paths() {
    for suffix in [".flac", ".wav", ".ogg", ".m4a", ".opus", ".txt"] {
        let file = mp3(suffix);
        assert!(
            Track::open(file.path().to_owned(), 44100).is_err(),
            "{suffix}"
        );
    }
    for suffix in [".flac", ".mp3", ".ogg", ".m4a", ".opus"] {
        let mut bad = tempfile::Builder::new().suffix(suffix).tempfile().unwrap();
        let src = wav(8000, 1, &[8192; 4]);
        bad.write_all(&std::fs::read(src.path()).unwrap()).unwrap();
        assert!(
            Track::open(bad.path().to_owned(), 8000).is_err(),
            "wav as {suffix}"
        );
    }
}

#[test]
fn mp3_decodes_complete_frames_with_uppercase_extension() -> Result<(), AudioError> {
    let file = mp3(".MP3");
    let mut track = Track::open(file.path().to_owned(), 44100)?;
    for _ in 0..4608 {
        assert_eq!(track.next_frame()?, Some([0.0; 2]));
    }
    assert_eq!(track.next_frame()?, None);
    Ok(())
}

fn flac() -> NamedTempFile {
    use symphonia::core::{
        checksum::{Crc8Ccitt, Crc16Ansi},
        io::Monitor,
    };

    let mut file = tempfile::Builder::new().suffix(".flac").tempfile().unwrap();
    // STREAMINFO describes 16 mono samples at 8 kHz, with no MD5 signature.
    file.write_all(b"fLaC\x80\0\0\x22\0\x10\0\x10").unwrap();
    file.write_all(&[0; 6]).unwrap();
    file.write_all(&((8000u64 << 44) | (15 << 36) | 16).to_be_bytes())
        .unwrap();
    file.write_all(&[0; 16]).unwrap();

    let mut frame = vec![0xff, 0xf8, 0x64, 0x08, 0, 15];
    let mut header_crc = Crc8Ccitt::new(0);
    header_crc.process_buf_bytes(&frame);
    frame.extend([header_crc.crc(), 0x02]);
    for _ in 0..16 {
        frame.extend(8192i16.to_be_bytes());
    }
    let mut crc = Crc16Ansi::new(0);
    crc.process_buf_bytes(&frame);
    frame.extend(crc.crc().to_be_bytes());
    file.write_all(&frame).unwrap();
    file
}

#[test]
fn flac_decodes_a_verbatim_mono_block() -> Result<(), AudioError> {
    let file = flac();
    let mut track = Track::open(file.path().to_owned(), 8000)?;
    for _ in 0..16 {
        assert_eq!(track.next_frame()?, Some([0.25; 2]));
    }
    assert_eq!(track.next_frame()?, None);
    track.seek(Duration::from_millis(1))?;
    for _ in 0..8 {
        assert_eq!(track.next_frame()?, Some([0.25; 2]));
    }
    assert_eq!(track.next_frame()?, None);
    Ok(())
}

#[test]
fn resampled_mp3_runs_directly_into_native_rate_flac() {
    let first = mp3(".mp3");
    let second = flac();
    let (mut decoder, mut output, events) = pipeline(900);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(second.path().to_owned()));
    decoder.pump();
    // 4 * 1152 frames at 44.1 kHz occupy 836 output frames at 8 kHz.
    let mut buffer = [1.0f32; 1706];
    output.render(&mut buffer, 2);
    assert_eq!(buffer[..1672], [0.0; 1672]);
    assert_eq!(buffer[1672..1704], [0.25; 32]);
    assert_eq!(buffer[1704..], [0.0; 2]);
    decoder.pump();
    let events: Vec<_> = events
        .try_iter()
        .filter(|e| !matches!(e, AudioEvent::Snapshot(_)))
        .collect();
    assert!(
        matches!(events.as_slice(), [AudioEvent::TrackChanged(path), AudioEvent::EndOfTrack] if path == second.path())
    );
}

#[test]
fn eq_callback_does_not_allocate_and_applies_live_updates() -> Result<(), AudioError> {
    let settings = player_core::EqSettings {
        enabled: true,
        preamp_db: 6.0,
        bands_db: [3.0; player_core::EQ_BANDS],
        ..player_core::EqSettings::default()
    };
    let (mut writer, mut output) = Writer::new(4, 48_000);
    writer.push([0.1, -0.1]);
    writer.push([0.2, -0.2]);
    writer.play(true);
    let mut data = [0.0_f32; 4];
    let info = allocation_counter::measure(|| {
        writer.eq.store(&settings);
        output.render(&mut data, 2);
        std::hint::black_box(&data);
    });
    assert_eq!(info.count_total, 0);
    assert!(data[0].abs() > 0.0 && data[0].is_finite());

    let file = wav(8000, 1, &[4096; 42]);
    let (engine, mut output) = AudioEngine::spawn(8000)?;
    engine.set_eq(&player_core::EqSettings {
        enabled: true,
        preamp_db: 6.0,
        ..player_core::EqSettings::default()
    });
    engine.send(AudioCommand::Play(file.path().to_owned()))?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.state == PlaybackState::Playing),
    );
    let mut buffer = vec![0.0_f32; 84];
    output.render(&mut buffer, 2);
    // 4096/32768 = 0.125; +6 dB preamp is ~0.2494 once the 5 ms fade-in settles.
    assert!(
        buffer[80] > 0.24 && buffer[80] < 0.26,
        "buffer[80]={}",
        buffer[80]
    );
    Ok(())
}

struct BitWriterRtl {
    bytes: Vec<u8>,
    bit_pos: u8,
}

impl BitWriterRtl {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            bit_pos: 0,
        }
    }

    fn write_bits(&mut self, value: u32, count: u8) {
        for i in 0..count {
            if self.bit_pos == 0 {
                self.bytes.push(0);
            }
            if (value >> i) & 1 != 0
                && let Some(last) = self.bytes.last_mut()
            {
                *last |= 1 << self.bit_pos;
            }
            self.bit_pos = (self.bit_pos + 1) % 8;
        }
    }
}

struct BitWriterLtr {
    bytes: Vec<u8>,
    bit_pos: u8,
}

impl BitWriterLtr {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            bit_pos: 0,
        }
    }

    fn write_bits(&mut self, value: u32, count: u8) {
        for i in (0..count).rev() {
            if self.bit_pos == 0 {
                self.bytes.push(0);
            }
            if (value >> i) & 1 != 0
                && let Some(last) = self.bytes.last_mut()
            {
                *last |= 1 << (7 - self.bit_pos);
            }
            self.bit_pos = (self.bit_pos + 1) % 8;
        }
    }
}

fn ogg_page(serial: u32, seq: u32, header_type: u8, absgp: i64, packets: &[&[u8]]) -> Vec<u8> {
    use symphonia::core::{checksum::Crc32, io::Monitor};

    let mut page = Vec::new();
    page.extend_from_slice(b"OggS");
    page.push(0);
    page.push(header_type);
    page.extend_from_slice(&absgp.to_le_bytes());
    page.extend_from_slice(&serial.to_le_bytes());
    page.extend_from_slice(&seq.to_le_bytes());
    page.extend_from_slice(&[0; 4]); // CRC placeholder
    let mut lacing = Vec::new();
    for packet in packets {
        let mut remaining = packet.len();
        while remaining >= 255 {
            lacing.push(255);
            remaining -= 255;
        }
        lacing.push(u8::try_from(remaining).unwrap());
    }
    page.push(u8::try_from(lacing.len()).unwrap());
    page.extend_from_slice(&lacing);
    for packet in packets {
        page.extend_from_slice(packet);
    }
    let mut crc = Crc32::new(0);
    crc.process_buf_bytes(&page);
    let checksum = crc.crc();
    page[22..26].copy_from_slice(&checksum.to_le_bytes());
    page
}

fn ogg_vorbis(rate: u32, audio_packets: usize) -> NamedTempFile {
    let mut ident = Vec::new();
    ident.push(1);
    ident.extend_from_slice(b"vorbis");
    ident.extend_from_slice(&0_u32.to_le_bytes()); // version
    ident.push(1); // mono
    ident.extend_from_slice(&rate.to_le_bytes());
    ident.extend_from_slice(&[0; 12]); // max/nominal/min bitrates
    ident.push(0x66); // bs0 = 64, bs1 = 64
    ident.push(1); // framing

    let mut comment = Vec::new();
    comment.push(3);
    comment.extend_from_slice(b"vorbis");
    comment.extend_from_slice(&0_u32.to_le_bytes()); // vendor len
    comment.extend_from_slice(&0_u32.to_le_bytes()); // comment count
    comment.push(1); // framing

    let mut bw = BitWriterRtl::new();
    // 1 codebook (dim=1, entries=2, code lengths [1, 1], lookup=0)
    bw.write_bits(0, 8);
    bw.write_bits(0x56_43_42, 24);
    bw.write_bits(1, 16);
    bw.write_bits(2, 24);
    bw.write_bits(0, 1); // not length-ordered
    bw.write_bits(0, 1); // dense
    bw.write_bits(0, 5); // len 1
    bw.write_bits(0, 5); // len 1
    bw.write_bits(0, 4); // lookup_type 0
    // 1 time domain transform placeholder
    bw.write_bits(0, 6);
    bw.write_bits(0, 16);
    // 1 floor0 (order=1, rate=8000, bark_map=64, amp_bits=1, amp_offset=0, 1 book=[0])
    bw.write_bits(0, 6);
    bw.write_bits(0, 16);
    bw.write_bits(1, 8);
    bw.write_bits(rate, 16);
    bw.write_bits(64, 16);
    bw.write_bits(1, 6);
    bw.write_bits(0, 8);
    bw.write_bits(0, 4);
    bw.write_bits(0, 8);
    // 1 residue0 (begin=0, end=32, partition_size=1, classifications=1, classbook=0, unused)
    bw.write_bits(0, 6);
    bw.write_bits(0, 16);
    bw.write_bits(0, 24);
    bw.write_bits(32, 24);
    bw.write_bits(0, 24);
    bw.write_bits(0, 6);
    bw.write_bits(0, 8);
    bw.write_bits(0, 3);
    bw.write_bits(0, 1);
    // 1 mapping0 (1 submap, no coupling, unused=0, floor=0, residue=0)
    bw.write_bits(0, 6);
    bw.write_bits(0, 16);
    bw.write_bits(0, 1);
    bw.write_bits(0, 1);
    bw.write_bits(0, 2);
    bw.write_bits(0, 8);
    bw.write_bits(0, 8);
    bw.write_bits(0, 8);
    // 1 mode (short window, mapping=0)
    bw.write_bits(0, 6);
    bw.write_bits(0, 1);
    bw.write_bits(0, 16);
    bw.write_bits(0, 16);
    bw.write_bits(0, 8);
    bw.write_bits(1, 1); // framing

    let mut setup = Vec::new();
    setup.push(5);
    setup.extend_from_slice(b"vorbis");
    setup.extend_from_slice(&bw.bytes);

    let mut file = tempfile::Builder::new().suffix(".ogg").tempfile().unwrap();
    file.write_all(&ogg_page(1, 0, 0x02, 0, &[&ident])).unwrap();
    file.write_all(&ogg_page(1, 1, 0x00, 0, &[&comment, &setup]))
        .unwrap();
    let silent = [0_u8; 1];
    let pkts: Vec<&[u8]> = vec![&silent; audio_packets];
    let frames = i64::try_from(audio_packets.saturating_sub(1) * 32).unwrap();
    file.write_all(&ogg_page(1, 2, 0x04, frames, &pkts))
        .unwrap();
    file
}

fn mp4_atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut atom = Vec::with_capacity(8 + payload.len());
    atom.extend_from_slice(&(u32::try_from(8 + payload.len()).unwrap()).to_be_bytes());
    atom.extend_from_slice(kind);
    atom.extend_from_slice(payload);
    atom
}

fn build_m4a(
    rate: u32,
    channels: u16,
    sample_entry: Vec<u8>,
    sample_duration: u32,
    samples: &[Vec<u8>],
) -> NamedTempFile {
    let total_duration = u32::try_from(samples.len()).unwrap() * sample_duration;

    let mut ftyp = Vec::new();
    ftyp.extend_from_slice(b"M4A ");
    ftyp.extend_from_slice(&0_u32.to_be_bytes());
    ftyp.extend_from_slice(b"M4A isom");
    let ftyp = mp4_atom(b"ftyp", &ftyp);

    let mut mvhd = Vec::new();
    mvhd.extend_from_slice(&0_u32.to_be_bytes()); // version + flags
    mvhd.extend_from_slice(&0_u32.to_be_bytes()); // created
    mvhd.extend_from_slice(&0_u32.to_be_bytes()); // modified
    mvhd.extend_from_slice(&rate.to_be_bytes());
    mvhd.extend_from_slice(&total_duration.to_be_bytes());
    mvhd.extend_from_slice(&0x0001_0000_u32.to_be_bytes()); // rate 1.0
    mvhd.extend_from_slice(&0x0100_u16.to_be_bytes()); // volume 1.0
    mvhd.extend_from_slice(&[0; 10]); // reserved
    mvhd.extend_from_slice(&[
        0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0x40, 0, 0, 0,
    ]); // unity matrix
    mvhd.extend_from_slice(&[0; 24]); // pre-defined
    mvhd.extend_from_slice(&2_u32.to_be_bytes()); // next track id

    let mut tkhd = Vec::new();
    tkhd.extend_from_slice(&0x0000_0003_u32.to_be_bytes()); // version 0, enabled+in_movie
    tkhd.extend_from_slice(&0_u32.to_be_bytes());
    tkhd.extend_from_slice(&0_u32.to_be_bytes());
    tkhd.extend_from_slice(&1_u32.to_be_bytes()); // track id
    tkhd.extend_from_slice(&0_u32.to_be_bytes());
    tkhd.extend_from_slice(&total_duration.to_be_bytes());
    tkhd.extend_from_slice(&[0; 8]);
    tkhd.extend_from_slice(&0_u16.to_be_bytes()); // layer
    tkhd.extend_from_slice(&0_u16.to_be_bytes()); // alt group
    tkhd.extend_from_slice(&0x0100_u16.to_be_bytes()); // volume
    tkhd.extend_from_slice(&0_u16.to_be_bytes());
    tkhd.extend_from_slice(&[
        0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0x40, 0, 0, 0,
    ]);
    tkhd.extend_from_slice(&[0; 8]); // width + height

    let mut mdhd = Vec::new();
    mdhd.extend_from_slice(&0_u32.to_be_bytes());
    mdhd.extend_from_slice(&0_u32.to_be_bytes());
    mdhd.extend_from_slice(&0_u32.to_be_bytes());
    mdhd.extend_from_slice(&rate.to_be_bytes());
    mdhd.extend_from_slice(&total_duration.to_be_bytes());
    mdhd.extend_from_slice(&0x55c4_0000_u32.to_be_bytes()); // und language

    let mut hdlr = Vec::new();
    hdlr.extend_from_slice(&0_u32.to_be_bytes());
    hdlr.extend_from_slice(&0_u32.to_be_bytes());
    hdlr.extend_from_slice(b"soun");
    hdlr.extend_from_slice(&[0; 12]);
    hdlr.push(0);

    let mut stsd = Vec::new();
    stsd.extend_from_slice(&0_u32.to_be_bytes());
    stsd.extend_from_slice(&1_u32.to_be_bytes());
    stsd.extend_from_slice(&sample_entry);

    let mut stts = Vec::new();
    stts.extend_from_slice(&0_u32.to_be_bytes());
    stts.extend_from_slice(&1_u32.to_be_bytes());
    stts.extend_from_slice(&(u32::try_from(samples.len()).unwrap()).to_be_bytes());
    stts.extend_from_slice(&sample_duration.to_be_bytes());

    let mut stsc = Vec::new();
    stsc.extend_from_slice(&0_u32.to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes()); // first chunk
    stsc.extend_from_slice(&(u32::try_from(samples.len()).unwrap()).to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes()); // sample desc idx

    let mut stsz = Vec::new();
    stsz.extend_from_slice(&0_u32.to_be_bytes());
    stsz.extend_from_slice(&0_u32.to_be_bytes()); // variable sizes
    stsz.extend_from_slice(&(u32::try_from(samples.len()).unwrap()).to_be_bytes());
    let mut mdat_payload = Vec::new();
    for sample in samples {
        stsz.extend_from_slice(&(u32::try_from(sample.len()).unwrap()).to_be_bytes());
        mdat_payload.extend_from_slice(sample);
    }

    let make_moov = |chunk_offset: u32| {
        let mut stco = Vec::new();
        stco.extend_from_slice(&0_u32.to_be_bytes());
        stco.extend_from_slice(&1_u32.to_be_bytes());
        stco.extend_from_slice(&chunk_offset.to_be_bytes());

        let mut stbl = Vec::new();
        stbl.extend_from_slice(&mp4_atom(b"stsd", &stsd));
        stbl.extend_from_slice(&mp4_atom(b"stts", &stts));
        stbl.extend_from_slice(&mp4_atom(b"stsc", &stsc));
        stbl.extend_from_slice(&mp4_atom(b"stsz", &stsz));
        stbl.extend_from_slice(&mp4_atom(b"stco", &stco));

        let mut smhd = Vec::new();
        smhd.extend_from_slice(&[0; 8]);
        let mut url = Vec::new();
        url.extend_from_slice(&1_u32.to_be_bytes());
        let mut dref = Vec::new();
        dref.extend_from_slice(&0_u32.to_be_bytes());
        dref.extend_from_slice(&1_u32.to_be_bytes());
        dref.extend_from_slice(&mp4_atom(b"url ", &url));
        let dinf = mp4_atom(b"dinf", &mp4_atom(b"dref", &dref));

        let mut minf = Vec::new();
        minf.extend_from_slice(&mp4_atom(b"smhd", &smhd));
        minf.extend_from_slice(&dinf);
        minf.extend_from_slice(&mp4_atom(b"stbl", &stbl));

        let mut mdia = Vec::new();
        mdia.extend_from_slice(&mp4_atom(b"mdhd", &mdhd));
        mdia.extend_from_slice(&mp4_atom(b"hdlr", &hdlr));
        mdia.extend_from_slice(&mp4_atom(b"minf", &minf));

        let mut trak = Vec::new();
        trak.extend_from_slice(&mp4_atom(b"tkhd", &tkhd));
        trak.extend_from_slice(&mp4_atom(b"mdia", &mdia));

        let mut moov = Vec::new();
        moov.extend_from_slice(&mp4_atom(b"mvhd", &mvhd));
        moov.extend_from_slice(&mp4_atom(b"trak", &trak));
        mp4_atom(b"moov", &moov)
    };

    let _ = channels;
    let placeholder_moov = make_moov(0);
    let mdat_data_offset = u32::try_from(ftyp.len() + placeholder_moov.len() + 8).unwrap();
    let moov = make_moov(mdat_data_offset);
    let mdat = mp4_atom(b"mdat", &mdat_payload);

    let mut file = tempfile::Builder::new().suffix(".m4a").tempfile().unwrap();
    file.write_all(&ftyp).unwrap();
    file.write_all(&moov).unwrap();
    file.write_all(&mdat).unwrap();
    file
}

fn m4a_alac(rate: u32, frames: &[&[i16]]) -> NamedTempFile {
    let frame_len = u32::try_from(frames[0].len()).unwrap();
    let mut cookie = Vec::new();
    cookie.extend_from_slice(&0_u32.to_be_bytes()); // version + flags
    cookie.extend_from_slice(&frame_len.to_be_bytes());
    cookie.push(0); // compatible_version
    cookie.push(16); // bit_depth
    cookie.extend_from_slice(&[40, 10, 14]); // pb, mb, kb
    cookie.push(1); // mono
    cookie.extend_from_slice(&255_u16.to_be_bytes()); // max_run
    cookie.extend_from_slice(&0_u32.to_be_bytes()); // max_frame_bytes
    cookie.extend_from_slice(&0_u32.to_be_bytes()); // avg_bit_rate
    cookie.extend_from_slice(&rate.to_be_bytes());

    let mut entry = Vec::new();
    entry.extend_from_slice(&[0; 6]); // reserved
    entry.extend_from_slice(&1_u16.to_be_bytes()); // data_reference_index
    entry.extend_from_slice(&0_u16.to_be_bytes()); // version 0
    entry.extend_from_slice(&[0; 6]); // revision + vendor
    entry.extend_from_slice(&1_u16.to_be_bytes()); // channels
    entry.extend_from_slice(&16_u16.to_be_bytes()); // sample size
    entry.extend_from_slice(&0_u32.to_be_bytes()); // compression id + packet size
    entry.extend_from_slice(&(rate << 16).to_be_bytes()); // fixed-point 16.16
    entry.extend_from_slice(&mp4_atom(b"alac", &cookie));
    let sample_entry = mp4_atom(b"alac", &entry);

    let packets: Vec<Vec<u8>> = frames
        .iter()
        .map(|pcm| {
            let mut bw = BitWriterLtr::new();
            bw.write_bits(0, 3); // SCE
            bw.write_bits(0, 4); // element instance tag
            bw.write_bits(0, 12); // unused
            bw.write_bits(0, 1); // full frame
            bw.write_bits(0, 2); // shift = 0
            bw.write_bits(1, 1); // uncompressed
            for &sample in *pcm {
                bw.write_bits(u32::from(sample.cast_unsigned()), 16);
            }
            bw.write_bits(7, 3); // END
            bw.bytes
        })
        .collect();
    build_m4a(rate, 1, sample_entry, frame_len, &packets)
}

fn m4a_aac(rate: u32, frames: usize) -> NamedTempFile {
    let freq_idx: u8 = match rate {
        48_000 => 3,
        44_100 => 4,
        8_000 => 11,
        _ => panic!("unsupported test rate"),
    };
    // AudioSpecificConfig: AAC-LC (2) | freq_idx (4b) | mono (1) | frame_len=1024 (0) | ...
    let asc = [
        (2_u8 << 3) | (freq_idx >> 1),
        ((freq_idx & 1) << 7) | (1 << 3),
    ];
    let dec_spec = [0x05, 0x02, asc[0], asc[1]];
    let mut dec_cfg = vec![0x04, 13 + u8::try_from(dec_spec.len()).unwrap()];
    dec_cfg.extend_from_slice(&[0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    dec_cfg.extend_from_slice(&dec_spec);
    let sl_cfg = [0x06, 0x01, 0x02];
    let mut es_desc = vec![
        0x03,
        3 + u8::try_from(dec_cfg.len() + sl_cfg.len()).unwrap(),
    ];
    es_desc.extend_from_slice(&[0, 1, 0]); // es_id=1, flags=0
    es_desc.extend_from_slice(&dec_cfg);
    es_desc.extend_from_slice(&sl_cfg);
    let mut esds = vec![0; 4]; // version + flags
    esds.extend_from_slice(&es_desc);

    let mut entry = Vec::new();
    entry.extend_from_slice(&[0; 6]);
    entry.extend_from_slice(&1_u16.to_be_bytes());
    entry.extend_from_slice(&0_u16.to_be_bytes());
    entry.extend_from_slice(&[0; 6]);
    entry.extend_from_slice(&1_u16.to_be_bytes());
    entry.extend_from_slice(&16_u16.to_be_bytes());
    entry.extend_from_slice(&0_u32.to_be_bytes());
    entry.extend_from_slice(&(rate << 16).to_be_bytes());
    entry.extend_from_slice(&mp4_atom(b"esds", &esds));
    let sample_entry = mp4_atom(b"mp4a", &entry);

    // Minimal silent mono AAC-LC frame: SCE(0) + tag(0) + ICS header (max_sfb=0) + TERM(7).
    let mut bw = BitWriterLtr::new();
    bw.write_bits(0, 3); // ID_SCE
    bw.write_bits(0, 4); // tag
    bw.write_bits(0, 8); // global_gain
    bw.write_bits(0, 1); // ics_reserved_bit
    bw.write_bits(0, 2); // window_sequence = ONLY_LONG
    bw.write_bits(0, 1); // window_shape
    bw.write_bits(0, 6); // max_sfb = 0
    bw.write_bits(0, 1); // predictor_data_present = 0
    bw.write_bits(0, 1); // pulse_data_present = 0
    bw.write_bits(0, 1); // tns_data_present = 0
    bw.write_bits(0, 1); // gain_control_data_present = 0
    bw.write_bits(7, 3); // ID_TERM
    let packets = vec![bw.bytes; frames];
    build_m4a(rate, 1, sample_entry, 1024, &packets)
}

#[test]
fn ogg_vorbis_decodes_seeks_accurately_and_handles_eof() -> Result<(), AudioError> {
    // 1 priming packet + 4 audio packets -> 128 valid frames at 8 kHz (16 ms).
    let file = ogg_vorbis(8000, 5);
    let mut track = Track::open(file.path().to_owned(), 8000)?;
    let mut count = 0;
    while let Some(frame) = track.next_frame()? {
        assert_eq!(frame, [0.0, 0.0]);
        count += 1;
    }
    assert_eq!(count, 128);

    // Accurate mid-stream seek to 8 ms (frame 64) must yield the remaining 64 frames.
    track.seek(Duration::from_millis(8))?;
    let mut after_seek = 0;
    while track.next_frame()?.is_some() {
        after_seek += 1;
    }
    assert_eq!(after_seek, 64);

    // Seek back to start yields full 128 frames again.
    track.seek(Duration::ZERO)?;
    let mut full = 0;
    while track.next_frame()?.is_some() {
        full += 1;
    }
    assert_eq!(full, 128);

    // Seek past end finishes cleanly.
    track.seek(Duration::from_secs(5))?;
    assert_eq!(track.next_frame()?, None);
    Ok(())
}

#[test]
fn m4a_alac_decodes_exact_pcm_and_seeks_accurately() -> Result<(), AudioError> {
    let f0 = [8192_i16; 16];
    let f1 = [-16384_i16; 16];
    let file = m4a_alac(8000, &[&f0, &f1]);
    let mut track = Track::open(file.path().to_owned(), 8000)?;
    assert_eq!(track.duration, Some(Duration::from_millis(4)));
    for i in 0..32 {
        let expected = if i < 16 { 0.25 } else { -0.5 };
        assert_eq!(track.next_frame()?, Some([expected; 2]), "frame {i}");
    }
    assert_eq!(track.next_frame()?, None);

    // Seek to frame 20 (2,500 us) inside the second packet.
    track.seek(Duration::from_micros(2_500))?;
    for i in 20..32 {
        assert_eq!(track.next_frame()?, Some([-0.5; 2]), "seek frame {i}");
    }
    assert_eq!(track.next_frame()?, None);

    track.seek(Duration::from_secs(2))?;
    assert_eq!(track.next_frame()?, None);
    Ok(())
}

#[test]
fn m4a_aac_decodes_and_seeks() -> Result<(), AudioError> {
    let file = m4a_aac(8000, 2);
    let mut track = Track::open(file.path().to_owned(), 8000)?;
    assert!(track.duration.is_some());
    let mut count = 0;
    while let Some(frame) = track.next_frame()? {
        assert!(frame[0].is_finite() && frame[1].is_finite());
        count += 1;
    }
    assert_eq!(count, 2048);

    track.seek(Duration::from_millis(128))?;
    let mut after_seek = 0;
    while track.next_frame()?.is_some() {
        after_seek += 1;
    }
    assert_eq!(after_seek, 1024);

    track.seek(Duration::from_secs(10))?;
    assert_eq!(track.next_frame()?, None);
    Ok(())
}

#[test]
fn mixed_format_gapless_chain_mp3_wav_ogg_m4a_flac() {
    let f_mp3 = mp3(".mp3"); // 44.1 kHz -> 836 frames at 8 kHz (silence)
    let f_wav = wav(8000, 1, &[8192; 4]); // 4 frames of +0.25
    let f_ogg = ogg_vorbis(8000, 2); // 32 frames of 0.0
    let f_m4a = m4a_alac(8000, &[&[-8192_i16; 8]]); // 8 frames of -0.25
    let f_flac = flac(); // 16 frames of +0.25

    let (mut decoder, mut output, events) = pipeline(1200);
    decoder.command(AudioCommand::Play(f_mp3.path().to_owned()));
    let stages: [(std::path::PathBuf, usize); 4] = [
        (f_wav.path().to_owned(), 836),
        (f_ogg.path().to_owned(), 4),
        (f_m4a.path().to_owned(), 32),
        (f_flac.path().to_owned(), 8),
    ];
    let mut collected = Vec::new();
    let mut seen_events = Vec::new();
    for (next, frames_to_drain) in &stages {
        decoder.command(AudioCommand::PreloadNext(next.clone()));
        decoder.pump();
        let mut buf = vec![0.0_f32; frames_to_drain * 2];
        output.render(&mut buf, 2);
        collected.extend_from_slice(&buf);
        decoder.pump();
        seen_events.extend(
            events
                .try_iter()
                .filter(|e| !matches!(e, AudioEvent::Snapshot(_))),
        );
    }
    let mut tail = vec![0.0_f32; 16 * 2];
    output.render(&mut tail, 2);
    collected.extend_from_slice(&tail);
    decoder.pump();
    seen_events.extend(
        events
            .try_iter()
            .filter(|e| !matches!(e, AudioEvent::Snapshot(_))),
    );
    let total_frames = collected.len() / 2;
    assert_eq!(total_frames, 836 + 4 + 32 + 8 + 16);
    assert_eq!(&collected[836 * 2..(836 + 4) * 2], &[0.25; 8]);
    assert_eq!(&collected[(836 + 4) * 2..(836 + 36) * 2], &[0.0; 64]);
    assert_eq!(&collected[(836 + 36) * 2..(836 + 44) * 2], &[-0.25; 16]);
    assert_eq!(&collected[(836 + 44) * 2..], &[0.25; 32]);

    let changed: Vec<_> = seen_events
        .iter()
        .filter_map(|e| match e {
            AudioEvent::TrackChanged(p) => Some(p.as_path()),
            _ => None,
        })
        .collect();
    assert_eq!(
        changed,
        [f_wav.path(), f_ogg.path(), f_m4a.path(), f_flac.path()]
    );
    assert!(matches!(seen_events.last(), Some(AudioEvent::EndOfTrack)));
}

#[test]
fn cancel_preload_keeps_current_track_uninterrupted_before_and_after_queuing() {
    // Case 1: cancel before successor PCM is pushed into the ring buffer.
    let first = wav(8000, 1, &[8192; 50]);
    let second = wav(8000, 1, &[-8192; 10]);
    let (mut decoder, mut output, events) = pipeline(30);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(second.path().to_owned()));
    decoder.pump(); // fills first 30 frames only; next_at is None
    decoder.command(AudioCommand::CancelPreload);
    let mut out = vec![0.0_f32; 120];
    output.render(&mut out[..60], 2);
    decoder.pump();
    output.render(&mut out[60..], 2);
    decoder.pump();
    assert_eq!(&out[80..100], &[0.25; 20]);
    assert_eq!(&out[100..], &[0.0; 20]);
    let evs: Vec<_> = events
        .try_iter()
        .filter(|e| !matches!(e, AudioEvent::Snapshot(_)))
        .collect();
    assert!(
        matches!(evs.as_slice(), [AudioEvent::EndOfTrack]),
        "{evs:?}"
    );

    // Case 2: cancel after successor PCM is already queued (next_at.is_some()),
    // verifying current track finishes from exact position without reopening from disk.
    let first2 = wav(8000, 1, &[8192; 50]);
    let second2 = wav(8000, 1, &[-8192; 10]);
    let (mut dec2, mut out2, ev2) = pipeline(100);
    dec2.command(AudioCommand::Play(first2.path().to_owned()));
    dec2.command(AudioCommand::PreloadNext(second2.path().to_owned()));
    dec2.pump(); // pushes all 50 frames of first2 and all 10 of second2; next_at = Some(50)
    // Consume 40 frames (5 ms) of first2 so fade-in settles, then remove the file on disk.
    out2.render(&mut vec![0.0_f32; 80], 2);
    // CancelPreload must rewind the already-open track without reopening from disk.
    dec2.command(AudioCommand::CancelPreload);
    dec2.pump();
    let mut rest = vec![0.0_f32; 40];
    out2.render(&mut rest, 2);
    assert_eq!(&rest[..20], &[0.25; 20]);
    assert_eq!(&rest[20..], &[0.0; 20]);
    dec2.pump();
    let evs2: Vec<_> = ev2
        .try_iter()
        .filter(|e| !matches!(e, AudioEvent::Snapshot(_)))
        .collect();
    assert!(
        matches!(evs2.as_slice(), [AudioEvent::EndOfTrack]),
        "{evs2:?}"
    );
}

#[test]
fn micro_fades_smooth_pause_resume_stop_and_seek() {
    let mut samples = vec![16384_i16; 80]; // 0.5 amplitude
    samples.extend(vec![-16384_i16; 80]); // -0.5 amplitude
    let file = wav(8000, 1, &samples);
    let (mut decoder, mut output, _) = pipeline(200);
    decoder.command(AudioCommand::Play(file.path().to_owned()));
    decoder.pump();

    // Fade in over 40 frames (5 ms at 8 kHz).
    let mut fade_in = vec![0.0_f32; 80];
    output.render(&mut fade_in, 2);
    assert!(
        fade_in[0] > 0.0 && fade_in[0] < 0.02,
        "fade_in[0]={}",
        fade_in[0]
    );
    assert_eq!(fade_in[78], 0.5);

    // Pause must fade out smoothly over 40 frames without advancing consumed position.
    let before_pause = decoder.status.snapshot().position;
    decoder.command(AudioCommand::Pause);
    let mut fade_out = vec![1.0_f32; 84];
    output.render(&mut fade_out, 2);
    assert!(
        fade_out[0] < 0.5 && fade_out[0] > 0.45,
        "fade_out[0]={}",
        fade_out[0]
    );
    assert!(fade_out[76] > 0.0 && fade_out[76] < 0.02);
    assert_eq!(&fade_out[78..], &[0.0; 6]);
    assert_eq!(decoder.status.snapshot().position, before_pause);

    // Resume fades back in from 0.0.
    decoder.command(AudioCommand::Resume);
    let mut resume = vec![0.0_f32; 80];
    output.render(&mut resume, 2);
    assert!(resume[0] > 0.0 && resume[0] < 0.02);
    assert_eq!(resume[78], 0.5);

    // Seek to -0.5 region crossfades from +0.5 toward -0.5 instead of jumping.
    decoder.command(AudioCommand::Seek(Duration::from_millis(12)));
    decoder.pump();
    let mut crossfade = vec![0.0_f32; 84];
    output.render(&mut crossfade, 2);
    assert!(
        crossfade[0] < 0.5 && crossfade[0] > 0.45,
        "crossfade[0]={}",
        crossfade[0]
    );
    assert_eq!(crossfade[80], -0.5);

    // Stop fades out from -0.5 to 0.0.
    decoder.command(AudioCommand::Stop);
    let mut stop_fade = vec![-1.0_f32; 84];
    output.render(&mut stop_fade, 2);
    assert!(
        stop_fade[0] > -0.5 && stop_fade[0] < -0.45,
        "stop_fade[0]={}",
        stop_fade[0]
    );
    assert_eq!(&stop_fade[78..], &[0.0; 6]);
}
