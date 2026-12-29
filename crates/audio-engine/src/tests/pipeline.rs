use std::time::Duration;

use crossbeam_channel::bounded;
use player_core::PlaybackState;

use super::{
    Events,
    fixtures::{flac, m4a_alac, mp3, ogg_vorbis, wav},
    pipeline,
};
use crate::{
    AudioCommand, AudioError, AudioEvent,
    engine::{Request, run},
    pipeline::Pipeline,
};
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
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 1.0,
    });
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
    decoder2.command(AudioCommand::PreloadNext {
        path: second2.path().to_owned(),
        replay_gain: 1.0,
    });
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
            run(
                pipeline,
                &rx,
                Some(Box::new(Device(actions))),
                None,
                &AtomicBool::new(false),
            );
        });
        commands
            .send(Request::Single(AudioCommand::Play(file.path().to_owned())))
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
fn deleted_selection_stops_the_old_audio_and_discards_its_preload() {
    let first = wav(8000, 1, &[8192; 3]);
    let second = wav(8000, 1, &[-8192; 3]);
    let deleted = wav(8000, 1, &[1]);
    let path = deleted.path().to_owned();
    deleted.close().unwrap();
    let (mut decoder, mut output, events) = pipeline(12);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 1.0,
    });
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
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 1.0,
    });
    decoder.command(AudioCommand::PreloadNext {
        path: first.path().with_extension("missing.mp3"),
        replay_gain: 1.0,
    });
    decoder.pump();
    let mut data = vec![0.0f32; 84];
    output.render(&mut data, 2);
    assert_eq!(&data[80..], &[0.25, 0.25, 0.0, 0.0]);
}

#[test]
fn gapless_transition_keeps_pcm_contiguous_and_advances_once_on_consumption() {
    let first = wav(8000, 1, &[8192; 43]);
    let second = wav(8000, 2, &[-16384, 8192, 8192, -8192]);
    let (mut decoder, mut output, events) = pipeline(50);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 1.0,
    });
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
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 1.0,
    });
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
    decoder.command(AudioCommand::PreloadNext {
        path: bad.path().to_owned(),
        replay_gain: 1.0,
    });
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
fn messages_can_cross_the_decoder_thread_boundary() {
    fn assert_send<T: Send + 'static>() {}

    assert_send::<AudioCommand>();
    assert_send::<AudioEvent>();
}

#[test]
fn resampled_mp3_runs_directly_into_native_rate_flac() {
    let first = mp3(".mp3");
    let second = flac();
    let (mut decoder, mut output, events) = pipeline(900);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 1.0,
    });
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
        decoder.command(AudioCommand::PreloadNext {
            path: next.clone(),
            replay_gain: 1.0,
        });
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
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 1.0,
    });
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
    dec2.command(AudioCommand::PreloadNext {
        path: second2.path().to_owned(),
        replay_gain: 1.0,
    });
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
fn gapless_mixed_rate_transitions_stay_contiguous() -> Result<(), AudioError> {
    let tone = |rate: u32, frames: usize, amp: f64| {
        let samples: Vec<i16> = (0..frames)
            .map(|n| {
                #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
                let s = (amp
                    * (std::f64::consts::TAU * 440.0 * n as f64 / f64::from(rate)).sin()
                    * 32767.0) as i16;
                s
            })
            .collect();
        wav(rate, 1, &samples)
    };
    let tracks = [
        tone(44_100, 4410, 0.5),
        tone(48_000, 4800, 0.5),
        tone(96_000, 9600, 0.5),
        tone(44_100, 4410, 0.5),
    ];
    let (mut decoder, mut output, events) = {
        let (tx, rx) = crossbeam_channel::bounded(64);
        let (pipe, out) = Pipeline::new(48_000, 48_000, tx);
        (pipe, out, Events(rx))
    };
    decoder.command(AudioCommand::Play(tracks[0].path().to_owned()));
    decoder.pump();
    let mut changed = Vec::new();
    let mut total_frames = 0_usize;
    let mut buf = vec![0.0_f32; 512];
    for (i, track) in tracks.iter().enumerate().skip(1) {
        decoder.command(AudioCommand::PreloadNext {
            path: track.path().to_owned(),
            replay_gain: 1.0,
        });
        let mut window_peak = 0.0_f32;
        while changed.len() < i {
            decoder.pump();
            output.render(&mut buf, 2);
            for &sample in &buf {
                assert!(sample.is_finite(), "non-finite PCM during transition {i}");
                window_peak = window_peak.max(sample.abs());
            }
            total_frames += 256;
            for event in events.try_iter() {
                if let AudioEvent::TrackChanged(path) = event {
                    changed.push(path);
                }
            }
            assert!(
                total_frames < 48_000,
                "timed out waiting for transition {i}"
            );
        }
        assert!(
            window_peak > 0.1,
            "unexpected silence during transition {i}: peak={window_peak}"
        );
    }
    assert_eq!(
        changed,
        tracks[1..]
            .iter()
            .map(|t| t.path().to_owned())
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn gapless_replay_gain_switches_atomically_at_boundary_with_zero_allocations() {
    let first = wav(8000, 1, &[8192; 44]);
    let second = wav(8000, 1, &[8192; 8]);
    let (mut decoder, mut output, events) = pipeline(100);
    decoder.command(AudioCommand::SetVolume(0.5));
    decoder.command(AudioCommand::SetReplayGain(1.0));
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 2.0,
    });
    decoder.pump();
    // Warm past the 40-frame (5 ms at 8 kHz) fade-in.
    output.render(&mut [0.0_f32; 80], 2);

    // Render 10 frames across the boundary (4 frames of track 1 + 6 of track 2).
    let mut across = [0.0_f32; 20];
    let info = allocation_counter::measure(|| {
        output.render(&mut across, 2);
    });
    assert_eq!(info.count_total, 0);
    // Track 1: 0.25 * 0.5 * 1.0 = 0.125; Track 2: 0.25 * 0.5 * 2.0 = 0.25.
    assert_eq!(&across[..8], &[0.125; 8]);
    assert_eq!(&across[8..], &[0.25; 12]);

    decoder.pump();
    let snapshot = decoder.status.snapshot();
    assert_eq!(snapshot.track.as_deref(), Some(second.path()));
    assert_eq!(snapshot.volume, 0.5);
    assert!((output.clock.gain() - 1.0).abs() < 1e-6);
    assert!(
        events
            .try_iter()
            .any(|e| matches!(e, AudioEvent::TrackChanged(path) if path == second.path()))
    );
}

#[test]
fn preload_gain_updates_when_buffered_and_survives_volume_seek_and_invalid_gain() {
    let first = wav(8000, 1, &[8192; 44]);
    let second = wav(8000, 1, &[8192; 4]);
    let (mut decoder, mut output, events) = pipeline(100);
    decoder.command(AudioCommand::SetVolume(0.5));
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 1.5,
    });
    decoder.pump();

    // Invalid preload gain emits an error without altering active or preloaded gain.
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 12.0,
    });
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: f32::NAN,
    });
    assert_eq!(
        events
            .try_iter()
            .filter(|e| matches!(e, AudioEvent::Error(AudioError::InvalidReplayGain(_))))
            .count(),
        2
    );

    // Updating replay_gain for the already-buffered successor and volume must
    // update the scheduled transition gain without reopening or fading.
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 2.0,
    });
    decoder.command(AudioCommand::SetVolume(0.4));
    output.render(&mut [0.0_f32; 80], 2);
    let mut buffered = [0.0_f32; 16];
    output.render(&mut buffered, 2);
    for &sample in &buffered[..8] {
        assert!((sample - 0.1).abs() < 1e-6, "sample={sample}");
    }
    for &sample in &buffered[8..] {
        assert!((sample - 0.2).abs() < 1e-6, "sample={sample}");
    }

    // Re-reaching the boundary after Seek preserves the updated next_replay_gain.
    let first2 = wav(8000, 1, &[8192; 44]);
    let second2 = wav(8000, 1, &[8192; 6]);
    let (mut dec2, mut out2, _) = pipeline(100);
    dec2.command(AudioCommand::SetVolume(0.5));
    dec2.command(AudioCommand::Play(first2.path().to_owned()));
    dec2.command(AudioCommand::PreloadNext {
        path: second2.path().to_owned(),
        replay_gain: 1.5,
    });
    dec2.pump();
    dec2.command(AudioCommand::PreloadNext {
        path: second2.path().to_owned(),
        replay_gain: 2.0,
    });
    dec2.command(AudioCommand::SetVolume(0.4));
    dec2.command(AudioCommand::Seek(Duration::ZERO));
    dec2.pump();
    out2.render(&mut [0.0_f32; 80], 2);
    let mut across = [0.0_f32; 16];
    out2.render(&mut across, 2);
    for &sample in &across[..8] {
        assert!((sample - 0.1).abs() < 1e-6, "sample={sample}");
    }
    for &sample in &across[8..] {
        assert!((sample - 0.2).abs() < 1e-6, "sample={sample}");
    }
    dec2.pump();
    assert_eq!(
        dec2.status.snapshot().track.as_deref(),
        Some(second2.path())
    );
    assert!((out2.clock.gain() - 0.8).abs() < 1e-6);
}

#[test]
fn replacing_buffered_preload_switches_to_new_successor_gaplessly() {
    let first = wav(8000, 1, &[8192; 100]);
    let second = wav(8000, 1, &[-8192; 12]);
    let third = wav(8000, 1, &[8192; 8]);
    let (mut decoder, mut output, events) = pipeline(150);
    decoder.command(AudioCommand::SetVolume(0.5));
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 1.0,
    });
    decoder.pump();
    // Settle the 40-frame (5 ms at 8 kHz) initial fade-in.
    output.render(&mut [0.0_f32; 40 * 2], 2);

    decoder.command(AudioCommand::PreloadNext {
        path: third.path().to_owned(),
        replay_gain: 2.0,
    });
    decoder.pump();

    let mut rest = vec![0.0_f32; 64 * 2];
    output.render(&mut rest, 2);
    for &sample in &rest[..60 * 2] {
        assert!((sample - 0.125).abs() < 1e-6, "sample={sample}");
    }
    for &sample in &rest[60 * 2..] {
        assert!((sample - 0.25).abs() < 1e-6, "sample={sample}");
    }

    decoder.pump();
    assert_eq!(
        decoder.status.snapshot().track.as_deref(),
        Some(third.path())
    );
    let mut tail = [0.0_f32; 4 * 2];
    output.render(&mut tail, 2);
    for &sample in &tail {
        assert!((sample - 0.25).abs() < 1e-6, "sample={sample}");
    }
    decoder.pump();
    let changed: Vec<_> = events
        .try_iter()
        .filter_map(|e| match e {
            AudioEvent::TrackChanged(path) => Some(path),
            _ => None,
        })
        .collect();
    assert_eq!(changed, [third.path().to_owned()]);
}

#[test]
fn replacing_buffered_preload_with_missing_track_discards_old_successor() {
    let first = wav(8000, 1, &[8192; 100]);
    let second = wav(8000, 1, &[-8192; 12]);
    let missing = first.path().with_extension("missing.mp3");
    let (mut decoder, mut output, events) = pipeline(150);
    decoder.command(AudioCommand::Play(first.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext {
        path: second.path().to_owned(),
        replay_gain: 1.0,
    });
    decoder.pump();
    output.render(&mut [0.0_f32; 40 * 2], 2);

    decoder.command(AudioCommand::PreloadNext {
        path: missing.clone(),
        replay_gain: 1.0,
    });
    decoder.pump();

    let mut rest = vec![0.0_f32; 70 * 2];
    output.render(&mut rest, 2);
    assert_eq!(&rest[..60 * 2], &[0.25; 60 * 2]);
    assert_eq!(&rest[60 * 2..], &[0.0; 10 * 2]);

    decoder.pump();
    let seen: Vec<_> = events
        .try_iter()
        .filter(|e| !matches!(e, AudioEvent::Snapshot(_)))
        .collect();
    assert!(
        seen.iter().any(
            |e| matches!(e, AudioEvent::Error(AudioError::Open { path, .. }) if path == &missing)
        ),
        "{seen:?}"
    );
    assert!(
        seen.iter().any(|e| matches!(e, AudioEvent::EndOfTrack)),
        "{seen:?}"
    );
    assert!(
        seen.iter()
            .all(|e| !matches!(e, AudioEvent::TrackChanged(_))),
        "{seen:?}"
    );
}

fn copy_m4a_to_dir(dir: &std::path::Path, name: &str, frames: usize) -> std::path::PathBuf {
    let chunk = vec![8192_i16; frames];
    let temp = m4a_alac(8000, &[&chunk]);
    let dest = dir.join(name);
    std::fs::copy(temp.path(), &dest).unwrap();
    dest
}

#[test]
fn rebuild_with_deleted_current_resets_state_and_publishes_new_rate() {
    let dir = tempfile::tempdir().unwrap();
    let current = copy_m4a_to_dir(dir.path(), "current.m4a", 400);
    let next = wav(8000, 1, &[-8192_i16; 100]);
    let (mut decoder, mut output, events) = pipeline(1000);
    decoder.command(AudioCommand::Play(current.clone()));
    decoder.command(AudioCommand::PreloadNext {
        path: next.path().to_owned(),
        replay_gain: 1.5,
    });
    decoder.pump(); // hits EOF on current and queues next
    // Consume fewer frames than duration so rebuild seeks before EOF and reopens ISO-MP4.
    output.render(&mut [0.0_f32; 80 * 2], 2);
    std::fs::remove_file(&current).unwrap();

    let mut rebuilt = decoder.rebuild(16_000, 4000).unwrap();
    assert_eq!(decoder.status.sample_rate(), 16_000);
    let snap = decoder.status.snapshot();
    assert_eq!(snap.state, PlaybackState::Stopped);
    assert_eq!(snap.track, None);
    assert_eq!(snap.position, Duration::ZERO);
    let seen: Vec<_> = events.try_iter().collect();
    assert!(
        seen.iter().any(
            |e| matches!(e, AudioEvent::Error(AudioError::Open { path, .. }) if path == &current)
        ),
        "{seen:?}"
    );
    let mut silence = [1.0_f32; 8];
    rebuilt.render(&mut silence, 2);
    assert_eq!(silence, [0.0; 8]);
}

#[test]
fn rebuild_with_deleted_next_clears_preload_and_keeps_current_playing() {
    let dir = tempfile::tempdir().unwrap();
    let current = wav(8000, 1, &[8192_i16; 400]);
    let next = copy_m4a_to_dir(dir.path(), "next.m4a", 120);
    let (mut decoder, mut output, events) = pipeline(1000);
    decoder.command(AudioCommand::Play(current.path().to_owned()));
    decoder.command(AudioCommand::PreloadNext {
        path: next.clone(),
        replay_gain: 1.5,
    });
    decoder.pump(); // fills current and EOFs next
    output.render(&mut [0.0_f32; 80 * 2], 2);
    std::fs::remove_file(&next).unwrap();

    let mut rebuilt = decoder.rebuild(16_000, 4000).unwrap();
    assert_eq!(decoder.status.sample_rate(), 16_000);
    let snap = decoder.status.snapshot();
    assert_eq!(snap.state, PlaybackState::Playing);
    assert_eq!(snap.track.as_deref(), Some(current.path()));
    let seen: Vec<_> = events.try_iter().collect();
    assert!(
        seen.iter().any(
            |e| matches!(e, AudioEvent::Error(AudioError::Open { path, .. }) if path == &next)
        ),
        "{seen:?}"
    );

    // Current track finishes cleanly without playing or changing to the deleted next track.
    let mut tail = vec![0.0_f32; 1024 * 2];
    let mut saw_eof = false;
    for _ in 0..8 {
        decoder.pump();
        rebuilt.render(&mut tail, 2);
        for event in events.try_iter() {
            assert!(
                !matches!(event, AudioEvent::TrackChanged(_)),
                "unexpected TrackChanged: {event:?}"
            );
            if matches!(event, AudioEvent::EndOfTrack) {
                saw_eof = true;
            }
        }
        if saw_eof {
            break;
        }
    }
    assert!(saw_eof);
}
