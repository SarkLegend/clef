use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, TrySendError, bounded};
use player_core::EqSettings;

use crate::{
    AudioCommand, AudioError, AudioEvent, PlaybackSnapshot,
    eq::EqParams,
    output::Output,
    pipeline::{Pipeline, Status},
};

/// Owns the decoder and output stream. Send commands and drain events from the UI.
pub struct AudioEngine {
    commands: Sender<Request>,
    events: Receiver<(u64, AudioEvent)>,
    generation: AtomicU64,
    status: Arc<Status>,
    eq: Arc<EqParams>,
    closing: Arc<AtomicBool>,
    // Drop both channel endpoints before joining, even if the event queue filled.
    _worker: Worker,
}

// A restart must not leave the UI paused while the decoder starts playing
// because only the first of several independent commands fit in the queue.
pub(crate) enum Request {
    Single(AudioCommand),
    Restart {
        path: PathBuf,
        position: Duration,
        paused: bool,
    },
}

pub(crate) type StreamOpener =
    Box<dyn FnMut(&mut Pipeline) -> Result<Box<dyn StreamTrait + Send>, AudioError> + Send>;

struct Worker(Option<thread::JoinHandle<()>>);

impl Drop for AudioEngine {
    fn drop(&mut self) {
        // Skip any queued file opens. Dropping the endpoints also wakes a
        // worker waiting for a command or blocked on a full event queue.
        self.closing.store(true, Ordering::Release);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(worker) = self.0.take() {
            let _ = worker.join();
        }
    }
}

impl AudioEngine {
    /// Open the default device once and keep it running across gapless transitions.
    ///
    /// # Errors
    /// Reports unavailable or unsupported devices, stream setup and thread creation failures.
    pub fn new() -> Result<Self, AudioError> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or(AudioError::NoOutputDevice)?;
        let config = device.default_output_config()?;
        if config.sample_rate() == 0 || config.channels() == 0 {
            return Err(AudioError::UnsupportedOutput);
        }
        let (engine, ()) = Self::launch(
            config.sample_rate(),
            |output| {
                let stream: Box<dyn StreamTrait + Send> =
                    Box::new(output.connect(&device, &config)?);
                Ok((Some(stream), ()))
            },
            Some(Box::new(open_default_stream)),
        )?;
        Ok(engine)
    }

    #[cfg(test)]
    pub(crate) fn spawn(rate: u32) -> Result<(Self, Output), AudioError> {
        Self::launch(rate, |output| Ok((None, output)), None)
    }

    #[cfg(test)]
    pub(crate) fn spawn_recoverable(
        rate: u32,
        stream: Box<dyn StreamTrait + Send>,
        opener: StreamOpener,
    ) -> Result<(Self, Output), AudioError> {
        Self::launch(rate, |output| Ok((Some(stream), output)), Some(opener))
    }

    fn launch<T>(
        rate: u32,
        connect: impl FnOnce(Output) -> Result<(Option<Box<dyn StreamTrait + Send>>, T), AudioError>,
        opener: Option<StreamOpener>,
    ) -> Result<(Self, T), AudioError> {
        let (commands, rx) = bounded(32);
        let (tx, events) = bounded(64);
        // Buffer a quarter second of stereo PCM, independent of the device period.
        let (pipeline, output) = Pipeline::new(rate, (rate as usize / 4).max(1), tx);
        let (stream, result) = connect(output)?;
        let status = pipeline.status.clone();
        let eq = pipeline.eq_params();
        let closing = Arc::new(AtomicBool::new(false));
        let shutdown = closing.clone();
        let worker = thread::Builder::new()
            .name("audio-decoder".into())
            .spawn(move || {
                run(pipeline, &rx, stream, opener, &shutdown);
            })
            .map_err(AudioError::Thread)?;
        Ok((
            Self {
                commands,
                events,
                generation: AtomicU64::new(0),
                status,
                eq,
                closing,
                _worker: Worker(Some(worker)),
            },
            result,
        ))
    }

    /// Enqueue without waiting. Play and Stop supersede pending playback events.
    ///
    /// # Errors
    /// Returns `QueueFull` or `Disconnected` if the command could not be accepted.
    pub fn send(&self, command: AudioCommand) -> Result<(), AudioError> {
        self.enqueue(Request::Single(command))
    }

    /// Queue Play, an optional absolute seek, and the desired pause state as
    /// one operation. No audio is pumped between these steps.
    ///
    /// # Errors
    /// Returns `QueueFull` or `Disconnected` if the request could not be accepted.
    pub fn play_at(
        &self,
        path: PathBuf,
        position: Duration,
        paused: bool,
    ) -> Result<(), AudioError> {
        self.enqueue(Request::Restart {
            path,
            position,
            paused,
        })
    }

    fn enqueue(&self, request: Request) -> Result<(), AudioError> {
        let replaces = match &request {
            Request::Single(command) => command.replaces_playback(),
            Request::Restart { .. } => true,
        };
        self.commands
            .try_send(request)
            .map_err(|error| match error {
                TrySendError::Full(_) => AudioError::QueueFull,
                TrySendError::Disconnected(_) => AudioError::Disconnected,
            })?;
        if replaces {
            self.generation.fetch_add(1, Ordering::Release);
        }
        Ok(())
    }

    /// Drain the latest selection's events in order until this returns `Ok(None)`.
    ///
    /// # Errors
    /// Returns `Disconnected` after the decoder exits and its events are drained.
    pub fn try_event(&self) -> Result<Option<AudioEvent>, AudioError> {
        loop {
            match self.events.try_recv() {
                Ok((generation, event)) => {
                    if generation == self.generation.load(Ordering::Acquire)
                        || matches!(
                            event,
                            AudioEvent::Error(
                                AudioError::StreamFailed
                                    | AudioError::Output(_)
                                    | AudioError::NoOutputDevice
                                    | AudioError::UnsupportedOutput
                            )
                        )
                    {
                        return Ok(Some(event));
                    }
                }
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => return Err(AudioError::Disconnected),
            }
        }
    }

    /// Read current metadata and position without a round trip to the decoder.
    #[must_use]
    pub fn snapshot(&self) -> PlaybackSnapshot {
        self.status.snapshot()
    }

    #[cfg(test)]
    pub(crate) fn sample_rate(&self) -> u32 {
        self.status.sample_rate()
    }

    /// Update the real-time equalizer without blocking or using the command queue.
    pub fn set_eq(&self, settings: &EqSettings) {
        self.eq.store(settings);
    }
}

fn open_default_stream(pipeline: &mut Pipeline) -> Result<Box<dyn StreamTrait + Send>, AudioError> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or(AudioError::NoOutputDevice)?;
    let config = device.default_output_config()?;
    let rate = config.sample_rate();
    if rate == 0 || config.channels() == 0 {
        return Err(AudioError::UnsupportedOutput);
    }
    let output = pipeline.rebuild(rate, (rate as usize / 4).max(1))?;
    Ok(Box::new(output.connect(&device, &config)?))
}

fn drain_duration(stream: Option<&(dyn StreamTrait + Send)>, rate: u32) -> Duration {
    stream
        .and_then(|s| s.buffer_size().ok())
        .map_or(Duration::from_millis(100), |frames| {
            Duration::from_secs_f64(3.0 * f64::from(frames) / f64::from(rate.max(1)))
                .clamp(Duration::from_millis(100), Duration::from_secs(1))
        })
}

pub(crate) fn run(
    mut pipeline: Pipeline,
    commands: &Receiver<Request>,
    mut stream: Option<Box<dyn StreamTrait + Send>>,
    mut opener: Option<StreamOpener>,
    closing: &AtomicBool,
) {
    let mut running = false;
    let mut can_pause = true;
    // The last callback copies PCM before the host submits its buffer. Keep
    // rendering silence for at least three estimated periods before pausing.
    // Commands interrupt this grace period, including an immediate restart.
    let mut drain = drain_duration(stream.as_deref(), pipeline.sample_rate());
    let mut wait = Duration::ZERO;
    while !closing.load(Ordering::Acquire) {
        if pipeline.stream_failed() {
            stream = None;
            running = false;
            can_pause = true;
            continue;
        }
        let command = if pipeline.playing() && (stream.is_some() || opener.is_none()) {
            commands.recv_timeout(wait)
        } else if running && can_pause && stream.is_some() {
            commands.recv_timeout(drain)
        } else {
            // Idle or disconnected playback has no deadline. Wait for a command.
            commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match command {
            Ok(command) => {
                if closing.load(Ordering::Acquire) {
                    return;
                }
                if pipeline.stream_failed() {
                    stream = None;
                    running = false;
                    can_pause = true;
                }
                match command {
                    Request::Single(AudioCommand::Reconnect) => {
                        if let Some(open) = opener.as_mut() {
                            stream = None;
                            running = false;
                            can_pause = true;
                            match open(&mut pipeline) {
                                Ok(new_stream) => {
                                    drain = drain_duration(
                                        Some(new_stream.as_ref()),
                                        pipeline.sample_rate(),
                                    );
                                    stream = Some(new_stream);
                                }
                                Err(error) => pipeline.emit_error(error),
                            }
                        }
                        continue;
                    }
                    Request::Single(command) => {
                        if stream.is_none()
                            && matches!(command, AudioCommand::Play(_) | AudioCommand::Resume)
                            && let Some(open) = opener.as_mut()
                        {
                            match open(&mut pipeline) {
                                Ok(new_stream) => {
                                    running = false;
                                    can_pause = true;
                                    drain = drain_duration(
                                        Some(new_stream.as_ref()),
                                        pipeline.sample_rate(),
                                    );
                                    stream = Some(new_stream);
                                }
                                Err(error) => {
                                    if command.replaces_playback() {
                                        pipeline.advance_generation();
                                    }
                                    pipeline.emit_error(error);
                                    continue;
                                }
                            }
                        }
                        pipeline.command(command);
                    }
                    Request::Restart {
                        path,
                        position,
                        paused,
                    } => {
                        if stream.is_none()
                            && !paused
                            && let Some(open) = opener.as_mut()
                        {
                            match open(&mut pipeline) {
                                Ok(new_stream) => {
                                    running = false;
                                    can_pause = true;
                                    drain = drain_duration(
                                        Some(new_stream.as_ref()),
                                        pipeline.sample_rate(),
                                    );
                                    stream = Some(new_stream);
                                }
                                Err(error) => {
                                    pipeline.advance_generation();
                                    pipeline.emit_error(error);
                                    continue;
                                }
                            }
                        }
                        pipeline.command(AudioCommand::Play(path));
                        if !position.is_zero() {
                            pipeline.command(AudioCommand::Seek(position));
                        }
                        if paused {
                            pipeline.command(AudioCommand::Pause);
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) if !pipeline.playing() => {
                if let Some(active) = stream.as_deref() {
                    match active.pause() {
                        Ok(()) => running = false,
                        Err(error) if error.kind() == cpal::ErrorKind::UnsupportedOperation => {
                            can_pause = false;
                        }
                        Err(error) => {
                            stream = None;
                            running = false;
                            can_pause = true;
                            pipeline.stream_lost(error.into());
                        }
                    }
                }
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        wait = if pipeline.playing() && pipeline.pump() {
            Duration::ZERO
        } else {
            Duration::from_millis(4)
        };
        if let Some(active) = stream.as_deref()
            && pipeline.playing()
            && !running
        {
            if let Err(error) = active.play() {
                stream = None;
                running = false;
                can_pause = true;
                pipeline.stream_lost(error.into());
            } else {
                running = true;
            }
        }
    }
}
