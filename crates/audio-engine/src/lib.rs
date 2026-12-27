//! Commands and events exchanged between the player and the audio engine.
//!
//! Use [`AudioEngine::send`] for local FLAC, MP3, WAV, OGG, and M4A playback
//! and poll [`AudioEngine::snapshot`] for position. Drain
//! [`AudioEngine::try_event`] regularly so the bounded queue can deliver every
//! track change and error.

use std::{io, path::PathBuf, time::Duration};

use player_core::PlaybackSnapshot;
use thiserror::Error;

mod decode;
mod engine;
mod eq;
mod output;
mod pipeline;

pub use engine::AudioEngine;

#[cfg(test)]
mod tests;

/// Requests for the decoder thread. The output callback never receives commands.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioCommand {
    Play(PathBuf),
    Pause,
    Resume,
    Stop,
    /// Seek to an absolute position in the current track.
    Seek(Duration),
    /// Set linear gain between 0.0 and 1.0.
    SetVolume(f32),
    /// Set linear ReplayGain multiplier between 0.0 and 10.0.
    SetReplayGain(f32),
    /// Prepare a gapless transition without interrupting the current track.
    PreloadNext {
        path: PathBuf,
        /// Linear ReplayGain multiplier between 0.0 and 10.0.
        replay_gain: f32,
    },
    /// Discard any preloaded next track without interrupting current playback.
    CancelPreload,
    /// Re-open the default audio output device after a stream failure.
    Reconnect,
}

impl AudioCommand {
    fn replaces_playback(&self) -> bool {
        matches!(self, Self::Play(_) | Self::Stop)
    }
}

#[derive(Debug)]
pub enum AudioEvent {
    Snapshot(PlaybackSnapshot),
    /// The preloaded track has become the current track.
    TrackChanged(PathBuf),
    /// Playback reached the end of the track without a preloaded successor.
    EndOfTrack,
    Error(AudioError),
}

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("Could not open {path}: {source}")]
    Open {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Could not decode {path}: {source}")]
    Decode {
        path: PathBuf,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error("No audio output device is available")]
    NoOutputDevice,
    #[error("Unsupported output stream configuration")]
    UnsupportedOutput,
    #[error("Volume must be between 0.0 and 1.0, got {0}")]
    InvalidVolume(f32),
    #[error("ReplayGain multiplier must be between 0.0 and 10.0, got {0}")]
    InvalidReplayGain(f32),
    #[error("The audio engine has disconnected")]
    Disconnected,
    #[error("The audio command queue is full")]
    QueueFull,
    #[error("Could not start the decoder thread: {0}")]
    Thread(#[source] io::Error),
    #[error("Audio output failed: {0}")]
    Output(#[from] cpal::Error),
    #[error("The output stream failed")]
    StreamFailed,
}
