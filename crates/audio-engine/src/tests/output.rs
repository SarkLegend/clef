use std::time::Duration;

use player_core::PlaybackState;

use super::{fixtures::wav, pipeline, wait_for_event, warm_output};
use crate::{AudioCommand, AudioEngine, AudioError, AudioEvent, output::Writer};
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
fn output_render_overwrites_playing_frames_and_zeroes_only_unfilled_tail() {
    let (mut writer, mut output) = Writer::new(8, 48_000);
    warm_output(&mut writer, &mut output, 48_000);
    writer.push_slice(&[[0.5, -0.5], [0.25, -0.25]]);

    // Pre-fill with sentinel values across stereo + odd tail sample.
    let mut stereo = [99.0_f32; 7];
    output.render(&mut stereo, 2);
    assert_eq!(stereo, [0.5, -0.5, 0.25, -0.25, 0.0, 0.0, 0.0]);

    // Pre-fill 4-channel surround buffer with sentinels.
    writer.push_slice(&[[0.75, -0.25]]);
    let mut surround = [99.0_f32; 8];
    output.render(&mut surround, 4);
    assert_eq!(surround, [0.75, -0.25, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);

    // Mono with underrun tail.
    writer.push_slice(&[[0.5, -0.5]]);
    let mut mono = [99.0_f32; 3];
    output.render(&mut mono, 1);
    assert_eq!(mono, [0.0, 0.0, 0.0]);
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

#[test]
fn replay_gain_scales_output_and_preserves_snapshot_volume_and_zero_allocations() {
    let (mut decoder, mut output, events) = pipeline(16);
    decoder.command(AudioCommand::SetVolume(0.5));
    decoder.command(AudioCommand::SetReplayGain(0.5));
    assert_eq!(decoder.status.snapshot().volume, 0.5);
    assert!((output.clock.gain() - 0.25).abs() < 1e-6);

    // Invalid ReplayGain emits error without changing active gain.
    decoder.command(AudioCommand::SetReplayGain(12.0));
    assert!(
        events
            .try_iter()
            .any(|e| matches!(e, AudioEvent::Error(AudioError::InvalidReplayGain(_))))
    );
    assert!((output.clock.gain() - 0.25).abs() < 1e-6);

    // Positive ReplayGain clamps integer output cleanly without overflow.
    decoder.command(AudioCommand::SetVolume(1.0));
    decoder.command(AudioCommand::SetReplayGain(2.0));
    assert_eq!(decoder.status.snapshot().volume, 1.0);
    assert!((output.clock.gain() - 2.0).abs() < 1e-6);
    warm_output(&mut decoder.writer, &mut output, 48_000);
    decoder.writer.push([0.8, -0.8]);
    let mut pcm16 = [0_i16; 2];
    output.render(&mut pcm16, 2);
    assert_eq!(pcm16, [i16::MAX, i16::MIN]);

    // Rebuild preserves combined volume * replay_gain.
    let mut rebuilt = decoder.rebuild(44_100, 16).unwrap();
    assert!((rebuilt.clock.gain() - 2.0).abs() < 1e-6);
    assert_eq!(decoder.status.snapshot().volume, 1.0);
    let mut buf = [0.0_f32; 4];
    let info = allocation_counter::measure(|| {
        rebuilt.render(&mut buf, 2);
    });
    assert_eq!(info.count_total, 0);
}
