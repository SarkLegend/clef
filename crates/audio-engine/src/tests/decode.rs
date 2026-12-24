use std::{io::Write, time::Duration};

use super::fixtures::{mp3, wav};
use crate::{AudioError, decode::Track};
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
    let mut frames = Vec::new();
    while let Some(frame) = track.next_frame()? {
        frames.push(frame);
    }
    assert_eq!(frames.len(), 8);
    // Exact integer-aligned frames match source samples with sinc fc = 1.0.
    for (idx, expected) in [(0, 0.0_f32), (2, 0.5), (4, 0.0), (6, -0.5)] {
        assert!(
            (frames[idx][0] - expected).abs() < 1e-5,
            "idx={idx} got={}",
            frames[idx][0]
        );
        assert_eq!(frames[idx][0], frames[idx][1]);
    }
    assert!((frames[1][0] - 0.25).abs() < 0.08, "mid={}", frames[1][0]);
    assert!(frames[7][0] < -0.3, "last={}", frames[7][0]);
    assert!(frames.iter().all(|f| f[0].is_finite() && f[0] == f[1]));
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
        let tol = if (16..4394).contains(&index) {
            2e-4
        } else {
            2e-3
        };
        assert!(
            (left - expected).abs() < tol,
            "index={index} left={left} expected={expected}"
        );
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

#[test]
fn batch_fill_frames_matches_single_frame_on_native_and_resampled_paths() -> Result<(), AudioError>
{
    let samples: Vec<i16> = (0..2500).flat_map(|i| [i, -i]).collect();
    let file = wav(8000, 2, &samples);

    for out_rate in [8000_u32, 16_000_u32, 11_025_u32] {
        let mut single = Track::open(file.path().to_owned(), out_rate)?;
        let mut batched = Track::open(file.path().to_owned(), out_rate)?;

        let mut expected = Vec::new();
        while let Some(frame) = single.next_frame()? {
            expected.push(frame);
        }

        let mut actual = Vec::new();
        let mut scratch = [[0.0_f32; 2]; 257];
        loop {
            let n = batched.fill_frames(&mut scratch)?;
            if n == 0 {
                break;
            }
            actual.extend_from_slice(&scratch[..n]);
        }
        assert_eq!(actual, expected, "out_rate={out_rate}");
    }

    // Switching output rate mid-stream between resampled and 1:1 preserves framing.
    let mut track = Track::open(file.path().to_owned(), 16_000)?;
    let mut buf = [[0.0_f32; 2]; 4];
    assert_eq!(track.fill_frames(&mut buf)?, 4);
    assert_eq!(buf[0], [0.0, 0.0]);
    track.set_output_rate(8_000);
    assert_eq!(track.fill_frames(&mut buf)?, 4);
    assert!(buf.iter().all(|f| f[0].is_finite() && f[1].is_finite()));
    Ok(())
}

#[test]
fn sinc_resampler_preserves_sine_phase_continuity_across_packets() -> Result<(), AudioError> {
    for (in_rate, out_rate) in [(48_000_u32, 44_100_u32), (44_100_u32, 48_000_u32)] {
        let in_frames = (in_rate / 2) as usize; // 0.5 s spans many packets.
        let expected_out =
            (in_frames as u64 * u64::from(out_rate)).div_ceil(u64::from(in_rate)) as usize;
        let samples: Vec<i16> = (0..in_frames)
            .flat_map(|n| {
                #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
                let s = (0.5
                    * (std::f64::consts::TAU * 1000.0 * n as f64 / f64::from(in_rate)).sin()
                    * 32767.0) as i16;
                [s, -s]
            })
            .collect();
        let file = wav(in_rate, 2, &samples);
        let mut track = Track::open(file.path().to_owned(), out_rate)?;
        let mut out = Vec::new();
        let mut chunk = [[0.0_f32; 2]; 313];
        loop {
            let n = track.fill_frames(&mut chunk)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..n]);
        }
        assert_eq!(out.len(), expected_out, "{in_rate}->{out_rate}");
        let mut max_err = 0.0_f64;
        for (i, &[l, r]) in out.iter().enumerate().take(out.len() - 24).skip(24) {
            #[allow(clippy::cast_precision_loss)]
            let expected =
                0.5 * (std::f64::consts::TAU * 1000.0 * i as f64 / f64::from(out_rate)).sin();
            max_err = max_err.max((f64::from(l) - expected).abs());
            assert!((l + r).abs() < 1e-5);
        }
        assert!(max_err < 2e-3, "{in_rate}->{out_rate} max_err={max_err}");
    }
    Ok(())
}

#[test]
fn sinc_resampler_attenuates_aliasing_above_nyquist() -> Result<(), AudioError> {
    let in_rate = 96_000_u32;
    let out_rate = 48_000_u32;
    let in_frames = 9600_usize;
    let samples: Vec<i16> = (0..in_frames)
        .map(|n| {
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            let s = (0.5
                * (std::f64::consts::TAU * 36_000.0 * n as f64 / f64::from(in_rate)).sin()
                * 32767.0) as i16;
            s
        })
        .collect();
    let file = wav(in_rate, 1, &samples);
    let mut track = Track::open(file.path().to_owned(), out_rate)?;
    let mut out = Vec::new();
    let mut chunk = [[0.0_f32; 2]; 512];
    loop {
        let n = track.fill_frames(&mut chunk)?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..n]);
    }
    let interior = &out[64..out.len() - 64];
    let peak = interior.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
    let attenuation_db = 20.0 * (f64::from(peak) / 0.5).log10();
    assert!(attenuation_db < -40.0, "attenuation_db={attenuation_db}");
    Ok(())
}
