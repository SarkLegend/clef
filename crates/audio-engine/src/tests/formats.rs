use std::{io::Write, time::Duration};

use super::fixtures::{flac, m4a_aac, m4a_alac, mp3, ogg_vorbis, wav};
use crate::{AudioError, decode::Track};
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
