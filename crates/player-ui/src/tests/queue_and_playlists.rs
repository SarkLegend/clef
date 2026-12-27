use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};

use audio_engine::AudioCommand;
use iced::{
    event,
    keyboard::{Key, Location, Modifiers, key},
    window,
};
use player_core::{Folder, PlaybackState, Playlist, PlaylistPathMode, RepeatMode, TagCache};

use super::{listed, player, send, worker_result};
use crate::{Message, Player, library, shortcut, view};

fn write_wav(path: &Path, rate: u32) {
    let mut bytes = Vec::with_capacity(46);
    bytes.extend_from_slice(b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&16_u16.to_le_bytes());
    bytes.extend_from_slice(b"data\x02\0\0\0\0\0");
    fs::write(path, bytes).unwrap();
}

#[test]
fn queue_drawer_toggles_via_shortcut_and_caps_large_preview() {
    let (mut player, _) = player();
    assert!(!player.queue_open);

    let key_u = Key::Character("u".into());
    let msg = shortcut(
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: key_u.clone(),
            modified_key: key_u,
            physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
            location: Location::Standard,
            modifiers: Modifiers::CTRL,
            text: None,
            repeat: false,
        }),
        event::Status::Ignored,
        window::Id::unique(),
    );
    assert!(matches!(msg, Some(Message::ToggleQueue)));

    send(&mut player, Message::ToggleQueue);
    assert!(player.queue_open);
    drop(view::view(&player));

    // 5,000-track queue renders capped preview without panicking.
    let tracks: Vec<PathBuf> = (0..5_000)
        .map(|i| PathBuf::from(format!("big/{i:04}.mp3")))
        .collect();
    let big = Arc::new(Folder {
        path: "big".into(),
        track_count: tracks.len(),
        tracks,
        children: Vec::new(),
    });
    listed(&mut player, big);
    send(&mut player, Message::PlayNext("big/4999.mp3".into()));
    drop(view::view(&player));

    send(&mut player, Message::ToggleQueue);
    assert!(!player.queue_open);
}

#[test]
fn queue_drawer_actions_stay_in_sync_with_preload_and_cancel_preload() {
    let (mut player, output) = player();
    // Playable rows are a.FLAC, c.mp3, d.mp3, live/e.mp3.
    send(&mut player, Message::Play);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play("music/a.FLAC".into()),
            AudioCommand::PreloadNext {
                path: "music/c.mp3".into(),
                replay_gain: 1.0,
            },
        ]
    );

    // Enqueue Play Next -> updates PreloadNext immediately.
    send(&mut player, Message::PlayNext("music/d.mp3".into()));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext {
            path: "music/d.mp3".into(),
            replay_gain: 1.0,
        }]
    );

    // Move queued `c.mp3` (upcoming index 1) ahead of Play Next `d.mp3` (index 0).
    send(&mut player, Message::QueueMove(1, 0));
    assert_eq!(player.queue.peek_next(), Some(Path::new("music/c.mp3")));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext {
            path: "music/c.mp3".into(),
            replay_gain: 1.0,
        }]
    );

    // Remove the front upcoming item (`c.mp3`) -> preload shifts to `d.mp3`.
    send(&mut player, Message::QueueRemove(0));
    assert_eq!(player.queue.peek_next(), Some(Path::new("music/d.mp3")));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext {
            path: "music/d.mp3".into(),
            replay_gain: 1.0,
        }]
    );

    // Jump straight to `live/e.mp3` (upcoming index 2, the last item).
    // Play itself clears the decoder's preload, so no extra CancelPreload is sent.
    send(&mut player, Message::QueuePlay(2));
    assert_eq!(
        player.state.track.as_deref(),
        Some(Path::new("music/live/e.mp3"))
    );
    assert_eq!(
        output.take(),
        [AudioCommand::Play("music/live/e.mp3".into())]
    );

    // Rejected QueuePlay leaves current track and queue intact.
    send(&mut player, Message::PlayNext("music/a.FLAC".into()));
    let _ = output.take();
    output.capacity.store(0, Ordering::Relaxed);
    send(&mut player, Message::QueuePlay(0));
    assert_eq!(
        player.state.track.as_deref(),
        Some(Path::new("music/live/e.mp3"))
    );
    assert_eq!(player.queue.peek_next(), Some(Path::new("music/a.FLAC")));

    // Clearing upcoming with QueueFull marks preload for retry, then sends CancelPreload.
    send(&mut player, Message::QueueClear);
    assert_eq!(player.queue.upcoming_len(), 0);
    output.capacity.store(usize::MAX, Ordering::Relaxed);
    player.preload();
    assert_eq!(output.take(), [AudioCommand::CancelPreload]);

    // RepeatMode::One still shows context cleanly when upcoming is empty.
    player.state.repeat = RepeatMode::One;
    player.queue_open = true;
    drop(view::view(&player));
}

#[test]
fn playlist_load_and_save_preserve_order_and_report_missing_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let t1 = root.join("02 Second.wav");
    let t2 = root.join("01 First.wav");
    write_wav(&t1, 8000);
    write_wav(&t2, 8000);
    let pl_path = root.join("custom.m3u8");
    fs::write(
        &pl_path,
        "#EXTM3U\n02 Second.wav\nmissing.wav\n01 First.wav\n",
    )
    .unwrap();

    // Drag-and-drop / CLI helper recognizes playlists.
    let ext = library::open_external_path(pl_path.clone()).unwrap();
    assert!(matches!(ext, library::ExternalOpen::Playlist(_)));

    let (mut player, _) = player();
    player.restored = true;
    let open_msg = worker_result(player.update(Message::PickedPlaylist(Some(pl_path))));
    send(&mut player, open_msg);
    assert!(player.library.active_playlist.is_some());
    assert_eq!(
        player.visible_tracks().cloned().collect::<Vec<_>>(),
        vec![t1.clone(), t2.clone()]
    );
    assert!(
        player
            .error
            .as_deref()
            .is_some_and(|e| e.contains("1 missing entry"))
    );

    // Receiving tags must NOT re-sort the explicit playlist order.
    let mut m1 = crate::tests::tags(&t1.to_string_lossy());
    m1.track_number = Some(2);
    let mut m2 = crate::tests::tags(&t2.to_string_lossy());
    m2.track_number = Some(1);
    let generation = player.library.request;
    send(
        &mut player,
        Message::Tags(generation, 0..2, Ok(Arc::from([m1, m2]))),
    );
    assert_eq!(
        player.visible_tracks().cloned().collect::<Vec<_>>(),
        vec![t1.clone(), t2.clone()]
    );

    // Save visible playlist tracks to a new .m3u8 file via worker.
    let out_pl = root.join("saved.m3u8");
    let save_msg = worker_result(player.update(Message::PickedSavePlaylist(Some(out_pl.clone()))));
    send(&mut player, save_msg);
    let reloaded = Playlist::load(&out_pl).unwrap();
    assert_eq!(reloaded.entries, vec![t1, t2]);
    assert!(reloaded.missing.is_empty());

    // Confirm Playlist::save uses relative paths when invoked by player-ui.
    Playlist::save(&out_pl, &reloaded.entries, PlaylistPathMode::Relative).unwrap();
    let text = fs::read_to_string(&out_pl).unwrap();
    assert!(text.contains("02 Second.wav"));
}

#[test]
fn playlist_filter_picks_up_late_tags_in_playlist_order_without_restarting() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("02.wav");
    let second = dir.path().join("01.wav");
    write_wav(&first, 8000);
    write_wav(&second, 8000);
    let playlist = dir.path().join("mix.m3u8");
    fs::write(&playlist, "02.wav\n01.wav\n").unwrap();

    let (mut player, output) = player();
    let opened = worker_result(player.update(Message::PickedPlaylist(Some(playlist))));
    send(&mut player, opened);
    send(&mut player, Message::Play);
    let _ = output.take();
    send(&mut player, Message::Filter("north line".into()));
    assert!(player.library.rows.is_empty());
    assert_eq!(output.take(), [AudioCommand::CancelPreload]);

    let mut a = super::tags(&first.to_string_lossy());
    a.track_number = Some(2);
    let mut b = super::tags(&second.to_string_lossy());
    b.track_number = Some(1);
    let generation = player.library.request;
    send(
        &mut player,
        Message::Tags(generation, 0..2, Ok(Arc::from([b, a]))),
    );

    assert_eq!(
        player.visible_tracks().collect::<Vec<_>>(),
        [&first, &second]
    );
    assert_eq!(player.queue.current(), Some(first.as_path()));
    assert_eq!(player.queue.peek_next(), Some(second.as_path()));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext {
            path: second,
            replay_gain: 1.0,
        }]
    );
}

#[test]
fn on_disk_tag_cache_hydrates_reopen_and_survives_corrupt_file() {
    let music_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    let a = music_dir.path().join("a.wav");
    let b = music_dir.path().join("b.wav");
    write_wav(&a, 8000);
    write_wav(&b, 16000);

    // Cold scan reads tags, populates in-memory TagCache, and writes tag-cache.bin.
    let mut first = Player {
        restored: true,
        ..Player::default()
    };
    first.library.tag_cache_dir = Some(cache_dir.path().to_owned());
    let listed_msg =
        worker_result(first.update(Message::Picked(Some(music_dir.path().to_owned()))));
    let _ = first.update(listed_msg);
    let batch_task = first.load_batch(0);
    assert_eq!(batch_task.units(), 1);
    let tags_msg = worker_result(batch_task);
    let save_task = first.update(tags_msg);
    assert!(save_task.units() >= 1);
    let saved_msg = worker_result(save_task);
    send(&mut first, saved_msg);
    assert!(cache_dir.path().join("tag-cache.bin").is_file());
    assert_eq!(first.library.tags.len(), 2);

    // Reopening in a fresh Player hydrates both tracks immediately with zero worker reads.
    let mut second = Player {
        restored: true,
        ..Player::default()
    };
    second.library.tag_cache_dir = Some(cache_dir.path().to_owned());
    let listed_msg2 =
        worker_result(second.update(Message::Picked(Some(music_dir.path().to_owned()))));
    let _ = second.update(listed_msg2);
    assert_eq!(second.library.tags.len(), 2);
    assert_eq!(second.library.tags[&a].sample_rate_hz, Some(8000));
    assert_eq!(second.library.tags[&b].sample_rate_hz, Some(16000));
    assert_eq!(second.load_batch(0).units(), 0);
    assert_eq!(second.playback, PlaybackState::Stopped);

    // Corrupt tag-cache.bin falls back cleanly to normal scanning.
    fs::write(
        cache_dir.path().join("tag-cache.bin"),
        b"corrupt-cache-data",
    )
    .unwrap();
    assert!(TagCache::load_from(cache_dir.path()).is_empty());

    let mut third = Player {
        restored: true,
        ..Player::default()
    };
    third.library.tag_cache_dir = Some(cache_dir.path().to_owned());
    let listed_msg3 =
        worker_result(third.update(Message::Picked(Some(music_dir.path().to_owned()))));
    let _ = third.update(listed_msg3);
    assert!(third.error.is_none());
    assert!(third.library.tags.is_empty());
    let batch_task3 = third.load_batch(0);
    assert_eq!(batch_task3.units(), 1);
    let tags_msg3 = worker_result(batch_task3);
    send(&mut third, tags_msg3);
    assert_eq!(third.library.tags.len(), 2);
}

#[test]
fn subfolder_reopen_hydrates_sibling_and_root_from_tag_cache() {
    let music_dir = tempfile::tempdir().unwrap();
    let cache_dir = tempfile::tempdir().unwrap();
    let album_a = music_dir.path().join("album_a");
    let album_b = music_dir.path().join("album_b");
    fs::create_dir_all(&album_a).unwrap();
    fs::create_dir_all(&album_b).unwrap();
    let a = album_a.join("a.wav");
    let b = album_b.join("b.wav");
    write_wav(&a, 8000);
    write_wav(&b, 16000);

    // Cold scan full root and persist tag-cache.bin.
    let mut first = Player {
        restored: true,
        ..Player::default()
    };
    first.library.tag_cache_dir = Some(cache_dir.path().to_owned());
    let listed_msg =
        worker_result(first.update(Message::Picked(Some(music_dir.path().to_owned()))));
    let _ = first.update(listed_msg);
    let batch_task = first.load_batch(0);
    assert_eq!(batch_task.units(), 1);
    let tags_msg = worker_result(batch_task);
    let save_task = first.update(tags_msg);
    assert!(save_task.units() >= 1);
    let saved_msg = worker_result(save_task);
    send(&mut first, saved_msg);
    assert!(cache_dir.path().join("tag-cache.bin").is_file());

    // Reopen straight onto album_a: only a.wav is hydrated initially.
    let mut reopened = Player::default();
    reopened.library.tag_cache_dir = Some(cache_dir.path().to_owned());
    let restore_task = reopened.update(Message::Restored(Ok(player_core::PersistedState {
        root_folder: Some(music_dir.path().to_owned()),
        selected_folder: Some(album_a),
        ..player_core::PersistedState::default()
    })));
    let listed_msg = worker_result(restore_task);
    let _ = reopened.update(listed_msg);
    assert_eq!(reopened.library.tags.len(), 1);
    assert_eq!(reopened.library.tags[&a].sample_rate_hz, Some(8000));
    assert_eq!(reopened.load_batch(0).units(), 0);

    // Switching to sibling album_b hydrates b.wav from retained stamps with zero worker reads.
    let sibling_msg = worker_result(reopened.update(Message::Folder(album_b)));
    let _ = reopened.update(sibling_msg);
    assert_eq!(
        reopened.library.tags.get(&b).and_then(|t| t.sample_rate_hz),
        Some(16000)
    );
    assert_eq!(reopened.load_batch(0).units(), 0);

    // Switching to root lists both tracks with zero worker reads.
    let root_msg = worker_result(reopened.update(Message::Folder(music_dir.path().to_owned())));
    let _ = reopened.update(root_msg);
    assert_eq!(reopened.library.rows.len(), 2);
    assert_eq!(reopened.library.tags.len(), 2);
    assert_eq!(reopened.load_batch(0).units(), 0);
}
