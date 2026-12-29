use std::{sync::Arc, time::Duration};

use arc_swap::ArcSwap;
use crossbeam_channel::Sender;
use player_core::{PlaybackSnapshot, PlaybackState};

use crate::{
    AudioCommand, AudioError, AudioEvent,
    decode::Track,
    output::{Clock, Output, Writer},
};

struct Timeline {
    base: PlaybackSnapshot,
    origin: u64,
    clock: Arc<Clock>,
    rate: u32,
}

// Only the decoder publishes metadata. The audio callback touches the clock alone.
pub(crate) struct Status {
    current: ArcSwap<Timeline>,
}

fn frames_to_duration(frames: u64, rate: u32) -> Duration {
    let rate = u64::from(rate).max(1);
    Duration::from_secs(frames / rate)
        + Duration::from_nanos((frames % rate * 1_000_000_000 + rate / 2) / rate)
}

impl Status {
    pub fn snapshot(&self) -> PlaybackSnapshot {
        let timeline = self.current.load();
        let mut snapshot = timeline.base.clone();
        if snapshot.state != PlaybackState::Stopped {
            let frames = timeline.clock.consumed().saturating_sub(timeline.origin);
            let elapsed = frames_to_duration(frames, timeline.rate);
            snapshot.position = snapshot.position.saturating_add(elapsed);
            if let Some(duration) = snapshot.duration {
                snapshot.position = snapshot.position.min(duration);
            }
        }
        snapshot
    }

    #[cfg(test)]
    pub fn sample_rate(&self) -> u32 {
        self.current.load().rate
    }
}

const PUMP_BATCH: usize = 1024;

pub(crate) struct Pipeline {
    #[cfg(test)]
    pub(crate) writer: Writer,
    #[cfg(not(test))]
    writer: Writer,
    events: Sender<(u64, AudioEvent)>,
    generation: u64,
    pub status: Arc<Status>,
    rate: u32,
    state: PlaybackState,
    current: Option<Track>,
    origin: u64,
    offset: Duration,
    next: Option<Track>,
    // Absolute output frame where the successor starts, once queued.
    next_at: Option<u64>,
    volume: f32,
    replay_gain: f32,
    next_replay_gain: f32,
    exhausted: bool,
    scratch: Box<[[f32; 2]]>,
}

impl Pipeline {
    pub fn new(rate: u32, capacity: usize, events: Sender<(u64, AudioEvent)>) -> (Self, Output) {
        let (writer, output) = Writer::new(capacity, rate);
        let status = Arc::new(Status {
            current: ArcSwap::from_pointee(Timeline {
                base: PlaybackSnapshot {
                    state: PlaybackState::Stopped,
                    track: None,
                    position: Duration::ZERO,
                    duration: None,
                    volume: 1.0,
                },
                origin: 0,
                clock: writer.clock.clone(),
                rate,
            }),
        });
        (
            Self {
                writer,
                events,
                generation: 0,
                status,
                rate,
                state: PlaybackState::Stopped,
                current: None,
                origin: 0,
                offset: Duration::ZERO,
                next: None,
                next_at: None,
                volume: 1.0,
                replay_gain: 1.0,
                next_replay_gain: 1.0,
                exhausted: false,
                scratch: vec![[0.0; 2]; PUMP_BATCH].into_boxed_slice(),
            },
            output,
        )
    }

    fn current_position(&self) -> Duration {
        let frames = self.writer.clock.consumed().saturating_sub(self.origin);
        let position = self
            .offset
            .saturating_add(frames_to_duration(frames, self.rate));
        self.current
            .as_ref()
            .and_then(|t| t.duration)
            .map_or(position, |duration| position.min(duration))
    }

    fn publish(&self, event: Option<AudioEvent>) {
        self.status.current.store(Arc::new(Timeline {
            base: PlaybackSnapshot {
                state: self.state,
                track: self.current.as_ref().map(|t| t.path.clone()),
                position: self.offset,
                duration: self.current.as_ref().and_then(|t| t.duration),
                volume: self.volume,
            },
            origin: self.origin,
            clock: self.writer.clock.clone(),
            rate: self.rate,
        }));
        if let Some(event) = event {
            let _ = self.events.send((self.generation, event));
        }
        // Snapshots can be polled. Reserve space for track changes, errors, and EOF.
        if self.events.len() < self.events.capacity().unwrap_or_default() / 2 {
            let _ = self.events.try_send((
                self.generation,
                AudioEvent::Snapshot(self.status.snapshot()),
            ));
        }
    }

    fn reset(&mut self, current: Option<Track>) {
        self.writer.play(false);
        self.writer.discard();
        self.writer.clear_next_gain();
        self.current = current;
        self.origin = self.writer.written;
        self.offset = Duration::ZERO;
        self.next = None;
        self.next_at = None;
        self.next_replay_gain = 1.0;
        self.exhausted = false;
        self.state = if self.current.is_some() {
            PlaybackState::Playing
        } else {
            PlaybackState::Stopped
        };
    }

    pub fn stream_failed(&mut self) -> bool {
        if !self.writer.clock.take_failed() {
            return false;
        }
        self.stream_lost(AudioError::StreamFailed);
        true
    }

    pub fn stream_lost(&mut self, error: AudioError) {
        let position = self.current_position();
        self.writer.play(false);
        self.writer.discard();
        self.writer.clear_next_gain();
        self.origin = self.writer.written;
        self.offset = position;
        self.next_at = None;
        self.exhausted = false;
        self.state = PlaybackState::Stopped;
        self.publish(Some(AudioEvent::Error(error)));
    }

    pub fn advance_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn emit_error(&self, error: AudioError) {
        let _ = self
            .events
            .send((self.generation, AudioEvent::Error(error)));
    }

    pub fn rebuild(&mut self, new_rate: u32, capacity: usize) -> Result<Output, AudioError> {
        let combined_gain = self.volume * self.replay_gain;
        let eq = self.writer.eq.clone();
        let position = self.current_position();
        let (writer, output) = Writer::with_shared(capacity, new_rate, combined_gain, eq);
        self.writer = writer;
        self.rate = new_rate;
        self.origin = 0;
        self.offset = position;
        self.next_at = None;
        self.exhausted = false;
        let mut error = None;
        if let Some(track) = &mut self.current {
            track.set_output_rate(new_rate);
            if let Err(err) = track.seek(position) {
                self.reset(None);
                error = Some(err);
            }
        }
        if let Some(next) = &mut self.next {
            next.set_output_rate(new_rate);
            if let Err(err) = next.seek(Duration::ZERO) {
                self.next = None;
                self.next_replay_gain = 1.0;
                error = Some(err);
            }
        }
        self.writer.play(self.state == PlaybackState::Playing);
        self.publish(error.map(AudioEvent::Error));
        Ok(output)
    }

    pub fn fail(&mut self, error: AudioError) {
        self.reset(None);
        self.publish(Some(AudioEvent::Error(error)));
    }

    pub fn playing(&self) -> bool {
        self.state == PlaybackState::Playing
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    pub fn eq_params(&self) -> Arc<crate::eq::EqParams> {
        self.writer.eq.clone()
    }

    fn discard_preload(&mut self) -> Result<(), AudioError> {
        self.next = None;
        self.next_replay_gain = 1.0;
        if self.next_at.take().is_some() {
            let position = self.current_position();
            self.writer.discard();
            self.writer.clear_next_gain();
            self.origin = self.writer.written;
            self.offset = position;
            self.exhausted = false;
            if let Some(track) = &mut self.current
                && let Err(error) = track.seek(position)
            {
                self.exhausted = true;
                self.publish(None);
                return Err(error);
            }
            self.publish(None);
        }
        Ok(())
    }

    pub fn command(&mut self, command: AudioCommand) {
        self.progress();
        let replaces = command.replaces_playback();
        if replaces {
            self.advance_generation();
        }
        if let Err(error) = self.apply(command) {
            if replaces {
                self.fail(error);
            } else {
                let _ = self
                    .events
                    .send((self.generation, AudioEvent::Error(error)));
            }
        }
    }

    fn apply(&mut self, command: AudioCommand) -> Result<(), AudioError> {
        match command {
            AudioCommand::Play(path) => {
                // Silence the old selection even if opening its replacement is slow.
                self.writer.play(false);
                let mut track = Track::open(path, self.rate)?;
                track.prime()?;
                self.reset(Some(track));
            }
            AudioCommand::Pause if self.current.is_some() => self.state = PlaybackState::Paused,
            AudioCommand::Resume if self.current.is_some() => self.state = PlaybackState::Playing,
            AudioCommand::Stop => self.reset(None),
            AudioCommand::Seek(position) => {
                let Some(track) = &mut self.current else {
                    return Ok(());
                };
                let position = track.duration.map_or(position, |d| d.min(position));
                if self.next_at.is_some()
                    && let Some(next) = &mut self.next
                {
                    next.seek(Duration::ZERO)?;
                }
                track.seek(position)?;
                self.writer.discard();
                self.writer.clear_next_gain();
                self.origin = self.writer.written;
                self.offset = position;
                self.next_at = None;
                self.exhausted = false;
            }
            AudioCommand::SetVolume(gain) => {
                if !(0.0..=1.0).contains(&gain) {
                    return Err(AudioError::InvalidVolume(gain));
                }
                self.volume = gain;
                self.writer.set_gain(self.volume * self.replay_gain);
                if let Some(boundary) = self.next_at {
                    self.writer
                        .set_next_gain(boundary, self.volume * self.next_replay_gain);
                }
            }
            AudioCommand::SetReplayGain(gain) => {
                if !gain.is_finite() || !(0.0..=10.0).contains(&gain) {
                    return Err(AudioError::InvalidReplayGain(gain));
                }
                self.replay_gain = gain;
                self.writer.set_gain(self.volume * self.replay_gain);
            }
            AudioCommand::PreloadNext { path, replay_gain } => {
                if !replay_gain.is_finite() || !(0.0..=10.0).contains(&replay_gain) {
                    return Err(AudioError::InvalidReplayGain(replay_gain));
                }
                if self.current.is_none() {
                    return Ok(());
                }
                if self.next.as_ref().is_some_and(|next| next.path == path) {
                    self.next_replay_gain = replay_gain;
                    if let Some(boundary) = self.next_at {
                        self.writer
                            .set_next_gain(boundary, self.volume * self.next_replay_gain);
                    }
                    return Ok(());
                }
                self.discard_preload()?;
                let mut next = Track::open(path, self.rate)?;
                next.prime()?;
                self.next = Some(next);
                self.next_replay_gain = replay_gain;
                self.exhausted = false;
                return Ok(());
            }
            AudioCommand::CancelPreload => {
                self.discard_preload()?;
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.writer.play(self.state == PlaybackState::Playing);
        self.publish(None);
        Ok(())
    }

    fn progress(&mut self) {
        let consumed = self.writer.clock.consumed();
        if let Some(boundary) = self.next_at
            && consumed >= boundary
            && let Some(next) = self.next.take()
        {
            let path = next.path.clone();
            self.current = Some(next);
            self.origin = boundary;
            self.offset = Duration::ZERO;
            self.next_at = None;
            self.replay_gain = self.next_replay_gain;
            self.next_replay_gain = 1.0;
            self.writer.commit_next_gain(self.volume * self.replay_gain);
            self.publish(Some(AudioEvent::TrackChanged(path)));
        }
        if self.exhausted && consumed >= self.writer.written {
            self.reset(None);
            self.publish(Some(AudioEvent::EndOfTrack));
        }
    }

    // Work in bounded batches so transport commands can interrupt decoding.
    pub fn pump(&mut self) -> bool {
        self.progress();
        if self.current.is_none() || self.exhausted {
            return false;
        }
        let count = self.writer.vacant().min(PUMP_BATCH);
        let mut remaining = count;
        while remaining != 0 {
            let track = if self.next_at.is_some() {
                &mut self.next
            } else {
                &mut self.current
            };
            let Some(track) = track else { return false };
            match track.fill_frames(&mut self.scratch[..remaining]) {
                Ok(0) if self.next_at.is_none() && self.next.is_some() => {
                    let boundary = self.writer.written;
                    self.next_at = Some(boundary);
                    // Publish the transition gain before pushing any successor PCM.
                    self.writer
                        .set_next_gain(boundary, self.volume * self.next_replay_gain);
                }
                Ok(0) => {
                    self.exhausted = true;
                    self.progress();
                    return false;
                }
                Ok(n) => {
                    let pushed = self.writer.push_slice(&self.scratch[..n]);
                    remaining -= pushed;
                    if pushed == 0 {
                        break;
                    }
                }
                Err(error) => {
                    self.fail(error);
                    return false;
                }
            }
        }
        count > 0
    }
}
