use std::fmt;

use serde::{Deserialize, Serialize};

use crate::CoreError;

/// Number of graphic equalizer bands.
pub const EQ_BANDS: usize = 10;

/// Standard ISO octave center frequencies in Hz.
pub const EQ_FREQUENCIES_HZ: [f32; EQ_BANDS] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

/// Minimum per-band or preamp gain in decibels.
pub const EQ_MIN_DB: f32 = -12.0;

/// Maximum per-band or preamp gain in decibels.
pub const EQ_MAX_DB: f32 = 12.0;

/// Built-in equalizer presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EqPreset {
    #[default]
    Flat,
    #[serde(rename = "Bass Boost")]
    BassBoost,
    Vocal,
    Acoustic,
    Electronic,
    Rock,
    Custom,
}

impl EqPreset {
    /// All presets in display order.
    pub const ALL: [Self; 7] = [
        Self::Flat,
        Self::BassBoost,
        Self::Vocal,
        Self::Acoustic,
        Self::Electronic,
        Self::Rock,
        Self::Custom,
    ];

    /// Human-readable label for this preset.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Flat => "Flat",
            Self::BassBoost => "Bass Boost",
            Self::Vocal => "Vocal",
            Self::Acoustic => "Acoustic",
            Self::Electronic => "Electronic",
            Self::Rock => "Rock",
            Self::Custom => "Custom",
        }
    }

    /// Band gains in dB for built-in presets, or `None` for `Custom`.
    #[must_use]
    pub const fn gains_db(self) -> Option<[f32; EQ_BANDS]> {
        match self {
            Self::Flat => Some([0.0; EQ_BANDS]),
            Self::BassBoost => Some([5.5, 4.5, 3.5, 1.5, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0]),
            Self::Vocal => Some([-2.0, -1.5, -1.0, 1.0, 3.0, 4.0, 3.5, 1.5, 0.0, -1.0]),
            Self::Acoustic => Some([2.0, 1.5, 1.0, 0.5, 1.5, 1.5, 2.5, 3.0, 2.5, 1.5]),
            Self::Electronic => Some([4.5, 3.5, 1.5, -1.0, -2.0, 0.5, 1.5, 3.0, 4.0, 4.5]),
            Self::Rock => Some([4.0, 3.0, 1.5, -1.0, -1.5, 0.5, 2.5, 3.5, 3.5, 2.5]),
            Self::Custom => None,
        }
    }
}

impl fmt::Display for EqPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Persisted 10-band equalizer state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqSettings {
    pub enabled: bool,
    pub preset: EqPreset,
    pub preamp_db: f32,
    pub bands_db: [f32; EQ_BANDS],
}

impl Default for EqSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            preset: EqPreset::Flat,
            preamp_db: 0.0,
            bands_db: [0.0; EQ_BANDS],
        }
    }
}

impl EqSettings {
    /// Applies a preset, updating band gains for built-in presets.
    pub fn apply_preset(&mut self, preset: EqPreset) {
        self.preset = preset;
        if let Some(gains) = preset.gains_db() {
            self.bands_db = gains;
        }
    }

    /// Sets one band gain in dB, clamped to `EQ_MIN_DB..=EQ_MAX_DB`, and selects `Custom`.
    /// Returns `true` if any field changed.
    pub fn set_band(&mut self, index: usize, db: f32) -> bool {
        let Some(band) = self.bands_db.get_mut(index) else {
            return false;
        };
        if !db.is_finite() {
            return false;
        }
        let clamped = db.clamp(EQ_MIN_DB, EQ_MAX_DB);
        let changed = (*band - clamped).abs() > f32::EPSILON || self.preset != EqPreset::Custom;
        *band = clamped;
        self.preset = EqPreset::Custom;
        changed
    }

    /// Sets preamp gain in dB, clamped to `EQ_MIN_DB..=EQ_MAX_DB`.
    /// Returns `true` if the value changed.
    pub fn set_preamp(&mut self, db: f32) -> bool {
        if !db.is_finite() {
            return false;
        }
        let clamped = db.clamp(EQ_MIN_DB, EQ_MAX_DB);
        let changed = (self.preamp_db - clamped).abs() > f32::EPSILON;
        self.preamp_db = clamped;
        changed
    }

    /// Resets preset, preamp, and all bands to flat while preserving `enabled`.
    pub fn reset(&mut self) {
        self.preset = EqPreset::Flat;
        self.preamp_db = 0.0;
        self.bands_db = [0.0; EQ_BANDS];
    }

    /// Validates that preamp and every band gain are finite and in range.
    ///
    /// # Errors
    /// Returns [`CoreError::InvalidEqGain`] if any gain is NaN, infinite, or outside `-12.0..=12.0`.
    pub fn validate(&self) -> Result<(), CoreError> {
        let range = EQ_MIN_DB..=EQ_MAX_DB;
        if !range.contains(&self.preamp_db) {
            return Err(CoreError::InvalidEqGain(self.preamp_db));
        }
        for &gain in &self.bands_db {
            if !range.contains(&gain) {
                return Err(CoreError::InvalidEqGain(gain));
            }
        }
        Ok(())
    }
}
