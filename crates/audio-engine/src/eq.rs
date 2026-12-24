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
        let clamped = db.clamp(EQ_MIN_DB, EQ_MAX_DB);
        if clamped == 0.0 { 0.0 } else { clamped }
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
    // Returns true when the band requires biquad processing, false for identity.
    fn set_peaking(&mut self, sample_rate: u32, freq_hz: f32, gain_db: f32) -> bool {
        if sample_rate == 0 || !gain_db.is_finite() || gain_db.abs() < 1e-4 {
            self.set_identity();
            return false;
        }
        let fs = f64::from(sample_rate);
        let f0 = f64::from(freq_hz);
        if f0 <= 0.0 || f0 >= 0.49 * fs {
            self.set_identity();
            return false;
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
        true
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
    computed_sample_rate: u32,
    fade_frames: u32,
    enabled: bool,
    preamp_db: f32,
    computed_preamp_db: f32,
    preamp_gain: f64,
    bands_db: [f32; EQ_BANDS],
    computed_bands_db: [f32; EQ_BANDS],
    band_active: [bool; EQ_BANDS],
    active_indices: [u8; EQ_BANDS],
    active_count: usize,
    bands: [Biquad; EQ_BANDS],
    last_generation: u64,
    wet: f64,
    fade_remaining: u32,
    fade_step: f64,
    has_processed: bool,
    #[cfg(test)]
    last_recomputed: usize,
}

impl Equalizer {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            computed_sample_rate: sample_rate,
            fade_frames: fade_frames(sample_rate),
            enabled: false,
            preamp_db: 0.0,
            computed_preamp_db: 0.0,
            preamp_gain: 1.0,
            bands_db: [0.0; EQ_BANDS],
            computed_bands_db: [0.0; EQ_BANDS],
            band_active: [false; EQ_BANDS],
            active_indices: [0; EQ_BANDS],
            active_count: 0,
            bands: [Biquad::identity(); EQ_BANDS],
            last_generation: 0,
            wet: 0.0,
            fade_remaining: 0,
            fade_step: 0.0,
            has_processed: false,
            #[cfg(test)]
            last_recomputed: 0,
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
        let rate_changed = self.sample_rate != self.computed_sample_rate;
        if rate_changed || self.preamp_db.to_bits() != self.computed_preamp_db.to_bits() {
            self.preamp_gain = if self.preamp_db == 0.0 {
                1.0
            } else {
                10_f64.powf(f64::from(self.preamp_db) / 20.0)
            };
            self.computed_preamp_db = self.preamp_db;
        }
        #[cfg(test)]
        let mut recomputed = 0_usize;
        for i in 0..EQ_BANDS {
            if rate_changed || self.bands_db[i].to_bits() != self.computed_bands_db[i].to_bits() {
                let active = self.bands[i].set_peaking(
                    self.sample_rate,
                    EQ_FREQUENCIES_HZ[i],
                    self.bands_db[i],
                );
                if !active {
                    self.bands[i].reset_state();
                }
                self.band_active[i] = active;
                self.computed_bands_db[i] = self.bands_db[i];
                #[cfg(test)]
                {
                    recomputed += 1;
                }
            }
        }
        #[cfg(test)]
        {
            self.last_recomputed = recomputed;
        }
        self.computed_sample_rate = self.sample_rate;
        let mut count = 0;
        for (i, &is_active) in self.band_active.iter().enumerate() {
            if is_active {
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "EQ_BANDS is 10, fits in u8"
                )]
                {
                    self.active_indices[count] = i as u8;
                }
                count += 1;
            }
        }
        self.active_count = count;
    }

    pub fn is_settled_bypass(&self) -> bool {
        !self.enabled && self.fade_remaining == 0
    }

    pub fn mark_processed(&mut self) {
        self.has_processed = true;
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
        for &idx in &self.active_indices[..self.active_count] {
            if let Some(band) = self.bands.get_mut(usize::from(idx)) {
                (left, right) = band.process_stereo(left, right);
            }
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

    #[test]
    fn active_band_compaction_and_dirty_check_skip_unchanged_and_flat_bands() {
        let params = EqParams::new();
        let mut settings = EqSettings {
            enabled: true,
            ..EqSettings::default()
        };
        settings.bands_db[1] = 4.0;
        settings.bands_db[5] = -3.0;
        settings.bands_db[9] = 2.0; // 16 kHz: active at 48 kHz, above Nyquist at 8 kHz.

        let mut eq = Equalizer::new(48_000);
        params.store(&settings);
        eq.sync(&params);
        assert_eq!(eq.active_count, 3);
        assert_eq!(&eq.active_indices[..eq.active_count], &[1, 5, 9]);
        assert_eq!(eq.last_recomputed, 3);

        // Moving one slider recomputes only that band.
        settings.bands_db[5] = 6.0;
        params.store(&settings);
        eq.sync(&params);
        assert_eq!(eq.last_recomputed, 1);
        assert_eq!(eq.active_count, 3);

        // Toggling enabled alone recomputes zero bands.
        settings.enabled = false;
        params.store(&settings);
        eq.sync(&params);
        assert_eq!(eq.last_recomputed, 0);

        // Returning a band to 0.0 compacts it out and resets its state.
        settings.enabled = true;
        settings.bands_db[1] = 0.0;
        params.store(&settings);
        eq.sync(&params);
        assert_eq!(eq.last_recomputed, 1);
        assert_eq!(eq.active_count, 2);
        assert_eq!(&eq.active_indices[..eq.active_count], &[5, 9]);

        // Sample-rate change recomputes all 10 bands and drops 16 kHz at 8 kHz.
        eq.set_sample_rate(8_000);
        assert_eq!(eq.last_recomputed, EQ_BANDS);
        assert_eq!(eq.active_count, 1);
        assert_eq!(&eq.active_indices[..eq.active_count], &[5]);
    }

    #[test]
    fn bench_eq_3_active_vs_10_active_bands() {
        use std::time::Instant;

        #[cfg(debug_assertions)]
        const FRAMES: usize = 8_000;
        #[cfg(not(debug_assertions))]
        const FRAMES: usize = 480_000;
        #[cfg(debug_assertions)]
        const SYNCS: usize = 200;
        #[cfg(not(debug_assertions))]
        const SYNCS: usize = 20_000;

        let params = EqParams::new();
        let mut settings_3 = EqSettings {
            enabled: true,
            ..EqSettings::default()
        };
        settings_3.bands_db[1] = 4.0;
        settings_3.bands_db[5] = -3.0;
        settings_3.bands_db[8] = 2.5;
        let settings_10 = EqSettings {
            enabled: true,
            bands_db: [3.0; EQ_BANDS],
            ..EqSettings::default()
        };

        let mut eq = Equalizer::new(48_000);
        params.store(&settings_3);
        eq.sync(&params);
        let start_3 = Instant::now();
        let mut acc_3 = [0.0_f32; 2];
        for n in 0..FRAMES {
            let s = ((n % 64) as f32 - 32.0) * 0.01;
            acc_3 = eq.process_frame(std::hint::black_box([s, -s]));
        }
        let elapsed_3 = start_3.elapsed();
        assert!(acc_3[0].is_finite() && acc_3[1].is_finite());

        eq.reset_state();
        params.store(&settings_10);
        eq.sync(&params);
        let start_10 = Instant::now();
        let mut acc_10 = [0.0_f32; 2];
        for n in 0..FRAMES {
            let s = ((n % 64) as f32 - 32.0) * 0.01;
            acc_10 = eq.process_frame(std::hint::black_box([s, -s]));
        }
        let elapsed_10 = start_10.elapsed();
        assert!(acc_10[0].is_finite() && acc_10[1].is_finite());

        let mut drag = settings_10;
        let start_sync = Instant::now();
        for i in 0..SYNCS {
            #[allow(clippy::cast_precision_loss)]
            let db = -12.0 + ((i % 49) as f32) * 0.5;
            drag.bands_db[5] = db;
            params.store(&drag);
            eq.sync(&params);
        }
        let elapsed_sync = start_sync.elapsed();

        #[allow(clippy::cast_precision_loss)]
        {
            eprintln!(
                "EQ bench ({FRAMES} frames): 3-band {:.3} ms ({:.1} ns/frame), 10-band {:.3} ms ({:.1} ns/frame), 1-band sync ({SYNCS}) {:.3} ms ({:.1} ns/sync)",
                elapsed_3.as_secs_f64() * 1000.0,
                elapsed_3.as_secs_f64() * 1e9 / FRAMES as f64,
                elapsed_10.as_secs_f64() * 1000.0,
                elapsed_10.as_secs_f64() * 1e9 / FRAMES as f64,
                elapsed_sync.as_secs_f64() * 1000.0,
                elapsed_sync.as_secs_f64() * 1e9 / SYNCS as f64,
            );
        }
    }
}
