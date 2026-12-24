use player_core::{EqPreset, PersistedState};

use super::{player, send};
use crate::{Message, SaveState, view};
#[test]
fn eq_slider_drag_updates_engine_immediately_and_saves_on_commit() {
    let (mut player, output) = player();
    player.restored = true;
    send(&mut player, Message::EqBand(5, 6.5));
    assert_eq!(player.saving, SaveState::Idle);
    assert!(player.eq_dirty);
    assert_eq!(player.state.eq.preset, EqPreset::Custom);
    assert_eq!(player.state.eq.bands_db[5], 6.5);

    send(&mut player, Message::EqPreamp(-2.0));
    assert_eq!(player.saving, SaveState::Idle);
    assert_eq!(output.eq_updates.lock().unwrap().len(), 2);
    assert_eq!(output.eq_updates.lock().unwrap()[1].preamp_db, -2.0);

    send(&mut player, Message::EqCommit);
    assert_eq!(player.saving, SaveState::Writing);
    assert!(!player.eq_dirty);
}

#[test]
fn eq_presets_toggle_reset_and_restore_sync_with_engine() {
    let (mut player, output) = player();
    player.restored = true;
    send(&mut player, Message::ToggleEq);
    assert!(player.eq_open);
    drop(view::view(&player));

    send(&mut player, Message::EqEnabled(true));
    assert_eq!(player.saving, SaveState::Writing);
    send(&mut player, Message::Saved(Ok(())));
    send(&mut player, Message::EqPreset(EqPreset::Rock));
    assert_eq!(player.state.eq.preset, EqPreset::Rock);
    assert_eq!(player.state.eq.bands_db, EqPreset::Rock.gains_db().unwrap());
    drop(view::view(&player));

    send(&mut player, Message::Saved(Ok(())));
    send(&mut player, Message::EqReset);
    assert!(player.state.eq.enabled);
    assert_eq!(player.state.eq.preset, EqPreset::Flat);
    assert_eq!(player.state.eq.bands_db, [0.0; 10]);

    let saved = PersistedState {
        eq: player_core::EqSettings {
            enabled: true,
            preset: EqPreset::Vocal,
            preamp_db: -1.0,
            bands_db: EqPreset::Vocal.gains_db().unwrap(),
        },
        ..PersistedState::default()
    };
    send(&mut player, Message::Restored(Ok(saved.clone())));
    assert_eq!(output.eq_updates.lock().unwrap().last(), Some(&saved.eq));
}

#[test]
fn eq_debounce_flushes_after_idle_and_defers_during_continuous_edits() {
    let (mut player, _) = player();
    player.restored = true;
    let idle = player.subscription().units();

    send(&mut player, Message::EqBand(2, 4.0));
    assert_eq!(player.saving, SaveState::Idle);
    assert_eq!(player.subscription().units(), idle + 1);

    // Another edit during the debounce window defers the first flush.
    send(&mut player, Message::EqBand(2, 5.0));
    send(&mut player, Message::EqFlush);
    assert_eq!(player.saving, SaveState::Idle);
    assert!(player.eq_dirty);

    // Once idle, the next flush persists and disables the debounce subscription.
    send(&mut player, Message::EqFlush);
    assert_eq!(player.saving, SaveState::Writing);
    assert!(!player.eq_dirty);
    assert_eq!(player.subscription().units(), idle);

    // EqCommit saves immediately and cancels the debounce subscription.
    send(&mut player, Message::Saved(Ok(())));
    send(&mut player, Message::EqBand(3, -2.0));
    assert_eq!(player.subscription().units(), idle + 1);
    send(&mut player, Message::EqCommit);
    assert_eq!(player.saving, SaveState::Writing);
    assert!(!player.eq_dirty);
    assert_eq!(player.subscription().units(), idle);
}
