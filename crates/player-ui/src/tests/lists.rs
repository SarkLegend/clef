use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use audio_engine::AudioCommand;
use iced::{
    Theme, event,
    keyboard::{
        self, Key, Location, Modifiers,
        key::{self, Named},
    },
    window,
};
use iced_runtime::user_interface::{Cache, UserInterface};
use player_core::{Folder, TrackMetadata};

use super::{click_event, find_scrollables, headless_renderer, listed, player, send, wheel_event};
use crate::{Message, TRACKS, TrackNav, lists, shortcut, view};
#[test]
fn large_library_filter_and_virtualized_view_handle_5000_tracks() {
    let mut children = Vec::new();
    for album in 0..50 {
        let tracks = (0..100)
            .map(|track| PathBuf::from(format!("lib/Album {album:02}/Track {track:03}.mp3")))
            .collect();
        children.push(Folder {
            path: format!("lib/Album {album:02}").into(),
            track_count: 100,
            tracks,
            children: Vec::new(),
        });
    }
    let big = Arc::new(Folder {
        path: "lib".into(),
        track_count: 5000,
        tracks: Vec::new(),
        children,
    });
    let (mut player, _) = player();
    listed(&mut player, big);
    assert_eq!(player.visible_tracks().count(), 5000);
    drop(view::view(&player));

    send(&mut player, Message::Filter("ALBUM 12".into()));
    assert_eq!(player.visible_tracks().count(), 100);
    send(&mut player, Message::Filter("track 042".into()));
    assert_eq!(player.visible_tracks().count(), 50);
}

#[test]
fn scrolling_5000_tracks_emits_zero_messages_and_handles_scrolled_clicks() {
    use iced::advanced::renderer::Headless as _;
    use iced_runtime::user_interface::{Cache, UserInterface};
    use std::time::Instant;

    let mut children = Vec::new();
    for album in 0..50 {
        let tracks = (0..100)
            .map(|track| {
                PathBuf::from(format!(
                    "lib/Album {album:02}/Long Track Title Number {track:03} For Clipping Check.mp3"
                ))
            })
            .collect();
        children.push(Folder {
            path: format!("lib/Album {album:02}").into(),
            track_count: 100,
            tracks,
            children: Vec::new(),
        });
    }
    let big = Arc::new(Folder {
        path: "lib".into(),
        track_count: 5000,
        tracks: Vec::new(),
        children,
    });
    let (mut player, _) = player();
    listed(&mut player, big);
    for &idx in &player.library.rows {
        let path = player.library.tracks[idx].path.clone();
        player.library.tags.insert(
            path.clone(),
            TrackMetadata {
                path,
                title: Some(format!(
                    "A Rather Long Song Title #{idx} With Extra Text To Fit"
                )),
                artist: Some("Artist With A Reasonably Long Display Name".into()),
                album: Some("Album".into()),
                track_number: None,
                duration: Some(Duration::from_secs(215)),
                codec: Some("MP3".into()),
                sample_rate_hz: Some(44100),
                replay_gain: player_core::ReplayGain::default(),
            },
        );
    }
    player.library.list_revision = player.library.list_revision.wrapping_add(1);

    let size = iced::Size::new(1060.0, 680.0);
    let mut renderer = headless_renderer();
    let mut ui = UserInterface::build(view::view(&player), size, Cache::new(), &mut renderer);
    let scrollables = find_scrollables(&mut ui, &renderer);
    let track_id = iced::widget::Id::new(TRACKS);
    let tracks_bounds = scrollables
        .iter()
        .find(|(id, _, _)| id.as_ref() == Some(&track_id))
        .unwrap()
        .1;

    let mut clipboard = iced::advanced::clipboard::Null;
    let mut messages = Vec::new();
    let cursor = iced::mouse::Cursor::Available(tracks_bounds.center());
    let draw_style = iced::advanced::renderer::Style {
        text_color: view::TEXT,
    };

    // Warm caches with one frame.
    ui.draw(&mut renderer, &Theme::Dark, &draw_style, cursor);
    let _ = renderer.screenshot(iced::Size::new(1060, 680), 1.0, view::BASE);

    let frames = 60_u32;
    let start = Instant::now();
    for _ in 0..frames {
        let _ = ui.update(
            &[wheel_event(-3.0)],
            cursor,
            &mut renderer,
            &mut clipboard,
            &mut messages,
        );
        assert!(messages.is_empty(), "scrolling must not emit Elm messages");
        ui.draw(&mut renderer, &Theme::Dark, &draw_style, cursor);
        let _ = renderer.screenshot(iced::Size::new(1060, 680), 1.0, view::BASE);
    }
    let elapsed = start.elapsed();
    eprintln!(
        "5000-track scroll ({frames} frames): {:.2} ms/frame",
        elapsed.as_secs_f64() * 1000.0 / f64::from(frames)
    );

    let after = find_scrollables(&mut ui, &renderer);
    let (_, bounds, translation) = after
        .iter()
        .find(|(id, _, _)| id.as_ref() == Some(&track_id))
        .unwrap();
    assert!(translation.y > 0.0, "track list must have scrolled down");

    // Click and double-click the visible row near the top of the scrolled viewport.
    let target_pos = iced::Point::new(bounds.x + 120.0, bounds.y + lists::ROW * 1.5);
    let expected_row = ((translation.y + lists::ROW * 1.5) / lists::ROW).floor() as usize;
    let expected_path = player.library.tracks[player.library.rows[expected_row]]
        .path
        .clone();
    let _ = ui.update(
        &[click_event()],
        iced::mouse::Cursor::Available(target_pos),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(matches!(&messages[..], [Message::Select(p)] if p == &expected_path));
    messages.clear();

    // Immediate click on a different row must NOT emit a double-click for row 2.
    let next_row_pos = iced::Point::new(bounds.x + 120.0, bounds.y + lists::ROW * 2.5);
    let next_row_path = player.library.tracks[player.library.rows[expected_row + 1]]
        .path
        .clone();
    let _ = ui.update(
        &[click_event()],
        iced::mouse::Cursor::Available(next_row_pos),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(matches!(&messages[..], [Message::Select(p)] if p == &next_row_path));
    messages.clear();

    // Second click on that same row emits Select + PlayFrom.
    let _ = ui.update(
        &[click_event()],
        iced::mouse::Cursor::Available(next_row_pos),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(
        matches!(&messages[..], [Message::Select(a), Message::PlayFrom(b)] if a == &next_row_path && b == &next_row_path)
    );
}

#[test]
fn virtualized_folder_tree_handles_500_folders_collapse_and_selection() {
    use iced_runtime::user_interface::{Cache, UserInterface};

    let children: Vec<_> = (0..500)
        .map(|i| Folder {
            path: format!("big/Folder {i:03}").into(),
            track_count: 1,
            tracks: vec![PathBuf::from(format!("big/Folder {i:03}/a.mp3"))],
            children: Vec::new(),
        })
        .collect();
    let root = Arc::new(Folder {
        path: "big".into(),
        track_count: 500,
        tracks: Vec::new(),
        children,
    });
    let (mut player, _) = player();
    send(&mut player, Message::Picked(Some("big".into())));
    listed(&mut player, root);
    assert_eq!(player.library.visible_folders.len(), 501);

    let size = iced::Size::new(1060.0, 680.0);
    let mut renderer = headless_renderer();
    let mut ui = UserInterface::build(view::view(&player), size, Cache::new(), &mut renderer);
    let sidebar_bounds = find_scrollables(&mut ui, &renderer)
        .into_iter()
        .find(|(id, _, _)| id.is_none())
        .unwrap()
        .1;

    let mut clipboard = iced::advanced::clipboard::Null;
    let mut messages = Vec::new();
    let _ = ui.update(
        &[wheel_event(-5.0), wheel_event(-5.0)],
        iced::mouse::Cursor::Available(sidebar_bounds.center()),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(
        messages.is_empty(),
        "sidebar scrolling must emit zero messages"
    );

    // Click the root chevron by scrolling back to top first.
    let cache = ui.into_cache();
    let mut ui = UserInterface::build(view::view(&player), size, cache, &mut renderer);
    let (_, bounds, translation) = find_scrollables(&mut ui, &renderer)
        .into_iter()
        .find(|(id, _, _)| id.is_none())
        .unwrap();
    let scrolled_row =
        ((translation.y + lists::FOLDER_ROW * 0.5) / lists::FOLDER_ROW).floor() as usize;
    let expected_folder = player.library.visible_folders[scrolled_row]
        .path
        .to_path_buf();
    let _ = ui.update(
        &[click_event()],
        iced::mouse::Cursor::Available(iced::Point::new(
            bounds.x + 100.0,
            bounds.y + lists::FOLDER_ROW * 0.5,
        )),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(matches!(&messages[..], [Message::Folder(p)] if p == &expected_folder));
    messages.clear();
    drop(ui);

    // Collapse root directly and confirm visible_folders shrinks to 1, then re-expand to 501.
    send(&mut player, Message::Collapse("big".into()));
    assert_eq!(player.library.visible_folders.len(), 1);
    send(&mut player, Message::Collapse("big".into()));
    assert_eq!(player.library.visible_folders.len(), 501);

    // Click chevron of root row (at top when not scrolled).
    let mut ui = UserInterface::build(view::view(&player), size, Cache::new(), &mut renderer);
    let bounds = find_scrollables(&mut ui, &renderer)
        .into_iter()
        .find(|(id, _, _)| id.is_none())
        .unwrap()
        .1;
    let _ = ui.update(
        &[click_event()],
        iced::mouse::Cursor::Available(iced::Point::new(
            bounds.x + 10.0,
            bounds.y + lists::FOLDER_ROW * 0.5,
        )),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(matches!(&messages[..], [Message::Collapse(p)] if p == Path::new("big")));
}

#[test]
fn sidebar_folder_tree_has_usable_height_at_min_and_default_window_sizes() {
    let children: Vec<_> = (0..20)
        .map(|i| Folder {
            path: format!("big/Folder {i:02}").into(),
            track_count: 2,
            tracks: vec![
                PathBuf::from(format!("big/Folder {i:02}/01.mp3")),
                PathBuf::from(format!("big/Folder {i:02}/02.mp3")),
            ],
            children: Vec::new(),
        })
        .collect();
    let root = Arc::new(Folder {
        path: "big".into(),
        track_count: 40,
        tracks: Vec::new(),
        children,
    });
    let (mut player, _) = player();
    send(&mut player, Message::Picked(Some("big".into())));
    listed(&mut player, root);

    let mut renderer = headless_renderer();
    let track_id = iced::widget::Id::new(TRACKS);
    let mut clipboard = iced::advanced::clipboard::Null;
    let mut messages = Vec::new();
    let mut sidebar_heights = Vec::new();

    for (size, min_sidebar_h, min_tracks_h) in [
        (iced::Size::new(800.0, 490.0), 120.0_f32, 120.0_f32),
        (iced::Size::new(1060.0, 680.0), 300.0_f32, 280.0_f32),
    ] {
        let mut ui = UserInterface::build(view::view(&player), size, Cache::new(), &mut renderer);
        let scrollables = find_scrollables(&mut ui, &renderer);
        let sidebar_bounds = scrollables
            .iter()
            .find(|(id, _, _)| id.is_none())
            .expect("sidebar scrollable should exist")
            .1;
        let tracks_bounds = scrollables
            .iter()
            .find(|(id, _, _)| id.as_ref() == Some(&track_id))
            .expect("tracks scrollable should exist")
            .1;
        assert!(
            sidebar_bounds.height >= min_sidebar_h,
            "at {}x{}, sidebar folder-tree height was {} (expected >= {min_sidebar_h})",
            size.width,
            size.height,
            sidebar_bounds.height
        );
        assert!(
            tracks_bounds.height >= min_tracks_h,
            "at {}x{}, track-list height was {} (expected >= {min_tracks_h})",
            size.width,
            size.height,
            tracks_bounds.height
        );

        let _ = ui.update(
            &[wheel_event(-3.0)],
            iced::mouse::Cursor::Available(sidebar_bounds.center()),
            &mut renderer,
            &mut clipboard,
            &mut messages,
        );
        assert!(
            messages.is_empty(),
            "sidebar scrolling at {}x{} must emit zero Elm messages",
            size.width,
            size.height
        );
        let translation = find_scrollables(&mut ui, &renderer)
            .into_iter()
            .find(|(id, _, _)| id.is_none())
            .expect("sidebar scrollable should exist")
            .2;
        assert!(
            translation.y > 0.0,
            "sidebar must scroll at {}x{}",
            size.width,
            size.height
        );
        sidebar_heights.push(sidebar_bounds.height);
    }
    assert!(
        sidebar_heights[1] > sidebar_heights[0],
        "1060x680 sidebar ({}) should be taller than 800x490 ({})",
        sidebar_heights[1],
        sidebar_heights[0]
    );
}

#[test]
fn track_list_hover_updates_clears_and_emits_zero_messages() {
    use iced::advanced::renderer::Headless as _;
    use iced::window::RedrawRequest;
    use iced_runtime::user_interface::State as UiState;

    let tracks: Vec<PathBuf> = (0..30)
        .map(|i| PathBuf::from(format!("lib/{i:02}.mp3")))
        .collect();
    let folder = Arc::new(Folder {
        path: "lib".into(),
        track_count: tracks.len(),
        tracks,
        children: Vec::new(),
    });
    let (mut player, _) = player();
    send(&mut player, Message::Picked(Some("lib".into())));
    listed(&mut player, folder);

    let size = iced::Size::new(1060.0, 680.0);
    let phys = iced::Size::new(1060, 680);
    let mut renderer = headless_renderer();
    let mut ui = UserInterface::build(view::view(&player), size, Cache::new(), &mut renderer);
    let track_id = iced::widget::Id::new(TRACKS);
    let tracks_bounds = find_scrollables(&mut ui, &renderer)
        .into_iter()
        .find(|(id, _, _)| id.as_ref() == Some(&track_id))
        .expect("tracks scrollable should exist")
        .1;

    let draw_style = iced::advanced::renderer::Style {
        text_color: view::TEXT,
    };
    let mut clipboard = iced::advanced::clipboard::Null;
    let mut messages = Vec::new();
    let pixel_at = |bytes: &[u8], x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * phys.width + x) * 4) as usize;
        [bytes[idx], bytes[idx + 1], bytes[idx + 2], bytes[idx + 3]]
    };
    let base_px = {
        let rgba = view::BASE.into_rgba8();
        [rgba[0], rgba[1], rgba[2], rgba[3]]
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let sample_x = (tracks_bounds.x + 8.0).round() as u32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let sample_y = (tracks_bounds.y + lists::ROW + 4.0).round() as u32;

    // Baseline frame: row 1 is unhovered, non-current, non-selected.
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Unavailable,
    );
    let baseline = renderer.screenshot(phys, 1.0, view::BASE);
    assert_eq!(pixel_at(&baseline, sample_x, sample_y), base_px);

    let row1_a = iced::Point::new(tracks_bounds.x + 80.0, tracks_bounds.y + lists::ROW + 12.0);
    let row1_b = iced::Point::new(tracks_bounds.x + 120.0, tracks_bounds.y + lists::ROW + 20.0);
    let row2 = iced::Point::new(
        tracks_bounds.x + 80.0,
        tracks_bounds.y + lists::ROW * 2.0 + 12.0,
    );
    let move_ev = |position| iced::Event::Mouse(iced::mouse::Event::CursorMoved { position });
    let left_ev = iced::Event::Mouse(iced::mouse::Event::CursorLeft);

    // Move onto row 1 -> redraw requested, zero messages, pixel changes from BASE.
    let (state, _) = ui.update(
        &[move_ev(row1_a)],
        iced::mouse::Cursor::Available(row1_a),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    assert!(matches!(
        state,
        UiState::Updated {
            redraw_request: RedrawRequest::NextFrame,
            ..
        }
    ));
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Available(row1_a),
    );
    let hovered = renderer.screenshot(phys, 1.0, view::BASE);
    assert_ne!(pixel_at(&hovered, sample_x, sample_y), base_px);

    // Move within the same row -> no redundant redraw, zero messages.
    let (state, _) = ui.update(
        &[move_ev(row1_b)],
        iced::mouse::Cursor::Available(row1_b),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    assert!(matches!(
        state,
        UiState::Updated {
            redraw_request: RedrawRequest::Wait,
            ..
        }
    ));

    // Move to row 2 -> redraw requested, zero messages.
    let (state, _) = ui.update(
        &[move_ev(row2)],
        iced::mouse::Cursor::Available(row2),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    assert!(matches!(
        state,
        UiState::Updated {
            redraw_request: RedrawRequest::NextFrame,
            ..
        }
    ));

    // Move outside viewport -> clears hover and requests redraw, zero messages.
    let outside = iced::Point::new(0.0, 0.0);
    let (state, _) = ui.update(
        &[move_ev(outside)],
        iced::mouse::Cursor::Available(outside),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    assert!(matches!(
        state,
        UiState::Updated {
            redraw_request: RedrawRequest::NextFrame,
            ..
        }
    ));

    // Hover row 1 again, then leave window -> clears hover, redraws back to BASE.
    let _ = ui.update(
        &[move_ev(row1_a)],
        iced::mouse::Cursor::Available(row1_a),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    let (state, _) = ui.update(
        std::slice::from_ref(&left_ev),
        iced::mouse::Cursor::Unavailable,
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    assert!(matches!(
        state,
        UiState::Updated {
            redraw_request: RedrawRequest::NextFrame,
            ..
        }
    ));
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Unavailable,
    );
    let cleared = renderer.screenshot(phys, 1.0, view::BASE);
    assert_eq!(pixel_at(&cleared, sample_x, sample_y), base_px);

    // Second CursorLeft is a no-op (no redraw).
    let (state, _) = ui.update(
        &[left_ev],
        iced::mouse::Cursor::Unavailable,
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    assert!(matches!(
        state,
        UiState::Updated {
            redraw_request: RedrawRequest::Wait,
            ..
        }
    ));

    // Wheel scrolling stays zero-message.
    let _ = ui.update(
        &[wheel_event(-3.0)],
        iced::mouse::Cursor::Available(tracks_bounds.center()),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
}

#[test]
fn track_list_hover_follows_wheel_scroll_and_list_mutations_with_zero_messages() {
    use iced::advanced::renderer::Headless as _;
    use iced::window::RedrawRequest;
    use iced_runtime::user_interface::State as UiState;

    let tracks: Vec<PathBuf> = (0..30)
        .map(|i| PathBuf::from(format!("lib/{i:02}.mp3")))
        .collect();
    let folder = Arc::new(Folder {
        path: "lib".into(),
        track_count: tracks.len(),
        tracks,
        children: Vec::new(),
    });
    let (mut player, _) = player();
    send(&mut player, Message::Picked(Some("lib".into())));
    listed(&mut player, folder);

    let size = iced::Size::new(1060.0, 680.0);
    let phys = iced::Size::new(1060, 680);
    let mut renderer = headless_renderer();
    let mut ui = UserInterface::build(view::view(&player), size, Cache::new(), &mut renderer);
    let track_id = iced::widget::Id::new(TRACKS);
    let tracks_bounds = find_scrollables(&mut ui, &renderer)
        .into_iter()
        .find(|(id, _, _)| id.as_ref() == Some(&track_id))
        .expect("tracks scrollable should exist")
        .1;

    let draw_style = iced::advanced::renderer::Style {
        text_color: view::TEXT,
    };
    let mut clipboard = iced::advanced::clipboard::Null;
    let mut messages = Vec::new();
    let pixel_at = |bytes: &[u8], x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * phys.width + x) * 4) as usize;
        [bytes[idx], bytes[idx + 1], bytes[idx + 2], bytes[idx + 3]]
    };
    let base_px = {
        let rgba = view::BASE.into_rgba8();
        [rgba[0], rgba[1], rgba[2], rgba[3]]
    };
    let row1_pos = iced::Point::new(tracks_bounds.x + 80.0, tracks_bounds.y + lists::ROW + 12.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let sample_x = (tracks_bounds.x + 8.0).round() as u32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let row1_sample_y = (tracks_bounds.y + lists::ROW + 4.0).round() as u32;
    let move_ev = |position| iced::Event::Mouse(iced::mouse::Event::CursorMoved { position });

    let _ = ui.update(
        &[move_ev(row1_pos)],
        iced::mouse::Cursor::Available(row1_pos),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Available(row1_pos),
    );
    let initial = renderer.screenshot(phys, 1.0, view::BASE);
    assert_ne!(pixel_at(&initial, sample_x, row1_sample_y), base_px);

    // Wheel scroll beneath the stationary cursor (no CursorMoved).
    let _ = ui.update(
        &[wheel_event(-1.0)],
        iced::mouse::Cursor::Available(row1_pos),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    let translation = find_scrollables(&mut ui, &renderer)
        .into_iter()
        .find(|(id, _, _)| id.as_ref() == Some(&track_id))
        .expect("tracks scrollable should exist")
        .2;
    assert!(translation.y > 0.0);
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Available(row1_pos),
    );
    let scrolled = renderer.screenshot(phys, 1.0, view::BASE);
    // Old row 1 scrolled above row1_pos and must no longer be highlighted.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let old_row1_y = (tracks_bounds.y + (lists::ROW * 2.0 - translation.y) - 4.0).round() as u32;
    assert_eq!(pixel_at(&scrolled, sample_x, old_row1_y), base_px);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let new_row = ((row1_pos.y - tracks_bounds.y + translation.y) / lists::ROW).floor() as usize;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let new_row_y =
        (tracks_bounds.y + new_row as f32 * lists::ROW - translation.y + 4.0).round() as u32;
    assert_ne!(pixel_at(&scrolled, sample_x, new_row_y), base_px);

    // CursorMoved inside the newly hovered row is synced (no redundant redraw).
    let row_same = iced::Point::new(row1_pos.x + 10.0, row1_pos.y);
    let (state, _) = ui.update(
        &[move_ev(row_same)],
        iced::mouse::Cursor::Available(row_same),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    assert!(matches!(
        state,
        UiState::Updated {
            redraw_request: RedrawRequest::Wait,
            ..
        }
    ));
    let above_pos = iced::Point::new(row1_pos.x, tracks_bounds.y + 4.0);
    let (state, _) = ui.update(
        &[move_ev(above_pos)],
        iced::mouse::Cursor::Available(above_pos),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    assert!(matches!(
        state,
        UiState::Updated {
            redraw_request: RedrawRequest::NextFrame,
            ..
        }
    ));

    // Filter down to a single row so row1_pos sits over empty space.
    let cache = ui.into_cache();
    send(&mut player, Message::Filter("00.mp3".into()));
    let mut ui = UserInterface::build(view::view(&player), size, cache, &mut renderer);
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Available(row1_pos),
    );
    let filtered = renderer.screenshot(phys, 1.0, view::BASE);
    assert_eq!(pixel_at(&filtered, sample_x, row1_sample_y), base_px);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let row0_sample_y = (tracks_bounds.y + 4.0).round() as u32;
    assert_eq!(pixel_at(&filtered, sample_x, row0_sample_y), base_px);

    // Clear filter so row 1 returns beneath the stationary cursor.
    let cache = ui.into_cache();
    send(&mut player, Message::Filter(String::new()));
    let mut ui = UserInterface::build(view::view(&player), size, cache, &mut renderer);
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Available(row1_pos),
    );
    let restored = renderer.screenshot(phys, 1.0, view::BASE);
    assert_ne!(pixel_at(&restored, sample_x, row1_sample_y), base_px);

    // Opening the context menu still suppresses TrackList hover.
    let cache = ui.into_cache();
    player.context_menu = Some(crate::TrackMenu {
        path: "lib/00.mp3".into(),
        position: row1_pos,
    });
    let mut ui = UserInterface::build(view::view(&player), size, cache, &mut renderer);
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Available(row1_pos),
    );
    let menu_open = renderer.screenshot(phys, 1.0, view::BASE);
    assert_eq!(pixel_at(&menu_open, sample_x, row1_sample_y), base_px);
}

#[test]
fn folder_tree_hover_follows_wheel_scroll_and_collapse_with_zero_messages() {
    use iced::advanced::renderer::Headless as _;

    let children: Vec<_> = (0..40)
        .map(|i| Folder {
            path: format!("big/Folder {i:02}").into(),
            track_count: 1,
            tracks: vec![PathBuf::from(format!("big/Folder {i:02}/a.mp3"))],
            children: Vec::new(),
        })
        .collect();
    let root = Arc::new(Folder {
        path: "big".into(),
        track_count: 40,
        tracks: Vec::new(),
        children,
    });
    let (mut player, _) = player();
    send(&mut player, Message::Picked(Some("big".into())));
    listed(&mut player, root);

    let size = iced::Size::new(1060.0, 680.0);
    let phys = iced::Size::new(1060, 680);
    let mut renderer = headless_renderer();
    let mut ui = UserInterface::build(view::view(&player), size, Cache::new(), &mut renderer);
    let sidebar_bounds = find_scrollables(&mut ui, &renderer)
        .into_iter()
        .find(|(id, _, _)| id.is_none())
        .expect("sidebar scrollable should exist")
        .1;

    let draw_style = iced::advanced::renderer::Style {
        text_color: view::TEXT,
    };
    let mut clipboard = iced::advanced::clipboard::Null;
    let mut messages = Vec::new();
    let pixel_at = |bytes: &[u8], x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * phys.width + x) * 4) as usize;
        [bytes[idx], bytes[idx + 1], bytes[idx + 2], bytes[idx + 3]]
    };
    // Depth-1 folder button starts at sidebar_bounds.x + indent(11) + arrow(21).
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let sample_x = (sidebar_bounds.x + 11.0 + 21.0 + 4.0).round() as u32;
    let row1_pos = iced::Point::new(
        sidebar_bounds.x + 80.0,
        sidebar_bounds.y + lists::FOLDER_ROW + 12.0,
    );
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let row1_sample_y = (sidebar_bounds.y + lists::FOLDER_ROW + 3.0).round() as u32;

    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Unavailable,
    );
    let baseline = renderer.screenshot(phys, 1.0, view::BASE);
    let panel_px = pixel_at(&baseline, sample_x, row1_sample_y);

    let move_ev = |position| iced::Event::Mouse(iced::mouse::Event::CursorMoved { position });
    let _ = ui.update(
        &[move_ev(row1_pos)],
        iced::mouse::Cursor::Available(row1_pos),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Available(row1_pos),
    );
    let hovered = renderer.screenshot(phys, 1.0, view::BASE);
    assert_ne!(pixel_at(&hovered, sample_x, row1_sample_y), panel_px);

    // Scroll by 30 px so old row 1 remains visible near the top while row 2 moves under row1_pos.
    let _ = ui.update(
        &[wheel_event(-0.5)],
        iced::mouse::Cursor::Available(row1_pos),
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    assert!(messages.is_empty());
    let translation = find_scrollables(&mut ui, &renderer)
        .into_iter()
        .find(|(id, _, _)| id.is_none())
        .expect("sidebar scrollable should exist")
        .2;
    assert!(translation.y > 0.0);
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Available(row1_pos),
    );
    let scrolled = renderer.screenshot(phys, 1.0, view::BASE);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let old_row1_y = (sidebar_bounds.y + lists::FOLDER_ROW - translation.y + 8.0).round() as u32;
    assert_eq!(pixel_at(&scrolled, sample_x, old_row1_y), panel_px);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let new_row =
        ((row1_pos.y - sidebar_bounds.y + translation.y) / lists::FOLDER_ROW).floor() as usize;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let new_row_y = (sidebar_bounds.y + new_row as f32 * lists::FOLDER_ROW - translation.y + 3.0)
        .round() as u32;
    assert_ne!(pixel_at(&scrolled, sample_x, new_row_y), panel_px);

    // Collapsing root leaves only row 0; row1_pos sits over empty sidebar space.
    let cache = ui.into_cache();
    send(&mut player, Message::Collapse("big".into()));
    let mut ui = UserInterface::build(view::view(&player), size, cache, &mut renderer);
    ui.draw(
        &mut renderer,
        &Theme::Dark,
        &draw_style,
        iced::mouse::Cursor::Available(row1_pos),
    );
    let collapsed = renderer.screenshot(phys, 1.0, view::BASE);
    assert_eq!(pixel_at(&collapsed, sample_x, row1_sample_y), panel_px);
}

#[test]
fn track_list_column_headers_are_clickable_and_emit_sort_messages() {
    use crate::library::{SortColumn, SortDirection, TrackSort};

    let (mut player, _) = player();
    let size = iced::Size::new(1060.0, 680.0);
    let mut renderer = headless_renderer();
    let mut clipboard = iced::advanced::clipboard::Null;
    let release = iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
        iced::mouse::Button::Left,
    ));

    let mut ui = UserInterface::build(view::view(&player), size, Cache::new(), &mut renderer);
    let tracks_bounds = find_scrollables(&mut ui, &renderer)
        .into_iter()
        .find(|(id, _, _)| id.as_ref() == Some(&iced::widget::Id::new(TRACKS)))
        .expect("tracks scrollable should exist")
        .1;

    // Header row sits above 12px spacing + 1px divider + 12px spacing above the tracks scrollable.
    let header_y = tracks_bounds.y - 31.5;
    let inner_x = tracks_bounds.x + 12.0;
    let inner_w = tracks_bounds.width - 24.0;
    let flex = inner_w - (30.0 + 64.0 + 58.0 + 40.0);
    let title_w = flex * (3.0 / 5.0);
    let artist_w = flex * (2.0 / 5.0);
    let xs = [
        inner_x + 15.0,
        inner_x + 30.0 + 10.0 + title_w * 0.5,
        inner_x + 30.0 + 10.0 + title_w + 10.0 + artist_w * 0.5,
        inner_x + 30.0 + 10.0 + title_w + 10.0 + artist_w + 10.0 + 32.0,
        inner_x + 30.0 + 10.0 + title_w + 10.0 + artist_w + 10.0 + 64.0 + 10.0 + 29.0,
    ];
    let expected = [
        SortColumn::TrackNumber,
        SortColumn::Title,
        SortColumn::Artist,
        SortColumn::Format,
        SortColumn::Duration,
    ];

    let mut messages = Vec::new();
    for x in xs {
        let _ = ui.update(
            &[click_event(), release.clone()],
            iced::mouse::Cursor::Available(iced::Point::new(x, header_y)),
            &mut renderer,
            &mut clipboard,
            &mut messages,
        );
    }
    drop(ui);
    let got: Vec<_> = messages
        .into_iter()
        .filter_map(|m| match m {
            Message::SortBy(col) => Some(col),
            _ => None,
        })
        .collect();
    assert_eq!(got, expected);

    // Ensure view renders cleanly in both Ascending and Descending active states.
    for direction in [SortDirection::Ascending, SortDirection::Descending] {
        for column in expected {
            player.library.sort = TrackSort::By { column, direction };
            drop(view::view(&player));
        }
    }
}

#[test]
fn shape_fitted_truncates_utf8_and_fits_within_max_width() {
    use iced::advanced::text::Paragraph as _;

    // Ensure the global font system is initialized.
    let _renderer = headless_renderer();
    type P = <iced::Renderer as iced::advanced::text::Renderer>::Paragraph;
    let samples = [
        "",
        "Short title",
        "A very long ASCII song title that should be truncated cleanly with ellipsis",
        "日本語の長いトラックタイトル・🎵🎵🎵・café résumé naïve",
    ];
    for sample in samples {
        for max_width in [0.0_f32, 20.0, 80.0, 200.0] {
            let para = lists::shape_fitted::<P>(sample, 14.0, iced::Font::DEFAULT, max_width);
            assert!(
                para.min_width() <= max_width + 0.01,
                "sample {sample:?} exceeded max_width {max_width}: got {}",
                para.min_width()
            );
        }
    }
}

#[test]
fn track_context_menu_opens_on_right_click_and_supports_play_next_and_dismiss() {
    let (mut player, output) = player();
    let size = iced::Size::new(1060.0, 680.0);
    let mut renderer = headless_renderer();
    let mut ui = UserInterface::build(view::view(&player), size, Cache::new(), &mut renderer);
    let scrollables = find_scrollables(&mut ui, &renderer);
    let track_id = iced::widget::Id::new(TRACKS);
    let tracks_bounds = scrollables
        .iter()
        .find(|(id, _, _)| id.as_ref() == Some(&track_id))
        .unwrap()
        .1;

    let pos = iced::Point::new(tracks_bounds.x + 80.0, tracks_bounds.y + 16.0);
    let mut messages = Vec::new();
    let _ = ui.update(
        &[iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
            iced::mouse::Button::Right,
        ))],
        iced::mouse::Cursor::Available(pos),
        &mut renderer,
        &mut iced::advanced::clipboard::Null,
        &mut messages,
    );
    assert!(
        messages
            .iter()
            .any(|m| matches!(m, Message::OpenTrackMenu(p, _) if p == Path::new("music/a.FLAC")))
    );
    let cache = ui.into_cache();
    for msg in messages.drain(..) {
        let _ = player.update(msg);
    }
    assert!(player.context_menu.is_some());

    // Escape closes the overlay menu.
    let mut ui = UserInterface::build(view::view(&player), size, cache, &mut renderer);
    let _ = ui.update(
        &[iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            modified_key: Key::Named(Named::Escape),
            physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        })],
        iced::mouse::Cursor::Available(pos),
        &mut renderer,
        &mut iced::advanced::clipboard::Null,
        &mut messages,
    );
    drop(ui);
    assert!(
        messages
            .iter()
            .any(|m| matches!(m, Message::CloseTrackMenu))
    );
    send(&mut player, Message::CloseTrackMenu);
    assert!(player.context_menu.is_none());

    // Play Next enqueues the track and refreshes preload.
    send(&mut player, Message::Play);
    let _ = output.take();
    send(&mut player, Message::PlayNext("music/live/e.mp3".into()));
    assert_eq!(
        player.queue.peek_next(),
        Some(Path::new("music/live/e.mp3"))
    );
    assert!(output.take().contains(&AudioCommand::PreloadNext {
        path: "music/live/e.mp3".into(),
        replay_gain: 1.0,
    }));
    // Unplayable .opus rows are ignored by PlayNext.
    send(&mut player, Message::PlayNext("music/b.opus".into()));
    assert_eq!(
        player.queue.peek_next(),
        Some(Path::new("music/live/e.mp3"))
    );
}

#[test]
fn artwork_and_clear_filter_clicks_use_the_list_actions() {
    let (mut player, output) = player();
    send(&mut player, Message::PlayFrom("music/c.mp3".into()));
    send(&mut player, Message::Filter(".mp3".into()));
    let _ = output.take();
    let mut renderer = headless_renderer();
    let mut ui = UserInterface::build(
        view::view(&player),
        iced::Size::new(1060.0, 680.0),
        Cache::new(),
        &mut renderer,
    );
    let filter_bounds = super::find_text_input_bounds(&mut ui, &renderer, crate::FILTER)
        .expect("filter text input should exist");
    let clear_pos = (
        filter_bounds.x + filter_bounds.width + 18.0,
        filter_bounds.center_y(),
    );
    let mut messages = Vec::new();
    let release = iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
        iced::mouse::Button::Left,
    ));
    for (x, y) in [(327.0, 93.0), clear_pos] {
        let _ = ui.update(
            &[click_event(), release.clone()],
            iced::mouse::Cursor::Available(iced::Point::new(x, y)),
            &mut renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
    }
    assert!(matches!(
        messages.as_slice(),
        [Message::NavigateList(TrackNav::Current), Message::Filter(query)] if query.is_empty()
    ));
    drop(ui);
    for message in messages {
        send(&mut player, message);
    }
    assert_eq!(player.library.rows.len(), 5);
    assert!(output.take().is_empty());
}

#[test]
fn current_track_jump_respects_play_next_and_the_active_filter() {
    let (mut player, output) = player();
    let track = PathBuf::from("music/live/e.mp3");
    let other = PathBuf::from("music/c.mp3");
    send(&mut player, Message::Play);
    send(&mut player, Message::PlayNext(track.clone()));
    send(&mut player, Message::Next);
    send(&mut player, Message::Select(other.clone()));
    let _ = output.take();

    let jump = Message::NavigateList(TrackNav::Current);
    assert_eq!(player.current_track_row(), Some(4));
    assert_eq!(player.update(jump.clone()).units(), 1);
    assert_eq!(player.library.selected.as_ref(), Some(&track));
    assert_eq!(player.queue.peek_next(), Some(other.as_path()));
    assert!(output.take().is_empty());

    send(&mut player, Message::Filter("c.mp3".into()));
    send(&mut player, Message::Select(other.clone()));
    let _ = output.take();
    assert_eq!(player.update(jump).units(), 0);
    assert_eq!(player.library.filter, "c.mp3");
    assert_eq!(player.library.selected.as_ref(), Some(&other));
    assert_eq!(player.state.track.as_ref(), Some(&track));
    assert!(output.take().is_empty());
}

#[test]
fn current_track_jump_prefers_the_playing_occurrence_in_a_playlist() {
    let dir = tempfile::tempdir().unwrap();
    let playlist = dir.path().join("repeat.m3u8");
    std::fs::write(dir.path().join("a.mp3"), []).unwrap();
    std::fs::write(dir.path().join("b.opus"), []).unwrap();
    std::fs::write(&playlist, "a.mp3\nb.opus\na.mp3\n").unwrap();
    let (mut player, _) = player();
    let opened = super::worker_result(player.update(Message::PickedPlaylist(Some(playlist))));
    send(&mut player, opened);
    send(&mut player, Message::Play);
    assert_eq!(player.current_track_row(), Some(0));
    send(&mut player, Message::Next);
    assert_eq!(player.current_track_row(), Some(2));
    send(&mut player, Message::Filter("a.mp3".into()));
    assert_eq!(player.current_track_row(), Some(1));
}

#[test]
fn keyboard_track_list_navigation_moves_selection_and_respects_text_focus() {
    let key_event = |key: Key, status: event::Status| {
        shortcut(
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
                location: Location::Standard,
                modifiers: Modifiers::empty(),
                text: None,
                repeat: false,
            }),
            status,
            window::Id::unique(),
        )
    };
    for named in [Named::Home, Named::End, Named::PageUp, Named::PageDown] {
        assert!(key_event(Key::Named(named), event::Status::Captured).is_none());
        assert!(matches!(
            key_event(Key::Named(named), event::Status::Ignored),
            Some(Message::NavigateList(_))
        ));
    }

    let (mut player, _) = player();
    let paths: Vec<PathBuf> = (0..25)
        .map(|i| PathBuf::from(format!("big/{i:02}.mp3")))
        .collect();
    let big = Arc::new(Folder {
        path: "big".into(),
        track_count: paths.len(),
        tracks: paths.clone(),
        children: Vec::new(),
    });
    listed(&mut player, big);

    send(&mut player, Message::NavigateList(TrackNav::Home));
    assert_eq!(player.library.selected.as_deref(), Some(paths[0].as_path()));
    send(&mut player, Message::NavigateList(TrackNav::PageDown));
    assert_eq!(
        player.library.selected.as_deref(),
        Some(paths[10].as_path())
    );
    send(&mut player, Message::NavigateList(TrackNav::PageDown));
    assert_eq!(
        player.library.selected.as_deref(),
        Some(paths[20].as_path())
    );
    send(&mut player, Message::NavigateList(TrackNav::PageDown));
    assert_eq!(
        player.library.selected.as_deref(),
        Some(paths[24].as_path())
    );
    send(&mut player, Message::NavigateList(TrackNav::End));
    assert_eq!(
        player.library.selected.as_deref(),
        Some(paths[24].as_path())
    );
    send(&mut player, Message::NavigateList(TrackNav::PageUp));
    assert_eq!(
        player.library.selected.as_deref(),
        Some(paths[14].as_path())
    );
    send(&mut player, Message::NavigateList(TrackNav::PageUp));
    assert_eq!(player.library.selected.as_deref(), Some(paths[4].as_path()));
    send(&mut player, Message::NavigateList(TrackNav::PageUp));
    assert_eq!(player.library.selected.as_deref(), Some(paths[0].as_path()));
}

#[test]
#[ignore = "Release evaluation benchmark for 1440p/4K HiDPI scroll performance"]
fn bench_hidpi_scroll_1440p_4k() {
    use iced::advanced::renderer::Headless as _;
    use std::time::Instant;

    let mut children = Vec::new();
    for album in 0..50 {
        let tracks = (0..100)
            .map(|track| {
                PathBuf::from(format!(
                    "lib/Album {album:02}/Long Track Title Number {track:03} For Clipping Check.mp3"
                ))
            })
            .collect();
        children.push(Folder {
            path: format!("lib/Album {album:02}").into(),
            track_count: 100,
            tracks,
            children: Vec::new(),
        });
    }
    let big = Arc::new(Folder {
        path: "lib".into(),
        track_count: 5000,
        tracks: Vec::new(),
        children,
    });
    let (mut player, _) = player();
    listed(&mut player, big);
    for &idx in &player.library.rows {
        let path = player.library.tracks[idx].path.clone();
        player.library.tags.insert(
            path.clone(),
            TrackMetadata {
                path,
                title: Some(format!(
                    "A Rather Long Song Title #{idx} With Extra Text To Fit"
                )),
                artist: Some("Artist With A Reasonably Long Display Name".into()),
                album: Some("Album".into()),
                track_number: None,
                duration: Some(Duration::from_secs(215)),
                codec: Some("MP3".into()),
                sample_rate_hz: Some(44100),
                replay_gain: player_core::ReplayGain::default(),
            },
        );
    }
    player.library.list_revision = player.library.list_revision.wrapping_add(1);

    let mut renderer = headless_renderer();
    eprintln!("renderer: {}", renderer.name());
    let draw_style = iced::advanced::renderer::Style {
        text_color: view::TEXT,
    };
    let frames = 60_u32;

    for (label, logical_w, logical_h, scale) in [
        ("1060x680@1.0x", 1060.0_f32, 680.0_f32, 1.0_f32),
        ("1707x960@1.5x (1440p)", 1707.0_f32, 960.0_f32, 1.5_f32),
        ("1920x1080@2.0x (4K)", 1920.0_f32, 1080.0_f32, 2.0_f32),
    ] {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let phys = iced::Size::new(
            (logical_w * scale).round() as u32,
            (logical_h * scale).round() as u32,
        );
        let size = iced::Size::new(logical_w, logical_h);
        let mut ui = UserInterface::build(view::view(&player), size, Cache::new(), &mut renderer);
        let scrollables = find_scrollables(&mut ui, &renderer);
        let track_id = iced::widget::Id::new(TRACKS);
        let tracks_bounds = scrollables
            .iter()
            .find(|(id, _, _)| id.as_ref() == Some(&track_id))
            .unwrap()
            .1;
        let cursor = iced::mouse::Cursor::Available(tracks_bounds.center());
        let mut clipboard = iced::advanced::clipboard::Null;
        let mut messages = Vec::new();

        // Warm caches with 3 frames.
        for _ in 0..3 {
            let _ = ui.update(
                &[wheel_event(-3.0)],
                cursor,
                &mut renderer,
                &mut clipboard,
                &mut messages,
            );
            ui.draw(&mut renderer, &Theme::Dark, &draw_style, cursor);
            let _ = renderer.screenshot(phys, scale, view::BASE);
        }

        let mut draw_time = Duration::ZERO;
        let mut total_time = Duration::ZERO;
        for _ in 0..frames {
            let t0 = Instant::now();
            let _ = ui.update(
                &[wheel_event(-3.0)],
                cursor,
                &mut renderer,
                &mut clipboard,
                &mut messages,
            );
            assert!(messages.is_empty());
            ui.draw(&mut renderer, &Theme::Dark, &draw_style, cursor);
            draw_time += t0.elapsed();
            let _ = renderer.screenshot(phys, scale, view::BASE);
            total_time += t0.elapsed();
        }
        eprintln!(
            "  {label} (phys {}x{}): draw={:.2} ms/frame, draw+shot={:.2} ms/frame",
            phys.width,
            phys.height,
            draw_time.as_secs_f64() * 1000.0 / f64::from(frames),
            total_time.as_secs_f64() * 1000.0 / f64::from(frames),
        );
    }
}
