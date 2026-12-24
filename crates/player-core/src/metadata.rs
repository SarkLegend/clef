use std::{
    borrow::Cow,
    fs::{self, File},
    io::BufReader,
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

use crate::{CoreError, ReplayGain, TrackMetadata};

// Limit retained encoded bytes independently of thumbnail dimensions and
// Lofty's own per-item parsing limit.
const MAX_COVER_BYTES: usize = 4 * 1024 * 1024;

/// A bounded number of track versions, including their encoded artwork.
pub struct MetadataCache {
    entries: LruCache<(PathBuf, SystemTime), CachedTrack>,
}

impl MetadataCache {
    #[must_use]
    pub fn new(capacity: NonZeroUsize) -> Self {
        Self {
            entries: LruCache::new(capacity),
        }
    }

    /// Checks the modification time on every lookup and parses only on a miss.
    ///
    /// # Errors
    /// Reports inaccessible files, unsupported formats and unreadable tags.
    pub fn get(&mut self, path: &Path) -> Result<&CachedTrack, CoreError> {
        let modified = fs::metadata(path)
            .and_then(|m| m.modified())
            .map_err(|e| CoreError::io(path, e))?;
        self.entries
            .try_get_or_insert((path.to_owned(), modified), || read_track(path))
    }
}

#[derive(Debug)]
pub struct CachedTrack {
    pub metadata: TrackMetadata,
    pub cover_art: Option<Vec<u8>>,
}

fn read_track(path: &Path) -> Result<CachedTrack, CoreError> {
    parse_track(path, ParseOptions::new())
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
        title: tags.clone().find_map(Accessor::title).map(Cow::into_owned),
        artist: tags.clone().find_map(Accessor::artist).map(Cow::into_owned),
        album: tags.clone().find_map(Accessor::album).map(Cow::into_owned),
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
    Ok(CachedTrack {
        metadata,
        cover_art,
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
