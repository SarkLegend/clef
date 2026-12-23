//! Shared domain types for the local music library and playback.

mod eq;
mod metadata;
mod queue;
mod scanner;
mod state;

pub use eq::{EQ_BANDS, EQ_FREQUENCIES_HZ, EQ_MAX_DB, EQ_MIN_DB, EqPreset, EqSettings};
pub use metadata::{CachedTrack, MetadataCache};
pub use queue::QueueManager;
pub use scanner::{Folder, FolderScanner, ListedTrack};

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Describes a local track without retaining its cover art.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackMetadata {
    pub path: PathBuf,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub duration: Option<Duration>,
    pub codec: Option<String>,
    pub sample_rate_hz: Option<u32>,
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
