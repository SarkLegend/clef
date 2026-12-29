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

#[test]
fn embedded_cover_takes_priority_over_sidecar_image() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("track.wav");
    write_wav(&path, 8000);
    let mut tag = Tag::new(TagType::Id3v2);
    tag.push_picture(
        Picture::unchecked(b"embedded-bytes".to_vec())
            .mime_type(MimeType::Png)
            .pic_type(PictureType::CoverFront)
            .build(),
    );
    tag.save_to_path(&path, WriteOptions::default()).unwrap();
    fs::write(dir.path().join("cover.jpg"), b"sidecar-bytes").unwrap();

    let entry = read_track(&path).unwrap();
    assert_eq!(entry.cover_art.as_deref(), Some(&b"embedded-bytes"[..]));
}

#[test]
fn sidecar_cover_fallback_loads_case_insensitive_candidates_in_priority_order() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("track.wav");
    write_wav(&path, 8000);

    fs::write(dir.path().join("Album.WEBP"), b"album-webp").unwrap();
    assert_eq!(
        read_track(&path).unwrap().cover_art.as_deref(),
        Some(&b"album-webp"[..])
    );

    fs::write(dir.path().join("FRONT.PNG"), b"front-png").unwrap();
    assert_eq!(
        read_track(&path).unwrap().cover_art.as_deref(),
        Some(&b"front-png"[..])
    );

    fs::write(dir.path().join("Folder.JPEG"), b"folder-jpeg").unwrap();
    assert_eq!(
        read_track(&path).unwrap().cover_art.as_deref(),
        Some(&b"folder-jpeg"[..])
    );

    fs::write(dir.path().join("CoVeR.JpG"), b"cover-jpg").unwrap();
    assert_eq!(
        read_track(&path).unwrap().cover_art.as_deref(),
        Some(&b"cover-jpg"[..])
    );

    // TrackMetadata::read must not touch cover art.
    assert!(TrackMetadata::read(&path).unwrap().path == path);
}

#[test]
fn oversized_embedded_falls_back_to_valid_sidecar_and_oversized_sidecar_is_rejected() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("big.wav");
    write_wav(&path, 8000);
    let mut tag = Tag::new(TagType::Id3v2);
    tag.push_picture(
        Picture::unchecked(vec![7; MAX_COVER_BYTES + 1])
            .mime_type(MimeType::Png)
            .pic_type(PictureType::CoverFront)
            .build(),
    );
    tag.save_to_path(&path, WriteOptions::default()).unwrap();

    fs::write(dir.path().join("folder.png"), b"valid-folder").unwrap();
    assert_eq!(
        read_track(&path).unwrap().cover_art.as_deref(),
        Some(&b"valid-folder"[..])
    );

    // Clean directory: oversized sidecar alone returns None.
    let dir2 = tempdir().unwrap();
    let path2 = dir2.path().join("only_big.wav");
    write_wav(&path2, 8000);
    let big_cover = dir2.path().join("cover.jpg");
    File::create(&big_cover)
        .unwrap()
        .set_len((MAX_COVER_BYTES + 1) as u64)
        .unwrap();
    assert_eq!(read_track(&path2).unwrap().cover_art, None);

    // Valid lower-priority sidecar is used when higher-priority one is oversized.
    fs::write(dir2.path().join("front.png"), b"valid-front").unwrap();
    assert_eq!(
        read_track(&path2).unwrap().cover_art.as_deref(),
        Some(&b"valid-front"[..])
    );

    // Empty file and directory matching sidecar names are ignored.
    let dir3 = tempdir().unwrap();
    let path3 = dir3.path().join("empty_dir.wav");
    write_wav(&path3, 8000);
    fs::create_dir(dir3.path().join("cover.jpg")).unwrap();
    fs::write(dir3.path().join("folder.png"), []).unwrap();
    assert_eq!(read_track(&path3).unwrap().cover_art, None);
}

#[test]
fn missing_sidecar_and_unrelated_images_return_none() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("plain.wav");
    write_wav(&path, 8000);
    fs::write(dir.path().join("notes.jpg"), b"x").unwrap();
    fs::write(dir.path().join("back.png"), b"y").unwrap();
    fs::write(dir.path().join("cover.txt"), b"z").unwrap();

    assert_eq!(read_track(&path).unwrap().cover_art, None);
}

#[test]
fn metadata_cache_reloads_when_sidecar_changes_with_same_track_mtime() {
    let dir = tempdir().unwrap();
    let track = dir.path().join("track.wav");
    let cover = dir.path().join("cover.jpg");
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    replace_at(&track, 8000, time);
    fs::write(&cover, b"sidecar-v1").unwrap();
    File::options()
        .write(true)
        .open(&cover)
        .unwrap()
        .set_modified(time)
        .unwrap();

    let mut cache = MetadataCache::new(NonZeroUsize::new(4).unwrap());
    assert_eq!(
        cache.get(&track).unwrap().cover_art.as_deref(),
        Some(&b"sidecar-v1"[..])
    );

    fs::write(&cover, b"sidecar-v2-longer").unwrap();
    File::options()
        .write(true)
        .open(&cover)
        .unwrap()
        .set_modified(time + Duration::from_secs(2))
        .unwrap();
    assert_eq!(
        cache.get(&track).unwrap().cover_art.as_deref(),
        Some(&b"sidecar-v2-longer"[..])
    );
}

#[test]
fn cover_key_reports_embedded_sidecar_and_missing_and_resolve_skips_cached_sidecar() {
    let dir = tempdir().unwrap();
    let embedded = dir.path().join("embedded.wav");
    write_wav(&embedded, 8000);
    let mut tag = Tag::new(TagType::Id3v2);
    tag.push_picture(
        Picture::unchecked(b"emb".to_vec())
            .mime_type(MimeType::Png)
            .pic_type(PictureType::CoverFront)
            .build(),
    );
    tag.save_to_path(&embedded, WriteOptions::default())
        .unwrap();

    let plain = dir.path().join("plain.wav");
    write_wav(&plain, 8000);
    assert_eq!(read_track(&plain).unwrap().cover_key, None);

    let cover = dir.path().join("cover.jpg");
    fs::write(&cover, b"sidecar-bytes").unwrap();
    let expected_stamp = FileStamp::from_path(&cover).unwrap();

    assert_eq!(
        read_track(&embedded).unwrap().cover_key,
        Some(CoverKey::Embedded)
    );
    let sidecar_track = read_track(&plain).unwrap();
    assert_eq!(
        sidecar_track.cover_key,
        Some(CoverKey::Sidecar {
            path: cover.clone(),
            stamp: expected_stamp,
        })
    );

    let mut cache = MetadataCache::new(NonZeroUsize::MIN);
    let mut seen = None;
    let miss = cache
        .resolve_track(&plain, |path, stamp| {
            seen = Some((path.to_owned(), stamp));
            false
        })
        .unwrap();
    assert_eq!(seen, Some((cover.clone(), expected_stamp)));
    assert_eq!(miss.cover_art.as_deref(), Some(&b"sidecar-bytes"[..]));
    assert_eq!(
        miss.cover_key,
        Some(CoverKey::Sidecar {
            path: cover.clone(),
            stamp: expected_stamp,
        })
    );

    let hit = cache
        .resolve_track(&plain, |path, stamp| {
            path == cover && stamp == expected_stamp
        })
        .unwrap();
    assert_eq!(hit.cover_art, None);
    assert_eq!(
        hit.cover_key,
        Some(CoverKey::Sidecar {
            path: cover,
            stamp: expected_stamp,
        })
    );
}

#[test]
fn negative_sidecar_cache_avoids_redundant_dir_scans_across_tracks() {
    let dir = tempdir().unwrap();
    let t1 = dir.path().join("t1.wav");
    let t2 = dir.path().join("t2.wav");
    write_wav(&t1, 8000);
    write_wav(&t2, 8000);

    let mut cache = MetadataCache::new(NonZeroUsize::new(4).unwrap());
    let _ = take_sidecar_dir_scans();
    assert_eq!(
        cache.resolve_track(&t1, |_, _| false).unwrap().cover_key,
        None
    );
    assert_eq!(take_sidecar_dir_scans(), 1);
    assert_eq!(
        cache.resolve_track(&t2, |_, _| false).unwrap().cover_key,
        None
    );
    assert_eq!(take_sidecar_dir_scans(), 0);

    let mut get_cache = MetadataCache::new(NonZeroUsize::new(4).unwrap());
    let _ = take_sidecar_dir_scans();
    assert_eq!(get_cache.get(&t1).unwrap().cover_key, None);
    assert_eq!(take_sidecar_dir_scans(), 1);
    assert_eq!(get_cache.get(&t2).unwrap().cover_key, None);
    assert_eq!(take_sidecar_dir_scans(), 0);
}

#[test]
fn adding_sidecar_with_bumped_dir_mtime_invalidates_negative_cache() {
    let dir = tempdir().unwrap();
    let t1 = dir.path().join("t1.wav");
    let t2 = dir.path().join("t2.wav");
    write_wav(&t1, 8000);
    write_wav(&t2, 8000);

    let mut cache = MetadataCache::new(NonZeroUsize::new(4).unwrap());
    assert_eq!(
        cache.resolve_track(&t1, |_, _| false).unwrap().cover_key,
        None
    );
    // Backdate the cached directory mtime deterministically so adding the file
    // always simulates a bumped directory modification timestamp on Windows.
    cache.sidecar_dir.as_mut().unwrap().modified -= Duration::from_secs(2);
    let cover = dir.path().join("cover.jpg");
    fs::write(&cover, b"added-cover").unwrap();
    let expected_stamp = FileStamp::from_path(&cover).unwrap();

    let found = cache.resolve_track(&t2, |_, _| false).unwrap();
    assert_eq!(found.cover_art.as_deref(), Some(&b"added-cover"[..]));
    assert_eq!(
        found.cover_key,
        Some(CoverKey::Sidecar {
            path: cover.clone(),
            stamp: expected_stamp,
        })
    );

    let dir2 = tempdir().unwrap();
    let g1 = dir2.path().join("g1.wav");
    let g2 = dir2.path().join("g2.wav");
    write_wav(&g1, 8000);
    write_wav(&g2, 8000);
    let mut get_cache = MetadataCache::new(NonZeroUsize::new(4).unwrap());
    assert_eq!(get_cache.get(&g1).unwrap().cover_key, None);
    get_cache.sidecar_dir.as_mut().unwrap().modified -= Duration::from_secs(2);
    let cover2 = dir2.path().join("cover.jpg");
    fs::write(&cover2, b"added-get-cover").unwrap();
    let expected_stamp2 = FileStamp::from_path(&cover2).unwrap();
    let found2 = get_cache.get(&g2).unwrap();
    assert_eq!(found2.cover_art.as_deref(), Some(&b"added-get-cover"[..]));
    assert_eq!(
        found2.cover_key,
        Some(CoverKey::Sidecar {
            path: cover2,
            stamp: expected_stamp2,
        })
    );
}

#[test]
fn stale_or_deleted_cached_sidecar_falls_back_to_next_valid_candidate() {
    let dir = tempdir().unwrap();
    let t1 = dir.path().join("t1.wav");
    let t2 = dir.path().join("t2.wav");
    let t3 = dir.path().join("t3.wav");
    write_wav(&t1, 8000);
    write_wav(&t2, 8000);
    write_wav(&t3, 8000);

    let cover = dir.path().join("cover.jpg");
    let front = dir.path().join("front.png");
    let album = dir.path().join("album.webp");
    fs::write(&cover, b"first").unwrap();
    fs::write(&front, b"second").unwrap();
    fs::write(&album, b"third").unwrap();

    let mut cache = MetadataCache::new(NonZeroUsize::new(4).unwrap());
    assert_eq!(
        cache
            .resolve_track(&t1, |_, _| false)
            .unwrap()
            .cover_art
            .as_deref(),
        Some(&b"first"[..])
    );

    fs::remove_file(&cover).unwrap();
    assert_eq!(
        cache
            .resolve_track(&t2, |_, _| false)
            .unwrap()
            .cover_art
            .as_deref(),
        Some(&b"second"[..])
    );

    File::options()
        .write(true)
        .open(&front)
        .unwrap()
        .set_len((MAX_COVER_BYTES + 1) as u64)
        .unwrap();
    assert_eq!(
        cache
            .resolve_track(&t3, |_, _| false)
            .unwrap()
            .cover_art
            .as_deref(),
        Some(&b"third"[..])
    );
}

#[test]
fn empty_and_whitespace_tags_fall_back_to_secondary_tag_or_none() {
    use lofty::tag::{ItemKey, ItemValue, TagItem};

    let dir = tempdir().unwrap();
    let fallback = dir.path().join("fallback.wav");
    write_wav(&fallback, 8000);
    let mut info = Tag::new(TagType::RiffInfo);
    info.set_title("  Real Title  ".into());
    info.set_artist("Real Artist".into());
    info.set_album("  Real Album  ".into());
    info.save_to_path(&fallback, WriteOptions::default())
        .unwrap();

    let mut id3 = Tag::new(TagType::Id3v2);
    id3.insert(TagItem::new(
        ItemKey::TrackTitle,
        ItemValue::Text(String::new()),
    ));
    id3.set_artist(" \t ".into());
    id3.set_album("   ".into());
    id3.save_to_path(&fallback, WriteOptions::default())
        .unwrap();

    let entry = read_track(&fallback).unwrap();
    assert_eq!(entry.metadata.title.as_deref(), Some("Real Title"));
    assert_eq!(entry.metadata.artist.as_deref(), Some("Real Artist"));
    assert_eq!(entry.metadata.album.as_deref(), Some("Real Album"));
    assert_eq!(TrackMetadata::read(&fallback).unwrap(), entry.metadata);

    let blank_only = dir.path().join("blank_only.wav");
    write_wav(&blank_only, 8000);
    let mut blank = Tag::new(TagType::Id3v2);
    blank.set_title("   ".into());
    blank.set_artist("\t\n".into());
    blank.set_album(" ".into());
    blank
        .save_to_path(&blank_only, WriteOptions::default())
        .unwrap();

    let entry = read_track(&blank_only).unwrap();
    assert_eq!(entry.metadata.title, None);
    assert_eq!(entry.metadata.artist, None);
    assert_eq!(entry.metadata.album, None);
}
