use std::{
    fs,
    num::NonZeroUsize,
    time::{Duration, SystemTime},
};

use lofty::{
    config::WriteOptions,
    picture::{MimeType, Picture, PictureType},
    prelude::{Accessor, TagExt},
    tag::{Tag, TagType},
};
use tempfile::tempdir;

use super::*;

fn replace_at(path: &Path, rate: u32, modified: SystemTime) {
    write_wav(path, rate);
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

#[test]
fn a_hit_updates_recency_and_only_the_least_recent_track_is_evicted() {
    let dir = tempdir().unwrap();
    let [a, b, c] = ["a.wav", "b.wav", "c.wav"].map(|name| dir.path().join(name));
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    replace_at(&a, 8000, time);
    replace_at(&b, 16000, time);
    replace_at(&c, 44100, time);
    let mut cache = MetadataCache::new(NonZeroUsize::new(2).unwrap());
    assert_eq!(cache.get(&a).unwrap().metadata.sample_rate_hz, Some(8000));
    assert_eq!(cache.get(&b).unwrap().metadata.sample_rate_hz, Some(16000));
    // Same keys, different contents. Only evicted entries should be parsed again.
    replace_at(&a, 48000, time);
    replace_at(&b, 48000, time);
    assert_eq!(cache.get(&a).unwrap().metadata.sample_rate_hz, Some(8000));
    cache.get(&c).unwrap();
    assert_eq!(cache.get(&a).unwrap().metadata.sample_rate_hz, Some(8000));
    assert_eq!(cache.get(&b).unwrap().metadata.sample_rate_hz, Some(48000));
}

#[test]
fn changed_mtime_reloads_the_same_path() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("updated.wav");
    let mut cache = MetadataCache::new(NonZeroUsize::MIN);
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    replace_at(&path, 8000, time);
    assert_eq!(
        cache.get(&path).unwrap().metadata.sample_rate_hz,
        Some(8000)
    );
    replace_at(&path, 16000, time + Duration::from_secs(2));
    assert_eq!(
        cache.get(&path).unwrap().metadata.sample_rate_hz,
        Some(16000)
    );
}

#[test]
fn failed_loads_can_be_retried_without_evicting_valid_entries() {
    let dir = tempdir().unwrap();
    let good = dir.path().join("good.wav");
    let bad = dir.path().join("bad.wav");
    let mut cache = MetadataCache::new(NonZeroUsize::MIN);
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    replace_at(&good, 8000, time);
    cache.get(&good).unwrap();
    replace_at(&good, 16000, time);
    assert!(matches!(cache.get(&bad), Err(CoreError::Io {path, ..}) if path == bad));
    fs::write(&bad, b"not audio").unwrap();
    assert!(matches!(cache.get(&bad), Err(CoreError::UnsupportedFormat(path)) if path == bad));
    let modified = fs::metadata(&bad).unwrap().modified().unwrap();
    assert_eq!(
        cache.get(&good).unwrap().metadata.sample_rate_hz,
        Some(8000)
    );
    replace_at(&bad, 16000, modified);
    assert_eq!(
        cache.get(&bad).unwrap().metadata.sample_rate_hz,
        Some(16000)
    );
}

/// One second of silence, mono 16-bit PCM.
fn write_wav(path: &Path, rate: u32) {
    let len = rate * 2;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend(len.to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(len.to_le_bytes());
    wav.resize(wav.len() + len as usize, 0);
    fs::write(path, wav).unwrap();
}

#[test]
fn reads_properties_from_the_file_even_when_the_extension_is_wrong() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("silence.mp3");
    write_wav(&path, 8000);
    let entry = read_track(&path).unwrap();
    assert_eq!(entry.metadata.path, path);
    assert_eq!(entry.metadata.codec.as_deref(), Some("PCM"));
    assert_eq!(entry.metadata.sample_rate_hz, Some(8000));
    assert_eq!(entry.metadata.duration, Some(Duration::from_secs(1)));
    assert_eq!(entry.metadata.title, None);
    assert_eq!(entry.cover_art, None);
}

#[test]
fn reads_tags_and_prefers_the_front_cover() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("tagged.wav");
    write_wav(&path, 44100);
    let mut tag = Tag::new(TagType::Id3v2);
    tag.set_title("Quiet".into());
    tag.set_artist("The Rest".into());
    tag.set_album("Silence".into());
    tag.set_track(7);
    for (kind, bytes) in [
        (PictureType::CoverBack, b"back"),
        (PictureType::CoverFront, b"face"),
    ] {
        tag.push_picture(
            Picture::unchecked(bytes.to_vec())
                .mime_type(MimeType::Png)
                .pic_type(kind)
                .build(),
        );
    }
    tag.save_to_path(&path, WriteOptions::default()).unwrap();

    let entry = read_track(&path).unwrap();
    assert_eq!(entry.metadata.title.as_deref(), Some("Quiet"));
    assert_eq!(entry.metadata.artist.as_deref(), Some("The Rest"));
    assert_eq!(entry.metadata.album.as_deref(), Some("Silence"));
    assert_eq!(entry.metadata.track_number, Some(7));
    assert_eq!(entry.cover_art.as_deref(), Some(&b"face"[..]));
}

#[test]
fn oversized_art_is_not_cached_but_text_tags_survive() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("large.wav");
    write_wav(&path, 8000);
    let mut tag = Tag::new(TagType::Id3v2);
    tag.set_title("Still readable".into());
    tag.push_picture(
        Picture::unchecked(vec![42; 4 * 1024 * 1024 + 1])
            .mime_type(MimeType::Png)
            .pic_type(PictureType::CoverFront)
            .build(),
    );
    tag.save_to_path(&path, WriteOptions::default()).unwrap();
    let mut cache = MetadataCache::new(NonZeroUsize::MIN);
    let entry = cache.get(&path).unwrap();
    assert_eq!(entry.metadata.title.as_deref(), Some("Still readable"));
    assert_eq!(TrackMetadata::read(&path).unwrap(), entry.metadata);
    assert!(entry.cover_art.is_none());
}

#[test]
fn deleted_cached_track_and_corrupt_tags_do_not_prevent_recovery() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("changed.mp3");
    let mut cache = MetadataCache::new(NonZeroUsize::MIN);
    let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    replace_at(&path, 8000, modified);
    cache.get(&path).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(matches!(cache.get(&path), Err(CoreError::Io { .. })));
    // ID3v2.4 declares a tag larger than the remainder of this file.
    fs::write(&path, b"ID3\x04\0\0\0\0\x01\0TIT2").unwrap();
    assert!(cache.get(&path).is_err());
    replace_at(&path, 16000, modified + Duration::from_secs(2));
    assert_eq!(
        cache.get(&path).unwrap().metadata.sample_rate_hz,
        Some(16000)
    );
}

#[test]
fn combines_fields_from_id3_and_riff_info() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("split.wav");
    write_wav(&path, 8000);
    let mut info = Tag::new(TagType::RiffInfo);
    info.set_album("Live".into());
    info.set_title("Old".into());
    info.save_to_path(&path, WriteOptions::default()).unwrap();
    let mut id3 = Tag::new(TagType::Id3v2);
    id3.set_title("New".into());
    id3.save_to_path(&path, WriteOptions::default()).unwrap();

    let entry = read_track(&path).unwrap();
    assert_eq!(entry.metadata.title.as_deref(), Some("New"));
    assert_eq!(entry.metadata.album.as_deref(), Some("Live"));
}

#[test]
fn identifies_flac_from_its_stream_info() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("stream.flac");
    let mut bytes = b"fLaC\x80\0\0\x22".to_vec();
    bytes.extend([0x10, 0, 0x10, 0, 0, 0, 0, 0, 0, 0]);
    // Sample rate, mono, 16 bits per sample, and one second of samples.
    let rate = 44_100_u64;
    bytes.extend(((rate << 44) | (15 << 36) | rate).to_be_bytes());
    bytes.extend([0; 16]);
    fs::write(&path, bytes).unwrap();
    let entry = read_track(&path).unwrap();
    assert_eq!(entry.metadata.codec.as_deref(), Some("FLAC"));
    assert_eq!(entry.metadata.sample_rate_hz, Some(44100));
}

#[test]
fn rejects_broken_audio_and_reports_its_path() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("broken.wav");
    fs::write(&path, b"RIFF\x30\0\0\0WAVEfmt ").unwrap();
    assert!(
        matches!(read_track(&path), Err(CoreError::Metadata {path: failed, ..}) if failed == path)
    );
}

#[test]
fn parses_replay_gain_tags_and_ignores_invalid_values() {
    use crate::{ReplayGain, ReplayGainMode};
    use lofty::tag::{ItemKey, ItemValue, TagItem};

    let dir = tempdir().unwrap();
    let path = dir.path().join("rg.wav");
    write_wav(&path, 44100);
    let mut tag = Tag::new(TagType::Id3v2);
    tag.insert(TagItem::new(
        ItemKey::ReplayGainTrackGain,
        ItemValue::Text(" -6.50 dB ".into()),
    ));
    tag.insert(TagItem::new(
        ItemKey::ReplayGainTrackPeak,
        ItemValue::Text("0.985".into()),
    ));
    tag.insert(TagItem::new(
        ItemKey::ReplayGainAlbumGain,
        ItemValue::Text("+3.0 db".into()),
    ));
    tag.insert(TagItem::new(
        ItemKey::ReplayGainAlbumPeak,
        ItemValue::Text("0.80".into()),
    ));
    tag.save_to_path(&path, WriteOptions::default()).unwrap();

    let entry = read_track(&path).unwrap();
    assert_eq!(
        entry.metadata.replay_gain,
        ReplayGain {
            track_gain_db: Some(-6.5),
            track_peak: Some(0.985),
            album_gain_db: Some(3.0),
            album_peak: Some(0.8),
        }
    );
    assert_eq!(
        TrackMetadata::read(&path).unwrap().replay_gain,
        entry.metadata.replay_gain
    );

    // Off is unity; Track uses track gain; Album clamps by peak (1.0 / 0.8 = 1.25 < 10^(3/20)).
    assert_eq!(
        entry.metadata.replay_gain.linear_gain(ReplayGainMode::Off),
        1.0
    );
    let expected_track = 10_f32.powf(-6.5 / 20.0);
    assert!(
        (entry
            .metadata
            .replay_gain
            .linear_gain(ReplayGainMode::Track)
            - expected_track)
            .abs()
            < 1e-5
    );
    assert!(
        (entry
            .metadata
            .replay_gain
            .linear_gain(ReplayGainMode::Album)
            - 1.25)
            .abs()
            < 1e-5
    );

    // Fallback when one mode's tag is missing.
    let album_only = ReplayGain {
        album_gain_db: Some(-6.0),
        album_peak: Some(1.0),
        ..ReplayGain::default()
    };
    let expected_album = 10_f32.powf(-6.0 / 20.0);
    assert!((album_only.linear_gain(ReplayGainMode::Track) - expected_album).abs() < 1e-5);

    // Malformed / out-of-range values are ignored.
    assert_eq!(parse_gain_db("abc"), None);
    assert_eq!(parse_gain_db("99 dB"), None);
    assert_eq!(parse_gain_db("NaN dB"), None);
    assert_eq!(parse_peak("0.0"), None);
    assert_eq!(parse_peak("-1.0"), None);
    assert_eq!(parse_peak("15.0"), None);
}
