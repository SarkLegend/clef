use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use audio_engine::AudioCommand;
use iced::widget::image::Handle;
use player_core::{Folder, PlaybackState, TrackMetadata};

use super::{listed, player, send, tags, worker_result};
use crate::{CachedCover, Message, library, view};
#[test]
fn empty_folder_and_a_missing_restored_track_are_idle() {
    let (mut player, output) = player();
    let idle = player.subscription().units();
    player.state.track = Some("music/gone.mp3".into());
    player.state.position = Duration::from_secs(8);
    let empty = Folder {
        path: "music".into(),
        ..Folder::default()
    };
    send(&mut player, Message::Picked(Some("music".into())));
    listed(&mut player, Arc::new(empty));
    for action in [
        Message::Activate,
        Message::Play,
        Message::Next,
        Message::Previous,
    ] {
        send(&mut player, action);
    }
    assert_eq!(player.visible_tracks().count(), 0);
    assert_eq!(player.state.track, None);
    assert_eq!(player.state.position, Duration::ZERO);
    assert_eq!(player.subscription().units(), idle);
    assert_eq!(output.take(), []);
    drop(view::view(&player));
}

#[test]
fn rapid_skips_schedule_only_the_latest_cover_after_the_current_job() {
    let (mut player, _) = player();
    let first = player.update(Message::Play);
    assert_eq!(first.units(), 1);
    assert_eq!(player.update(Message::Next).units(), 0);
    assert_eq!(player.update(Message::Next).units(), 0);
    let latest = player.update(Message::Cover(
        "music/a.FLAC".into(),
        Err("obsolete".into()),
    ));
    assert_eq!(latest.units(), 1);
    assert_eq!(
        player.state.track.as_deref(),
        Some(Path::new("music/d.mp3"))
    );
    assert!(player.error.is_none());
}

#[test]
fn enormous_image_dimensions_are_rejected_before_thumbnailing() {
    let image = image::RgbaImage::new(8193, 1);
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    assert!(library::decode_cover(bytes.get_ref()).is_none());
}

#[test]
fn unicode_filter_matches_mixed_case_tags_and_skips_ascii_only_fields() {
    let (mut player, _) = player();
    let mut tag = tags("music/c.mp3");
    tag.title = Some("ÉTÉ à Kyoto".into());
    send(&mut player, Message::Tags(1, 0..4, Ok(Arc::from([tag]))));
    for query in ["été", "KYOTO", "Été à"] {
        send(&mut player, Message::Filter(query.into()));
        assert_eq!(player.library.rows, [2]);
    }
}

#[test]
fn filtering_and_folder_changes_replace_the_successor_without_interrupting_playback() {
    let (mut player, output) = player();
    send(&mut player, Message::Filter("north line".into()));
    assert_eq!(player.visible_tracks().count(), 0);
    send(
        &mut player,
        Message::Tags(1, 0..4, Ok(Arc::from([tags("music/c.mp3")]))),
    );
    assert_eq!(player.visible_tracks().count(), 1);
    for query in ["ATLANTIC", " c.Mp3 "] {
        send(&mut player, Message::Filter(query.into()));
        assert_eq!(player.visible_tracks().count(), 1);
    }
    send(&mut player, Message::Activate);
    assert_eq!(player.queue.current(), Some(Path::new("music/c.mp3")));
    assert_eq!(output.take(), [AudioCommand::Play("music/c.mp3".into())]);
    send(&mut player, Message::Filter(String::new()));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext {
            path: "music/d.mp3".into(),
            replay_gain: 1.0,
        }]
    );
    let result = worker_result(player.update(Message::Folder("music/live".into())));
    send(&mut player, result);
    assert_eq!(player.visible_tracks().count(), 1);
    assert_eq!(player.library.filter, "");
    send(
        &mut player,
        Message::Tags(1, 4..5, Ok(Arc::from([tags("music/a.FLAC")]))),
    );
    assert!(!player.library.tags.contains_key(Path::new("music/a.FLAC")));
    assert_eq!(
        player.state.track.as_deref(),
        Some(Path::new("music/c.mp3"))
    );
    assert_eq!(player.queue.current(), None);
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext {
            path: "music/live/e.mp3".into(),
            replay_gain: 1.0,
        }]
    );
    send(&mut player, Message::Next);
    assert_eq!(
        output.take(),
        [AudioCommand::Play("music/live/e.mp3".into())]
    );
    assert_eq!(player.queue.peek_previous(), None);
    let result = worker_result(player.update(Message::Folder("music".into())));
    send(&mut player, result);
    send(&mut player, Message::Previous);
    assert_eq!(player.queue.current(), Some(Path::new("music/d.mp3")));
}

#[test]
fn root_and_sidebar_workers_list_the_latest_subtree_and_filter_relative_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let artist = root.join("Artist 2");
    let album = artist.join("Album 10");
    let empty = artist.join("Empty");
    std::fs::create_dir_all(&album).unwrap();
    std::fs::create_dir(&empty).unwrap();
    let files = [
        artist.join("intro.opus"),
        album.join("2.mp3"),
        album.join("10.flac"),
        root.join("Artist 10/1.mp3"),
    ];
    std::fs::create_dir(root.join("Artist 10")).unwrap();
    for path in &files {
        std::fs::write(path, []).unwrap();
    }

    let (mut player, output) = player();
    let result = worker_result(player.update(Message::Picked(Some(root.into()))));
    let tags = worker_result(player.update(result));
    assert!(player.visible_tracks().eq(files.iter()));
    assert_eq!(player.queue.peek_next(), Some(files[1].as_path()));
    send(&mut player, tags);
    send(&mut player, Message::Filter("artist 2/ALBUM 10".into()));
    assert!(player.visible_tracks().eq(files[1..3].iter()));
    drop(view::view(&player));
    send(&mut player, Message::Play);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play(files[1].clone()),
            AudioCommand::PreloadNext {
                path: files[2].clone(),
                replay_gain: 1.0,
            }
        ]
    );

    let late = player.update(Message::Folder(empty.clone()));
    let latest = player.update(Message::Folder(artist.clone()));
    send(&mut player, worker_result(latest));
    send(&mut player, worker_result(late));
    assert_eq!(player.state.selected_folder, Some(artist));
    assert!(player.visible_tracks().eq(files[..3].iter()));
    assert_eq!(
        player.library.tracks[1].relative_folder.as_ref(),
        "Album 10"
    );
    assert_eq!(output.take(), []);
    let result = worker_result(player.update(Message::Folder(empty)));
    send(&mut player, result);
    assert_eq!(player.visible_tracks().count(), 0);
    assert_eq!(player.queue.peek_next(), None);
    assert!(player.preload.sent.is_none());
    assert_eq!(output.take(), [AudioCommand::CancelPreload]);
    let result = worker_result(player.update(Message::Folder(root.into())));
    send(&mut player, result);
    assert!(player.visible_tracks().eq(files.iter()));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext {
            path: files[2].clone(),
            replay_gain: 1.0,
        }]
    );
}

#[test]
fn filtering_to_no_playable_tracks_retries_preload_cancellation_while_paused() {
    let (mut player, output) = player();
    send(&mut player, Message::Play);
    output.playing("music/a.FLAC", 12);
    send(&mut player, Message::Tick);
    send(&mut player, Message::Pause);
    output.take();
    output.capacity.store(0, Ordering::Relaxed);
    send(&mut player, Message::Filter(".opus".into()));
    assert_eq!(player.visible_tracks().count(), 1);
    assert_eq!(player.queue.peek_next(), None);
    assert!(player.preload.sent.is_some());
    output.capacity.store(1, Ordering::Relaxed);
    send(&mut player, Message::Next);
    assert_eq!(player.playback, PlaybackState::Paused);
    assert_eq!(output.take(), [AudioCommand::CancelPreload]);
    assert!(player.preload.sent.is_none());
    assert!(player.error.is_none());
}

#[test]
fn metadata_orders_complete_albums_and_updates_the_filtered_preload() {
    let (mut player, output) = player();
    let numbered = |path, number| TrackMetadata {
        track_number: Some(number),
        ..tags(path)
    };
    send(&mut player, Message::Filter(".mp3".into()));
    send(&mut player, Message::Play);
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play("music/c.mp3".into()),
            AudioCommand::PreloadNext {
                path: "music/d.mp3".into(),
                replay_gain: 1.0,
            }
        ]
    );
    send(
        &mut player,
        Message::Tags(
            1,
            0..3,
            Ok(Arc::from([
                numbered("music/a.FLAC", 1),
                numbered("music/c.mp3", 3),
            ])),
        ),
    );
    assert_eq!(output.take(), []);
    send(
        &mut player,
        Message::Tags(
            1,
            3..5,
            Ok(Arc::from([
                numbered("music/d.mp3", 2),
                numbered("music/live/e.mp3", 1),
            ])),
        ),
    );
    let expected = ["music/d.mp3", "music/c.mp3", "music/live/e.mp3"].map(PathBuf::from);
    assert!(player.visible_tracks().eq(expected.iter()));
    assert_eq!(player.queue.current_index(), Some(1));
    assert_eq!(player.queue.peek_next(), Some(expected[2].as_path()));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext {
            path: expected[2].clone(),
            replay_gain: 1.0,
        }]
    );
}

#[test]
fn artwork_is_bounded_and_stale_loads_cannot_replace_the_header() {
    let (mut player, _) = player();
    let capacity = player.library.covers.cap().get();
    let cover = CachedCover {
        handle: Handle::from_rgba(1, 1, vec![0; 4]),
        png: Arc::from([1_u8, 2, 3]),
        hash: 42,
    };
    let expected_id = cover.handle.id();
    for index in 0..=capacity {
        let path = format!("music/{index}.mp3");
        player.state.track = Some(path.clone().into());
        send(
            &mut player,
            Message::Cover(
                path.clone().into(),
                Ok((
                    tags(&path),
                    Some(CachedCover {
                        handle: cover.handle.clone(),
                        png: Arc::clone(&cover.png),
                        hash: cover.hash,
                    }),
                )),
            ),
        );
    }
    assert_eq!(player.library.covers.len(), capacity);
    assert!(!player.library.covers.contains(Path::new("music/0.mp3")));
    send(
        &mut player,
        Message::Cover("old.mp3".into(), Err("stale".into())),
    );
    assert!(player.error.is_none());
    let current = player.state.track.as_ref().unwrap();
    assert_eq!(
        player
            .library
            .covers
            .peek(current)
            .unwrap()
            .as_ref()
            .unwrap()
            .handle
            .id(),
        expected_id
    );
}

#[test]
fn decoding_crops_and_rounds_the_cached_pixels() {
    let source = image::RgbaImage::from_pixel(320, 220, image::Rgba([8, 24, 42, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    source
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let Some(CachedCover {
        handle:
            Handle::Rgba {
                width,
                height,
                pixels,
                ..
            },
        png,
        hash,
    }) = library::decode_cover(bytes.get_ref())
    else {
        panic!("Cover was not decoded to RGBA");
    };
    assert!(!png.is_empty());
    assert_ne!(hash, 0);
    assert_eq!((width, height), (192, 192));
    assert_eq!(pixels.len(), 192 * 192 * 4);
    assert_eq!(pixels[3], 0);
    assert_eq!(pixels[pixels.len() - 1], 0);
    let center = (96 * 192 + 96) * 4;
    assert_eq!(&pixels[center..center + 4], &[8, 24, 42, 255]);
    assert!(library::decode_cover(b"broken").is_none());
}

#[test]
fn intra_root_folder_switch_reuses_cached_tags_without_rereading() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let sub = root.join("Sub");
    std::fs::create_dir(&sub).unwrap();
    let root_track = root.join("root.mp3");
    let sub_track = sub.join("sub.mp3");
    std::fs::write(&root_track, []).unwrap();
    std::fs::write(&sub_track, []).unwrap();

    let (mut player, _) = player();
    let listed_msg = worker_result(player.update(Message::Picked(Some(root.into()))));
    send(&mut player, listed_msg);
    player
        .library
        .tags
        .insert(root_track.clone(), tags(&root_track.to_string_lossy()));
    player
        .library
        .tags
        .insert(sub_track.clone(), tags(&sub_track.to_string_lossy()));

    let sub_listed = worker_result(player.update(Message::Folder(sub.clone())));
    send(&mut player, sub_listed);
    assert!(player.library.tags.contains_key(&root_track));
    assert!(player.library.tags.contains_key(&sub_track));
    assert_eq!(player.load_batch(0).units(), 0);

    let root_listed = worker_result(player.update(Message::Folder(root.into())));
    send(&mut player, root_listed);
    assert!(player.library.tags.contains_key(&root_track));
    assert!(player.library.tags.contains_key(&sub_track));
    assert_eq!(player.load_batch(0).units(), 0);
}

#[test]
fn oversized_cover_downscales_to_bounded_thumbnail() {
    let source = image::RgbaImage::from_pixel(2048, 1536, image::Rgba([20, 40, 60, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    source
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let Some(CachedCover {
        handle:
            Handle::Rgba {
                width,
                height,
                pixels,
                ..
            },
        ..
    }) = library::decode_cover(bytes.get_ref())
    else {
        panic!("Cover was not decoded to RGBA");
    };
    assert_eq!((width, height), (192, 192));
    assert_eq!(pixels.len(), 192 * 192 * 4);
}

#[test]
fn expanded_formats_are_playable_and_opus_remains_browsable() {
    let folder = Arc::new(Folder {
        path: "mixed".into(),
        track_count: 6,
        tracks: [
            "mixed/1.flac",
            "mixed/2.mp3",
            "mixed/3.wav",
            "mixed/4.OGG",
            "mixed/5.m4a",
            "mixed/6.opus",
        ]
        .map(PathBuf::from)
        .into(),
        children: Vec::new(),
    });
    let (mut player, output) = player();
    send(&mut player, Message::Picked(Some("mixed".into())));
    listed(&mut player, folder);
    assert_eq!(player.visible_tracks().count(), 6);
    assert_eq!(player.queue.index_of(Path::new("mixed/5.m4a")), Some(4));
    assert!(player.queue.index_of(Path::new("mixed/6.opus")).is_none());
    send(&mut player, Message::PlayFrom("mixed/3.wav".into()));
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play("mixed/3.wav".into()),
            AudioCommand::PreloadNext {
                path: "mixed/4.OGG".into(),
                replay_gain: 1.0,
            }
        ]
    );
    send(&mut player, Message::PlayFrom("mixed/5.m4a".into()));
    assert_eq!(output.take(), [AudioCommand::Play("mixed/5.m4a".into())]);
    send(&mut player, Message::PlayFrom("mixed/6.opus".into()));
    assert_eq!(output.take(), []);
    assert!(
        player
            .error
            .as_deref()
            .is_some_and(|e| e.contains("Opus playback is not supported"))
    );
}

#[test]
fn format_returns_static_borrowed_labels_for_known_extensions() {
    use std::borrow::Cow;

    for (path, expected) in [
        ("a/song.flac", "FLAC"),
        ("a/song.FLAC", "FLAC"),
        ("a/song.mp3", "MP3"),
        ("a/song.wav", "WAV"),
        ("a/song.OGG", "OGG"),
        ("a/song.m4a", "M4A"),
        ("a/song.opus", "OPUS"),
        ("a/song", ""),
    ] {
        let result = player_core::format_label(Path::new(path));
        assert!(matches!(result, Cow::Borrowed(_)), "path={path}");
        assert_eq!(result.as_ref(), expected);
    }
    let unknown = player_core::format_label(Path::new("a/song.aiff"));
    assert!(matches!(unknown, Cow::Owned(_)));
    assert_eq!(unknown.as_ref(), "AIFF");
}

#[test]
fn parallel_metadata_batch_reads_files_and_stops_on_stale_generation() {
    use std::sync::atomic::AtomicU64;

    let dir = tempfile::tempdir().unwrap();
    let mut paths = Vec::new();
    for i in 0..8 {
        let p = dir.path().join(format!("song_{i}.wav"));
        // Minimal 1-frame mono 8 kHz 16-bit PCM WAV.
        let mut bytes = Vec::with_capacity(46);
        bytes.extend_from_slice(b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0");
        bytes.extend_from_slice(&8000_u32.to_le_bytes());
        bytes.extend_from_slice(&16000_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data\x02\0\0\0\0\0");
        std::fs::write(&p, bytes).unwrap();
        paths.push(p);
    }

    let active = AtomicU64::new(7);
    let loaded = library::read_metadata_batch(&paths, 7, &active);
    assert_eq!(loaded.len(), 8);

    // Stale generation cancels immediately with zero files read.
    active.store(8, Ordering::Release);
    let cancelled = library::read_metadata_batch(&paths, 7, &active);
    assert!(cancelled.is_empty());
}

#[test]
fn contains_ignore_case_handles_empty_needles_unicode_and_multibyte_boundaries() {
    assert!(library::contains_ignore_case("", ""));
    assert!(library::contains_ignore_case("abc", ""));
    assert!(library::contains_ignore_case("Кино", ""));
    assert!(!library::contains_ignore_case("", "a"));
    assert!(!library::contains_ignore_case("", "é"));

    assert!(library::contains_ignore_case("Hello World", "world"));
    assert!(!library::contains_ignore_case("Hello World", "xyz"));
    assert!(!library::contains_ignore_case("Hello World", "é"));

    assert!(library::contains_ignore_case("ÉTÉ à Kyoto", "été"));
    assert!(library::contains_ignore_case("ÉTÉ à Kyoto", "kyoto"));
    assert!(library::contains_ignore_case("Café", "café"));
    assert!(!library::contains_ignore_case("Café", "cafe"));

    assert!(library::contains_ignore_case(
        "Кино — Группа Крови",
        "группа крови"
    ));
    assert!(library::contains_ignore_case("АБАБВ", "абв"));
    assert!(!library::contains_ignore_case("АБАБВ", "абг"));

    assert!(library::contains_ignore_case("🎵Кино—Été", "кино—été"));
    assert!(!library::contains_ignore_case("é", "éé"));

    assert!(library::contains_ignore_case(
        "İSTANBUL",
        "i\u{0307}stanbul"
    ));
    assert!(library::contains_ignore_case("İSTANBUL", "\u{0307}stan"));

    // Non-ASCII filter remains active across multiple tag batches.
    let (mut player, _) = player();
    send(&mut player, Message::Filter("  КИНО  ".into()));
    assert!(player.library.rows.is_empty());
    let mut first = tags("music/c.mp3");
    first.title = Some("Другое".into());
    send(&mut player, Message::Tags(1, 0..3, Ok(Arc::from([first]))));
    assert!(player.library.rows.is_empty());
    let mut second = tags("music/d.mp3");
    second.title = Some("Кино — Пачка сигарет".into());
    send(&mut player, Message::Tags(1, 3..5, Ok(Arc::from([second]))));
    assert_eq!(player.library.rows, [3]);
    assert_eq!(player.library.filter, "  КИНО  ");
}

#[test]
fn prune_cached_tags_retains_active_and_listing_entries_without_cliff_eviction() {
    use std::collections::HashMap;

    let listing = [
        player_core::ListedTrack {
            path: "music/keep_a.mp3".into(),
            relative_folder: "".into(),
        },
        player_core::ListedTrack {
            path: "music/keep_b.mp3".into(),
            relative_folder: "".into(),
        },
    ];
    let active = PathBuf::from("music/active.mp3");

    let mut map = HashMap::new();
    map.insert(active.clone(), tags("music/active.mp3"));
    for track in &listing {
        map.insert(track.path.clone(), tags(&track.path.to_string_lossy()));
    }
    for i in 0..7 {
        let path = format!("music/stale_{i}.mp3");
        map.insert(PathBuf::from(&path), tags(&path));
    }

    library::prune_cached_tags(&mut map, Some(active.as_path()), &listing, 6);
    assert_eq!(map.len(), 6);
    assert!(map.contains_key(&active));
    for track in &listing {
        assert!(map.contains_key(&track.path));
    }
    let surviving_stale = (0..7)
        .filter(|i| map.contains_key(Path::new(&format!("music/stale_{i}.mp3"))))
        .count();
    assert_eq!(surviving_stale, 3);

    // When protected entries alone exceed the cap, only unprotected entries are evicted.
    let mut tight = HashMap::new();
    tight.insert(active.clone(), tags("music/active.mp3"));
    let listing_three = [
        player_core::ListedTrack {
            path: "music/l1.mp3".into(),
            relative_folder: "".into(),
        },
        player_core::ListedTrack {
            path: "music/l2.mp3".into(),
            relative_folder: "".into(),
        },
        player_core::ListedTrack {
            path: "music/l3.mp3".into(),
            relative_folder: "".into(),
        },
    ];
    for track in &listing_three {
        tight.insert(track.path.clone(), tags(&track.path.to_string_lossy()));
    }
    for i in 0..4 {
        let path = format!("music/extra_{i}.mp3");
        tight.insert(PathBuf::from(&path), tags(&path));
    }

    library::prune_cached_tags(&mut tight, Some(active.as_path()), &listing_three, 2);
    assert_eq!(tight.len(), 4);
    assert!(tight.contains_key(&active));
    for track in &listing_three {
        assert!(tight.contains_key(&track.path));
    }
}

#[test]
fn install_bounds_cached_tags_on_folder_switch_and_playlist_load() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let sub = root.join("sub");
    std::fs::create_dir(&sub).unwrap();
    let active = root.join("active.wav");
    let sub_a = sub.join("sub_a.wav");
    let sub_b = sub.join("sub_b.wav");
    for path in [&active, &sub_a, &sub_b] {
        std::fs::write(path, []).unwrap();
    }
    let playlist_path = root.join("mix.m3u8");
    std::fs::write(&playlist_path, "sub/sub_a.wav\nsub/sub_b.wav\n").unwrap();

    let (mut player, _) = player();
    let listed_msg = worker_result(player.update(Message::Picked(Some(root.to_owned()))));
    send(&mut player, listed_msg);
    player.playback = PlaybackState::Playing;
    player.state.track = Some(active.clone());

    let fill_over_cap = |player: &mut crate::Player, tag_prefix: &str| {
        player
            .library
            .tags
            .insert(active.clone(), tags(&active.to_string_lossy()));
        player
            .library
            .tags
            .insert(sub_a.clone(), tags(&sub_a.to_string_lossy()));
        player
            .library
            .tags
            .insert(sub_b.clone(), tags(&sub_b.to_string_lossy()));
        let mut idx = 0;
        while player.library.tags.len() < library::MAX_CACHED_TAGS + 25 {
            let path = format!("{tag_prefix}_{idx}.mp3");
            player
                .library
                .tags
                .insert(PathBuf::from(&path), tags(&path));
            idx += 1;
        }
    };

    fill_over_cap(&mut player, "folder_stale");
    let sub_msg = worker_result(player.update(Message::Folder(sub)));
    send(&mut player, sub_msg);
    assert_eq!(player.library.tags.len(), library::MAX_CACHED_TAGS);
    assert!(player.library.tags.contains_key(&active));
    assert!(player.library.tags.contains_key(&sub_a));
    assert!(player.library.tags.contains_key(&sub_b));

    fill_over_cap(&mut player, "playlist_stale");
    let pl_msg = worker_result(player.update(Message::PickedPlaylist(Some(playlist_path))));
    send(&mut player, pl_msg);
    assert_eq!(player.library.tags.len(), library::MAX_CACHED_TAGS);
    assert!(player.library.tags.contains_key(&active));
    assert!(player.library.tags.contains_key(&sub_a));
    assert!(player.library.tags.contains_key(&sub_b));
}

#[test]
fn load_cover_worker_loads_sidecar_into_lru_cache_and_populates_media_png() {
    let dir = tempfile::tempdir().unwrap();
    let track = dir.path().join("song.wav");
    // Minimal 1-frame mono 8 kHz 16-bit PCM WAV (no embedded picture).
    let mut wav = Vec::with_capacity(46);
    wav.extend_from_slice(b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&8000_u32.to_le_bytes());
    wav.extend_from_slice(&16000_u32.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data\x02\0\0\0\0\0");
    std::fs::write(&track, wav).unwrap();

    let source = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 120, 200, 255]));
    source
        .save_with_format(dir.path().join("Cover.PNG"), image::ImageFormat::Png)
        .unwrap();

    let (mut player, _) = player();
    player.state.track = Some(track.clone());
    let cover_msg = worker_result(player.load_cover());
    send(&mut player, cover_msg);

    let cached = player
        .library
        .covers
        .peek(&track)
        .expect("cover should be cached")
        .as_ref()
        .expect("sidecar cover should decode");
    assert!(!cached.png.is_empty());
    assert_ne!(cached.hash, 0);
}

#[test]
fn shared_sidecar_cover_reuses_handle_invalidates_on_change_and_keeps_embedded_priority() {
    use std::time::SystemTime;

    let write_tiny_wav = |path: &Path, embedded_png: Option<&[u8]>| {
        let mut wav = Vec::with_capacity(46);
        wav.extend_from_slice(b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend_from_slice(&8000_u32.to_le_bytes());
        wav.extend_from_slice(&16000_u32.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data\x02\0\0\0\0\0");
        if let Some(png) = embedded_png {
            // Append an ID3v2.3 APIC CoverFront frame inside a RIFF `id3 ` chunk.
            let mut apic = Vec::with_capacity(13 + png.len());
            apic.push(0); // ISO-8859-1 encoding
            apic.extend_from_slice(b"image/png\0");
            apic.push(3); // CoverFront
            apic.push(0); // empty description
            apic.extend_from_slice(png);

            let mut id3_body = Vec::with_capacity(10 + apic.len());
            id3_body.extend_from_slice(b"APIC");
            id3_body.extend_from_slice(&u32::try_from(apic.len()).unwrap().to_be_bytes());
            id3_body.extend_from_slice(&[0, 0]);
            id3_body.extend_from_slice(&apic);

            let body_len = u32::try_from(id3_body.len()).unwrap();
            let synchsafe = [
                ((body_len >> 21) & 0x7f) as u8,
                ((body_len >> 14) & 0x7f) as u8,
                ((body_len >> 7) & 0x7f) as u8,
                (body_len & 0x7f) as u8,
            ];
            let mut id3 = Vec::with_capacity(10 + id3_body.len());
            id3.extend_from_slice(b"ID3\x03\0\0");
            id3.extend_from_slice(&synchsafe);
            id3.extend_from_slice(&id3_body);

            wav.extend_from_slice(b"id3 ");
            wav.extend_from_slice(&u32::try_from(id3.len()).unwrap().to_le_bytes());
            wav.extend_from_slice(&id3);
            if id3.len() % 2 == 1 {
                wav.push(0);
            }
            let riff_len = u32::try_from(wav.len() - 8).unwrap();
            wav[4..8].copy_from_slice(&riff_len.to_le_bytes());
        }
        std::fs::write(path, wav).unwrap();
    };
    let png_bytes = |w: u32, h: u32, rgba: [u8; 4]| {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba(rgba));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        buf.into_inner()
    };

    let dir = tempfile::tempdir().unwrap();
    let t1 = dir.path().join("01.wav");
    let t2 = dir.path().join("02.wav");
    let t3 = dir.path().join("03.wav");
    let t4 = dir.path().join("04_embedded.wav");
    for path in [&t1, &t2, &t3] {
        write_tiny_wav(path, None);
    }
    let embedded_png = png_bytes(48, 48, [10, 220, 40, 255]);
    write_tiny_wav(&t4, Some(&embedded_png));

    let cover_path = dir.path().join("Cover.PNG");
    let base_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    std::fs::write(&cover_path, png_bytes(64, 64, [40, 120, 200, 255])).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&cover_path)
        .unwrap()
        .set_modified(base_time)
        .unwrap();

    let (mut player, _) = player();
    let load = |player: &mut crate::Player, track: &Path| {
        player.state.track = Some(track.to_owned());
        let msg = worker_result(player.load_cover());
        send(player, msg);
        player
            .library
            .covers
            .peek(track)
            .expect("cover entry should exist")
            .as_ref()
            .expect("cover should decode")
            .clone()
    };

    let c1 = load(&mut player, &t1);
    assert_eq!(player.library.cover_decodes.load(Ordering::Relaxed), 1);

    let c2 = load(&mut player, &t2);
    assert_eq!(player.library.cover_decodes.load(Ordering::Relaxed), 1);
    assert_eq!(c1.handle.id(), c2.handle.id());
    assert!(Arc::ptr_eq(&c1.png, &c2.png));
    assert_eq!(c1.hash, c2.hash);

    // Modifying sidecar mtime and bytes invalidates the shared cache.
    std::fs::write(&cover_path, png_bytes(80, 80, [220, 60, 40, 255])).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&cover_path)
        .unwrap()
        .set_modified(base_time + Duration::from_secs(2))
        .unwrap();
    let c3 = load(&mut player, &t3);
    assert_eq!(player.library.cover_decodes.load(Ordering::Relaxed), 2);
    assert_ne!(c1.handle.id(), c3.handle.id());
    assert!(!Arc::ptr_eq(&c1.png, &c3.png));
    assert_ne!(c1.hash, c3.hash);

    // Embedded cover still takes priority over sidecar.
    let c4 = load(&mut player, &t4);
    assert_eq!(player.library.cover_decodes.load(Ordering::Relaxed), 3);
    assert_ne!(c4.handle.id(), c3.handle.id());
    assert_ne!(c4.hash, c3.hash);

    // Sidecar cache remains bounded across distinct folders.
    let cap = player
        .library
        .sidecar_covers
        .lock()
        .unwrap()
        .lru
        .cap()
        .get();
    let sidecar_bytes = png_bytes(32, 32, [90, 90, 180, 255]);
    for i in 0..=cap {
        let sub = dir.path().join(format!("album_{i}"));
        std::fs::create_dir(&sub).unwrap();
        let track = sub.join("track.wav");
        write_tiny_wav(&track, None);
        std::fs::write(sub.join("cover.png"), &sidecar_bytes).unwrap();
        let _ = load(&mut player, &track);
    }
    assert_eq!(player.library.sidecar_covers.lock().unwrap().lru.len(), cap);
}

#[test]
fn sort_direction_toggles_and_resets_across_columns() {
    use library::{SortColumn, SortDirection, TrackSort};

    let mut sort = TrackSort::Default;
    sort = sort.toggle(SortColumn::Title);
    assert_eq!(
        sort,
        TrackSort::By {
            column: SortColumn::Title,
            direction: SortDirection::Ascending,
        }
    );
    sort = sort.toggle(SortColumn::Title);
    assert_eq!(
        sort,
        TrackSort::By {
            column: SortColumn::Title,
            direction: SortDirection::Descending,
        }
    );
    // Switching columns starts at Ascending for the new column.
    sort = sort.toggle(SortColumn::Artist);
    assert_eq!(
        sort,
        TrackSort::By {
            column: SortColumn::Artist,
            direction: SortDirection::Ascending,
        }
    );
    sort = sort.toggle(SortColumn::Artist);
    sort = sort.toggle(SortColumn::Artist);
    assert_eq!(sort, TrackSort::Default);
}

#[test]
fn column_sorting_handles_missing_metadata_and_natural_ties() {
    use library::SortColumn;

    let files = [
        "lib/02 Zeta.mp3",
        "lib/Alpha 10.flac",
        "lib/Alpha 2.wav",
        "lib/Beta.ogg",
        "lib/Gamma.m4a",
    ];
    let folder = Arc::new(Folder {
        path: "lib".into(),
        track_count: files.len(),
        tracks: files.map(PathBuf::from).into(),
        children: Vec::new(),
    });
    let (mut player, _) = player();
    send(&mut player, Message::Picked(Some("lib".into())));
    listed(&mut player, folder);

    let meta = |path: &str,
                title: Option<&str>,
                artist: Option<&str>,
                track_number: Option<u32>,
                secs: Option<u64>| TrackMetadata {
        path: path.into(),
        title: title.map(str::to_owned),
        artist: artist.map(str::to_owned),
        album: None,
        track_number,
        duration: secs.map(Duration::from_secs),
        codec: None,
        sample_rate_hz: None,
        replay_gain: player_core::ReplayGain::default(),
    };
    let batch = [
        // Tag track_number 5 overrides leading filename 02.
        meta(
            "lib/02 Zeta.mp3",
            Some("Zeta"),
            Some("B"),
            Some(5),
            Some(180),
        ),
        // Missing title falls back to filename "Alpha 10.flac"; missing artist & duration.
        meta("lib/Alpha 10.flac", None, None, Some(1), None),
        // Missing title falls back to filename "Alpha 2.wav"; missing track number.
        meta("lib/Alpha 2.wav", None, Some("a"), None, Some(60)),
        meta("lib/Beta.ogg", Some("Beta"), Some("A"), Some(1), Some(60)),
        meta("lib/Gamma.m4a", Some("Gamma"), None, None, None),
    ];
    let generation = player.library.request;
    send(
        &mut player,
        Message::Tags(generation, 0..5, Ok(Arc::from(batch))),
    );

    let names = |p: &crate::Player| -> Vec<String> {
        p.visible_tracks().map(|path| library::name(path)).collect()
    };

    // Track number Asc: 1 (Alpha 10.flac, Beta.ogg by natural title), 5 (Zeta), missing last (Alpha 2.wav, Gamma.m4a).
    send(&mut player, Message::SortBy(SortColumn::TrackNumber));
    assert_eq!(
        names(&player),
        [
            "Alpha 10.flac",
            "Beta.ogg",
            "02 Zeta.mp3",
            "Alpha 2.wav",
            "Gamma.m4a"
        ]
    );
    // Track number Desc: missing still last.
    send(&mut player, Message::SortBy(SortColumn::TrackNumber));
    assert_eq!(
        names(&player),
        [
            "02 Zeta.mp3",
            "Alpha 10.flac",
            "Beta.ogg",
            "Alpha 2.wav",
            "Gamma.m4a"
        ]
    );

    // Title Asc: natural order Alpha 2.wav < Alpha 10.flac < Beta < Gamma < Zeta.
    send(&mut player, Message::SortBy(SortColumn::Title));
    assert_eq!(
        names(&player),
        [
            "Alpha 2.wav",
            "Alpha 10.flac",
            "Beta.ogg",
            "Gamma.m4a",
            "02 Zeta.mp3"
        ]
    );
    // Title Desc.
    send(&mut player, Message::SortBy(SortColumn::Title));
    assert_eq!(
        names(&player),
        [
            "02 Zeta.mp3",
            "Gamma.m4a",
            "Beta.ogg",
            "Alpha 10.flac",
            "Alpha 2.wav"
        ]
    );

    // Artist Asc: missing last; case-insensitive tie "a" vs "A" breaks by title (Alpha 2.wav before Beta).
    send(&mut player, Message::SortBy(SortColumn::Artist));
    assert_eq!(
        names(&player),
        [
            "Alpha 2.wav",
            "Beta.ogg",
            "02 Zeta.mp3",
            "Alpha 10.flac",
            "Gamma.m4a"
        ]
    );
    // Artist Desc: missing still last.
    send(&mut player, Message::SortBy(SortColumn::Artist));
    assert_eq!(
        names(&player),
        [
            "02 Zeta.mp3",
            "Alpha 2.wav",
            "Beta.ogg",
            "Alpha 10.flac",
            "Gamma.m4a"
        ]
    );

    // Format Asc: FLAC, M4A, MP3, OGG, WAV.
    send(&mut player, Message::SortBy(SortColumn::Format));
    assert_eq!(
        names(&player),
        [
            "Alpha 10.flac",
            "Gamma.m4a",
            "02 Zeta.mp3",
            "Beta.ogg",
            "Alpha 2.wav"
        ]
    );

    // Time Asc: 60s (Alpha 2.wav, Beta), 180s (Zeta), missing last (Alpha 10.flac, Gamma).
    send(&mut player, Message::SortBy(SortColumn::Duration));
    assert_eq!(
        names(&player),
        [
            "Alpha 2.wav",
            "Beta.ogg",
            "02 Zeta.mp3",
            "Alpha 10.flac",
            "Gamma.m4a"
        ]
    );
    // Time Desc: missing still last.
    send(&mut player, Message::SortBy(SortColumn::Duration));
    assert_eq!(
        names(&player),
        [
            "02 Zeta.mp3",
            "Alpha 2.wav",
            "Beta.ogg",
            "Alpha 10.flac",
            "Gamma.m4a"
        ]
    );
}

#[test]
fn sorting_syncs_queue_preload_cancel_and_late_tags_on_playlists() {
    use library::SortColumn;

    let dir = tempfile::tempdir().unwrap();
    let t2 = dir.path().join("02.wav");
    let t1 = dir.path().join("01.wav");
    let t3 = dir.path().join("03.wav");
    for p in [&t2, &t1, &t3] {
        let mut bytes = Vec::with_capacity(46);
        bytes.extend_from_slice(b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0");
        bytes.extend_from_slice(&8000_u32.to_le_bytes());
        bytes.extend_from_slice(&16000_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data\x02\0\0\0\0\0");
        std::fs::write(p, bytes).unwrap();
    }
    let pl_path = dir.path().join("mix.m3u8");
    std::fs::write(&pl_path, "02.wav\n01.wav\n03.wav\n").unwrap();

    let (mut player, output) = player();
    let opened = worker_result(player.update(Message::PickedPlaylist(Some(pl_path))));
    send(&mut player, opened);
    send(&mut player, Message::PlayFrom(t2.clone()));
    assert_eq!(
        output.take(),
        [
            AudioCommand::Play(t2.clone()),
            AudioCommand::PreloadNext {
                path: t1.clone(),
                replay_gain: 1.0,
            }
        ]
    );

    // Sorting Title Asc orders [01, 02, 03] so current track 02 moves to row 1 and next becomes 03.
    send(&mut player, Message::SortBy(SortColumn::Title));
    assert_eq!(
        player.visible_tracks().cloned().collect::<Vec<_>>(),
        vec![t1.clone(), t2.clone(), t3.clone()]
    );
    assert_eq!(player.current_track_row(), Some(1));
    assert_eq!(player.queue.peek_next(), Some(t3.as_path()));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext {
            path: t3.clone(),
            replay_gain: 1.0,
        }]
    );

    // Late tags arrive while sorted on a playlist -> re-applies sort immediately!
    // Give 02 title "Zzz" so it becomes last under Title Asc and triggers CancelPreload.
    let mut m2 = tags(&t2.to_string_lossy());
    m2.title = Some("Zzz".into());
    let mut m1 = tags(&t1.to_string_lossy());
    m1.title = Some("Mmm".into());
    let mut m3 = tags(&t3.to_string_lossy());
    m3.title = Some("Aaa".into());
    let generation = player.library.request;
    send(
        &mut player,
        Message::Tags(generation, 0..3, Ok(Arc::from([m2, m1, m3]))),
    );
    assert_eq!(
        player.visible_tracks().cloned().collect::<Vec<_>>(),
        vec![t3.clone(), t1.clone(), t2.clone()]
    );
    assert_eq!(player.current_track_row(), Some(2));
    assert_eq!(player.queue.peek_next(), None);
    assert_eq!(output.take(), [AudioCommand::CancelPreload]);

    // Toggling Title -> Desc puts 02 first; next becomes 01.
    send(&mut player, Message::SortBy(SortColumn::Title));
    assert_eq!(
        player.visible_tracks().cloned().collect::<Vec<_>>(),
        vec![t2.clone(), t1.clone(), t3.clone()]
    );
    assert_eq!(player.current_track_row(), Some(0));
    assert_eq!(
        output.take(),
        [AudioCommand::PreloadNext {
            path: t1.clone(),
            replay_gain: 1.0,
        }]
    );

    // Toggling Title -> Default restores explicit playlist order [02, 01, 03].
    send(&mut player, Message::SortBy(SortColumn::Title));
    assert_eq!(
        player.visible_tracks().cloned().collect::<Vec<_>>(),
        vec![t2, t1, t3]
    );
    assert_eq!(player.current_track_row(), Some(0));
}

#[test]
fn cover_with_unchanged_tags_preserves_list_revision_and_caches_cover() {
    use library::SortColumn;

    let cover = CachedCover {
        handle: Handle::from_rgba(1, 1, vec![0; 4]),
        png: Arc::from([1_u8, 2, 3]),
        hash: 7,
    };
    let expected_id = cover.handle.id();

    let (mut p, output) = player();
    p.library
        .tags
        .insert("music/a.FLAC".into(), tags("music/a.FLAC"));
    send(&mut p, Message::SortBy(SortColumn::Title));
    send(&mut p, Message::Filter("Atlantic".into()));
    send(&mut p, Message::Play);
    let _ = output.take();
    let rev = p.library.list_revision;

    send(
        &mut p,
        Message::Cover(
            "music/a.FLAC".into(),
            Ok((tags("music/a.FLAC"), Some(cover))),
        ),
    );
    assert_eq!(p.library.list_revision, rev);
    assert_eq!(
        p.library
            .covers
            .peek(Path::new("music/a.FLAC"))
            .and_then(Option::as_ref)
            .map(|c| c.handle.id()),
        Some(expected_id)
    );
    assert_eq!(output.take(), []);

    // When a previous preload hit QueueFull, unchanged tags still retry preload without bumping revision.
    let (mut p2, output2) = player();
    p2.library
        .tags
        .insert("music/a.FLAC".into(), tags("music/a.FLAC"));
    output2.capacity.store(1, Ordering::Relaxed);
    send(&mut p2, Message::Play);
    assert_eq!(output2.take(), [AudioCommand::Play("music/a.FLAC".into())]);
    output2.capacity.store(usize::MAX, Ordering::Relaxed);
    let rev2 = p2.library.list_revision;

    send(
        &mut p2,
        Message::Cover("music/a.FLAC".into(), Ok((tags("music/a.FLAC"), None))),
    );
    assert_eq!(p2.library.list_revision, rev2);
    assert_eq!(
        output2.take(),
        [AudioCommand::PreloadNext {
            path: "music/c.mp3".into(),
            replay_gain: 1.0,
        }]
    );
}

#[test]
fn cover_with_changed_tags_updates_revision_replay_gain_and_sort() {
    use library::SortColumn;
    use player_core::ReplayGain;

    let titled = |path: &str, title: &str| TrackMetadata {
        title: Some(title.into()),
        ..tags(path)
    };
    let (mut p, output) = player();
    p.library
        .tags
        .insert("music/a.FLAC".into(), titled("music/a.FLAC", "Alpha"));
    p.library
        .tags
        .insert("music/c.mp3".into(), titled("music/c.mp3", "Beta"));
    p.library
        .tags
        .insert("music/d.mp3".into(), titled("music/d.mp3", "Gamma"));
    send(&mut p, Message::SortBy(SortColumn::Title));
    send(&mut p, Message::CycleReplayGain);
    send(&mut p, Message::PlayFrom("music/a.FLAC".into()));
    let _ = output.take();
    let rev = p.library.list_revision;

    let mut updated = titled("music/a.FLAC", "Zeta");
    updated.replay_gain = ReplayGain {
        track_gain_db: Some(-6.0),
        track_peak: Some(1.0),
        ..ReplayGain::default()
    };
    send(
        &mut p,
        Message::Cover("music/a.FLAC".into(), Ok((updated, None))),
    );

    assert_ne!(p.library.list_revision, rev);
    assert_eq!(
        p.library.tags[Path::new("music/a.FLAC")].title.as_deref(),
        Some("Zeta")
    );
    assert_eq!(
        p.visible_tracks().last().map(PathBuf::as_path),
        Some(Path::new("music/a.FLAC"))
    );
    let expected_gain = 10_f32.powf(-6.0 / 20.0);
    let cmds = output.take();
    assert!(
        cmds.iter().any(
            |c| matches!(c, AudioCommand::SetReplayGain(g) if (*g - expected_gain).abs() < 1e-5)
        ),
        "cmds={cmds:?}"
    );
    assert!(
        cmds.iter()
            .any(|c| matches!(c, AudioCommand::CancelPreload)),
        "cmds={cmds:?}"
    );
}

#[test]
fn fully_cached_install_sends_only_sorted_preload_and_syncs_replay_gain() {
    use player_core::{ReplayGain, ReplayGainMode};

    let (mut player, output) = player();
    player.state.replay_gain = ReplayGainMode::Track;
    player.playback = PlaybackState::Playing;
    player.state.track = Some("music/c.mp3".into());
    output.take();

    let tag = |path: &str, number: u32, gain_db: f32| TrackMetadata {
        track_number: Some(number),
        replay_gain: ReplayGain {
            track_gain_db: Some(gain_db),
            ..ReplayGain::default()
        },
        ..tags(path)
    };
    // d=1, c=2, a=3, b=4 sorts the folder to [d, c, a, b]; e is its own folder.
    let cached = vec![
        tag("music/a.FLAC", 3, -3.0),
        tag("music/b.opus", 4, -1.0),
        tag("music/c.mp3", 2, -6.0),
        tag("music/d.mp3", 1, -9.0),
        tag("music/live/e.mp3", 1, -2.0),
    ];
    let gain = |t: &TrackMetadata| t.replay_gain.linear_gain(ReplayGainMode::Track);
    let (a_gain, c_gain) = (gain(&cached[0]), gain(&cached[2]));
    let listing = library::Listing::new(super::root(), None).with_cached_tags(cached);
    let request = player.library.request;
    send(&mut player, Message::Listed(request, Ok(Arc::new(listing))));

    assert_eq!(
        output.take(),
        [
            AudioCommand::PreloadNext {
                path: "music/a.FLAC".into(),
                replay_gain: a_gain,
            },
            AudioCommand::SetReplayGain(c_gain),
        ]
    );
    assert_eq!(player.queue.peek_next(), Some(Path::new("music/a.FLAC")));
}

fn write_minimal_wav(path: &Path) {
    let mut wav = Vec::with_capacity(46);
    wav.extend_from_slice(b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&8000_u32.to_le_bytes());
    wav.extend_from_slice(&16000_u32.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data\x02\0\0\0\0\0");
    std::fs::write(path, wav).unwrap();
}

fn write_solid_png(path: &Path, rgba: [u8; 4]) {
    let img = image::RgbaImage::from_pixel(32, 32, image::Rgba(rgba));
    img.save_with_format(path, image::ImageFormat::Png).unwrap();
}

#[test]
fn root_switch_while_sidecar_cache_locked_invalidates_lazily_without_blocking() {
    let dir = tempfile::tempdir().unwrap();
    let root_a = dir.path().join("root_a");
    let root_b = dir.path().join("root_b");
    std::fs::create_dir_all(&root_a).unwrap();
    std::fs::create_dir_all(&root_b).unwrap();

    let a1 = root_a.join("a1.wav");
    let a2 = root_a.join("a2.wav");
    let b1 = root_b.join("b1.wav");
    let cover_a = root_a.join("cover.png");
    let cover_b = root_b.join("cover.png");
    for p in [&a1, &a2, &b1] {
        write_minimal_wav(p);
    }
    write_solid_png(&cover_a, [20, 120, 220, 255]);
    write_solid_png(&cover_b, [220, 80, 40, 255]);

    let folder_a = Arc::new(Folder {
        path: root_a.clone(),
        track_count: 2,
        tracks: vec![a1.clone(), a2.clone()],
        children: Vec::new(),
    });
    let folder_b = Arc::new(Folder {
        path: root_b.clone(),
        track_count: 1,
        tracks: vec![b1.clone()],
        children: Vec::new(),
    });

    let (mut player, _) = player();
    send(&mut player, Message::Picked(Some(root_a.clone())));
    listed(&mut player, folder_a);

    player.state.track = Some(a1);
    let msg_a = worker_result(player.load_cover());
    send(&mut player, msg_a);
    assert_eq!(player.library.cover_decodes.load(Ordering::Relaxed), 1);
    assert!(
        player
            .library
            .sidecar_covers
            .lock()
            .unwrap()
            .lru
            .contains(&cover_a)
    );

    // Switch roots while the sidecar cache mutex is held: install must not block.
    let sidecars_arc = Arc::clone(&player.library.sidecar_covers);
    let guard = sidecars_arc.lock().unwrap();
    send(&mut player, Message::Picked(Some(root_b)));
    listed(&mut player, folder_b);
    drop(guard);

    player.state.track = Some(b1);
    let msg_b = worker_result(player.load_cover());
    send(&mut player, msg_b);
    assert_eq!(player.library.cover_decodes.load(Ordering::Relaxed), 2);
    {
        let sidecars = player.library.sidecar_covers.lock().unwrap();
        assert!(!sidecars.lru.contains(&cover_a));
        assert!(sidecars.lru.contains(&cover_b));
    }

    // Switching to a fresh Arc<Folder> for root_a while locked must still invalidate cover_a.
    let folder_a_again = Arc::new(Folder {
        path: root_a.clone(),
        track_count: 2,
        tracks: vec![root_a.join("a1.wav"), a2.clone()],
        children: Vec::new(),
    });
    let guard = sidecars_arc.lock().unwrap();
    send(&mut player, Message::Picked(Some(root_a)));
    listed(&mut player, folder_a_again);
    drop(guard);

    player.state.track = Some(a2);
    let msg_a2 = worker_result(player.load_cover());
    send(&mut player, msg_a2);
    assert_eq!(player.library.cover_decodes.load(Ordering::Relaxed), 3);
}

#[test]
fn stale_cover_worker_from_older_root_epoch_cannot_reinsert_sidecar_cache() {
    let dir = tempfile::tempdir().unwrap();
    let root_a = dir.path().join("root_a");
    let root_b = dir.path().join("root_b");
    std::fs::create_dir_all(&root_a).unwrap();
    std::fs::create_dir_all(&root_b).unwrap();

    let a1 = root_a.join("a1.wav");
    let b1 = root_b.join("b1.wav");
    let cover_a = root_a.join("cover.png");
    let cover_b = root_b.join("cover.png");
    write_minimal_wav(&a1);
    write_minimal_wav(&b1);
    write_solid_png(&cover_a, [20, 120, 220, 255]);
    write_solid_png(&cover_b, [220, 80, 40, 255]);

    let folder_a = Arc::new(Folder {
        path: root_a.clone(),
        track_count: 1,
        tracks: vec![a1.clone()],
        children: Vec::new(),
    });
    let folder_b = Arc::new(Folder {
        path: root_b.clone(),
        track_count: 1,
        tracks: vec![b1],
        children: Vec::new(),
    });

    let (mut player, _) = player();
    send(&mut player, Message::Picked(Some(root_a)));
    listed(&mut player, folder_a);

    player.state.track = Some(a1);
    let stale_task = player.load_cover();

    send(&mut player, Message::Picked(Some(root_b)));
    listed(&mut player, folder_b);

    let stale_msg = worker_result(stale_task);
    assert!(matches!(stale_msg, Message::Cover(_, Ok((_, Some(_))))));
    assert!(
        !player
            .library
            .sidecar_covers
            .lock()
            .unwrap()
            .lru
            .contains(&cover_a)
    );
    assert!(player.library.sidecar_covers.lock().unwrap().lru.is_empty());
}

#[test]
fn sort_rows_preserves_order_for_all_columns_unicode_ties_and_non_ascii_paths() {
    use library::SortColumn;

    let folder = Arc::new(Folder {
        path: "lib".into(),
        track_count: 10,
        tracks: [
            "lib/02 Кино.flac",
            "lib/Кино 10.mp3",
            "lib/Кино 2.ogg",
            "lib/Étoile.wav",
            "lib/no_ext",
            "lib/alpha_lower.m4a",
            "lib/alpha_upper.mp3",
            "lib/cafe_lower.wav",
            "lib/cafe_upper.flac",
        ]
        .map(PathBuf::from)
        .into(),
        children: vec![
            Folder {
                path: "lib/Disc 10".into(),
                track_count: 1,
                tracks: vec!["lib/Disc 10/dup.mp3".into()],
                children: Vec::new(),
            },
            Folder {
                path: "lib/Disc 2".into(),
                track_count: 1,
                tracks: vec!["lib/Disc 2/dup.mp3".into()],
                children: Vec::new(),
            },
        ],
    });
    let (mut player, _) = player();
    send(&mut player, Message::Picked(Some("lib".into())));
    listed(&mut player, folder);

    let meta = |path: &str,
                title: Option<&str>,
                artist: Option<&str>,
                track_number: Option<u32>,
                secs: Option<u64>| TrackMetadata {
        path: path.into(),
        title: title.map(str::to_owned),
        artist: artist.map(str::to_owned),
        album: None,
        track_number,
        duration: secs.map(Duration::from_secs),
        codec: None,
        sample_rate_hz: None,
        replay_gain: player_core::ReplayGain::default(),
    };
    let batch = [
        // Untagged / empty & whitespace title & artist exercise filename fallback and missing-last.
        meta(
            "lib/02 Кино.flac",
            Some("   "),
            Some(" \t "),
            None,
            Some(120),
        ),
        meta("lib/Кино 10.mp3", None, Some("été 10"), Some(3), Some(30)),
        meta("lib/Кино 2.ogg", None, Some("Été 2"), Some(1), None),
        meta("lib/Étoile.wav", None, Some("Zed"), None, Some(90)),
        meta("lib/no_ext", Some("NoExt"), None, Some(10), Some(60)),
        meta(
            "lib/alpha_lower.m4a",
            Some("alpha"),
            Some("b"),
            Some(2),
            Some(60),
        ),
        meta(
            "lib/alpha_upper.mp3",
            Some("Alpha"),
            Some("B"),
            Some(2),
            Some(60),
        ),
        meta("lib/cafe_lower.wav", Some("café"), Some("a"), None, None),
        meta("lib/cafe_upper.flac", Some("Café"), Some("A"), None, None),
        meta(
            "lib/Disc 10/dup.mp3",
            Some("Same"),
            Some("Same"),
            Some(5),
            Some(45),
        ),
        meta(
            "lib/Disc 2/dup.mp3",
            Some("Same"),
            Some("Same"),
            Some(5),
            Some(45),
        ),
    ];
    let generation = player.library.request;
    send(
        &mut player,
        Message::Tags(generation, 0..11, Ok(Arc::from(batch))),
    );

    let keys = |p: &crate::Player| -> Vec<String> {
        p.library
            .rows
            .iter()
            .map(|&i| {
                let t = &p.library.tracks[i];
                if t.relative_folder.is_empty() {
                    library::name(&t.path)
                } else {
                    format!("{}/{}", t.relative_folder, library::name(&t.path))
                }
            })
            .collect()
    };

    // TrackNumber Asc: 1 (Кино 2), 2 (02 Кино via filename, Alpha, alpha), 3 (Кино 10),
    // 5 (Disc 2/dup, Disc 10/dup), 10 (no_ext), missing last (café, Café, Étoile).
    send(&mut player, Message::SortBy(SortColumn::TrackNumber));
    assert_eq!(
        keys(&player),
        [
            "Кино 2.ogg",
            "02 Кино.flac",
            "alpha_upper.mp3",
            "alpha_lower.m4a",
            "Кино 10.mp3",
            "Disc 2/dup.mp3",
            "Disc 10/dup.mp3",
            "no_ext",
            "cafe_upper.flac",
            "cafe_lower.wav",
            "Étoile.wav",
        ]
    );
    // TrackNumber Desc: missing still last, ties still by natural title then case-sensitive title then folder.
    send(&mut player, Message::SortBy(SortColumn::TrackNumber));
    assert_eq!(
        keys(&player),
        [
            "no_ext",
            "Disc 2/dup.mp3",
            "Disc 10/dup.mp3",
            "Кино 10.mp3",
            "02 Кино.flac",
            "alpha_upper.mp3",
            "alpha_lower.m4a",
            "Кино 2.ogg",
            "cafe_upper.flac",
            "cafe_lower.wav",
            "Étoile.wav",
        ]
    );

    // Title Asc.
    send(&mut player, Message::SortBy(SortColumn::Title));
    assert_eq!(
        keys(&player),
        [
            "02 Кино.flac",
            "alpha_upper.mp3",
            "alpha_lower.m4a",
            "cafe_upper.flac",
            "cafe_lower.wav",
            "no_ext",
            "Disc 2/dup.mp3",
            "Disc 10/dup.mp3",
            "Étoile.wav",
            "Кино 2.ogg",
            "Кино 10.mp3",
        ]
    );
    // Title Desc: case-insensitive ties ("Alpha"/"alpha", "Café"/"café") break ascending by exact title,
    // and identical titles break naturally by relative_folder ("Disc 2" < "Disc 10").
    send(&mut player, Message::SortBy(SortColumn::Title));
    assert_eq!(
        keys(&player),
        [
            "Кино 10.mp3",
            "Кино 2.ogg",
            "Étoile.wav",
            "Disc 2/dup.mp3",
            "Disc 10/dup.mp3",
            "no_ext",
            "cafe_upper.flac",
            "cafe_lower.wav",
            "alpha_upper.mp3",
            "alpha_lower.m4a",
            "02 Кино.flac",
        ]
    );

    // Artist Asc: missing/empty last (02 Кино.flac, no_ext).
    send(&mut player, Message::SortBy(SortColumn::Artist));
    assert_eq!(
        keys(&player),
        [
            "cafe_upper.flac",
            "cafe_lower.wav",
            "alpha_upper.mp3",
            "alpha_lower.m4a",
            "Disc 2/dup.mp3",
            "Disc 10/dup.mp3",
            "Étoile.wav",
            "Кино 2.ogg",
            "Кино 10.mp3",
            "02 Кино.flac",
            "no_ext",
        ]
    );
    // Artist Desc: missing/empty still last.
    send(&mut player, Message::SortBy(SortColumn::Artist));
    assert_eq!(
        keys(&player),
        [
            "Кино 10.mp3",
            "Кино 2.ogg",
            "Étoile.wav",
            "Disc 2/dup.mp3",
            "Disc 10/dup.mp3",
            "alpha_upper.mp3",
            "alpha_lower.m4a",
            "cafe_upper.flac",
            "cafe_lower.wav",
            "02 Кино.flac",
            "no_ext",
        ]
    );

    // Format Asc: extensionless "no_ext" sorts last.
    send(&mut player, Message::SortBy(SortColumn::Format));
    assert_eq!(
        keys(&player),
        [
            "02 Кино.flac",
            "cafe_upper.flac",
            "alpha_lower.m4a",
            "alpha_upper.mp3",
            "Disc 2/dup.mp3",
            "Disc 10/dup.mp3",
            "Кино 10.mp3",
            "Кино 2.ogg",
            "cafe_lower.wav",
            "Étoile.wav",
            "no_ext",
        ]
    );
    // Format Desc: extensionless "no_ext" still sorts last.
    send(&mut player, Message::SortBy(SortColumn::Format));
    assert_eq!(
        keys(&player),
        [
            "cafe_lower.wav",
            "Étoile.wav",
            "Кино 2.ogg",
            "alpha_upper.mp3",
            "Disc 2/dup.mp3",
            "Disc 10/dup.mp3",
            "Кино 10.mp3",
            "alpha_lower.m4a",
            "02 Кино.flac",
            "cafe_upper.flac",
            "no_ext",
        ]
    );

    // Duration Asc: missing last (cafe_upper, cafe_lower, Кино 2).
    send(&mut player, Message::SortBy(SortColumn::Duration));
    assert_eq!(
        keys(&player),
        [
            "Кино 10.mp3",
            "Disc 2/dup.mp3",
            "Disc 10/dup.mp3",
            "alpha_upper.mp3",
            "alpha_lower.m4a",
            "no_ext",
            "Étoile.wav",
            "02 Кино.flac",
            "cafe_upper.flac",
            "cafe_lower.wav",
            "Кино 2.ogg",
        ]
    );
    // Duration Desc: missing still last.
    send(&mut player, Message::SortBy(SortColumn::Duration));
    assert_eq!(
        keys(&player),
        [
            "02 Кино.flac",
            "Étoile.wav",
            "alpha_upper.mp3",
            "alpha_lower.m4a",
            "no_ext",
            "Disc 2/dup.mp3",
            "Disc 10/dup.mp3",
            "Кино 10.mp3",
            "cafe_upper.flac",
            "cafe_lower.wav",
            "Кино 2.ogg",
        ]
    );
}

#[test]
fn load_batch_reuses_scanned_stamps_for_folders_and_stats_fresh_for_playlists() {
    use player_core::FileStamp;
    use std::time::{Duration, SystemTime};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let cache_dir = dir.path().join("cache");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&cache_dir).unwrap();
    let a = root.join("a.wav");
    write_minimal_wav(&a);
    let t1 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    std::fs::File::options()
        .write(true)
        .open(&a)
        .unwrap()
        .set_modified(t1)
        .unwrap();
    let stamp_t1 = FileStamp::from_path(&a).unwrap();

    let pl = dir.path().join("mix.m3u8");
    std::fs::write(&pl, format!("{}\n", a.to_string_lossy())).unwrap();

    let (mut p, _) = player();
    p.library.tag_cache_dir = Some(cache_dir);
    p.state.tag_cache = true;

    let listed_msg = worker_result(p.update(Message::Picked(Some(root))));
    send(&mut p, listed_msg);

    let t2 = t1 + Duration::from_secs(10);
    std::fs::File::options()
        .write(true)
        .open(&a)
        .unwrap()
        .set_modified(t2)
        .unwrap();
    let stamp_t2 = FileStamp::from_path(&a).unwrap();
    assert_ne!(stamp_t1, stamp_t2);

    let tags_msg = worker_result(p.load_batch(0));
    send(&mut p, tags_msg);
    {
        let mut guard = p.library.tag_cache.lock().unwrap();
        let cache = guard.as_mut().unwrap();
        assert!(cache.get(&a, stamp_t1).is_some());
        assert!(cache.get(&a, stamp_t2).is_none());
    }

    let opened = worker_result(p.update(Message::PickedPlaylist(Some(pl))));
    send(&mut p, opened);
    p.library.tags.remove(&a);
    let pl_tags = worker_result(p.load_batch(0));
    send(&mut p, pl_tags);
    {
        let mut guard = p.library.tag_cache.lock().unwrap();
        let cache = guard.as_mut().unwrap();
        assert!(cache.get(&a, stamp_t2).is_some());
    }
}

#[test]
fn read_metadata_batch_cached_uses_supplied_stamps_and_falls_back_when_missing() {
    use player_core::{FileStamp, TagCache};
    use std::sync::atomic::AtomicU64;

    let dir = tempfile::tempdir().unwrap();
    let cache_dir = dir.path().join("cache");
    std::fs::create_dir_all(&cache_dir).unwrap();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    write_minimal_wav(&a);
    write_minimal_wav(&b);
    let real_a = FileStamp::from_path(&a).unwrap();
    let real_b = FileStamp::from_path(&b).unwrap();
    let sentinel_a = FileStamp {
        mtime_secs: real_a.mtime_secs.saturating_sub(123),
        ..real_a
    };

    let mut stamps = std::collections::HashMap::new();
    stamps.insert(a.clone(), sentinel_a);
    let slot = Arc::new(std::sync::Mutex::new(Some(TagCache::new())));
    let ctx = (Arc::clone(&slot), cache_dir);
    let active = AtomicU64::new(1);

    let read = library::read_metadata_batch_cached(
        &[a.clone(), b.clone()],
        1,
        &active,
        Some(&ctx),
        Some(&stamps),
    );
    assert_eq!(read.len(), 2);
    let mut guard = slot.lock().unwrap();
    let cache = guard.as_mut().unwrap();
    assert!(cache.get(&a, sentinel_a).is_some());
    assert!(cache.get(&a, real_a).is_none());
    assert!(cache.get(&b, real_b).is_some());
}

#[test]
fn playlist_load_batch_reuses_playlist_stamps_without_overwriting_root_stamps() {
    use player_core::FileStamp;
    use std::time::{Duration, SystemTime};

    let set_mtime = |path: &Path, secs: u64| {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
        FileStamp::from_path(path).unwrap()
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let cache_dir = dir.path().join("cache");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&cache_dir).unwrap();
    let a = root.join("a.wav");
    let b = root.join("b.wav");
    write_minimal_wav(&a);
    write_minimal_wav(&b);
    let t1 = 1_700_000_000_u64;
    let stamp_a_t1 = set_mtime(&a, t1);
    let stamp_b_t1 = set_mtime(&b, t1);

    let pl = dir.path().join("mix.m3u8");
    std::fs::write(&pl, format!("{}\n", a.to_string_lossy())).unwrap();

    let (mut p, _) = player();
    p.library.tag_cache_dir = Some(cache_dir.clone());
    p.state.tag_cache = true;

    // 1. Open root folder -> root stamps hold t1 for both a and b.
    let listed_msg = worker_result(p.update(Message::Picked(Some(root.clone()))));
    send(&mut p, listed_msg);

    // 2. Bump a.wav to t2 and open playlist -> playlist_stamps holds t2, root stamps keep t1.
    let stamp_a_t2 = set_mtime(&a, t1 + 10);
    assert_ne!(stamp_a_t1, stamp_a_t2);
    let opened = worker_result(p.update(Message::PickedPlaylist(Some(pl.clone()))));
    send(&mut p, opened);

    // 3. Bump a.wav to t3 on disk; load_batch must reuse playlist_stamps (t2), not re-stat (t3).
    let stamp_a_t3 = set_mtime(&a, t1 + 20);
    p.library.tags.remove(&a);
    let pl_tags = worker_result(p.load_batch(0));
    send(&mut p, pl_tags);
    {
        let mut guard = p.library.tag_cache.lock().unwrap();
        let cache = guard.as_mut().unwrap();
        assert!(cache.get(&a, stamp_a_t2).is_some());
        assert!(cache.get(&a, stamp_a_t3).is_none());
    }

    // 4. Seed TagCache at t3 and reopen playlist via open_external_path_with_cache;
    //    Listing::from_playlist must hydrate cached tags directly from the collected stamps.
    {
        let mut guard = p.library.tag_cache.lock().unwrap();
        let cache = guard.as_mut().unwrap();
        let mut seeded = tags(&a.to_string_lossy());
        seeded.title = Some("Seeded From Playlist Stamp".into());
        cache.insert(stamp_a_t3, seeded);
    }
    let ctx = (Arc::clone(&p.library.tag_cache), cache_dir);
    let ext = library::open_external_path_with_cache(pl, Some(&ctx)).unwrap();
    let library::ExternalOpen::Playlist(listing) = ext else {
        panic!("expected playlist external open");
    };
    let request = p.library.request;
    send(&mut p, Message::Listed(request, Ok(listing)));
    assert_eq!(
        p.library.tags.get(&a).and_then(|t| t.title.as_deref()),
        Some("Seeded From Playlist Stamp")
    );
    assert_eq!(p.load_batch(0).units(), 0);

    // 5. Switch back to root folder, bump b.wav to t3, and run load_batch ->
    //    root stamps must still hold t1 (not overwritten by playlist switch).
    let stamp_b_t3 = set_mtime(&b, t1 + 30);
    let back = worker_result(p.update(Message::Folder(root)));
    send(&mut p, back);
    p.library.tags.remove(&b);
    let root_tags = worker_result(p.load_batch(0));
    send(&mut p, root_tags);
    {
        let mut guard = p.library.tag_cache.lock().unwrap();
        let cache = guard.as_mut().unwrap();
        assert!(cache.get(&b, stamp_b_t1).is_some());
        assert!(cache.get(&b, stamp_b_t3).is_none());
    }
}
