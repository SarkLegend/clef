use cpal::{FromSample, SampleFormat, SizedSample, traits::DeviceTrait};
use ringbuf::{
    HeapCons, HeapProd, HeapRb,
    traits::{Consumer, Observer, Producer, Split},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};

use crate::{
    AudioError,
    eq::{EqParams, Equalizer, fade_frames},
};

pub(crate) struct Clock {
    playing: AtomicBool,
    gain: AtomicU32,
    next_gain: AtomicU32,
    next_gain_at: AtomicU64,
    read: AtomicU64,
    discard_before: AtomicU64,
    failed: AtomicBool,
}

impl Clock {
    fn new(gain: f32) -> Self {
        Self {
            playing: AtomicBool::new(false),
            gain: AtomicU32::new(gain.to_bits()),
            next_gain: AtomicU32::new(gain.to_bits()),
            next_gain_at: AtomicU64::new(u64::MAX),
            read: AtomicU64::new(0),
            discard_before: AtomicU64::new(0),
            failed: AtomicBool::new(false),
        }
    }

    pub fn report_error(&self, kind: cpal::ErrorKind) {
        if !matches!(
            kind,
            cpal::ErrorKind::Xrun
                | cpal::ErrorKind::RealtimeDenied
                | cpal::ErrorKind::DeviceChanged
        ) {
            self.failed.store(true, Ordering::Release);
        }
    }

    pub fn take_failed(&self) -> bool {
        self.failed.swap(false, Ordering::AcqRel)
    }

    pub fn consumed(&self) -> u64 {
        self.read.load(Ordering::Acquire)
    }

    pub fn gains(&self) -> (f32, f32, u64) {
        let next_at = self.next_gain_at.load(Ordering::Acquire);
        let gain = f32::from_bits(self.gain.load(Ordering::Acquire));
        let next_gain = if next_at != u64::MAX {
            f32::from_bits(self.next_gain.load(Ordering::Acquire))
        } else {
            gain
        };
        (gain, next_gain, next_at)
    }

    #[cfg(test)]
    pub fn gain(&self) -> f32 {
        let (gain, next_gain, next_at) = self.gains();
        if next_at != u64::MAX && self.consumed() >= next_at {
            next_gain
        } else {
            gain
        }
    }
}

pub(crate) struct Writer {
    producer: HeapProd<[f32; 2]>,
    pub clock: Arc<Clock>,
    pub eq: Arc<EqParams>,
    pub written: u64,
}

pub(crate) struct Output {
    consumer: HeapCons<[f32; 2]>,
    pub clock: Arc<Clock>,
    eq: Arc<EqParams>,
    equalizer: Equalizer,
    read: u64,
    fade_frames: u32,
    was_playing: bool,
    last_frame: [f32; 2],
    fade_in_from: [f32; 2],
    fade_in_pos: u32,
    fade_in_len: u32,
    fade_out_from: [f32; 2],
    fade_out_pos: u32,
    fade_out_len: u32,
}

impl Writer {
    pub fn new(capacity: usize, sample_rate: u32) -> (Self, Output) {
        Self::with_shared(capacity, sample_rate, 1.0, Arc::new(EqParams::new()))
    }

    pub fn with_shared(
        capacity: usize,
        sample_rate: u32,
        volume: f32,
        eq: Arc<EqParams>,
    ) -> (Self, Output) {
        let (producer, consumer) = HeapRb::new(capacity).split();
        let clock = Arc::new(Clock::new(volume));
        let output = Output {
            consumer,
            clock: clock.clone(),
            eq: eq.clone(),
            equalizer: Equalizer::new(sample_rate),
            read: 0,
            fade_frames: fade_frames(sample_rate),
            was_playing: false,
            last_frame: [0.0, 0.0],
            fade_in_from: [0.0, 0.0],
            fade_in_pos: 0,
            fade_in_len: 0,
            fade_out_from: [0.0, 0.0],
            fade_out_pos: 0,
            fade_out_len: 0,
        };
        (
            Self {
                producer,
                clock,
                eq,
                written: 0,
            },
            output,
        )
    }

    #[cfg(test)]
    pub fn push(&mut self, frame: [f32; 2]) {
        if self.producer.try_push(frame).is_ok() {
            self.written += 1;
        }
    }

    pub fn push_slice(&mut self, frames: &[[f32; 2]]) -> usize {
        let pushed = self.producer.push_slice(frames);
        self.written = self.written.saturating_add(pushed as u64);
        pushed
    }

    pub fn discard(&self) {
        self.clock
            .discard_before
            .store(self.written, Ordering::Release);
    }

    pub fn play(&self, playing: bool) {
        self.clock.playing.store(playing, Ordering::Release);
    }

    pub fn set_gain(&self, gain: f32) {
        self.clock.gain.store(gain.to_bits(), Ordering::Release);
    }

    pub fn set_next_gain(&self, at: u64, gain: f32) {
        self.clock
            .next_gain
            .store(gain.to_bits(), Ordering::Release);
        self.clock.next_gain_at.store(at, Ordering::Release);
    }

    pub fn clear_next_gain(&self) {
        self.clock.next_gain_at.store(u64::MAX, Ordering::Release);
    }

    pub fn commit_next_gain(&self, gain: f32) {
        // Store the active gain before clearing next_gain_at so an Acquire reader
        // always observes the committed value once next_gain_at is u64::MAX.
        self.clock.gain.store(gain.to_bits(), Ordering::Release);
        self.clock.next_gain_at.store(u64::MAX, Ordering::Release);
    }

    #[cfg(test)]
    pub fn set_volume(&self, volume: f32) {
        self.set_gain(volume);
    }

    pub fn vacant(&self) -> usize {
        self.producer.vacant_len()
    }
}

impl Output {
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.equalizer.set_sample_rate(sample_rate);
        self.fade_frames = fade_frames(sample_rate);
    }

    pub fn connect(
        mut self,
        device: &cpal::Device,
        supported: &cpal::SupportedStreamConfig,
    ) -> Result<cpal::Stream, AudioError> {
        let config = supported.config();
        let channels = usize::from(config.channels);
        self.set_sample_rate(supported.sample_rate());
        self.equalizer.sync(&self.eq);
        let render: fn(&mut Self, &mut cpal::Data, usize) = match supported.sample_format() {
            SampleFormat::F32 => Self::render_data::<f32>,
            SampleFormat::F64 => Self::render_data::<f64>,
            SampleFormat::I8 => Self::render_data::<i8>,
            SampleFormat::I16 => Self::render_data::<i16>,
            SampleFormat::I24 => Self::render_data::<cpal::I24>,
            SampleFormat::I32 => Self::render_data::<i32>,
            SampleFormat::I64 => Self::render_data::<i64>,
            SampleFormat::U8 => Self::render_data::<u8>,
            SampleFormat::U16 => Self::render_data::<u16>,
            SampleFormat::U24 => Self::render_data::<cpal::U24>,
            SampleFormat::U32 => Self::render_data::<u32>,
            SampleFormat::U64 => Self::render_data::<u64>,
            _ => return Err(AudioError::UnsupportedOutput),
        };
        let clock = self.clock.clone();
        Ok(device.build_output_stream_raw(
            config,
            supported.sample_format(),
            move |data, _| render(&mut self, data, channels),
            move |error| clock.report_error(error.kind()),
            None,
        )?)
    }

    fn render_data<T: SizedSample + FromSample<f32>>(
        &mut self,
        data: &mut cpal::Data,
        channels: usize,
    ) {
        if let Some(samples) = data.as_slice_mut::<T>() {
            self.render(samples, channels);
        } else {
            self.clock.report_error(cpal::ErrorKind::UnsupportedConfig);
        }
    }

    pub fn render<T: SizedSample + FromSample<f32>>(&mut self, data: &mut [T], channels: usize) {
        let Some(slots) = data.len().checked_div(channels) else {
            data.fill(T::EQUILIBRIUM);
            self.clock.read.store(self.read, Ordering::Release);
            return;
        };
        // Take a bounded view before reading the discard marker. A concurrent seek
        // cannot mix frames from its new timeline into this callback.
        let available = self.consumer.occupied_len();
        let discard = self.clock.discard_before.load(Ordering::Acquire);
        let count = usize::try_from(discard.saturating_sub(self.read)).unwrap_or(usize::MAX);
        // Frames are Copy, so ringbuf advances its read index in constant time.
        let skipped = self.consumer.skip(count);
        if skipped > 0 {
            self.equalizer.reset_state();
        }
        self.read = self.read.saturating_add(skipped as u64);

        self.equalizer.sync(&self.eq);
        let playing = self.clock.playing.load(Ordering::Acquire);
        let convert = |sample: f32| match T::FORMAT {
            SampleFormat::F32 | SampleFormat::F64 => T::from_sample(sample),
            // dasp's packed 24-bit conversions require values strictly below +1.
            SampleFormat::I24 | SampleFormat::U24 => {
                T::from_sample(sample.clamp(-1.0, 1.0f32.next_down()))
            }
            _ => T::from_sample(sample.clamp(-1.0, 1.0)),
        };
        let write_frame = |dest: &mut [T], out: [f32; 2]| match dest {
            [mono] => *mono = convert(out[0].midpoint(out[1])),
            [left, right] => {
                *left = convert(out[0]);
                *right = convert(out[1]);
            }
            [left, right, extra @ ..] => {
                *left = convert(out[0]);
                *right = convert(out[1]);
                extra.fill(T::EQUILIBRIUM);
            }
            [] => {}
        };

        if playing {
            if !self.was_playing || skipped > 0 {
                self.fade_out_len = 0;
                self.fade_out_pos = 0;
                self.fade_in_from = self.last_frame;
                self.fade_in_pos = 0;
                self.fade_in_len = self.fade_frames;
            }
            self.was_playing = true;
            let (base_gain, next_gain, next_gain_at) = self.clock.gains();
            let to_render = slots.min(available.saturating_sub(skipped));
            let (slice_a, slice_b) = self.consumer.as_slices();
            let mut src_iter = slice_a.iter().chain(slice_b.iter()).take(to_render);
            let mut rendered = 0_usize;
            let mut last_out = self.last_frame;

            // Phase 1: micro fade-in after start, resume, or seek.
            if self.fade_in_pos < self.fade_in_len && to_render > 0 {
                let fade_budget = (self.fade_in_len - self.fade_in_pos) as usize;
                let fade_end = to_render.min(fade_budget);
                let fade_len = self.fade_in_len;
                let fade_from = self.fade_in_from;
                for dest in data.chunks_exact_mut(channels).take(fade_end) {
                    let Some(&frame) = src_iter.next() else {
                        break;
                    };
                    let frame_gain = if self.read.saturating_add(rendered as u64) >= next_gain_at {
                        next_gain
                    } else {
                        base_gain
                    };
                    let [el, er] = self.equalizer.process_frame(frame);
                    let target = [el * frame_gain, er * frame_gain];
                    #[allow(
                        clippy::cast_precision_loss,
                        reason = "fade_frames is bounded to ~5 ms of audio samples"
                    )]
                    let alpha = (self.fade_in_pos + 1) as f32 / fade_len as f32;
                    self.fade_in_pos += 1;
                    let out = [
                        fade_from[0] + (target[0] - fade_from[0]) * alpha,
                        fade_from[1] + (target[1] - fade_from[1]) * alpha,
                    ];
                    last_out = out;
                    write_frame(dest, out);
                    rendered += 1;
                }
            }

            // Phase 2: steady-state playing loop with no fade or pause branches.
            let steady_count = to_render.saturating_sub(rendered);
            if steady_count > 0 {
                let bypass_eq = self.equalizer.is_settled_bypass();
                if bypass_eq {
                    self.equalizer.mark_processed();
                }
                let steady_start = self.read.saturating_add(rendered as u64);
                let before_boundary = usize::try_from(next_gain_at.saturating_sub(steady_start))
                    .unwrap_or(usize::MAX)
                    .min(steady_count);
                for (chunk_len, gain) in [
                    (before_boundary, base_gain),
                    (steady_count - before_boundary, next_gain),
                ] {
                    if chunk_len == 0 {
                        continue;
                    }
                    let start = rendered * channels;
                    let end = (rendered + chunk_len) * channels;
                    let steady_data = &mut data[start..end];
                    if channels == 2 {
                        if bypass_eq {
                            for pair in steady_data.as_chunks_mut::<2>().0 {
                                let Some(&frame) = src_iter.next() else {
                                    break;
                                };
                                let out = [frame[0] * gain, frame[1] * gain];
                                last_out = out;
                                pair[0] = convert(out[0]);
                                pair[1] = convert(out[1]);
                                rendered += 1;
                            }
                        } else {
                            for pair in steady_data.as_chunks_mut::<2>().0 {
                                let Some(&frame) = src_iter.next() else {
                                    break;
                                };
                                let [el, er] = self.equalizer.process_frame(frame);
                                let out = [el * gain, er * gain];
                                last_out = out;
                                pair[0] = convert(out[0]);
                                pair[1] = convert(out[1]);
                                rendered += 1;
                            }
                        }
                    } else if bypass_eq {
                        for dest in steady_data.chunks_exact_mut(channels) {
                            let Some(&frame) = src_iter.next() else {
                                break;
                            };
                            let out = [frame[0] * gain, frame[1] * gain];
                            last_out = out;
                            write_frame(dest, out);
                            rendered += 1;
                        }
                    } else {
                        for dest in steady_data.chunks_exact_mut(channels) {
                            let Some(&frame) = src_iter.next() else {
                                break;
                            };
                            let [el, er] = self.equalizer.process_frame(frame);
                            let out = [el * gain, er * gain];
                            last_out = out;
                            write_frame(dest, out);
                            rendered += 1;
                        }
                    }
                }
            }

            if rendered > 0 {
                let _ = self.consumer.skip(rendered);
                self.read = self.read.saturating_add(rendered as u64);
                self.last_frame = [sanitize(last_out[0]), sanitize(last_out[1])];
            }
            if rendered < slots {
                self.last_frame = [0.0, 0.0];
            }
            let filled = rendered * channels;
            if filled < data.len() {
                data[filled..].fill(T::EQUILIBRIUM);
            }
        } else {
            if self.was_playing {
                self.was_playing = false;
                self.fade_in_len = 0;
                self.fade_in_pos = 0;
                if self.last_frame != [0.0, 0.0] {
                    self.fade_out_from = self.last_frame;
                    self.fade_out_pos = 0;
                    self.fade_out_len = self.fade_frames;
                }
            }
            if self.fade_out_pos < self.fade_out_len {
                let mut rendered = 0_usize;
                for dest in data.chunks_exact_mut(channels) {
                    if self.fade_out_pos >= self.fade_out_len {
                        break;
                    }
                    self.fade_out_pos += 1;
                    #[allow(
                        clippy::cast_precision_loss,
                        reason = "fade_frames is bounded to ~5 ms of audio samples"
                    )]
                    let remain =
                        (self.fade_out_len - self.fade_out_pos) as f32 / self.fade_out_len as f32;
                    let out = [
                        self.fade_out_from[0] * remain,
                        self.fade_out_from[1] * remain,
                    ];
                    self.last_frame = out;
                    write_frame(dest, out);
                    rendered += 1;
                }
                if self.fade_out_pos >= self.fade_out_len {
                    self.last_frame = [0.0, 0.0];
                }
                let filled = rendered * channels;
                if filled < data.len() {
                    data[filled..].fill(T::EQUILIBRIUM);
                }
            } else {
                data.fill(T::EQUILIBRIUM);
            }
        }
        self.clock.read.store(self.read, Ordering::Release);
    }
}

fn sanitize(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}
