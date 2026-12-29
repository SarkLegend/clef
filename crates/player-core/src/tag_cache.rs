use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use tempfile::NamedTempFile;

use crate::{CoreError, ReplayGain, TrackMetadata, state::clef_data_dir};

const CACHE_FILE: &str = "tag-cache.bin";
const MAGIC: [u8; 8] = *b"CLEFTAG\0";
const FORMAT_VERSION: u32 = 1;
const HEADER_LEN: usize = 24;
const MAX_STRING_BYTES: usize = 64 * 1024;
const NANOS_PER_SEC: u32 = 1_000_000_000;

pub const DEFAULT_MAX_ENTRIES: usize = 50_000;
pub const DEFAULT_MAX_BYTES: usize = 16 * 1024 * 1024;

const FLAG_TITLE: u16 = 1 << 0;
const FLAG_ARTIST: u16 = 1 << 1;
const FLAG_ALBUM: u16 = 1 << 2;
const FLAG_CODEC: u16 = 1 << 3;
const FLAG_TRACK_NUMBER: u16 = 1 << 4;
const FLAG_DURATION: u16 = 1 << 5;
const FLAG_SAMPLE_RATE: u16 = 1 << 6;
const FLAG_RG_TRACK_GAIN: u16 = 1 << 7;
const FLAG_RG_TRACK_PEAK: u16 = 1 << 8;
const FLAG_RG_ALBUM_GAIN: u16 = 1 << 9;
const FLAG_RG_ALBUM_PEAK: u16 = 1 << 10;
const KNOWN_FLAGS: u16 = FLAG_TITLE
    | FLAG_ARTIST
    | FLAG_ALBUM
    | FLAG_CODEC
    | FLAG_TRACK_NUMBER
    | FLAG_DURATION
    | FLAG_SAMPLE_RATE
    | FLAG_RG_TRACK_GAIN
    | FLAG_RG_TRACK_PEAK
    | FLAG_RG_ALBUM_GAIN
    | FLAG_RG_ALBUM_PEAK;

/// Modification time and file size used to validate cached track metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileStamp {
    pub mtime_secs: u64,
    pub mtime_nanos: u32,
    pub size: u64,
}

impl FileStamp {
    #[must_use]
    pub fn from_metadata(meta: &fs::Metadata) -> Option<Self> {
        let modified = meta.modified().ok()?;
        let since_epoch = modified.duration_since(SystemTime::UNIX_EPOCH).ok()?;
        Some(Self {
            mtime_secs: since_epoch.as_secs(),
            mtime_nanos: since_epoch.subsec_nanos(),
            size: meta.len(),
        })
    }

    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        meta.is_file().then(|| Self::from_metadata(&meta)).flatten()
    }
}

struct CacheRecord {
    stamp: FileStamp,
    metadata: TrackMetadata,
    last_seen: u64,
}

/// Optional on-disk metadata cache keyed by path, modification time, and file size.
pub struct TagCache {
    entries: HashMap<PathBuf, CacheRecord>,
    max_entries: usize,
    max_bytes: usize,
    tick: u64,
}

impl Default for TagCache {
    fn default() -> Self {
        Self::new()
    }
}

impl TagCache {
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_MAX_ENTRIES, DEFAULT_MAX_BYTES)
    }

    #[must_use]
    pub fn with_limits(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            max_entries,
            max_bytes,
            tick: 0,
        }
    }

    /// Loads `tag-cache.bin` from the Clef app data directory, falling back to
    /// an empty cache if missing, unreadable, or corrupt.
    #[must_use]
    pub fn load() -> Self {
        let Ok(dir) = clef_data_dir() else {
            return Self::new();
        };
        Self::load_from(&dir)
    }

    /// Loads `tag-cache.bin` from `dir`, falling back to an empty cache on any error.
    #[must_use]
    pub fn load_from(dir: &Path) -> Self {
        Self::load_from_with_limits(dir, DEFAULT_MAX_ENTRIES, DEFAULT_MAX_BYTES)
    }

    /// Loads `tag-cache.bin` from `dir` with explicit entry and byte limits,
    /// falling back to an empty cache on any error.
    #[must_use]
    pub fn load_from_with_limits(dir: &Path, max_entries: usize, max_bytes: usize) -> Self {
        try_load_from(dir, max_entries, max_bytes)
            .unwrap_or_else(|| Self::with_limits(max_entries, max_bytes))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns cached metadata when both modification time and size match.
    pub fn get(&mut self, path: &Path, stamp: FileStamp) -> Option<&TrackMetadata> {
        let record = self.entries.get_mut(path)?;
        if record.stamp != stamp {
            return None;
        }
        self.tick = self.tick.saturating_add(1);
        record.last_seen = self.tick;
        Some(&record.metadata)
    }

    /// Inserts or updates a cached metadata entry, trimming old entries when
    /// significantly over `max_entries`.
    pub fn insert(&mut self, stamp: FileStamp, metadata: TrackMetadata) {
        if self.max_entries == 0 {
            return;
        }
        self.tick = self.tick.saturating_add(1);
        let path = metadata.path.clone();
        self.entries.insert(
            path,
            CacheRecord {
                stamp,
                metadata,
                last_seen: self.tick,
            },
        );
        let threshold = self
            .max_entries
            .saturating_add(self.max_entries / 8)
            .max(self.max_entries.saturating_add(1));
        if self.entries.len() > threshold {
            self.trim_to_max_entries();
        }
    }

    /// Atomically writes the cache to `tag-cache.bin` in the Clef app data directory.
    ///
    /// # Errors
    /// Reports missing storage directories or failed atomic writes.
    pub fn save(&self) -> Result<(), CoreError> {
        self.save_to(&clef_data_dir()?)
    }

    /// Atomically writes the cache to `tag-cache.bin` in `dir`, keeping the
    /// most recently used entries within `max_entries` and `max_bytes`.
    ///
    /// # Errors
    /// Reports failed directory creation or atomic replacement.
    pub fn save_to(&self, dir: &Path) -> Result<(), CoreError> {
        if self.max_bytes < HEADER_LEN {
            return Err(CoreError::io(
                &dir.join(CACHE_FILE),
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "tag cache byte limit is smaller than header",
                ),
            ));
        }

        let mut ordered: Vec<&CacheRecord> = self.entries.values().collect();
        ordered.sort_unstable_by_key(|a| std::cmp::Reverse(a.last_seen));

        let mut buf = Vec::with_capacity((ordered.len() * 128 + HEADER_LEN).min(self.max_bytes));
        buf.resize(HEADER_LEN, 0);
        let mut entry_buf = Vec::with_capacity(256);
        let mut written = 0_u32;

        for record in ordered.into_iter().take(self.max_entries) {
            if written == u32::MAX {
                break;
            }
            entry_buf.clear();
            if !encode_record(&mut entry_buf, record) {
                continue;
            }
            if buf.len().saturating_add(entry_buf.len()) > self.max_bytes {
                break;
            }
            buf.extend_from_slice(&entry_buf);
            written += 1;
        }

        let checksum = fnv1a64(&buf[HEADER_LEN..]);
        buf[0..8].copy_from_slice(&MAGIC);
        buf[8..12].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
        buf[12..16].copy_from_slice(&written.to_le_bytes());
        buf[16..24].copy_from_slice(&checksum.to_le_bytes());

        let path = dir.join(CACHE_FILE);
        fs::create_dir_all(dir).map_err(|source| CoreError::io(dir, source))?;
        let mut temp = NamedTempFile::new_in(dir).map_err(|source| CoreError::io(dir, source))?;
        temp.write_all(&buf)
            .and_then(|()| temp.as_file().sync_all())
            .map_err(|source| CoreError::io(temp.path(), source))?;
        temp.persist(&path)
            .map_err(|error| CoreError::io(&path, error.error))?;
        Ok(())
    }

    fn trim_to_max_entries(&mut self) {
        let mut ages: Vec<(u64, PathBuf)> = self
            .entries
            .iter()
            .map(|(path, record)| (record.last_seen, path.clone()))
            .collect();
        ages.sort_unstable_by_key(|a| a.0);
        let drop_count = self.entries.len().saturating_sub(self.max_entries);
        for (_, path) in ages.into_iter().take(drop_count) {
            self.entries.remove(&path);
        }
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn push_string(buf: &mut Vec<u8>, value: &str) -> bool {
    let Ok(len) = u32::try_from(value.len()) else {
        return false;
    };
    if value.len() > MAX_STRING_BYTES {
        return false;
    }
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(value.as_bytes());
    true
}

fn encode_record(buf: &mut Vec<u8>, record: &CacheRecord) -> bool {
    let meta = &record.metadata;
    let Some(path_str) = meta.path.to_str() else {
        return false;
    };
    if !push_string(buf, path_str) {
        return false;
    }
    buf.extend_from_slice(&record.stamp.mtime_secs.to_le_bytes());
    buf.extend_from_slice(&record.stamp.mtime_nanos.to_le_bytes());
    buf.extend_from_slice(&record.stamp.size.to_le_bytes());
    buf.extend_from_slice(&record.last_seen.to_le_bytes());

    let mut flags = 0_u16;
    if meta.title.is_some() {
        flags |= FLAG_TITLE;
    }
    if meta.artist.is_some() {
        flags |= FLAG_ARTIST;
    }
    if meta.album.is_some() {
        flags |= FLAG_ALBUM;
    }
    if meta.codec.is_some() {
        flags |= FLAG_CODEC;
    }
    if meta.track_number.is_some() {
        flags |= FLAG_TRACK_NUMBER;
    }
    if meta.duration.is_some() {
        flags |= FLAG_DURATION;
    }
    if meta.sample_rate_hz.is_some() {
        flags |= FLAG_SAMPLE_RATE;
    }
    if meta.replay_gain.track_gain_db.is_some() {
        flags |= FLAG_RG_TRACK_GAIN;
    }
    if meta.replay_gain.track_peak.is_some() {
        flags |= FLAG_RG_TRACK_PEAK;
    }
    if meta.replay_gain.album_gain_db.is_some() {
        flags |= FLAG_RG_ALBUM_GAIN;
    }
    if meta.replay_gain.album_peak.is_some() {
        flags |= FLAG_RG_ALBUM_PEAK;
    }
    buf.extend_from_slice(&flags.to_le_bytes());

    for opt in [&meta.title, &meta.artist, &meta.album, &meta.codec] {
        if let Some(value) = opt
            && !push_string(buf, value)
        {
            return false;
        }
    }
    if let Some(number) = meta.track_number {
        buf.extend_from_slice(&number.to_le_bytes());
    }
    if let Some(duration) = meta.duration {
        buf.extend_from_slice(&duration.as_secs().to_le_bytes());
        buf.extend_from_slice(&duration.subsec_nanos().to_le_bytes());
    }
    if let Some(rate) = meta.sample_rate_hz {
        buf.extend_from_slice(&rate.to_le_bytes());
    }
    for gain in [
        meta.replay_gain.track_gain_db,
        meta.replay_gain.track_peak,
        meta.replay_gain.album_gain_db,
        meta.replay_gain.album_peak,
    ]
    .into_iter()
    .flatten()
    {
        buf.extend_from_slice(&gain.to_le_bytes());
    }
    true
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.bytes.split_at_checked(len)?;
        self.bytes = tail;
        Some(head)
    }

    fn read_u16(&mut self) -> Option<u16> {
        let raw: [u8; 2] = self.take(2)?.try_into().ok()?;
        Some(u16::from_le_bytes(raw))
    }

    fn read_u32(&mut self) -> Option<u32> {
        let raw: [u8; 4] = self.take(4)?.try_into().ok()?;
        Some(u32::from_le_bytes(raw))
    }

    fn read_u64(&mut self) -> Option<u64> {
        let raw: [u8; 8] = self.take(8)?.try_into().ok()?;
        Some(u64::from_le_bytes(raw))
    }

    fn read_f32(&mut self) -> Option<f32> {
        let raw: [u8; 4] = self.take(4)?.try_into().ok()?;
        let value = f32::from_le_bytes(raw);
        Some(value)
    }

    fn read_string(&mut self) -> Option<String> {
        let len = usize::try_from(self.read_u32()?).ok()?;
        if len > MAX_STRING_BYTES {
            return None;
        }
        let slice = self.take(len)?;
        let text = std::str::from_utf8(slice).ok()?;
        Some(text.to_owned())
    }
}

fn try_load_from(dir: &Path, max_entries: usize, max_bytes: usize) -> Option<TagCache> {
    let path = dir.join(CACHE_FILE);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > max_bytes as u64 {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    if bytes.len() < HEADER_LEN || bytes.len() > max_bytes {
        return None;
    }
    if bytes[0..8] != MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
    if version != FORMAT_VERSION {
        return None;
    }
    let count = usize::try_from(u32::from_le_bytes(bytes[12..16].try_into().ok()?)).ok()?;
    if count > max_entries {
        return None;
    }
    let stored_checksum = u64::from_le_bytes(bytes[16..24].try_into().ok()?);
    let payload = &bytes[HEADER_LEN..];
    if fnv1a64(payload) != stored_checksum {
        return None;
    }

    let mut reader = Reader { bytes: payload };
    let mut entries = HashMap::with_capacity(count);
    let mut max_tick = 0_u64;

    for _ in 0..count {
        let path_str = reader.read_string()?;
        let mtime_secs = reader.read_u64()?;
        let mtime_nanos = reader.read_u32()?;
        if mtime_nanos >= NANOS_PER_SEC {
            return None;
        }
        let size = reader.read_u64()?;
        let last_seen = reader.read_u64()?;
        max_tick = max_tick.max(last_seen);
        let flags = reader.read_u16()?;
        if flags & !KNOWN_FLAGS != 0 {
            return None;
        }

        let title = if flags & FLAG_TITLE != 0 {
            Some(reader.read_string()?)
        } else {
            None
        };
        let artist = if flags & FLAG_ARTIST != 0 {
            Some(reader.read_string()?)
        } else {
            None
        };
        let album = if flags & FLAG_ALBUM != 0 {
            Some(reader.read_string()?)
        } else {
            None
        };
        let codec = if flags & FLAG_CODEC != 0 {
            Some(reader.read_string()?)
        } else {
            None
        };
        let track_number = if flags & FLAG_TRACK_NUMBER != 0 {
            Some(reader.read_u32()?)
        } else {
            None
        };
        let duration = if flags & FLAG_DURATION != 0 {
            let secs = reader.read_u64()?;
            let nanos = reader.read_u32()?;
            if nanos >= NANOS_PER_SEC {
                return None;
            }
            Some(Duration::new(secs, nanos))
        } else {
            None
        };
        let sample_rate_hz = if flags & FLAG_SAMPLE_RATE != 0 {
            Some(reader.read_u32()?)
        } else {
            None
        };
        let track_gain_db = if flags & FLAG_RG_TRACK_GAIN != 0 {
            let val = reader.read_f32()?;
            val.is_finite().then_some(val)
        } else {
            None
        };
        let track_peak = if flags & FLAG_RG_TRACK_PEAK != 0 {
            let val = reader.read_f32()?;
            val.is_finite().then_some(val)
        } else {
            None
        };
        let album_gain_db = if flags & FLAG_RG_ALBUM_GAIN != 0 {
            let val = reader.read_f32()?;
            val.is_finite().then_some(val)
        } else {
            None
        };
        let album_peak = if flags & FLAG_RG_ALBUM_PEAK != 0 {
            let val = reader.read_f32()?;
            val.is_finite().then_some(val)
        } else {
            None
        };

        let path_buf = PathBuf::from(path_str);
        entries.insert(
            path_buf.clone(),
            CacheRecord {
                stamp: FileStamp {
                    mtime_secs,
                    mtime_nanos,
                    size,
                },
                metadata: TrackMetadata {
                    path: path_buf,
                    title,
                    artist,
                    album,
                    track_number,
                    duration,
                    codec,
                    sample_rate_hz,
                    replay_gain: ReplayGain {
                        track_gain_db,
                        track_peak,
                        album_gain_db,
                        album_peak,
                    },
                },
                last_seen,
            },
        );
    }

    if !reader.bytes.is_empty() {
        return None;
    }

    Some(TagCache {
        entries,
        max_entries,
        max_bytes,
        tick: max_tick,
    })
}

#[cfg(test)]
mod tests;
