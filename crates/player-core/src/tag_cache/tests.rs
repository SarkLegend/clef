use std::{fs, time::Instant};

use tempfile::tempdir;

use super::*;

fn sample_meta(path: &str, idx: u32) -> TrackMetadata {
    TrackMetadata {
        path: PathBuf::from(path),
        title: Some(format!("Song Été #{idx}")),
        artist: Some("Artist 日本語".into()),
        album: Some("Album".into()),
        track_number: Some(idx),
        duration: Some(Duration::new(180 + u64::from(idx % 60), 500_000_000)),
        codec: Some("FLAC".into()),
        sample_rate_hz: Some(44_100),
        replay_gain: ReplayGain {
            track_gain_db: Some(-4.5),
            track_peak: Some(0.95),
            album_gain_db: Some(-3.0),
            album_peak: Some(0.99),
        },
    }
}

fn stamp(secs: u64, size: u64) -> FileStamp {
    FileStamp {
        mtime_secs: secs,
        mtime_nanos: 123_456_789,
        size,
    }
}

#[test]
fn round_trips_full_metadata_and_replaces_atomically() {
    let dir = tempdir().unwrap();
    let mut cache = TagCache::new();
    let s1 = stamp(1_700_000_000, 12_345);
    let m1 = sample_meta("music/Été/01.flac", 1);
    cache.insert(s1, m1.clone());
    cache.save_to(dir.path()).unwrap();

    let path = dir.path().join(CACHE_FILE);
    let link = dir.path().join("old.bin");
    fs::hard_link(&path, &link).unwrap();
    let old_bytes = fs::read(&link).unwrap();

    let s2 = stamp(1_700_000_010, 99_999);
    let m2 = sample_meta("music/Été/02.flac", 2);
    cache.insert(s2, m2.clone());
    cache.save_to(dir.path()).unwrap();

    assert_eq!(fs::read(&link).unwrap(), old_bytes);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);

    let mut reloaded = TagCache::load_from(dir.path());
    assert_eq!(reloaded.len(), 2);
    assert_eq!(reloaded.get(Path::new("music/Été/01.flac"), s1), Some(&m1));
    assert_eq!(reloaded.get(Path::new("music/Été/02.flac"), s2), Some(&m2));
}

#[test]
fn mtime_or_size_change_invalidates_entry() {
    let mut cache = TagCache::new();
    let s = stamp(1_700_000_000, 1000);
    let m = sample_meta("a.mp3", 1);
    cache.insert(s, m.clone());
    assert_eq!(cache.get(Path::new("a.mp3"), s), Some(&m));
    assert!(
        cache
            .get(Path::new("a.mp3"), stamp(1_700_000_001, 1000))
            .is_none()
    );
    assert!(
        cache
            .get(Path::new("a.mp3"), stamp(1_700_000_000, 1001))
            .is_none()
    );
    assert!(
        cache
            .get(
                Path::new("a.mp3"),
                FileStamp {
                    mtime_nanos: 0,
                    ..s
                }
            )
            .is_none()
    );
}

#[test]
fn respects_entry_and_byte_bounds_keeping_most_recent() {
    let dir = tempdir().unwrap();
    let mut cache = TagCache::with_limits(2, 16 * 1024);
    let s = stamp(1_700_000_000, 10);
    let a = sample_meta("a.flac", 1);
    let b = sample_meta("b.flac", 2);
    let c = sample_meta("c.flac", 3);
    cache.insert(s, a.clone());
    cache.insert(s, b.clone());
    // Refresh `a` so `b` becomes least recent.
    assert!(cache.get(Path::new("a.flac"), s).is_some());
    cache.insert(s, c.clone());
    cache.save_to(dir.path()).unwrap();

    let mut loaded = TagCache::load_from_with_limits(dir.path(), 2, 16 * 1024);
    assert_eq!(loaded.len(), 2);
    assert!(loaded.get(Path::new("a.flac"), s).is_some());
    assert!(loaded.get(Path::new("c.flac"), s).is_some());
    assert!(loaded.get(Path::new("b.flac"), s).is_none());

    // Byte bound keeps only entries that fit.
    let tiny_limit = 160;
    let mut tiny = TagCache::with_limits(10, tiny_limit);
    tiny.insert(s, a);
    tiny.insert(s, b);
    tiny.insert(s, c);
    tiny.save_to(dir.path()).unwrap();
    let raw_len = fs::metadata(dir.path().join(CACHE_FILE)).unwrap().len();
    assert!(raw_len <= tiny_limit as u64);
    let loaded_tiny = TagCache::load_from_with_limits(dir.path(), 10, tiny_limit);
    assert!(loaded_tiny.len() <= 1);
}

#[test]
fn corrupt_files_fall_back_to_empty_cache() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(CACHE_FILE);

    // Missing file.
    assert!(TagCache::load_from(dir.path()).is_empty());

    // Prepare one valid file first so we can mutate header/checksum/payload.
    let mut valid = TagCache::new();
    valid.insert(stamp(10, 20), sample_meta("ok.flac", 1));
    valid.save_to(dir.path()).unwrap();
    let good = fs::read(&path).unwrap();

    // Bad magic.
    let mut bad_magic = good.clone();
    bad_magic[0] = b'X';
    fs::write(&path, &bad_magic).unwrap();
    assert!(TagCache::load_from(dir.path()).is_empty());

    // Bad version.
    let mut bad_ver = good.clone();
    bad_ver[8..12].copy_from_slice(&99_u32.to_le_bytes());
    fs::write(&path, &bad_ver).unwrap();
    assert!(TagCache::load_from(dir.path()).is_empty());

    // Bad checksum.
    let mut bad_crc = good.clone();
    bad_crc[16] ^= 0xff;
    fs::write(&path, &bad_crc).unwrap();
    assert!(TagCache::load_from(dir.path()).is_empty());

    // Truncated payload.
    fs::write(&path, &good[..good.len() - 4]).unwrap();
    assert!(TagCache::load_from(dir.path()).is_empty());

    // Trailing garbage with recomputed checksum.
    let mut trailing = good.clone();
    trailing.push(0xaa);
    let new_sum = fnv1a64(&trailing[HEADER_LEN..]);
    trailing[16..24].copy_from_slice(&new_sum.to_le_bytes());
    fs::write(&path, &trailing).unwrap();
    assert!(TagCache::load_from(dir.path()).is_empty());

    // Unknown flag bits with recomputed checksum.
    let mut bad_flags = good.clone();
    let flags_offset = HEADER_LEN + 4 + "ok.flac".len() + 8 + 4 + 8 + 8;
    bad_flags[flags_offset + 1] |= 0x80;
    let new_sum = fnv1a64(&bad_flags[HEADER_LEN..]);
    bad_flags[16..24].copy_from_slice(&new_sum.to_le_bytes());
    fs::write(&path, &bad_flags).unwrap();
    assert!(TagCache::load_from(dir.path()).is_empty());

    // Invalid UTF-8 path with recomputed checksum.
    let mut bad_utf8 = good;
    bad_utf8[HEADER_LEN + 4] = 0xff;
    let new_sum = fnv1a64(&bad_utf8[HEADER_LEN..]);
    bad_utf8[16..24].copy_from_slice(&new_sum.to_le_bytes());
    fs::write(&path, &bad_utf8).unwrap();
    assert!(TagCache::load_from(dir.path()).is_empty());

    // Oversized file.
    fs::write(&path, vec![0_u8; 2048]).unwrap();
    assert!(TagCache::load_from_with_limits(dir.path(), 100, 1024).is_empty());
}

#[test]
fn bench_tag_cache_20k_tracks() {
    let dir = tempdir().unwrap();
    let count = 20_000_usize;
    let mut cache = TagCache::new();
    let mut paths = Vec::with_capacity(count);
    for i in 0..count {
        let p = format!("music/Album {:03}/Track {:02}.flac", i / 20, i % 20);
        cache.insert(
            stamp(1_700_000_000 + i as u64, 5_000_000 + i as u64),
            sample_meta(&p, i as u32),
        );
        paths.push(PathBuf::from(p));
    }

    let t_save = Instant::now();
    cache.save_to(dir.path()).unwrap();
    let save_ms = t_save.elapsed().as_secs_f64() * 1000.0;
    let file_bytes = fs::metadata(dir.path().join(CACHE_FILE)).unwrap().len();

    let t_load = Instant::now();
    let mut loaded = TagCache::load_from(dir.path());
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(loaded.len(), count);

    let t_lookup = Instant::now();
    let mut hits = 0_usize;
    for (i, path) in paths.iter().enumerate() {
        if loaded
            .get(path, stamp(1_700_000_000 + i as u64, 5_000_000 + i as u64))
            .is_some()
        {
            hits += 1;
        }
    }
    let lookup_ms = t_lookup.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(hits, count);
    eprintln!(
        "TagCache 20k tracks: size={file_bytes} B, save={save_ms:.2} ms, load={load_ms:.2} ms, lookup={lookup_ms:.2} ms"
    );
}
