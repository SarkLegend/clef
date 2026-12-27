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
        [AudioCommand::PreloadNext("music/d.mp3".into())]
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
        [AudioCommand::PreloadNext("music/live/e.mp3".into())]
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
            AudioCommand::PreloadNext(files[2].clone())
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
    assert_eq!(output.take(), [AudioCommand::PreloadNext(files[2].clone())]);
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
            AudioCommand::PreloadNext("music/d.mp3".into())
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
        [AudioCommand::PreloadNext(expected[2].clone())]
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
            AudioCommand::PreloadNext("mixed/4.OGG".into())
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
        let result = library::format(Path::new(path));
        assert!(matches!(result, Cow::Borrowed(_)), "path={path}");
        assert_eq!(result.as_ref(), expected);
    }
    let unknown = library::format(Path::new("a/song.aiff"));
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
