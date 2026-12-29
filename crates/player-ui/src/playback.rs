use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use audio_engine::{AudioCommand, AudioEngine, AudioError, AudioEvent};
use iced::Task;
use player_core::{
    EqSettings, PlaybackSnapshot, PlaybackState, RepeatMode, is_opus_path, is_playable_path,
};

use crate::{Message, Player};

/// The UI only needs nonblocking operations. Tests can supply a headless output.
pub trait Audio: Send + Sync {
    fn send(&self, command: AudioCommand) -> Result<(), AudioError>;
    fn play_at(&self, path: PathBuf, position: Duration, paused: bool) -> Result<(), AudioError>;
    fn try_event(&self) -> Result<Option<AudioEvent>, AudioError>;
    fn snapshot(&self) -> PlaybackSnapshot;
    fn set_eq(&self, settings: &EqSettings);
}

impl Audio for AudioEngine {
    fn send(&self, command: AudioCommand) -> Result<(), AudioError> {
        self.send(command)
    }
    fn play_at(&self, path: PathBuf, position: Duration, paused: bool) -> Result<(), AudioError> {
        self.play_at(path, position, paused)
    }
    fn try_event(&self) -> Result<Option<AudioEvent>, AudioError> {
        self.try_event()
    }
    fn snapshot(&self) -> PlaybackSnapshot {
        self.snapshot()
    }
    fn set_eq(&self, settings: &EqSettings) {
        self.set_eq(settings);
    }
}

pub struct Preload {
    pub sent: Option<PathBuf>,
    pub replay_gain: f32,
    retry: bool,
}

impl Default for Preload {
    fn default() -> Self {
        Self {
            sent: None,
            replay_gain: 1.0,
            retry: false,
        }
    }
}

impl Preload {
    pub(crate) fn needs_retry(&self) -> bool {
        self.retry
    }
}

impl Player {
    pub fn duration(&self) -> Option<Duration> {
        self.engine_duration
            .or_else(|| self.library.tags.get(self.state.track.as_ref()?)?.duration)
    }

    pub fn send(&mut self, command: AudioCommand) -> bool {
        self.enqueue(|engine| engine.send(command))
    }

    fn enqueue(&mut self, request: impl FnOnce(&dyn Audio) -> Result<(), AudioError>) -> bool {
        let Some(engine) = &self.engine else {
            self.error = Some("Audio output is unavailable.".into());
            return false;
        };
        match request(engine.as_ref()) {
            Ok(()) => true,
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }

    pub fn play_from(&mut self, path: PathBuf) -> Task<Message> {
        let Some(index) = self.queue.index_of(&path) else {
            if !is_playable_path(&path) {
                let message = if is_opus_path(&path) {
                    "Opus playback is not supported yet. Supported formats: FLAC, MP3, WAV, OGG, and M4A."
                } else {
                    "Playback supports FLAC, MP3, WAV, OGG, and M4A files."
                };
                self.error = Some(message.into());
            }
            return Task::none();
        };
        self.sync_replay_gain_for(&path);
        if !self.send(AudioCommand::Play(path.clone())) {
            return Task::none();
        }
        self.queue.select(index);
        self.library.selected = Some(path.clone());
        self.started(path, Duration::ZERO)
    }

    pub fn replay_gain_for(&self, path: &Path) -> f32 {
        self.library
            .tags
            .get(path)
            .map_or(1.0, |m| m.replay_gain.linear_gain(self.state.replay_gain))
    }

    pub fn sync_replay_gain_for(&mut self, path: &Path) {
        let target = self.replay_gain_for(path);
        if self.engine.is_some()
            && target.to_bits() != self.applied_replay_gain.to_bits()
            && self.send(AudioCommand::SetReplayGain(target))
        {
            self.applied_replay_gain = target;
        }
    }

    pub fn sync_replay_gain(&mut self) {
        let target = self
            .state
            .track
            .as_deref()
            .map_or(1.0, |path| self.replay_gain_for(path));
        if self.engine.is_some()
            && target.to_bits() != self.applied_replay_gain.to_bits()
            && self.send(AudioCommand::SetReplayGain(target))
        {
            self.applied_replay_gain = target;
        }
    }

    // Commit the selection only after the bounded command queue accepts Play.
    pub(crate) fn started(&mut self, path: PathBuf, position: Duration) -> Task<Message> {
        self.error = None;
        self.output_failed = false;
        self.playback = PlaybackState::Playing;
        self.starting = true;
        self.state.track = Some(path);
        self.engine_duration = None;
        self.preview = None;
        self.preload = Preload::default();
        self.state.position = position;
        self.preload();
        self.load_cover()
    }

    pub fn play(&mut self) -> Task<Message> {
        match self.playback {
            PlaybackState::Playing => {}
            PlaybackState::Paused => {
                if self.send(AudioCommand::Resume) {
                    self.playback = PlaybackState::Playing;
                }
            }
            PlaybackState::Stopped => {
                if let Some(path) = self.queue.current().map(Path::to_owned) {
                    let position = self.state.position;
                    self.sync_replay_gain_for(&path);
                    if self.enqueue(|engine| engine.play_at(path.clone(), position, false)) {
                        return self.started(path, position);
                    }
                    return Task::none();
                }
                let first = self.visible_tracks().find(|p| is_playable_path(p)).cloned();
                if let Some(path) = self.library.selected.clone().or(first) {
                    return self.play_from(path);
                }
            }
        }
        Task::none()
    }

    pub fn pause(&mut self) {
        if self.playback == PlaybackState::Playing && self.send(AudioCommand::Pause) {
            self.playback = PlaybackState::Paused;
        }
    }

    pub fn stopped(&mut self) {
        self.playback = PlaybackState::Stopped;
        self.starting = false;
        self.preload = Preload::default();
        self.preview = None;
        self.state.position = Duration::ZERO;
    }

    pub fn disconnected(&mut self) {
        self.playback = PlaybackState::Stopped;
        self.starting = false;
        self.preload = Preload::default();
        self.preview = None;
        self.output_failed = true;
    }

    pub fn seek(&mut self, target: Duration) {
        let target = self.duration().map_or(target, |d| target.min(d));
        self.preview = None;
        if self.state.track.is_some()
            && (self.playback == PlaybackState::Stopped || self.send(AudioCommand::Seek(target)))
        {
            self.state.position = target;
        }
    }

    pub fn preload(&mut self) {
        self.preload.retry = false;
        if self.playback == PlaybackState::Stopped {
            return;
        }
        let next = self.queue.peek_next();
        let next_gain = next.map_or(1.0, |path| self.replay_gain_for(path));
        if next == self.preload.sent.as_deref()
            && (next.is_none() || next_gain.to_bits() == self.preload.replay_gain.to_bits())
        {
            return;
        }
        let Some(engine) = &self.engine else {
            return;
        };
        let result = if let Some(path) = next {
            engine.send(AudioCommand::PreloadNext {
                path: path.to_owned(),
                replay_gain: next_gain,
            })
        } else if self.state.track.is_some() {
            engine.send(AudioCommand::CancelPreload)
        } else {
            return;
        };
        match result {
            Ok(()) => {
                self.preload.sent = next.map(Path::to_owned);
                self.preload.replay_gain = next_gain;
            }
            Err(AudioError::QueueFull) => self.preload.retry = true,
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn navigate(&mut self, forward: bool) -> Task<Message> {
        let target = if forward {
            self.queue.peek_next()
        } else {
            self.queue.peek_previous()
        };
        if let Some(path) = target.map(Path::to_owned) {
            self.sync_replay_gain_for(&path);
            if !self.send(AudioCommand::Play(path.clone())) {
                return Task::none();
            }
            if forward {
                self.queue.next_track();
            } else {
                self.queue.prev_track();
            }
            self.library.selected = Some(path.clone());
            return self.started(path, Duration::ZERO);
        }
        if !forward {
            self.seek(Duration::ZERO);
        }
        Task::none()
    }

    pub fn cycle_repeat(&mut self) {
        self.state.repeat = match self.state.repeat {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        };
        self.queue.set_repeat(self.state.repeat);
        self.preload();
    }

    pub fn poll(&mut self) -> (Task<Message>, bool) {
        let Some(engine) = self.engine.clone() else {
            return (Task::none(), false);
        };
        let mut cover_changed = false;
        let mut track_changed = false;
        loop {
            match engine.try_event() {
                Ok(None) => break,
                Err(error) => {
                    self.error.get_or_insert_with(|| error.to_string());
                    self.stopped();
                    break;
                }
                Ok(Some(AudioEvent::Snapshot(snapshot))) => {
                    if snapshot.track == self.state.track
                        && snapshot.state == PlaybackState::Playing
                    {
                        self.starting = false;
                    }
                }
                Ok(Some(AudioEvent::TrackChanged(path))) => {
                    self.applied_replay_gain =
                        if self.preload.sent.as_deref() == Some(path.as_path()) {
                            self.preload.replay_gain
                        } else {
                            f32::NAN
                        };
                    // A change of shuffle or repeat can arrive after the decoder
                    // has already buffered the old successor's first samples.
                    if self.queue.peek_next() != Some(&path) {
                        if self.queue.peek_next().is_some() {
                            return (self.navigate(true), true);
                        }
                        self.send(AudioCommand::Stop);
                        self.stopped();
                        return (Task::none(), false);
                    }
                    self.starting = false;
                    self.queue.next_track();
                    if self.library.selected == self.state.track {
                        self.library.selected = Some(path.clone());
                    }
                    self.preload = Preload::default();
                    self.state.track = Some(path);
                    self.state.position = Duration::ZERO;
                    self.engine_duration = None;
                    self.preview = None;
                    self.preload();
                    cover_changed = true;
                    track_changed = true;
                }
                // The engine filters superseded events. Short tracks can finish
                // before the first position snapshot reaches this window.
                Ok(Some(AudioEvent::EndOfTrack)) => {
                    let missed_preload =
                        self.preload.retry && self.playback == PlaybackState::Playing;
                    self.stopped();
                    if missed_preload {
                        return (self.navigate(true), true);
                    }
                }
                Ok(Some(AudioEvent::Error(error))) => {
                    if matches!(
                        error,
                        AudioError::StreamFailed
                            | AudioError::Output(_)
                            | AudioError::NoOutputDevice
                            | AudioError::UnsupportedOutput
                    ) {
                        let snap = engine.snapshot();
                        if snap.track == self.state.track {
                            self.state.position = snap.position;
                        }
                        self.error = Some(error.to_string());
                        self.disconnected();
                        continue;
                    }
                    if let AudioError::Open { path, .. } | AudioError::Decode { path, .. } = &error
                        && self.state.track.as_ref() != Some(path)
                    {
                        // Preload failures must not stop the current track. A
                        // failure from a superseded Play request is stale.
                        if self.preload.sent.as_ref() == Some(path) {
                            self.preload.sent = None;
                            self.preload.replay_gain = 1.0;
                            self.error = Some(error.to_string());
                        }
                        continue;
                    }
                    self.error = Some(error.to_string());
                    if self.starting {
                        self.send(AudioCommand::Stop);
                        self.stopped();
                    }
                }
            }
        }
        let task = if cover_changed {
            self.sync_replay_gain();
            self.load_cover()
        } else {
            Task::none()
        };
        if self.preload.retry {
            self.preload();
        }
        if self.playback != PlaybackState::Playing {
            return (task, track_changed);
        }
        let snapshot = engine.snapshot();
        if snapshot.track == self.state.track && snapshot.state == PlaybackState::Playing {
            self.starting = false;
            self.state.position = snapshot.position;
            self.engine_duration = snapshot.duration;
        } else if !self.starting && snapshot.state == PlaybackState::Stopped {
            self.stopped();
        }
        (task, track_changed)
    }
}
