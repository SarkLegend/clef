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
    eq::{EqParams, Equalizer},
};

#[derive(Default)]
pub(crate) struct Clock {
    playing: AtomicBool,
    gain: AtomicU32,
    read: AtomicU64,
    discard_before: AtomicU64,
    failed: AtomicBool,
}

impl Clock {
    pub fn report_error(&self, kind: cpal::ErrorKind) {
        if kind != cpal::ErrorKind::Xrun {
            self.failed.store(true, Ordering::Release);
        }
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub fn consumed(&self) -> u64 {
        self.read.load(Ordering::Acquire)
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.gain.load(Ordering::Relaxed))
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
}

impl Writer {
    pub fn new(capacity: usize, sample_rate: u32) -> (Self, Output) {
        let (producer, consumer) = HeapRb::new(capacity).split();
        let clock = Arc::new(Clock {
            gain: AtomicU32::new(1.0f32.to_bits()),
            ..Clock::default()
        });
        let eq = Arc::new(EqParams::new());
        let output = Output {
            consumer,
            clock: clock.clone(),
            eq: eq.clone(),
            equalizer: Equalizer::new(sample_rate),
            read: 0,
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

    pub fn push(&mut self, frame: [f32; 2]) {
        if self.producer.try_push(frame).is_ok() {
            self.written += 1;
        }
    }

    pub fn discard(&self) {
        self.clock
            .discard_before
            .store(self.written, Ordering::Release);
    }

    pub fn play(&self, playing: bool) {
        self.clock.playing.store(playing, Ordering::Release);
    }

    pub fn set_volume(&self, volume: f32) {
        self.clock.gain.store(volume.to_bits(), Ordering::Relaxed);
    }

    pub fn vacant(&self) -> usize {
        self.producer.vacant_len()
    }
}

impl Output {
    pub fn connect(
        mut self,
        device: &cpal::Device,
        supported: &cpal::SupportedStreamConfig,
    ) -> Result<cpal::Stream, AudioError> {
        let config = supported.config();
        let channels = usize::from(config.channels);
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
        data.fill(T::EQUILIBRIUM);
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
        if channels != 0 && self.clock.playing.load(Ordering::Acquire) {
            let gain = self.clock.volume();
            let convert = |sample: f32| {
                let scaled = sample * gain;
                // dasp's packed 24-bit conversions require values strictly below +1.
                if matches!(T::FORMAT, SampleFormat::I24 | SampleFormat::U24) {
                    T::from_sample(scaled.clamp(-1.0, 1.0f32.next_down()))
                } else {
                    T::from_sample(scaled)
                }
            };
            for dest in data
                .chunks_exact_mut(channels)
                .take(available.saturating_sub(skipped))
            {
                let Some(frame) = self.consumer.try_pop() else {
                    break;
                };
                let [l, r] = self.equalizer.process_frame(frame);
                match dest {
                    [mono] => *mono = convert(l.midpoint(r)),
                    [left, right, ..] => {
                        *left = convert(l);
                        *right = convert(r);
                    }
                    [] => {}
                }
                self.read = self.read.saturating_add(1);
            }
        }
        self.clock.read.store(self.read, Ordering::Release);
    }
}
