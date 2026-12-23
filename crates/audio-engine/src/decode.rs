use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Duration,
};

use symphonia::core::{
    codecs::audio::{AudioDecoder, AudioDecoderOptions},
    errors::{Error, SeekErrorKind},
    formats::{
        FormatOptions, FormatReader, SeekMode, SeekTo, TrackType,
        probe::Hint,
        well_known::{FORMAT_ID_FLAC, FORMAT_ID_MP3},
    },
    io::{MediaSourceStream, MediaSourceStreamOptions},
    meta::MetadataOptions,
    units::{Duration as FrameDuration, Time, Timestamp},
};

use crate::AudioError;

pub(crate) struct Track {
    pub path: PathBuf,
    pub duration: Option<Duration>,
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    id: u32,
    samples: Vec<f32>,
    cursor: usize,
    channels: usize,
    skip_frames: u64,
    input_rate: u32,
    output_rate: u32,
    phase: u64,
    current: Option<[f32; 2]>,
    following: Option<[f32; 2]>,
    eof: bool,
}

fn decode_error(path: &Path, source: Error) -> AudioError {
    AudioError::Decode {
        path: path.to_owned(),
        source: Box::new(source),
    }
}

impl Track {
    pub fn open(path: PathBuf, output_rate: u32) -> Result<Self, AudioError> {
        let file = File::open(&path).map_err(|source| AudioError::Open {
            path: path.clone(),
            source,
        })?;
        let mut hint = Hint::new();
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        let expected = match ext.to_ascii_lowercase().as_str() {
            "flac" => FORMAT_ID_FLAC,
            "mp3" => FORMAT_ID_MP3,
            #[cfg(test)]
            "wav" => symphonia::core::formats::well_known::FORMAT_ID_WAVE,
            _ => {
                return Err(decode_error(
                    &path,
                    Error::Unsupported("expected FLAC or MP3"),
                ));
            }
        };
        hint.with_extension(ext);
        let stream = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
        let reader = symphonia::default::get_probe()
            .probe(
                &hint,
                stream,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| decode_error(&path, e))?;
        if reader.format_info().format != expected {
            return Err(decode_error(
                &path,
                Error::Unsupported("file format does not match extension"),
            ));
        }
        let track = reader
            .default_track(TrackType::Audio)
            .ok_or_else(|| decode_error(&path, Error::Unsupported("no audio track")))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| decode_error(&path, Error::Unsupported("no audio codec")))?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(|e| decode_error(&path, e))?;
        let duration = track
            .time_base
            .zip(track.duration)
            .and_then(|(base, length)| base.calc_duration(length))
            .and_then(|time| Duration::try_from_secs_f64(time.as_secs_f64()).ok());
        Ok(Self {
            path,
            duration,
            id: track.id,
            reader,
            decoder,
            samples: Vec::new(),
            cursor: 0,
            channels: 0,
            skip_frames: 0,
            input_rate: 0,
            output_rate,
            phase: 0,
            current: None,
            following: None,
            eof: false,
        })
    }

    pub fn seek(&mut self, position: Duration) -> Result<(), AudioError> {
        if self.duration.is_some_and(|duration| position >= duration) {
            // Some readers cannot seek beyond their last packet.
            self.reset_buffers();
            self.eof = true;
            return Ok(());
        }
        let time = Time::try_from_nanos_u128(position.as_nanos())
            .ok_or_else(|| decode_error(&self.path, Error::Unsupported("position out of range")))?;
        let target = SeekTo::Time {
            time,
            track_id: Some(self.id),
        };
        let seeked = match self.reader.seek(SeekMode::Accurate, target) {
            Ok(seeked) => seeked,
            Err(Error::SeekError(SeekErrorKind::OutOfRange)) if self.duration.is_none() => {
                self.reset_buffers();
                self.eof = true;
                return Ok(());
            }
            Err(error) => return Err(decode_error(&self.path, error)),
        };
        self.reset_buffers();
        // FLAC and MP3 timestamps count source frames. Accurate seeks land on
        // a packet boundary at or before the requested frame.
        // Symphonia already trims negative timestamps for MP3 encoder delay.
        self.skip_frames = seeked
            .required_ts
            .duration_from(seeked.actual_ts.max(Timestamp::ZERO))
            .map_or(0, FrameDuration::get);
        Ok(())
    }

    fn reset_buffers(&mut self) {
        self.decoder.reset();
        self.samples.clear();
        self.current = None;
        self.following = None;
        self.phase = 0;
        self.eof = false;
    }

    pub fn prime(&mut self) -> Result<(), AudioError> {
        if self.current.is_none() {
            self.current = self.read_frame()?;
            self.following = self.read_frame()?;
        }
        Ok(())
    }

    pub fn next_frame(&mut self) -> Result<Option<[f32; 2]>, AudioError> {
        self.prime()?;
        // Keep fractional source position as an integer over the output rate.
        // Neither packet boundaries nor long tracks introduce rounding drift.
        while self.phase >= u64::from(self.output_rate) {
            self.phase -= u64::from(self.output_rate);
            self.current = self.following;
            self.following = self.read_frame()?;
            if self.current.is_none() {
                return Ok(None);
            }
        }
        let Some([l, r]) = self.current else {
            return Ok(None);
        };
        let [next_l, next_r] = self.following.unwrap_or([l, r]);
        // The remainder is below the output rate. Only the interpolation
        // weight uses sample precision, never the running phase.
        #[allow(clippy::cast_precision_loss)]
        let t = self.phase as f32 / self.output_rate as f32;
        self.phase += u64::from(self.input_rate);
        Ok(Some([l + t * (next_l - l), r + t * (next_r - r)]))
    }

    fn read_frame(&mut self) -> Result<Option<[f32; 2]>, AudioError> {
        while self.cursor >= self.samples.len() {
            if self.eof {
                return Ok(None);
            }
            let Some(packet) = self
                .reader
                .next_packet()
                .map_err(|e| decode_error(&self.path, e))?
            else {
                self.eof = true;
                return Ok(None);
            };
            if packet.track_id != self.id {
                continue;
            }
            let audio = self
                .decoder
                .decode(&packet)
                .map_err(|e| decode_error(&self.path, e))?;
            self.channels = audio.spec().channels().count();
            self.input_rate = audio.spec().rate();
            if self.channels == 0 || self.input_rate == 0 {
                return Err(decode_error(
                    &self.path,
                    Error::DecodeError("invalid audio format"),
                ));
            }
            self.samples.resize(audio.samples_interleaved(), 0.0);
            audio.copy_to_slice_interleaved(&mut self.samples);
            let discard = usize::try_from(self.skip_frames)
                .unwrap_or(usize::MAX)
                .min(audio.frames());
            self.cursor = discard * self.channels;
            self.skip_frames -= discard as u64;
        }
        let left = self.samples[self.cursor];
        let right = if self.channels == 1 {
            left
        } else {
            self.samples[self.cursor + 1]
        };
        let frame = [left, right];
        self.cursor += self.channels;
        Ok(Some(frame))
    }
}
