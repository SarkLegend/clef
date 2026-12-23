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
    let first = wav(8000, 1, &[8192, 16384, 8192, 16384]);
    let second = wav(8000, 1, &[-8192, -16384]);
    let (mut decoder, mut output, events) = pipeline(12);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(second.path().to_owned()));
    decoder.pump();
    decoder.command(AudioCommand::Seek(Duration::from_micros(250)));
    decoder.pump();
    let mut data = [0.0f32; 8];
    output.render(&mut data, 2);
    assert_eq!(data, [0.25, 0.25, 0.5, 0.5, -0.25, -0.25, -0.5, -0.5]);
    decoder.pump();
    assert_eq!(
        events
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

#[test]
fn engine_commands_cross_the_worker_and_errors_do_not_kill_it() -> Result<(), AudioError> {
    let (engine, mut output) = AudioEngine::spawn(8000)?;
    assert_eq!(engine.snapshot().state, PlaybackState::Stopped);
    let file = wav(8000, 1, &[8192, -8192]);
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
    let mut buffer = [1.0f32; 6];
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.125, 0.125, -0.125, -0.125, 0.0, 0.0]);
    wait_for_event(&engine, |e| matches!(e, AudioEvent::EndOfTrack));
    assert_eq!(engine.snapshot().state, PlaybackState::Stopped);
    Ok(())
}

#[test]
fn stream_fault_stops_playback_and_reaches_the_ui() -> Result<(), AudioError> {
    let (engine, output) = AudioEngine::spawn(8000)?;
    let file = wav(8000, 1, &[8192, -8192]);
    engine.send(AudioCommand::Play(file.path().to_owned()))?;
    wait_for_event(
        &engine,
        |e| matches!(e, AudioEvent::Snapshot(s) if s.state == PlaybackState::Playing),
    );
    output
        .clock
        .report_error(cpal::ErrorKind::DeviceNotAvailable);
    wait_for_event(&engine, |e| {
        matches!(e, AudioEvent::Error(AudioError::StreamFailed))
    });
    assert_eq!(engine.snapshot().state, PlaybackState::Stopped);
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
                Some(&Device(actions)),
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
        assert_eq!(data, [0.25; 800]);
        let (playing, when) = device.recv_timeout(timeout).unwrap();
        drop(commands);
        assert!(!playing);
        assert!(when.duration_since(start) >= Duration::from_millis(50));
    });
}

#[test]
fn restarting_paused_does_not_feed_pcm_until_resume() -> Result<(), AudioError> {
    let file = wav(8000, 1, &[8192, -16384, 8192]);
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
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [-0.25; 2]);
    Ok(())
}

#[test]
fn callback_does_not_allocate_for_any_output_format() {
    fn check<T: cpal::SizedSample + cpal::FromSample<f32>>() {
        let (mut writer, mut output) = Writer::new(4, 48_000);
        let mut data = [T::EQUILIBRIUM; 7];
        let info = allocation_counter::measure(|| {
            for channels in [0, 1, 2, 4] {
                writer.play(false);
                writer.discard();
                output.render(&mut data, channels);
                writer.push([1.0, -1.0]);
                writer.push([f32::MAX, f32::MAX]);
                writer.push([f32::NAN, f32::NEG_INFINITY]);
                writer.play(true);
                for _ in 0..4 {
                    output.render(&mut data, channels);
                    std::hint::black_box(&data);
                }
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
    writer.push([f32::MAX; 2]);
    writer.play(true);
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
    let first = wav(8000, 1, &[8192]);
    let second = wav(8000, 1, &[-8192]);
    let (mut decoder, mut output, _events) = pipeline(4);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(second.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(
        first.path().with_extension("missing.mp3"),
    ));
    decoder.pump();
    let mut data = [0.0f32; 4];
    output.render(&mut data, 2);
    assert_eq!(data, [0.25, 0.25, 0.0, 0.0]);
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
    let first = wav(8000, 1, &[8192; 3]);
    let second = wav(8000, 2, &[-16384, 8192, 8192, -8192]);
    let (mut decoder, mut output, events) = pipeline(10);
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

    let mut buffer = [0.0f32; 8];
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.25, 0.25, 0.25, 0.25, 0.25, 0.25, -0.5, 0.25]);
    decoder.pump();
    let snapshot = decoder.status.snapshot();
    assert_eq!(snapshot.track.as_deref(), Some(second.path()));
    assert_eq!(snapshot.position, Duration::from_micros(125));
    assert_eq!(snapshot.duration, Some(Duration::from_micros(250)));
    assert!(
        matches!(events.try_iter().next(), Some(AudioEvent::TrackChanged(path)) if path == second.path())
    );
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.25, -0.25, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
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
    let first = wav(8000, 1, &[8192; 2]);
    let second = wav(8000, 1, &[-8192; 3]);
    let (mut decoder, mut output, _events) = pipeline(3);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.pump();
    output.render(&mut [0f32; 2], 2);
    decoder.command(AudioCommand::PreloadNext(second.path().to_owned()));
    decoder.pump();
    let mut buffer = [0.0f32; 6];
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.25, 0.25, -0.25, -0.25, -0.25, -0.25]);
}

#[test]
fn paused_seek_flushes_old_pcm_and_resumes_at_the_absolute_position() {
    let file = wav(8000, 1, &[8192, 16384, 24576, -8192]);
    let (mut decoder, mut output, _events) = pipeline(4);
    decoder.command(AudioCommand::Play(file.path().to_owned()));
    decoder.pump();
    output.render(&mut [0.0f32; 2], 2);
    assert_eq!(
        decoder.status.snapshot().position,
        Duration::from_micros(125)
    );
    decoder.command(AudioCommand::Pause);
    decoder.command(AudioCommand::Seek(Duration::from_micros(250)));
    decoder.command(AudioCommand::SetVolume(0.5));
    let mut buffer = [1.0f32; 2];
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.0; 2]);
    decoder.pump();
    let snapshot = decoder.status.snapshot();
    assert_eq!(snapshot.state, PlaybackState::Paused);
    assert_eq!(snapshot.position, Duration::from_micros(250));
    assert_eq!(snapshot.volume, 0.5);
    decoder.command(AudioCommand::Resume);
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.375; 2]);
    decoder.command(AudioCommand::Stop);
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.0; 2]);
    let snapshot = decoder.status.snapshot();
    assert_eq!(snapshot.state, PlaybackState::Stopped);
    assert!(snapshot.track.is_none());
    assert_eq!(snapshot.position, Duration::ZERO);
}

#[test]
fn failed_preload_and_invalid_gain_leave_current_audio_intact() {
    let file = wav(8000, 1, &[8192, 16384]);
    let bad = tempfile::Builder::new().suffix(".mp3").tempfile().unwrap();
    let (mut decoder, mut output, events) = pipeline(4);
    decoder.command(AudioCommand::Play(file.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext(bad.path().to_owned()));
    decoder.command(AudioCommand::SetVolume(f32::NAN));
    decoder.pump();
    let mut buffer = [0.0f32; 4];
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.25, 0.25, 0.5, 0.5]);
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
    writer.play(true);
    writer.push([1.0, -0.5]);
    writer.set_volume(0.25);
    let mut buffer = [1.0f32; 5];
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.25, -0.125, 0.0, 0.0, 0.0]);
    assert_eq!(writer.clock.consumed(), 1);
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [0.0; 5]);
    assert_eq!(writer.clock.consumed(), 1);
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
    output.render(&mut buffer, 2);
    assert_eq!(buffer, [8192, -8192, 0, 0]);
}

#[test]
fn output_maps_mono_and_extra_channels_with_device_silence() {
    let (mut writer, mut output) = Writer::new(2, 48_000);
    writer.play(true);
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
    for suffix in [".flac", ".ogg", ".opus", ".m4a", ".txt"] {
        let file = mp3(suffix);
        assert!(
            Track::open(file.path().to_owned(), 44100).is_err(),
            "{suffix}"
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
    assert!(data[0].abs() > 0.1 && data[0].is_finite());

    let file = wav(8000, 1, &[4096, 4096]);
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
    let mut buffer = [0.0_f32; 4];
    output.render(&mut buffer, 2);
    // 4096/32768 = 0.125; +6 dB preamp is ~0.2494.
    assert!(buffer[0] > 0.24 && buffer[0] < 0.26, "buffer={buffer:?}");
    Ok(())
}
