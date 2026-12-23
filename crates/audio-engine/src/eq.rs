use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use player_core::{EQ_BANDS, EQ_FREQUENCIES_HZ, EQ_MAX_DB, EQ_MIN_DB, EqSettings};

const SOFT_CLIP_KNEE: f64 = 0.85;
const SOFT_CLIP_HEADROOM: f64 = 1.0 - SOFT_CLIP_KNEE;
const SUBNORMAL_THRESHOLD: f64 = 1e-30;

// Approximate 5 ms linear micro-fade length in output frames (minimum 1).
pub(crate) fn fade_frames(sample_rate: u32) -> u32 {
    (sample_rate / 200).max(1)
}

pub(crate) struct EqParams {
    enabled: AtomicBool,
    preamp_db: AtomicU32,
    bands_db: [AtomicU32; EQ_BANDS],
    generation: AtomicU64,
}

impl EqParams {
    pub fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            preamp_db: AtomicU32::new(0.0_f32.to_bits()),
            bands_db: std::array::from_fn(|_| AtomicU32::new(0.0_f32.to_bits())),
            generation: AtomicU64::new(0),
        }
    }

    pub fn store(&self, settings: &EqSettings) {
        self.enabled.store(settings.enabled, Ordering::Relaxed);
        self.preamp_db
            .store(sanitize_db(settings.preamp_db).to_bits(), Ordering::Relaxed);
        for (slot, &db) in self.bands_db.iter().zip(&settings.bands_db) {
            slot.store(sanitize_db(db).to_bits(), Ordering::Relaxed);
        }
        self.generation.fetch_add(1, Ordering::Release);
    }
}

fn sanitize_db(db: f32) -> f32 {
    if db.is_finite() {
        db.clamp(EQ_MIN_DB, EQ_MAX_DB)
    } else {
        0.0
    }
}

fn flush_subnormal(value: f64) -> f64 {
    if value.abs() < SUBNORMAL_THRESHOLD {
        0.0
    } else {
        value
    }
}

fn soft_clip(sample: f64) -> f64 {
    if !sample.is_finite() {
        return 0.0;
    }
    let abs = sample.abs();
    if abs <= SOFT_CLIP_KNEE {
        sample
    } else {
        let compressed = SOFT_CLIP_KNEE
            + SOFT_CLIP_HEADROOM * ((abs - SOFT_CLIP_KNEE) / SOFT_CLIP_HEADROOM).tanh();
        sample.signum() * compressed.min(1.0)
    }
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1_l: f64,
    z2_l: f64,
    z1_r: f64,
    z2_r: f64,
}

impl Biquad {
    const fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        }
    }

    fn reset_state(&mut self) {
        self.z1_l = 0.0;
        self.z2_l = 0.0;
        self.z1_r = 0.0;
        self.z2_r = 0.0;
    }

    fn set_identity(&mut self) {
        self.b0 = 1.0;
        self.b1 = 0.0;
        self.b2 = 0.0;
        self.a1 = 0.0;
        self.a2 = 0.0;
    }

    // RBJ Audio EQ Cookbook peaking EQ with Q = sqrt(2) (one octave bandwidth).
    fn set_peaking(&mut self, sample_rate: u32, freq_hz: f32, gain_db: f32) {
        if sample_rate == 0 || !gain_db.is_finite() || gain_db.abs() < 1e-4 {
            self.set_identity();
            return;
        }
        let fs = f64::from(sample_rate);
        let f0 = f64::from(freq_hz);
        if f0 <= 0.0 || f0 >= 0.49 * fs {
            self.set_identity();
            return;
        }
        let a = 10_f64.powf(f64::from(gain_db.clamp(EQ_MIN_DB, EQ_MAX_DB)) / 40.0);
        let w0 = std::f64::consts::TAU * f0 / fs;
        let (sin_w0, cos_w0) = w0.sin_cos();
        let alpha = sin_w0 / (2.0 * std::f64::consts::SQRT_2);
        let a0 = 1.0 + alpha / a;

        self.b0 = (1.0 + alpha * a) / a0;
        self.b1 = (-2.0 * cos_w0) / a0;
        self.b2 = (1.0 - alpha * a) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha / a) / a0;
    }

    fn process_stereo(&mut self, left: f64, right: f64) -> (f64, f64) {
        let out_l = self.b0 * left + self.z1_l;
        self.z1_l = flush_subnormal(self.b1 * left - self.a1 * out_l + self.z2_l);
        self.z2_l = flush_subnormal(self.b2 * left - self.a2 * out_l);

        let out_r = self.b0 * right + self.z1_r;
        self.z1_r = flush_subnormal(self.b1 * right - self.a1 * out_r + self.z2_r);
        self.z2_r = flush_subnormal(self.b2 * right - self.a2 * out_r);

        (out_l, out_r)
    }
}

pub(crate) struct Equalizer {
    sample_rate: u32,
    fade_frames: u32,
    enabled: bool,
    preamp_db: f32,
    preamp_gain: f64,
    bands_db: [f32; EQ_BANDS],
    bands: [Biquad; EQ_BANDS],
    last_generation: u64,
    wet: f64,
    fade_remaining: u32,
    fade_step: f64,
    has_processed: bool,
}

impl Equalizer {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            fade_frames: fade_frames(sample_rate),
            enabled: false,
            preamp_db: 0.0,
            preamp_gain: 1.0,
            bands_db: [0.0; EQ_BANDS],
            bands: [Biquad::identity(); EQ_BANDS],
            last_generation: 0,
            wet: 0.0,
            fade_remaining: 0,
            fade_step: 0.0,
            has_processed: false,
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        if self.sample_rate != sample_rate {
            self.sample_rate = sample_rate;
            self.fade_frames = fade_frames(sample_rate);
            self.reset_state();
            self.recalculate();
        }
    }

    fn clear_filters(&mut self) {
        for band in &mut self.bands {
            band.reset_state();
        }
    }

    pub fn reset_state(&mut self) {
        self.clear_filters();
        self.fade_remaining = 0;
        self.fade_step = 0.0;
        self.wet = if self.enabled { 1.0 } else { 0.0 };
    }

    pub fn sync(&mut self, params: &EqParams) {
        let generation = params.generation.load(Ordering::Acquire);
        if generation == self.last_generation {
            return;
        }
        let was_enabled = self.enabled;
        self.enabled = params.enabled.load(Ordering::Relaxed);
        self.preamp_db = sanitize_db(f32::from_bits(params.preamp_db.load(Ordering::Relaxed)));
        for (dst, slot) in self.bands_db.iter_mut().zip(&params.bands_db) {
            *dst = sanitize_db(f32::from_bits(slot.load(Ordering::Relaxed)));
        }
        self.last_generation = generation;
        if self.enabled != was_enabled {
            let target = if self.enabled { 1.0 } else { 0.0 };
            if self.has_processed {
                // Keep filter history intact when re-enabling mid fade-out.
                if self.enabled && self.wet == 0.0 {
                    self.clear_filters();
                }
                let len = self.fade_frames.max(1);
                self.fade_remaining = len;
                self.fade_step = (target - self.wet) / f64::from(len);
            } else {
                self.wet = target;
                self.fade_remaining = 0;
                self.fade_step = 0.0;
                if self.enabled {
                    self.clear_filters();
                }
            }
        }
        self.recalculate();
    }

    fn recalculate(&mut self) {
        self.preamp_gain = 10_f64.powf(f64::from(self.preamp_db) / 20.0);
        for ((band, &freq), &gain) in self
            .bands
            .iter_mut()
            .zip(&EQ_FREQUENCIES_HZ)
            .zip(&self.bands_db)
        {
            band.set_peaking(self.sample_rate, freq, gain);
        }
    }

    #[cfg(test)]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn process_frame(&mut self, frame: [f32; 2]) -> [f32; 2] {
        self.has_processed = true;
        if !self.enabled && self.fade_remaining == 0 {
            return frame;
        }
        let dry_l = if frame[0].is_finite() {
            f64::from(frame[0])
        } else {
            0.0
        };
        let dry_r = if frame[1].is_finite() {
            f64::from(frame[1])
        } else {
            0.0
        };
        let mut left = dry_l * self.preamp_gain;
        let mut right = dry_r * self.preamp_gain;
        for band in &mut self.bands {
            (left, right) = band.process_stereo(left, right);
        }
        let wet_l = soft_clip(left);
        let wet_r = soft_clip(right);
        let (out_l, out_r) = if self.fade_remaining > 0 {
            self.fade_remaining -= 1;
            let mix = if self.fade_remaining == 0 {
                self.wet = if self.enabled { 1.0 } else { 0.0 };
                self.fade_step = 0.0;
                if !self.enabled {
                    self.clear_filters();
                }
                self.wet
            } else {
                self.wet = (self.wet + self.fade_step).clamp(0.0, 1.0);
                self.wet
            };
            (dry_l + (wet_l - dry_l) * mix, dry_r + (wet_r - dry_r) * mix)
        } else {
            (wet_l, wet_r)
        };
        #[allow(
            clippy::cast_possible_truncation,
            reason = "Soft-clipped and dry-mixed output is finite and bounded in f32 range"
        )]
        [out_l as f32, out_r as f32]
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use player_core::{EQ_BANDS, EqSettings};

    use super::{EqParams, Equalizer};

    fn sine_gain_db(eq: &mut Equalizer, sample_rate: u32, freq_hz: f64, amplitude: f32) -> f64 {
        let total_frames = 4096;
        let skip = 2048;
        let mut in_sq = 0.0;
        let mut out_sq = 0.0;
        for n in 0..total_frames {
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            let sample = (amplitude as f64
                * (TAU * freq_hz * n as f64 / f64::from(sample_rate)).sin())
                as f32;
            let [out_l, out_r] = eq.process_frame([sample, sample]);
            assert!(out_l.is_finite() && out_r.is_finite());
            if n >= skip {
                let input = f64::from(sample);
                in_sq += input * input;
                out_sq += f64::from(out_l) * f64::from(out_l);
            }
        }
        10.0 * (out_sq / in_sq).log10()
    }

    #[test]
    fn bypass_is_bit_exact() {
        let params = EqParams::new();
        params.store(&EqSettings {
            enabled: false,
            preamp_db: 12.0,
            bands_db: [12.0; EQ_BANDS],
            ..EqSettings::default()
        });
        let mut eq = Equalizer::new(48_000);
        eq.sync(&params);
        assert!(!eq.is_enabled());
        for frame in [
            [0.0, -0.0],
            [1e-30, -1e-30],
            [0.5, -0.5],
            [-1.0, 1.0],
            [1.5, -1.5],
        ] {
            let out = eq.process_frame(frame);
            assert_eq!(out[0].to_bits(), frame[0].to_bits());
            assert_eq!(out[1].to_bits(), frame[1].to_bits());
        }
    }

    #[test]
    fn boost_and_cut_match_rbj_target_band_gain() {
        let params = EqParams::new();
        let mut settings = EqSettings {
            enabled: true,
            ..EqSettings::default()
        };
        settings.bands_db[5] = 6.0;
        params.store(&settings);

        let mut eq = Equalizer::new(48_000);
        eq.sync(&params);
        assert!(eq.is_enabled());
        let boosted = sine_gain_db(&mut eq, 48_000, 1000.0, 0.1);
        assert!((boosted - 6.0).abs() < 0.2, "boosted={boosted}");

        eq.reset_state();
        let off_band = sine_gain_db(&mut eq, 48_000, 62.0, 0.1);
        assert!(off_band.abs() < 0.2, "off_band={off_band}");

        settings.bands_db[5] = -6.0;
        params.store(&settings);
        eq.sync(&params);
        let cut = sine_gain_db(&mut eq, 48_000, 1000.0, 0.1);
        assert!((cut + 6.0).abs() < 0.2, "cut={cut}");

        settings.bands_db[5] = 0.0;
        settings.preamp_db = 6.0;
        params.store(&settings);
        eq.sync(&params);
        let preamp = sine_gain_db(&mut eq, 48_000, 1000.0, 0.1);
        assert!((preamp - 6.0).abs() < 0.1, "preamp={preamp}");
    }

    #[test]
    fn sample_rate_change_recalculates_filter_coefficients() {
        let params = EqParams::new();
        let mut settings = EqSettings {
            enabled: true,
            ..EqSettings::default()
        };
        settings.bands_db[5] = 6.0;
        params.store(&settings);

        let mut eq = Equalizer::new(48_000);
        eq.sync(&params);
        let at_48k = sine_gain_db(&mut eq, 48_000, 1000.0, 0.1);
        assert!((at_48k - 6.0).abs() < 0.2, "at_48k={at_48k}");

        eq.set_sample_rate(24_000);
        let at_24k = sine_gain_db(&mut eq, 24_000, 1000.0, 0.1);
        assert!((at_24k - 6.0).abs() < 0.2, "at_24k={at_24k}");

        settings.bands_db = [12.0; EQ_BANDS];
        params.store(&settings);
        eq.sync(&params);
        eq.set_sample_rate(8_000);
        for n in 0..512 {
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            let s = (0.9 * (TAU * 1000.0 * n as f64 / 8_000.0).sin()) as f32;
            let [l, r] = eq.process_frame([s, -s]);
            assert!(l.is_finite() && (-1.0..=1.0).contains(&l));
            assert!(r.is_finite() && (-1.0..=1.0).contains(&r));
        }
    }

    #[test]
    fn enable_and_bypass_toggles_crossfade_smoothly_and_settle_bit_exact() {
        let params = EqParams::new();
        let mut eq = Equalizer::new(48_000);
        // Prime steady-state bypass so toggle transitions crossfade over ~5 ms.
        assert_eq!(eq.process_frame([0.25, -0.25]), [0.25, -0.25]);

        params.store(&EqSettings {
            enabled: true,
            preamp_db: 6.0,
            ..EqSettings::default()
        });
        eq.sync(&params);
        let first = eq.process_frame([0.25, -0.25]);
        assert!(
            first[0] > 0.25 && first[0] < 0.26,
            "expected smooth ramp start, got {first:?}"
        );
        let mut last = first;
        for _ in 1..240 {
            last = eq.process_frame([0.25, -0.25]);
        }
        assert!(
            last[0] > 0.49 && last[0] < 0.505,
            "expected +6 dB settled output, got {last:?}"
        );

        params.store(&EqSettings {
            enabled: false,
            preamp_db: 6.0,
            ..EqSettings::default()
        });
        eq.sync(&params);
        let fade_out_first = eq.process_frame([0.25, -0.25]);
        assert!(
            fade_out_first[0] < last[0] && fade_out_first[0] > 0.48,
            "expected smooth bypass fade-out, got {fade_out_first:?}"
        );
        for _ in 1..240 {
            let _ = eq.process_frame([0.25, -0.25]);
        }
        // Once settled, bypass must be bit-exact with no soft-clipping.
        let frame = [1.5_f32, -1.5_f32];
        let bypassed = eq.process_frame(frame);
        assert_eq!(bypassed[0].to_bits(), frame[0].to_bits());
        assert_eq!(bypassed[1].to_bits(), frame[1].to_bits());
    }

    #[test]
    fn extreme_sweeps_and_non_finite_inputs_stay_bounded() {
        let params = EqParams::new();
        let mut eq = Equalizer::new(44_100);
        for &gain in &[-12.0_f32, 0.0, 12.0] {
            params.store(&EqSettings {
                enabled: true,
                preamp_db: gain,
                bands_db: [gain; EQ_BANDS],
                ..EqSettings::default()
            });
            eq.sync(&params);
            for n in 0..512 {
                let sample = if n == 0 {
                    1.0
                } else {
                    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
                    let v = (TAU * 1000.0 * n as f64 / 44_100.0).sin() as f32;
                    v
                };
                let [l, r] = eq.process_frame([sample, -sample]);
                assert!(l.is_finite() && (-1.0..=1.0).contains(&l), "l={l}");
                assert!(r.is_finite() && (-1.0..=1.0).contains(&r), "r={r}");
            }
        }
        for bad in [[f32::NAN, f32::INFINITY], [f32::NEG_INFINITY, f32::MAX]] {
            let [l, r] = eq.process_frame(bad);
            assert!(l.is_finite() && (-1.0..=1.0).contains(&l), "l={l}");
            assert!(r.is_finite() && (-1.0..=1.0).contains(&r), "r={r}");
        }
    }
}
