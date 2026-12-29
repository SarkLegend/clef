//! Shared domain types for the local music library and playback.

mod eq;
mod formats;
mod metadata;
mod playlist;
mod queue;
mod scanner;
mod state;
mod tag_cache;

pub use eq::{EQ_BANDS, EQ_FREQUENCIES_HZ, EQ_MAX_DB, EQ_MIN_DB, EqPreset, EqSettings};
pub use formats::{
    AudioFormat, BROWSABLE_EXTENSIONS, PLAYABLE_EXTENSIONS, format_label, is_browsable_path,
    is_opus_path, is_playable_path,
};
pub use metadata::{CachedTrack, CoverKey, MetadataCache};
pub use playlist::{Playlist, PlaylistPathMode, is_playlist_path};
pub use queue::{QueueEntryKind, QueueManager, UpcomingTrack};
pub use scanner::{Folder, FolderScanner, ListedTrack, compare_natural_ci, leading_track_number};
pub use state::app_data_dir;
pub use tag_cache::{FileStamp, TagCache};

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Describes a local track without retaining its cover art.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackMetadata {
    pub path: PathBuf,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub duration: Option<Duration>,
    pub codec: Option<String>,
    pub sample_rate_hz: Option<u32>,
    pub replay_gain: ReplayGain,
}

/// ReplayGain loudness normalization mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ReplayGainMode {
    #[default]
    Off,
    Track,
    Album,
}

impl ReplayGainMode {
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Track,
            Self::Track => Self::Album,
            Self::Album => Self::Off,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Track => "Track",
            Self::Album => "Album",
        }
    }
}

/// Parsed ReplayGain adjustment and peak tags.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ReplayGain {
    pub track_gain_db: Option<f32>,
    pub track_peak: Option<f32>,
    pub album_gain_db: Option<f32>,
    pub album_peak: Option<f32>,
}

impl ReplayGain {
    /// Returns the linear gain multiplier for the requested mode, with peak clipping prevention.
    #[must_use]
    pub fn linear_gain(self, mode: ReplayGainMode) -> f32 {
        let (gain_db, peak) = match mode {
            ReplayGainMode::Off => return 1.0,
            ReplayGainMode::Track => {
                if self.track_gain_db.is_some() {
                    (self.track_gain_db, self.track_peak)
                } else {
                    (self.album_gain_db, self.album_peak)
                }
            }
            ReplayGainMode::Album => {
                if self.album_gain_db.is_some() {
                    (self.album_gain_db, self.album_peak)
                } else {
                    (self.track_gain_db, self.track_peak)
                }
            }
        };
        let Some(db) = gain_db.filter(|v| v.is_finite()) else {
            return 1.0;
        };
        let mut raw = 10_f32.powf(db.clamp(-60.0, 60.0) / 20.0);
        if let Some(p) = peak.filter(|v| v.is_finite() && *v > 0.0) {
            raw = raw.min(1.0 / p);
        }
        if raw.is_finite() {
            raw.clamp(0.0, 10.0)
        } else {
            1.0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackState {
    #[default]
    Stopped,
    Playing,
    Paused,
}

/// A point-in-time view of the engine, independent of the playback queue.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackSnapshot {
    pub state: PlaybackState,
    pub track: Option<PathBuf>,
    pub position: Duration,
    pub duration: Option<Duration>,
    /// Linear gain from 0.0 (silent) to 1.0 (full volume).
    pub volume: f32,
}

/// The library selection and playback settings to restore on startup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedState {
    pub root_folder: Option<PathBuf>,
    pub selected_folder: Option<PathBuf>,
    pub track: Option<PathBuf>,
    pub position: Duration,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    #[serde(default)]
    pub eq: EqSettings,
    #[serde(default)]
    pub replay_gain: ReplayGainMode,
    #[serde(default = "default_tag_cache")]
    pub tag_cache: bool,
}

const fn default_tag_cache() -> bool {
    true
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            root_folder: None,
            selected_folder: None,
            track: None,
            position: Duration::ZERO,
            volume: 1.0,
            shuffle: false,
            repeat: RepeatMode::Off,
            eq: EqSettings::default(),
            replay_gain: ReplayGainMode::Off,
            tag_cache: true,
        }
    }
}

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("Could not access {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Unsupported audio format: {0}")]
    UnsupportedFormat(PathBuf),
    #[error("Could not read metadata from {path}: {source}")]
    Metadata {
        path: PathBuf,
        #[source]
        source: lofty::error::FileParseError,
    },
    #[error("Could not process state in {path}: {source}")]
    StateJson {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("Could not locate the application data directory")]
    NoDataDirectory,
    #[error("Volume must be between 0.0 and 1.0, got {0}")]
    InvalidVolume(f32),
    #[error("Equalizer gain must be between -12.0 and 12.0 dB, got {0}")]
    InvalidEqGain(f32),
}

impl CoreError {
    fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_launch_has_no_track_to_resume() {
        let state = PersistedState::default();
        assert!(state.track.is_none());
        assert_eq!(state.position, Duration::ZERO);
        assert!(!state.shuffle);
        assert_eq!(state.repeat, RepeatMode::Off);
        assert!(state.volume > 0.0 && state.volume <= 1.0);
    }
}
