use std::{
    borrow::Cow,
    fs::{self, File},
    io::{BufReader, Read},
    num::NonZeroUsize,
    path::{Path, PathBuf},
    time::SystemTime,
};

use lofty::{
    config::ParseOptions,
    file::{AudioFile, FileType, TaggedFile, TaggedFileExt},
    iff::wav::{WavFile, WavFormat},
    mp4::Mp4File,
    mpeg::{Layer, MpegFile},
    picture::PictureType,
    probe::Probe,
    tag::{Accessor, ItemKey, Tag},
};
use lru::LruCache;

use crate::{CoreError, FileStamp, ReplayGain, TrackMetadata};

// Limit retained encoded bytes independently of thumbnail dimensions and
// Lofty's own per-item parsing limit.
const MAX_COVER_BYTES: usize = 4 * 1024 * 1024;
const SIDECAR_STEMS: [&str; 4] = ["cover", "folder", "front", "album"];
const SIDECAR_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

/// Identifies where a track's artwork came from so callers can share
/// decoded sidecar images across tracks in the same folder.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CoverKey {
    Embedded,
    Sidecar { path: PathBuf, stamp: FileStamp },
}

struct CachedSidecarDir {
    parent: PathBuf,
    modified: SystemTime,
    path: Option<PathBuf>,
}

/// A bounded number of track versions, including their encoded artwork.
pub struct MetadataCache {
    entries: LruCache<(PathBuf, SystemTime), CachedTrack>,
    sidecar_dir: Option<CachedSidecarDir>,
}

impl MetadataCache {
    #[must_use]
    pub fn new(capacity: NonZeroUsize) -> Self {
        Self {
            entries: LruCache::new(capacity),
            sidecar_dir: None,
        }
    }

    /// Checks the modification time on every lookup and parses only on a miss.
    /// Sidecar artwork entries are invalidated when the sidecar's stamp changes.
    ///
    /// # Errors
    /// Reports inaccessible files, unsupported formats and unreadable tags.
    pub fn get(&mut self, path: &Path) -> Result<&CachedTrack, CoreError> {
        let modified = fs::metadata(path)
            .and_then(|m| m.modified())
            .map_err(|e| CoreError::io(path, e))?;
        let key = (path.to_owned(), modified);
        if let Some(cached) = self.entries.peek(&key)
            && let Some(CoverKey::Sidecar {
                path: sidecar_path,
                stamp,
            }) = &cached.cover_key
            && sidecar_stamp(sidecar_path) != Some(*stamp)
        {
            self.entries.pop(&key);
            self.sidecar_dir = None;
        }
        let Self {
            entries,
            sidecar_dir,
        } = self;
        entries.try_get_or_insert(key, || read_track_with_dir_cache(path, sidecar_dir))
    }

    /// Reads tags and cover art while reusing the cached sidecar directory scan.
    /// When no embedded picture fits and `has_sidecar` returns `true` for the
    /// discovered `(path, stamp)`, `cover_art` is left `None` so callers can
    /// reuse an already-decoded cover without re-reading the file.
    ///
    /// # Errors
    /// Reports inaccessible files, unsupported formats and unreadable tags.
    pub fn resolve_track<F>(
        &mut self,
        path: &Path,
        has_sidecar: F,
    ) -> Result<CachedTrack, CoreError>
    where
        F: FnMut(&Path, FileStamp) -> bool,
    {
        resolve_track_with_dir_cache(path, &mut self.sidecar_dir, has_sidecar)
    }
}

#[derive(Debug)]
pub struct CachedTrack {
    pub metadata: TrackMetadata,
    pub cover_art: Option<Vec<u8>>,
    pub cover_key: Option<CoverKey>,
}

#[cfg(test)]
fn read_track(path: &Path) -> Result<CachedTrack, CoreError> {
    let mut sidecar_dir = None;
    read_track_with_dir_cache(path, &mut sidecar_dir)
}

fn read_track_with_dir_cache(
    path: &Path,
    sidecar_dir: &mut Option<CachedSidecarDir>,
) -> Result<CachedTrack, CoreError> {
    resolve_track_with_dir_cache(path, sidecar_dir, |_, _| false)
}

fn resolve_track_with_dir_cache<F>(
    path: &Path,
    sidecar_dir: &mut Option<CachedSidecarDir>,
    mut has_sidecar: F,
) -> Result<CachedTrack, CoreError>
where
    F: FnMut(&Path, FileStamp) -> bool,
{
    let mut track = parse_track(path, ParseOptions::new())?;
    if track.cover_art.is_some() {
        return Ok(track);
    }
    if let Some((sidecar_path, stamp)) = find_sidecar_cached(path, sidecar_dir) {
        if has_sidecar(&sidecar_path, stamp) {
            track.cover_key = Some(CoverKey::Sidecar {
                path: sidecar_path,
                stamp,
            });
            return Ok(track);
        }
        if let Some((bytes, actual_stamp)) = read_bounded_with_stamp(&sidecar_path, MAX_COVER_BYTES)
        {
            track.cover_art = Some(bytes);
            track.cover_key = Some(CoverKey::Sidecar {
                path: sidecar_path,
                stamp: actual_stamp,
            });
            return Ok(track);
        }
        *sidecar_dir = None;
        if let Some((bytes, key)) = read_sidecar_cover(path) {
            track.cover_art = Some(bytes);
            track.cover_key = Some(key);
        }
    }
    Ok(track)
}

fn sidecar_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_COVER_BYTES as u64 {
        return None;
    }
    FileStamp::from_metadata(&meta)
}

#[cfg(test)]
thread_local! {
    static SIDECAR_DIR_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn take_sidecar_dir_scans() -> usize {
    SIDECAR_DIR_SCANS.with(|count| count.replace(0))
}

fn scan_sidecar_candidates(parent: &Path) -> Option<Vec<PathBuf>> {
    #[cfg(test)]
    SIDECAR_DIR_SCANS.with(|count| count.set(count.get() + 1));
    let mut candidates = Vec::new();
    for entry in fs::read_dir(parent).ok()?.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let path = Path::new(name);
        let (Some(stem), Some(ext)) = (
            path.file_stem().and_then(|s| s.to_str()),
            path.extension().and_then(|s| s.to_str()),
        ) else {
            continue;
        };
        let Some(stem_rank) = SIDECAR_STEMS
            .iter()
            .position(|candidate| stem.eq_ignore_ascii_case(candidate))
        else {
            continue;
        };
        let Some(ext_rank) = SIDECAR_EXTENSIONS
            .iter()
            .position(|candidate| ext.eq_ignore_ascii_case(candidate))
        else {
            continue;
        };
        candidates.push((stem_rank, ext_rank, file_name, entry.path()));
    }
    candidates.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    Some(candidates.into_iter().map(|(_, _, _, path)| path).collect())
}

fn find_sidecar_cached(
    track_path: &Path,
    sidecar_dir: &mut Option<CachedSidecarDir>,
) -> Option<(PathBuf, FileStamp)> {
    let parent = track_path.parent()?;
    let dir_modified = fs::metadata(parent).and_then(|m| m.modified()).ok();
    if let (Some(modified), Some(cached)) = (dir_modified, sidecar_dir.as_ref())
        && cached.parent == parent
        && cached.modified == modified
    {
        let path = cached.path.as_ref()?;
        if let Some(stamp) = sidecar_stamp(path) {
            return Some((path.clone(), stamp));
        }
    }
    let found = scan_sidecar_candidates(parent).and_then(|candidates| {
        candidates
            .into_iter()
            .find_map(|candidate| sidecar_stamp(&candidate).map(|stamp| (candidate, stamp)))
    });
    if let Some(modified) = dir_modified {
        *sidecar_dir = Some(CachedSidecarDir {
            parent: parent.to_owned(),
            modified,
            path: found.as_ref().map(|(path, _)| path.clone()),
        });
    }
    found
}

fn read_sidecar_cover(track_path: &Path) -> Option<(Vec<u8>, CoverKey)> {
    let parent = track_path.parent()?;
    for candidate_path in scan_sidecar_candidates(parent)? {
        if let Some((bytes, stamp)) = read_bounded_with_stamp(&candidate_path, MAX_COVER_BYTES) {
            return Some((
                bytes,
                CoverKey::Sidecar {
                    path: candidate_path,
                    stamp,
                },
            ));
        }
    }
    None
}

fn read_bounded_with_stamp(path: &Path, max_bytes: usize) -> Option<(Vec<u8>, FileStamp)> {
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max_bytes as u64 {
        return None;
    }
    let mut stamp = FileStamp::from_metadata(&meta)?;
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.is_empty() || bytes.len() > max_bytes {
        return None;
    }
    stamp.size = bytes.len() as u64;
    Some((bytes, stamp))
}

impl TrackMetadata {
    /// Read list-row details without loading embedded artwork.
    ///
    /// # Errors
    /// Reports inaccessible files, unsupported formats and unreadable tags.
    pub fn read(path: &Path) -> Result<Self, CoreError> {
        Ok(parse_track(path, ParseOptions::new().read_cover_art(false))?.metadata)
    }
}

fn parse_track(path: &Path, options: ParseOptions) -> Result<CachedTrack, CoreError> {
    let file = File::open(path).map_err(|e| CoreError::io(path, e))?;
    let probe = Probe::new(BufReader::new(file))
        .guess_file_type()
        .map_err(|e| CoreError::io(path, e))?;
    let parse_error = |source| CoreError::Metadata {
        path: path.to_owned(),
        source,
    };

    // Converting to TaggedFile discards container-specific codec information.
    let (file, codec): (TaggedFile, _) = match probe.file_type() {
        Some(FileType::Wav) => {
            let wav = WavFile::read_from(&mut probe.into_inner(), options).map_err(parse_error)?;
            let codec = match wav.properties().format() {
                WavFormat::PCM => "PCM".to_owned(),
                WavFormat::IEEE_FLOAT => "IEEE Float".to_owned(),
                WavFormat::Other(tag) => format!("WAVE 0x{tag:04X}"),
            };
            (wav.into(), Some(codec))
        }
        Some(FileType::Mp4) => {
            let mp4 = Mp4File::read_from(&mut probe.into_inner(), options).map_err(parse_error)?;
            let codec = mp4.properties().codec().map(|codec| format!("{codec:?}"));
            (mp4.into(), codec)
        }
        Some(FileType::Mpeg) => {
            let mpeg =
                MpegFile::read_from(&mut probe.into_inner(), options).map_err(parse_error)?;
            let codec = match mpeg.properties().layer() {
                Layer::Layer1 => "MP1",
                Layer::Layer2 => "MP2",
                Layer::Layer3 => "MP3",
            };
            (mpeg.into(), Some(codec.to_owned()))
        }
        kind => {
            let codec = match kind {
                Some(FileType::Flac) => "FLAC",
                Some(FileType::Opus) => "Opus",
                Some(FileType::Vorbis) => "Vorbis",
                Some(FileType::Aac) => "AAC",
                _ => return Err(CoreError::UnsupportedFormat(path.to_owned())),
            };
            (
                probe.options(options).read().map_err(parse_error)?,
                Some(codec.to_owned()),
            )
        }
    };

    let mut tags = file.primary_tag().into_iter().chain(file.tags());
    let replay_gain = parse_replay_gain(tags.clone());
    let metadata = TrackMetadata {
        path: path.to_owned(),
        title: first_non_empty(tags.clone(), Accessor::title),
        artist: first_non_empty(tags.clone(), Accessor::artist),
        album: first_non_empty(tags.clone(), Accessor::album),
        track_number: tags.find_map(Accessor::track),
        duration: Some(file.properties().duration()),
        codec,
        sample_rate_hz: file.properties().sample_rate(),
        replay_gain,
    };
    let cover_art = file
        .tags()
        .iter()
        .flat_map(Tag::pictures)
        .filter(|picture| picture.data().len() <= MAX_COVER_BYTES)
        .min_by_key(|picture| picture.pic_type() != PictureType::CoverFront)
        .map(|picture| picture.data().to_vec());
    let cover_key = cover_art.as_ref().map(|_| CoverKey::Embedded);
    Ok(CachedTrack {
        metadata,
        cover_art,
        cover_key,
    })
}

fn first_non_empty<'a>(
    tags: impl Iterator<Item = &'a Tag>,
    mut get: impl FnMut(&'a Tag) -> Option<Cow<'a, str>>,
) -> Option<String> {
    tags.filter_map(&mut get).find_map(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else if trimmed.len() == value.len() {
            Some(value.into_owned())
        } else {
            Some(trimmed.to_owned())
        }
    })
}

fn parse_gain_db(text: &str) -> Option<f32> {
    let trimmed = text.trim();
    let numeric = if trimmed.len() >= 2 && trimmed[trimmed.len() - 2..].eq_ignore_ascii_case("db") {
        trimmed[..trimmed.len() - 2].trim()
    } else {
        trimmed
    };
    let value = numeric.parse::<f32>().ok()?;
    (value.is_finite() && (-60.0..=60.0).contains(&value)).then_some(value)
}

fn parse_peak(text: &str) -> Option<f32> {
    let value = text.trim().parse::<f32>().ok()?;
    (value.is_finite() && value > 0.0 && value <= 10.0).then_some(value)
}

fn parse_replay_gain<'a>(tags: impl Iterator<Item = &'a Tag> + Clone) -> ReplayGain {
    let mut rg = ReplayGain::default();
    for tag in tags {
        if rg.track_gain_db.is_none() {
            rg.track_gain_db = tag
                .get_string(ItemKey::ReplayGainTrackGain)
                .and_then(parse_gain_db);
        }
        if rg.track_peak.is_none() {
            rg.track_peak = tag
                .get_string(ItemKey::ReplayGainTrackPeak)
                .and_then(parse_peak);
        }
        if rg.album_gain_db.is_none() {
            rg.album_gain_db = tag
                .get_string(ItemKey::ReplayGainAlbumGain)
                .and_then(parse_gain_db);
        }
        if rg.album_peak.is_none() {
            rg.album_peak = tag
                .get_string(ItemKey::ReplayGainAlbumPeak)
                .and_then(parse_peak);
        }
        if rg.track_gain_db.is_some()
            && rg.track_peak.is_some()
            && rg.album_gain_db.is_some()
            && rg.album_peak.is_some()
        {
            break;
        }
    }
    rg
}

#[cfg(test)]
mod tests;
