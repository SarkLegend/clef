use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Duration,
};

use player_core::AudioFormat;
use symphonia::core::{
    audio::{Audio, AudioBuffer, GenericAudioBufferRef, conv::FromSample, sample::Sample},
    codecs::audio::{AudioDecoder, AudioDecoderOptions},
    errors::{Error, SeekErrorKind},
    formats::{
        FormatOptions, FormatReader, SeekMode, SeekTo, TrackType,
        probe::Hint,
        well_known::{
            FORMAT_ID_FLAC, FORMAT_ID_ISOMP4, FORMAT_ID_MP3, FORMAT_ID_OGG, FORMAT_ID_WAVE,
        },
    },
    io::{MediaSourceStream, MediaSourceStreamOptions},
    meta::MetadataOptions,
    units::{Duration as FrameDuration, Time, TimeBase, Timestamp},
};

use crate::AudioError;

const SINC_TAPS: usize = 16;
const SINC_HALF: usize = SINC_TAPS / 2;
const SINC_CENTER: usize = SINC_HALF - 1;
const SINC_LOOKAHEAD: usize = SINC_TAPS - 1 - SINC_CENTER;
const SINC_PHASES: usize = 128;

// 16-tap Blackman-windowed sinc polyphase resampler. Allocated lazily on the
// decoder thread only when input_rate != output_rate; never used on the callback.
struct SincResampler {
    input_rate: u32,
    output_rate: u32,
    weights: Box<[[f32; SINC_TAPS]]>,
    window: [[f32; 2]; SINC_TAPS],
    has_center: bool,
    lookahead: usize,
    phase: u64,
    eof_flushing: bool,
}

impl SincResampler {
    fn new(input_rate: u32, output_rate: u32) -> Self {
        let fc = if output_rate < input_rate {
            (f64::from(output_rate) / f64::from(input_rate)) * 0.95
        } else {
            1.0
        };
        let mut weights = Vec::with_capacity(SINC_PHASES + 1);
        #[allow(
            clippy::cast_precision_loss,
            reason = "Small fixed filter constants (SINC_TAPS=16, SINC_PHASES=128) are exact in f64"
        )]
        for p in 0..=SINC_PHASES {
            if p == 0 && (fc - 1.0).abs() < 1e-12 {
                let mut row = [0.0_f32; SINC_TAPS];
                row[SINC_CENTER] = 1.0;
                weights.push(row);
                continue;
            }
            let t = p as f64 / SINC_PHASES as f64;
            let mut raw = [0.0_f64; SINC_TAPS];
            let mut sum = 0.0_f64;
            for (i, slot) in raw.iter_mut().enumerate() {
                let k = (i as f64) - (SINC_CENTER as f64);
                let x = k - t;
                let u = x / (SINC_HALF as f64);
                let w = if u.abs() >= 1.0 {
                    0.0
                } else {
                    0.42 + 0.5 * (std::f64::consts::PI * u).cos()
                        + 0.08 * (std::f64::consts::TAU * u).cos()
                };
                let s = if (fc * x).abs() < 1e-12 {
                    1.0
                } else {
                    let arg = std::f64::consts::PI * fc * x;
                    arg.sin() / arg
                };
                let value = s * w;
                *slot = value;
                sum += value;
            }
            let inv = if sum.abs() > 1e-12 { 1.0 / sum } else { 1.0 };
            let mut row = [0.0_f32; SINC_TAPS];
            for (dst, &val) in row.iter_mut().zip(&raw) {
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "Normalized Blackman-sinc filter coefficients fit accurately in f32"
                )]
                {
                    *dst = (val * inv) as f32;
                }
            }
            weights.push(row);
        }
        Self {
            input_rate,
            output_rate,
            weights: weights.into_boxed_slice(),
            window: [[0.0; 2]; SINC_TAPS],
            has_center: false,
            lookahead: 0,
            phase: 0,
            eof_flushing: false,
        }
    }

    fn matches_rates(&self, input_rate: u32, output_rate: u32) -> bool {
        self.input_rate == input_rate && self.output_rate == output_rate
    }

    fn reset(&mut self) {
        self.window = [[0.0; 2]; SINC_TAPS];
        self.has_center = false;
        self.lookahead = 0;
        self.phase = 0;
        self.eof_flushing = false;
    }

    fn has_buffered(&self) -> bool {
        self.has_center
    }

    fn needs_prime(&self) -> bool {
        !self.eof_flushing && (!self.has_center || self.lookahead < SINC_LOOKAHEAD)
    }

    fn push_frame(&mut self, frame: [f32; 2]) {
        if !self.has_center {
            self.window[..=SINC_CENTER].fill(frame);
            self.has_center = true;
            self.lookahead = 0;
        } else if self.lookahead < SINC_LOOKAHEAD {
            self.window[SINC_CENTER + 1 + self.lookahead] = frame;
            self.lookahead += 1;
        } else {
            self.window.copy_within(1..SINC_TAPS, 0);
            self.window[SINC_TAPS - 1] = frame;
        }
    }

    fn mark_eof(&mut self) {
        if self.eof_flushing {
            return;
        }
        self.eof_flushing = true;
        if self.has_center {
            let last = self.window[SINC_CENTER + self.lookahead];
            let tail_start = SINC_CENTER + 1 + self.lookahead;
            if tail_start < SINC_TAPS {
                self.window[tail_start..].fill(last);
            }
        }
    }

    fn advance_eof(&mut self) {
        if !self.has_center {
            return;
        }
        if self.lookahead == 0 {
            self.has_center = false;
            return;
        }
        let last = self.window[SINC_TAPS - 1];
        self.window.copy_within(1..SINC_TAPS, 0);
        self.window[SINC_TAPS - 1] = last;
        self.lookahead -= 1;
    }

    fn pop_center(&mut self) -> Option<[f32; 2]> {
        if !self.has_center {
            return None;
        }
        let frame = self.window[SINC_CENTER];
        if self.lookahead == 0 {
            self.has_center = false;
            self.eof_flushing = false;
            self.phase = 0;
        } else {
            let last = self.window[SINC_TAPS - 1];
            self.window.copy_within(1..SINC_TAPS, 0);
            self.window[SINC_TAPS - 1] = last;
            self.lookahead -= 1;
        }
        Some(frame)
    }

    fn eval(&self) -> [f32; 2] {
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "phase is bounded below output_rate so frac is in [0.0, SINC_PHASES)"
        )]
        let (idx, alpha) = {
            let frac = (self.phase as f64 / f64::from(self.output_rate)) * (SINC_PHASES as f64);
            let idx = (frac as usize).min(SINC_PHASES - 1);
            (idx, (frac - idx as f64) as f32)
        };
        let w0 = &self.weights[idx];
        let w1 = &self.weights[idx + 1];
        let mut left = 0.0_f32;
        let mut right = 0.0_f32;
        for i in 0..SINC_TAPS {
            let w = w0[i] + (w1[i] - w0[i]) * alpha;
            let [l, r] = self.window[i];
            left += l * w;
            right += r * w;
        }
        [left, right]
    }
}

pub(crate) struct Track {
    pub path: PathBuf,
    pub duration: Option<Duration>,
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    id: u32,
    cursor: usize,
    buffered_frames: usize,
    time_base: Option<TimeBase>,
    seek_target: Option<Timestamp>,
    input_rate: u32,
    output_rate: u32,
    resampler: Option<SincResampler>,
    eof: bool,
}

fn decode_error(path: &Path, source: Error) -> AudioError {
    AudioError::Decode {
        path: path.to_owned(),
        source: Box::new(source),
    }
}

struct OpenedTrack {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    id: u32,
    time_base: Option<TimeBase>,
    duration: Option<Duration>,
}

fn open_reader(path: &Path) -> Result<OpenedTrack, AudioError> {
    let file = File::open(path).map_err(|source| AudioError::Open {
        path: path.to_owned(),
        source,
    })?;
    let Some(format) = AudioFormat::from_path(path) else {
        return Err(decode_error(
            path,
            Error::Unsupported("expected FLAC, MP3, WAV, OGG, or M4A"),
        ));
    };
    let expected = match format {
        AudioFormat::Flac => FORMAT_ID_FLAC,
        AudioFormat::Mp3 => FORMAT_ID_MP3,
        AudioFormat::Wav => FORMAT_ID_WAVE,
        AudioFormat::Ogg => FORMAT_ID_OGG,
        AudioFormat::M4a => FORMAT_ID_ISOMP4,
        AudioFormat::Opus => {
            return Err(decode_error(
                path,
                Error::Unsupported("expected FLAC, MP3, WAV, OGG, or M4A"),
            ));
        }
    };
    let mut hint = Hint::new();
    hint.with_extension(format.extension());
    let stream = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let reader = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| decode_error(path, e))?;
    if reader.format_info().format != expected {
        return Err(decode_error(
            path,
            Error::Unsupported("file format does not match extension"),
        ));
    }
    let track = reader
        .default_track(TrackType::Audio)
        .ok_or_else(|| decode_error(path, Error::Unsupported("no audio track")))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| decode_error(path, Error::Unsupported("no audio codec")))?;
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| decode_error(path, e))?;
    let id = track.id;
    let time_base = track.time_base;
    let duration = track
        .time_base
        .zip(track.duration)
        .and_then(|(base, length)| base.calc_duration(length))
        .and_then(|time| Duration::try_from_secs_f64(time.as_secs_f64()).ok());
    Ok(OpenedTrack {
        reader,
        decoder,
        id,
        time_base,
        duration,
    })
}

impl Track {
    pub fn open(path: PathBuf, output_rate: u32) -> Result<Self, AudioError> {
        let opened = open_reader(&path)?;
        Ok(Self {
            path,
            duration: opened.duration,
            id: opened.id,
            reader: opened.reader,
            decoder: opened.decoder,
            cursor: 0,
            buffered_frames: 0,
            time_base: opened.time_base,
            seek_target: None,
            input_rate: 0,
            output_rate,
            resampler: None,
            eof: false,
        })
    }

    pub fn set_output_rate(&mut self, output_rate: u32) {
        self.output_rate = output_rate;
        if let Some(resampler) = &mut self.resampler {
            resampler.phase = 0;
        }
    }

    pub fn seek(&mut self, position: Duration) -> Result<(), AudioError> {
        if self.duration.is_some_and(|duration| position >= duration) {
            // Some readers cannot seek beyond their last packet.
            self.reset_buffers();
            self.eof = true;
            return Ok(());
        }
        // Symphonia's ISO-MP4 demuxer drops its pending atom when hitting EOF,
        // so seeking afterwards fails with "no atom pending read". Reopen first.
        if self.eof && self.reader.format_info().format == FORMAT_ID_ISOMP4 {
            let opened = open_reader(&self.path)?;
            self.reader = opened.reader;
            self.decoder = opened.decoder;
            self.id = opened.id;
            self.time_base = opened.time_base;
            self.duration = opened.duration;
            self.eof = false;
        }
        let time = Time::try_from_nanos_u128(position.as_nanos())
            .ok_or_else(|| decode_error(&self.path, Error::Unsupported("position out of range")))?;
        let target = SeekTo::Time {
            time,
            track_id: Some(self.id),
        };
        let seeked = match self.reader.seek(SeekMode::Accurate, target) {
            Ok(seeked) => seeked,
            Err(Error::SeekError(SeekErrorKind::OutOfRange))
                if self.duration.is_none() || !position.is_zero() =>
            {
                self.reset_buffers();
                self.eof = true;
                return Ok(());
            }
            Err(error) => return Err(decode_error(&self.path, error)),
        };
        self.reset_buffers();
        // Record the target timestamp instead of assuming the very next packet
        // starts at `actual_ts`. Gapless decoders such as OGG Vorbis may emit an
        // empty priming packet after reset, and MP4 tracks can use a timescale
        // that differs from the decoded sample rate.
        self.seek_target = Some(seeked.required_ts);
        Ok(())
    }

    fn reset_buffers(&mut self) {
        self.decoder.reset();
        self.cursor = 0;
        self.buffered_frames = 0;
        if let Some(resampler) = &mut self.resampler {
            resampler.reset();
        }
        self.seek_target = None;
        self.eof = false;
    }

    fn ensure_resampler(&mut self) {
        if self
            .resampler
            .as_ref()
            .is_none_or(|r| !r.matches_rates(self.input_rate, self.output_rate))
        {
            let mut next = SincResampler::new(self.input_rate, self.output_rate);
            if let Some(old) = self.resampler.take() {
                next.has_center = old.has_center;
                next.lookahead = old.lookahead;
                next.window = old.window;
                next.eof_flushing = old.eof_flushing;
            }
            self.resampler = Some(next);
        }
    }

    pub fn prime(&mut self) -> Result<(), AudioError> {
        if self.cursor >= self.buffered_frames && !self.eof {
            self.decode_next_packet()?;
        }
        if self.input_rate != 0 && self.input_rate != self.output_rate {
            self.prime_resampler()?;
        }
        Ok(())
    }

    fn prime_resampler(&mut self) -> Result<(), AudioError> {
        self.ensure_resampler();
        loop {
            let needs_prime = self
                .resampler
                .as_ref()
                .is_some_and(SincResampler::needs_prime);
            if !needs_prime {
                break;
            }
            match self.read_frame()? {
                Some(frame) => {
                    if let Some(resampler) = &mut self.resampler {
                        resampler.push_frame(frame);
                    }
                }
                None => {
                    if let Some(resampler) = &mut self.resampler {
                        resampler.mark_eof();
                    }
                    break;
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn next_frame(&mut self) -> Result<Option<[f32; 2]>, AudioError> {
        let mut frame = [[0.0; 2]];
        if self.fill_frames(&mut frame)? == 1 {
            Ok(Some(frame[0]))
        } else {
            Ok(None)
        }
    }

    pub fn fill_frames(&mut self, out: &mut [[f32; 2]]) -> Result<usize, AudioError> {
        let mut written = 0;
        while written < out.len() {
            let has_buffered = self
                .resampler
                .as_ref()
                .is_some_and(SincResampler::has_buffered);
            if !has_buffered && self.cursor >= self.buffered_frames && !self.decode_next_packet()? {
                break;
            }

            if self.input_rate == self.output_rate {
                if let Some(resampler) = &mut self.resampler
                    && let Some(frame) = resampler.pop_center()
                {
                    out[written] = frame;
                    written += 1;
                    continue;
                }
                let avail = self.buffered_frames.saturating_sub(self.cursor);
                let take = (out.len() - written).min(avail);
                if take == 0 {
                    continue;
                }
                let copied = copy_stereo_from_generic(
                    &self.decoder.last_decoded(),
                    self.cursor,
                    &mut out[written..written + take],
                );
                self.cursor = self.cursor.saturating_add(copied);
                written += copied;
                if copied == 0 {
                    self.cursor = self.buffered_frames;
                }
                continue;
            }

            // Resampled path: keep integer phase over output_rate so neither
            // packet boundaries nor long tracks accumulate rounding drift.
            self.ensure_resampler();
            if self
                .resampler
                .as_ref()
                .is_some_and(SincResampler::needs_prime)
            {
                self.prime_resampler()?;
            }
            let Some(resampler) = &mut self.resampler else {
                break;
            };
            if !resampler.has_buffered() {
                break;
            }
            if self.cursor < self.buffered_frames {
                let produced = resample_from_generic(
                    &self.decoder.last_decoded(),
                    &mut self.cursor,
                    self.buffered_frames,
                    resampler,
                    &mut out[written..],
                );
                written += produced;
                if produced == 0 && self.cursor < self.buffered_frames {
                    self.cursor = self.buffered_frames;
                }
            } else if !self.eof {
                if !self.decode_next_packet()?
                    && let Some(resampler) = &mut self.resampler
                {
                    resampler.mark_eof();
                }
            } else {
                resampler.mark_eof();
                let out_rate = u64::from(resampler.output_rate);
                let in_rate = u64::from(resampler.input_rate);
                while written < out.len() {
                    while resampler.phase >= out_rate {
                        resampler.advance_eof();
                        resampler.phase -= out_rate;
                        if !resampler.has_buffered() {
                            return Ok(written);
                        }
                    }
                    if !resampler.has_buffered() {
                        return Ok(written);
                    }
                    out[written] = resampler.eval();
                    resampler.phase += in_rate;
                    written += 1;
                }
            }
        }
        Ok(written)
    }

    fn read_frame(&mut self) -> Result<Option<[f32; 2]>, AudioError> {
        if self.cursor >= self.buffered_frames && !self.decode_next_packet()? {
            return Ok(None);
        }
        let frame = read_stereo_from_generic(&self.decoder.last_decoded(), self.cursor);
        if frame.is_some() {
            self.cursor = self.cursor.saturating_add(1);
        } else {
            self.cursor = self.buffered_frames;
        }
        Ok(frame)
    }

    fn decode_next_packet(&mut self) -> Result<bool, AudioError> {
        while self.cursor >= self.buffered_frames {
            if self.eof {
                return Ok(false);
            }
            let Some(packet) = self
                .reader
                .next_packet()
                .map_err(|e| decode_error(&self.path, e))?
            else {
                self.eof = true;
                return Ok(false);
            };
            if packet.track_id != self.id {
                continue;
            }
            let audio = self
                .decoder
                .decode(&packet)
                .map_err(|e| decode_error(&self.path, e))?;
            let frames = audio.frames();
            if frames == 0 {
                // OGG Vorbis clears the first packet after reset while priming
                // overlap-add, and MP3 encoder delay can trim an entire frame.
                continue;
            }
            let channels = audio.spec().channels().count();
            let rate = audio.spec().rate();
            if channels == 0 || rate == 0 {
                return Err(decode_error(
                    &self.path,
                    Error::DecodeError("invalid audio format"),
                ));
            }
            self.input_rate = rate;
            let discard = if let Some(target) = self.seek_target {
                // Gapless decoders already trimmed `packet.trim_start` leading
                // frames, so the first frame in `audio` starts at `pts + trim_start`.
                let packet_start = packet.pts.saturating_add(packet.trim_start);
                if target <= packet_start {
                    self.seek_target = None;
                    0
                } else {
                    let delta_ticks = target
                        .duration_from(packet_start)
                        .map_or(0, FrameDuration::get);
                    let delta_frames =
                        ticks_to_frames(self.time_base, delta_ticks, self.input_rate);
                    if delta_frames < frames as u64 {
                        self.seek_target = None;
                        usize::try_from(delta_frames).unwrap_or(frames)
                    } else {
                        frames
                    }
                }
            } else {
                0
            };
            if discard >= frames {
                continue;
            }
            self.cursor = discard;
            self.buffered_frames = frames;
            return Ok(true);
        }
        Ok(true)
    }
}

macro_rules! dispatch_generic_buffer {
    ($audio:expr, $buf:ident, $expr:expr) => {
        match $audio {
            GenericAudioBufferRef::U8($buf) => $expr,
            GenericAudioBufferRef::U16($buf) => $expr,
            GenericAudioBufferRef::U24($buf) => $expr,
            GenericAudioBufferRef::U32($buf) => $expr,
            GenericAudioBufferRef::S8($buf) => $expr,
            GenericAudioBufferRef::S16($buf) => $expr,
            GenericAudioBufferRef::S24($buf) => $expr,
            GenericAudioBufferRef::S32($buf) => $expr,
            GenericAudioBufferRef::F32($buf) => $expr,
            GenericAudioBufferRef::F64($buf) => $expr,
        }
    };
}

fn read_stereo_from_buffer<S>(buf: &AudioBuffer<S>, cursor: usize) -> Option<[f32; 2]>
where
    S: Sample,
    f32: FromSample<S>,
{
    if buf.num_planes() == 1 {
        let sample = f32::from_sample(*buf.plane(0)?.get(cursor)?);
        Some([sample, sample])
    } else {
        let (left, right) = buf.plane_pair(0, 1)?;
        Some([
            f32::from_sample(*left.get(cursor)?),
            f32::from_sample(*right.get(cursor)?),
        ])
    }
}

fn read_stereo_from_generic(audio: &GenericAudioBufferRef<'_>, cursor: usize) -> Option<[f32; 2]> {
    dispatch_generic_buffer!(audio, buf, read_stereo_from_buffer(buf, cursor))
}

fn copy_stereo_from_buffer<S>(buf: &AudioBuffer<S>, start: usize, out: &mut [[f32; 2]]) -> usize
where
    S: Sample,
    f32: FromSample<S>,
{
    let end = start.saturating_add(out.len());
    if buf.num_planes() == 1 {
        let Some(plane) = buf.plane(0).and_then(|p| p.get(start..end)) else {
            return 0;
        };
        for (dst, &sample) in out.iter_mut().zip(plane) {
            let s = f32::from_sample(sample);
            *dst = [s, s];
        }
        plane.len()
    } else {
        let Some((left, right)) = buf.plane_pair(0, 1) else {
            return 0;
        };
        let (Some(left), Some(right)) = (left.get(start..end), right.get(start..end)) else {
            return 0;
        };
        for (dst, (&l, &r)) in out.iter_mut().zip(left.iter().zip(right)) {
            *dst = [f32::from_sample(l), f32::from_sample(r)];
        }
        left.len().min(right.len())
    }
}

fn copy_stereo_from_generic(
    audio: &GenericAudioBufferRef<'_>,
    start: usize,
    out: &mut [[f32; 2]],
) -> usize {
    dispatch_generic_buffer!(audio, buf, copy_stereo_from_buffer(buf, start, out))
}

fn resample_from_buffer<S>(
    buf: &AudioBuffer<S>,
    cursor: &mut usize,
    buffered_frames: usize,
    resampler: &mut SincResampler,
    out: &mut [[f32; 2]],
) -> usize
where
    S: Sample,
    f32: FromSample<S>,
{
    let out_rate = u64::from(resampler.output_rate);
    let in_rate = u64::from(resampler.input_rate);
    let mut written = 0;

    let planes = if buf.num_planes() == 1 {
        (buf.plane(0), None, None)
    } else {
        let Some((l, r)) = buf.plane_pair(0, 1) else {
            return 0;
        };
        (None, Some(l), Some(r))
    };

    let next_from_planes = |idx: &mut usize| -> Option<[f32; 2]> {
        if *idx >= buffered_frames {
            return None;
        }
        let frame = match planes {
            (Some(plane), _, _) => {
                let s = f32::from_sample(*plane.get(*idx)?);
                [s, s]
            }
            (None, Some(l), Some(r)) => [
                f32::from_sample(*l.get(*idx)?),
                f32::from_sample(*r.get(*idx)?),
            ],
            _ => return None,
        };
        *idx = idx.saturating_add(1);
        Some(frame)
    };

    while written < out.len() {
        while resampler.phase >= out_rate {
            let Some(next) = next_from_planes(cursor) else {
                // Return before decrementing phase so the next packet resumes cleanly.
                return written;
            };
            resampler.phase -= out_rate;
            resampler.push_frame(next);
        }
        if !resampler.has_buffered() {
            return written;
        }
        out[written] = resampler.eval();
        resampler.phase += in_rate;
        written += 1;
    }
    written
}

fn resample_from_generic(
    audio: &GenericAudioBufferRef<'_>,
    cursor: &mut usize,
    buffered_frames: usize,
    resampler: &mut SincResampler,
    out: &mut [[f32; 2]],
) -> usize {
    dispatch_generic_buffer!(
        audio,
        buf,
        resample_from_buffer(buf, cursor, buffered_frames, resampler, out)
    )
}

fn ticks_to_frames(time_base: Option<TimeBase>, ticks: u64, input_rate: u32) -> u64 {
    if let Some(tb) = time_base
        && !(tb.numer.get() == 1 && tb.denom.get() == input_rate)
    {
        let frames = u128::from(ticks)
            .saturating_mul(u128::from(tb.numer.get()))
            .saturating_mul(u128::from(input_rate))
            / u128::from(tb.denom.get());
        return u64::try_from(frames).unwrap_or(u64::MAX);
    }
    ticks
}
