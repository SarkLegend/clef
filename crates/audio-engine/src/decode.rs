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
        well_known::{
            FORMAT_ID_FLAC, FORMAT_ID_ISOMP4, FORMAT_ID_MP3, FORMAT_ID_OGG, FORMAT_ID_WAVE,
        },
    },
    io::{MediaSourceStream, MediaSourceStreamOptions},
    meta::MetadataOptions,
    units::{Duration as FrameDuration, Time, TimeBase, Timestamp},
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
    time_base: Option<TimeBase>,
    seek_target: Option<Timestamp>,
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
    let mut hint = Hint::new();
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    let expected = match ext.to_ascii_lowercase().as_str() {
        "flac" => FORMAT_ID_FLAC,
        "mp3" => FORMAT_ID_MP3,
        "wav" => FORMAT_ID_WAVE,
        "ogg" => FORMAT_ID_OGG,
        "m4a" => FORMAT_ID_ISOMP4,
        _ => {
            return Err(decode_error(
                path,
                Error::Unsupported("expected FLAC, MP3, WAV, OGG, or M4A"),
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
            samples: Vec::new(),
            cursor: 0,
            channels: 0,
            time_base: opened.time_base,
            seek_target: None,
            input_rate: 0,
            output_rate,
            phase: 0,
            current: None,
            following: None,
            eof: false,
        })
    }

    pub fn set_output_rate(&mut self, output_rate: u32) {
        self.output_rate = output_rate;
        self.phase = 0;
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
        self.samples.clear();
        self.cursor = 0;
        self.current = None;
        self.following = None;
        self.phase = 0;
        self.seek_target = None;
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
            if audio.frames() == 0 {
                // OGG Vorbis clears the first packet after reset while priming
                // overlap-add, and MP3 encoder delay can trim an entire frame.
                continue;
            }
            self.channels = audio.spec().channels().count();
            self.input_rate = audio.spec().rate();
            if self.channels == 0 || self.input_rate == 0 {
                return Err(decode_error(
                    &self.path,
                    Error::DecodeError("invalid audio format"),
                ));
            }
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
                    let frames = audio.frames();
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
            if discard >= audio.frames() {
                continue;
            }
            self.samples.resize(audio.samples_interleaved(), 0.0);
            audio.copy_to_slice_interleaved(&mut self.samples);
            self.cursor = discard * self.channels;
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
