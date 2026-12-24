use super::*;
use crate::{EqPreset, EqSettings, RepeatMode, ReplayGainMode};
use std::{fs, time::Duration};
use tempfile::tempdir;

fn sample_state() -> PersistedState {
    PersistedState {
        root_folder: Some("Music".into()),
        selected_folder: Some("Music/Été".into()),
        track: Some("Music/Été/03.wav".into()),
        position: Duration::new(72, 123_456_789),
        volume: 0.375,
        shuffle: true,
        repeat: RepeatMode::All,
        eq: EqSettings {
            enabled: true,
            preset: EqPreset::Rock,
            preamp_db: -1.5,
            bands_db: [4.0, 3.0, 1.5, -1.0, -1.5, 0.5, 2.5, 3.5, 3.5, 2.5],
        },
        replay_gain: ReplayGainMode::Album,
        tag_cache: true,
    }
}

#[test]
fn missing_state_uses_defaults_without_creating_files() {
    let dir = tempdir().unwrap();
    let data = dir.path().join("new");
    assert_eq!(
        PersistedState::load_from(&data).unwrap(),
        PersistedState::default()
    );
    assert!(!data.exists());
}

#[test]
fn round_trips_all_fields_and_replaces_the_file_atomically() {
    let dir = tempdir().unwrap();
    let data = dir.path().join("new");
    let path = data.join("state.json");
    let first = sample_state();
    first.save_to(&data).unwrap();
    assert_eq!(PersistedState::load_from(&data).unwrap(), first);
    // A hard link preserves the old file without holding a Windows file lock.
    let old = dir.path().join("previous.json");
    fs::hard_link(path, &old).unwrap();

    let second = PersistedState {
        repeat: RepeatMode::One,
        volume: 0.0,
        ..first.clone()
    };
    second.save_to(&data).unwrap();
    assert_eq!(PersistedState::load_from(&data).unwrap(), second);
    // In-place truncation would change the bytes visible through the link.
    assert_eq!(
        serde_json::from_slice::<PersistedState>(&fs::read(old).unwrap()).unwrap(),
        first
    );
    assert_eq!(fs::read_dir(data).unwrap().count(), 1);
}

#[test]
fn malformed_or_incomplete_state_is_reported_without_overwriting_it() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.json");
    for invalid in ["{", "{}", r#"{"volume":0.5}"#] {
        fs::write(&path, invalid).unwrap();
        assert!(
            matches!(PersistedState::load_from(dir.path()), Err(CoreError::StateJson {path: failed, ..}) if failed == path)
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
    }
}

#[test]
fn invalid_gain_cannot_replace_the_last_good_state() {
    let dir = tempdir().unwrap();
    PersistedState::default().save_to(dir.path()).unwrap();
    for volume in [-0.01, 1.01, f32::NAN, f32::INFINITY] {
        let invalid = PersistedState {
            volume,
            ..sample_state()
        };
        assert!(invalid.save_to(dir.path()).is_err());
        assert_eq!(
            PersistedState::load_from(dir.path()).unwrap(),
            PersistedState::default()
        );
    }
}

#[test]
fn loading_rejects_out_of_range_gain() {
    let dir = tempdir().unwrap();
    for volume in [-0.01, 1.01] {
        let invalid = PersistedState {
            volume,
            ..sample_state()
        };
        fs::write(
            dir.path().join("state.json"),
            serde_json::to_vec(&invalid).unwrap(),
        )
        .unwrap();
        assert!(PersistedState::load_from(dir.path()).is_err());
    }
}

#[test]
fn failed_replacement_reports_the_destination_and_cleans_up() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.json");
    fs::create_dir(&path).unwrap();
    assert!(
        matches!(sample_state().save_to(dir.path()), Err(CoreError::Io {path: failed, ..}) if failed == path)
    );
    assert!(path.is_dir());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn falls_back_to_legacy_directory_until_primary_state_exists() {
    let dir = tempdir().unwrap();
    let primary = dir.path().join("Clef");
    let legacy = dir.path().join("Local Music Player");
    let legacy_state = sample_state();
    legacy_state.save_to(&legacy).unwrap();

    assert_eq!(
        PersistedState::load_with_fallback(&primary, Some(&legacy)).unwrap(),
        legacy_state
    );
    assert!(!primary.exists());

    let primary_state = PersistedState {
        volume: 0.75,
        repeat: RepeatMode::One,
        ..sample_state()
    };
    primary_state.save_to(&primary).unwrap();
    assert_eq!(
        PersistedState::load_with_fallback(&primary, Some(&legacy)).unwrap(),
        primary_state
    );

    let primary_path = primary.join("state.json");
    fs::write(&primary_path, "{").unwrap();
    assert!(
        matches!(PersistedState::load_with_fallback(&primary, Some(&legacy)), Err(CoreError::StateJson { path: failed, .. }) if failed == primary_path)
    );
}

#[test]
fn legacy_state_without_eq_defaults_to_bypassed_flat() {
    let dir = tempdir().unwrap();
    let json = r#"{
        "root_folder": "Music",
        "selected_folder": "Music",
        "track": null,
        "position": { "secs": 0, "nanos": 0 },
        "volume": 0.5,
        "shuffle": false,
        "repeat": "Off"
    }"#;
    fs::write(dir.path().join("state.json"), json).unwrap();
    let loaded = PersistedState::load_from(dir.path()).unwrap();
    assert_eq!(loaded.volume, 0.5);
    assert_eq!(loaded.eq, EqSettings::default());
    assert_eq!(loaded.replay_gain, ReplayGainMode::Off);
    assert!(loaded.tag_cache);

    let disabled = PersistedState {
        tag_cache: false,
        ..loaded
    };
    disabled.save_to(dir.path()).unwrap();
    assert!(!PersistedState::load_from(dir.path()).unwrap().tag_cache);
}

#[test]
fn replay_gain_mode_round_trips() {
    let dir = tempdir().unwrap();
    for mode in [
        ReplayGainMode::Off,
        ReplayGainMode::Track,
        ReplayGainMode::Album,
    ] {
        let state = PersistedState {
            replay_gain: mode,
            ..sample_state()
        };
        state.save_to(dir.path()).unwrap();
        assert_eq!(
            PersistedState::load_from(dir.path()).unwrap().replay_gain,
            mode
        );
    }
    assert_eq!(ReplayGainMode::Off.next(), ReplayGainMode::Track);
    assert_eq!(ReplayGainMode::Track.next(), ReplayGainMode::Album);
    assert_eq!(ReplayGainMode::Album.next(), ReplayGainMode::Off);
}

#[test]
fn eq_presets_round_trip_and_manual_edits_switch_to_custom() {
    for preset in EqPreset::ALL {
        let json = serde_json::to_string(&preset).unwrap();
        let parsed: EqPreset = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, preset);
    }

    let mut eq = EqSettings::default();
    eq.apply_preset(EqPreset::BassBoost);
    assert_eq!(eq.preset, EqPreset::BassBoost);
    assert_eq!(eq.bands_db, EqPreset::BassBoost.gains_db().unwrap());

    assert!(eq.set_band(5, 20.0));
    assert_eq!(eq.bands_db[5], 12.0);
    assert_eq!(eq.preset, EqPreset::Custom);
    assert!(!eq.set_band(99, 1.0));
    assert!(!eq.set_band(0, f32::NAN));

    assert!(eq.set_preamp(-20.0));
    assert_eq!(eq.preamp_db, -12.0);
    assert!(!eq.set_preamp(f32::INFINITY));

    eq.enabled = true;
    eq.reset();
    assert!(eq.enabled);
    assert_eq!(eq.preset, EqPreset::Flat);
    assert_eq!(eq.preamp_db, 0.0);
    assert_eq!(eq.bands_db, [0.0; 10]);
}

#[test]
fn invalid_eq_gains_are_rejected_on_save_and_load() {
    let dir = tempdir().unwrap();
    PersistedState::default().save_to(dir.path()).unwrap();
    for gain in [-12.5, 12.5, f32::NAN, f32::INFINITY] {
        let mut invalid = sample_state();
        invalid.eq.preamp_db = gain;
        assert!(matches!(
            invalid.save_to(dir.path()),
            Err(CoreError::InvalidEqGain(_))
        ));

        let mut bad_band = sample_state();
        bad_band.eq.bands_db[3] = gain;
        assert!(matches!(
            bad_band.save_to(dir.path()),
            Err(CoreError::InvalidEqGain(_))
        ));
    }

    let mut bad = sample_state();
    bad.eq.bands_db[0] = 15.0;
    fs::write(
        dir.path().join("state.json"),
        serde_json::to_vec(&bad).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        PersistedState::load_from(dir.path()),
        Err(CoreError::InvalidEqGain(_))
    ));
}
