use super::*;

fn queue() -> QueueManager {
    QueueManager::new(["a", "b", "c"].map(PathBuf::from).into())
}

#[test]
fn filtering_out_the_current_track_does_not_skip_the_first_match() {
    for mode in [RepeatMode::Off, RepeatMode::All, RepeatMode::One] {
        let mut queue =
            QueueManager::with_current(vec!["b".into(), "c".into()], Some(Path::new("a")));
        queue.set_repeat(mode);
        queue.set_shuffle(true);
        assert_eq!(queue.current(), None);
        assert_eq!(queue.peek_previous(), None);
        queue.set_shuffle(false);
        assert_eq!(queue.peek_next(), Some(Path::new("b")));
        assert_eq!(queue.next_track(), Some(Path::new("b")));
        assert_eq!(queue.current_index(), Some(0));
    }
}

#[test]
fn metadata_updates_shift_or_restore_the_current_queue_position() {
    let mut queue = queue();
    queue.select(1);
    let current = Some(Path::new("b"));
    queue.replace_range(0..1, vec!["x".into(), "y".into()], current);
    assert_eq!(queue.current(), current);
    assert_eq!(queue.current_index(), Some(2));
    assert_eq!(queue.peek_previous(), Some(Path::new("y")));
    queue.replace_range(2..3, vec![], current);
    assert_eq!(queue.current(), None);
    assert_eq!(queue.peek_next(), Some(Path::new("x")));
    queue.replace_range(2..2, vec!["b".into()], current);
    assert_eq!(queue.current(), current);
    assert_eq!(queue.peek_next(), Some(Path::new("c")));
}

#[test]
fn sorting_an_album_preserves_shuffle_history_and_the_preloaded_path() {
    let mut queue = queue();
    queue.set_shuffle(true);
    let current = queue.next_track().unwrap().to_owned();
    let next = queue.peek_next().unwrap().to_owned();
    queue.replace_range(
        0..3,
        vec!["c".into(), "a".into(), "b".into()],
        Some(&current),
    );
    assert_eq!(queue.current(), Some(current.as_path()));
    assert_eq!(queue.peek_previous(), Some(Path::new("a")));
    assert_eq!(queue.peek_next(), Some(next.as_path()));
    queue.set_shuffle(false);
    assert_eq!(queue.current(), Some(current.as_path()));
    assert_eq!(queue.current_index(), queue.index_of(&current));
}

#[test]
fn peeking_does_not_consume_a_track_and_off_stops_at_each_end() {
    let mut queue = queue();
    assert_eq!(queue.current_index(), Some(0));
    assert_eq!(queue.prev_track(), None);
    assert_eq!(queue.peek_next(), Some(Path::new("b")));
    assert_eq!(queue.peek_next(), Some(Path::new("b")));
    assert_eq!(queue.current(), Some(Path::new("a")));
    assert_eq!(queue.next_track(), Some(Path::new("b")));
    assert_eq!(queue.current_index(), Some(1));
    assert_eq!(queue.next_track(), Some(Path::new("c")));
    assert_eq!(queue.peek_next(), None);
    assert_eq!(queue.next_track(), None);
    assert_eq!(queue.current_index(), Some(2));
    assert_eq!(queue.prev_track(), Some(Path::new("b")));
}

#[test]
fn selection_uses_the_original_index_and_ignores_out_of_bounds_requests() {
    let mut queue = queue();
    assert_eq!(queue.select(2), Some(Path::new("c")));
    assert_eq!(queue.select(3), None);
    assert_eq!(queue.current_index(), Some(2));
    assert_eq!(queue.prev_track(), Some(Path::new("b")));
}

#[test]
fn repeat_all_wraps_in_both_directions() {
    let mut queue = queue();
    queue.set_repeat(RepeatMode::All);
    assert_eq!(queue.prev_track(), Some(Path::new("c")));
    assert_eq!(queue.peek_next(), Some(Path::new("a")));
    assert_eq!(queue.next_track(), Some(Path::new("a")));
    assert_eq!(queue.next_track(), Some(Path::new("b")));
}

#[test]
fn repeat_one_holds_the_current_track_until_disabled() {
    let mut queue = queue();
    queue.select(1);
    queue.set_repeat(RepeatMode::One);
    assert_eq!(queue.peek_next(), Some(Path::new("b")));
    assert_eq!(queue.next_track(), Some(Path::new("b")));
    assert_eq!(queue.prev_track(), Some(Path::new("b")));
    queue.set_repeat(RepeatMode::Off);
    assert_eq!(queue.next_track(), Some(Path::new("c")));
}

#[test]
fn an_empty_queue_has_no_current_or_next_track_in_any_repeat_mode() {
    let mut queue = QueueManager::new(Vec::new());
    queue.set_shuffle(true);
    assert!(queue.shuffle());
    for repeat in [RepeatMode::Off, RepeatMode::One, RepeatMode::All] {
        queue.set_repeat(repeat);
        assert_eq!(queue.current_index(), None);
        assert_eq!(queue.current(), None);
        assert_eq!(queue.select(0), None);
        assert_eq!(queue.peek_next(), None);
        assert_eq!(queue.next_track(), None);
        assert_eq!(queue.prev_track(), None);
    }
}

#[test]
fn shuffle_visits_each_index_once_and_replays_history_in_both_directions() {
    let mut queue = queue();
    queue.select(2);
    queue.set_shuffle(true);
    assert_eq!(queue.current_index(), Some(2));
    assert_eq!(queue.prev_track(), None);
    let mut visited = vec![2];
    for _ in 0..2 {
        let next = queue.peek_next().unwrap().to_owned();
        assert_eq!(queue.peek_next(), Some(next.as_path()));
        assert_eq!(queue.next_track(), Some(next.as_path()));
        visited.push(queue.current_index().unwrap());
    }
    assert_eq!(queue.peek_next(), None);
    assert_eq!(queue.next_track(), None);
    assert_ne!(visited[1], visited[2]);
    assert_ne!(visited[1], 2);
    assert_ne!(visited[2], 2);

    queue.set_shuffle(true);
    for &expected in &[visited[1], 2] {
        queue.prev_track().unwrap();
        assert_eq!(queue.current_index(), Some(expected));
    }
    assert_eq!(queue.prev_track(), None);
    for &expected in &visited[1..] {
        queue.next_track().unwrap();
        assert_eq!(queue.current_index(), Some(expected));
    }
}

#[test]
fn shuffle_preserves_the_original_index_across_repeat_and_mode_changes() {
    let mut queue = queue();
    queue.set_shuffle(true);
    assert_eq!(queue.select(2), Some(Path::new("c")));
    assert_eq!(queue.prev_track(), None);
    queue.set_repeat(RepeatMode::One);
    assert_eq!(queue.repeat(), RepeatMode::One);
    assert_eq!(queue.next_track(), Some(Path::new("c")));
    queue.set_repeat(RepeatMode::All);
    queue.next_track().unwrap();
    let last = queue.next_track().unwrap().to_owned();
    assert_eq!(queue.peek_next(), Some(Path::new("c")));
    assert_eq!(queue.next_track(), Some(Path::new("c")));
    assert_eq!(queue.prev_track(), Some(last.as_path()));
    let index = queue.current_index();
    queue.set_shuffle(false);
    assert!(!queue.shuffle());
    assert_eq!(queue.current_index(), index);
    assert_eq!(queue.current(), Some(last.as_path()));
    assert_eq!(
        queue.peek_next(),
        Some(if index == Some(0) {
            Path::new("b")
        } else {
            Path::new("c")
        })
    );
}

#[test]
fn shuffle_treats_repeated_paths_as_distinct_entries() {
    let mut queue = QueueManager::new(vec![PathBuf::from("a"), PathBuf::from("a")]);
    queue.select(1);
    queue.set_shuffle(true);
    assert_eq!(queue.next_track(), Some(Path::new("a")));
    assert_eq!(queue.current_index(), Some(0));
    assert_eq!(queue.next_track(), None);
    assert_eq!(queue.prev_track(), Some(Path::new("a")));
    assert_eq!(queue.current_index(), Some(1));
    assert_eq!(queue.index_of(Path::new("a")), Some(0));
}

#[test]
fn index_of_stays_in_sync_across_replace_range_and_duplicates() {
    let mut queue = QueueManager::with_current(
        ["a", "b", "c", "d"].map(PathBuf::from).into(),
        Some(Path::new("c")),
    );
    assert_eq!(queue.current_index(), Some(2));
    assert_eq!(queue.index_of(Path::new("a")), Some(0));
    assert_eq!(queue.index_of(Path::new("d")), Some(3));
    assert_eq!(queue.index_of(Path::new("missing")), None);

    // Same-length reorder updates indices in place.
    queue.replace_range(1..3, vec!["c".into(), "b".into()], Some(Path::new("c")));
    assert_eq!(queue.index_of(Path::new("c")), Some(1));
    assert_eq!(queue.index_of(Path::new("b")), Some(2));
    assert_eq!(queue.index_of(Path::new("d")), Some(3));

    // Insert shifts trailing indices.
    queue.replace_range(0..1, vec!["x".into(), "y".into()], Some(Path::new("c")));
    assert_eq!(queue.index_of(Path::new("a")), None);
    assert_eq!(queue.index_of(Path::new("x")), Some(0));
    assert_eq!(queue.index_of(Path::new("y")), Some(1));
    assert_eq!(queue.index_of(Path::new("c")), Some(2));
    assert_eq!(queue.index_of(Path::new("d")), Some(4));

    // Delete removes entries and shifts trailing indices back.
    queue.replace_range(2..4, vec![], Some(Path::new("x")));
    assert_eq!(queue.index_of(Path::new("c")), None);
    assert_eq!(queue.index_of(Path::new("b")), None);
    assert_eq!(queue.index_of(Path::new("d")), Some(2));

    // Duplicate path inserted via replace_range maps to first occurrence.
    queue.replace_range(2..3, vec!["x".into()], None);
    assert_eq!(queue.index_of(Path::new("x")), Some(0));
}

#[test]
fn bench_queue_index_of() {
    use std::time::Instant;

    #[cfg(debug_assertions)]
    const LOOKUPS: usize = 512;
    #[cfg(not(debug_assertions))]
    const LOOKUPS: usize = 100_000;

    let tracks: Vec<PathBuf> = (0..5_000)
        .map(|i| PathBuf::from(format!("lib/Album {:02}/Track {:03}.mp3", i / 100, i % 100)))
        .collect();
    let queue = QueueManager::new(tracks.clone());

    let mut targets = Vec::with_capacity(64);
    for track in tracks.iter().take(16) {
        targets.push(track.clone());
    }
    for i in 0..16 {
        targets.push(tracks[2_500 + i].clone());
    }
    for i in 0..16 {
        targets.push(tracks[4_984 + i].clone());
    }
    for i in 0..16 {
        targets.push(PathBuf::from(format!("lib/Missing/Track {i:03}.mp3")));
    }

    let start = Instant::now();
    let mut found = 0_usize;
    for i in 0..LOOKUPS {
        let target = &targets[i & 63];
        if std::hint::black_box(queue.index_of(std::hint::black_box(target.as_path()))).is_some() {
            found += 1;
        }
    }
    let elapsed = start.elapsed();
    let expected = (LOOKUPS / 64) * 48 + (LOOKUPS % 64);
    assert_eq!(found, expected);
    #[allow(clippy::cast_precision_loss)]
    {
        eprintln!(
            "QueueManager::index_of bench ({LOOKUPS} lookups in 5000 tracks): {:.3} ms ({:.1} ns/lookup)",
            elapsed.as_secs_f64() * 1000.0,
            elapsed.as_secs_f64() * 1e9 / LOOKUPS as f64
        );
    }
}

#[test]
fn enqueue_next_plays_before_regular_order_and_resumes_cleanly() {
    let mut queue = queue();
    assert_eq!(queue.current(), Some(Path::new("a")));
    queue.enqueue_next("x".into());
    queue.enqueue_next("y".into());
    assert_eq!(queue.peek_next(), Some(Path::new("y")));
    assert_eq!(queue.next_track(), Some(Path::new("y")));
    assert_eq!(queue.current(), Some(Path::new("y")));
    assert_eq!(queue.peek_next(), Some(Path::new("x")));
    assert_eq!(queue.next_track(), Some(Path::new("x")));
    assert_eq!(queue.peek_next(), Some(Path::new("b")));
    assert_eq!(queue.next_track(), Some(Path::new("b")));
    assert_eq!(queue.current_index(), Some(1));

    // Works with repeat-one and shuffle enabled.
    queue.set_repeat(RepeatMode::One);
    queue.set_shuffle(true);
    queue.enqueue_next("z".into());
    assert_eq!(queue.peek_next(), Some(Path::new("z")));
    assert_eq!(queue.next_track(), Some(Path::new("z")));
    assert_eq!(queue.current(), Some(Path::new("z")));
    assert_eq!(queue.peek_next(), Some(Path::new("z")));
    assert_eq!(queue.next_track(), Some(Path::new("z")));
    assert_eq!(queue.peek_previous(), Some(Path::new("z")));
    assert_eq!(queue.prev_track(), Some(Path::new("z")));
    assert_eq!(queue.current(), Some(Path::new("z")));
    queue.set_repeat(RepeatMode::Off);
    assert_eq!(queue.prev_track(), Some(Path::new("b")));
    assert_eq!(queue.current(), Some(Path::new("b")));
}

#[test]
fn upcoming_lists_up_next_then_regular_order_and_supports_jump() {
    let mut queue = QueueManager::new(["a", "b", "c", "d"].map(PathBuf::from).into());
    queue.enqueue_next("x".into());
    queue.enqueue_next("y".into());
    assert_eq!(queue.up_next_len(), 2);
    assert_eq!(queue.upcoming_len(), 5);
    assert_eq!(
        queue.upcoming_take(4),
        vec![
            UpcomingTrack {
                path: "y".into(),
                kind: QueueEntryKind::UpNext
            },
            UpcomingTrack {
                path: "x".into(),
                kind: QueueEntryKind::UpNext
            },
            UpcomingTrack {
                path: "b".into(),
                kind: QueueEntryKind::Queued
            },
            UpcomingTrack {
                path: "c".into(),
                kind: QueueEntryKind::Queued
            },
        ]
    );
    assert_eq!(queue.peek_upcoming(1), Some(Path::new("x")));
    assert_eq!(queue.peek_upcoming(3), Some(Path::new("c")));
    assert_eq!(queue.jump_to_upcoming(1), Some(Path::new("x")));
    assert_eq!(queue.up_next_len(), 0);
    assert_eq!(queue.peek_next(), Some(Path::new("b")));
    assert_eq!(queue.jump_to_upcoming(1), Some(Path::new("c")));
    assert_eq!(queue.current(), Some(Path::new("c")));
    assert_eq!(queue.peek_next(), Some(Path::new("d")));
}

#[test]
fn remove_reorder_and_clear_upcoming_keep_queue_and_replace_range_safe() {
    let mut queue = QueueManager::new(["a", "b", "c", "d"].map(PathBuf::from).into());
    queue.enqueue_next("x".into());
    // Remove Play Next entry.
    assert_eq!(queue.remove_upcoming(0), Some("x".into()));
    assert_eq!(queue.peek_next(), Some(Path::new("b")));
    // Remove queued entry `c` (upcoming index 1).
    assert_eq!(queue.remove_upcoming(1), Some("c".into()));
    assert_eq!(queue.upcoming_take(10).len(), 2);
    // Pure reorder via replace_range still preserves custom order.
    queue.replace_range(
        0..4,
        vec!["d".into(), "c".into(), "b".into(), "a".into()],
        Some(Path::new("a")),
    );
    assert_eq!(queue.current(), Some(Path::new("a")));
    assert_eq!(queue.peek_next(), Some(Path::new("b")));

    // Reorder within queued, and across UpNext/Queued boundary in both directions.
    assert!(queue.move_upcoming(1, 0));
    assert_eq!(queue.peek_next(), Some(Path::new("d")));
    queue.enqueue_next("n".into());
    assert!(queue.move_upcoming(2, 0));
    assert_eq!(queue.peek_next(), Some(Path::new("b")));
    assert!(queue.move_upcoming(0, 2));
    assert_eq!(queue.peek_next(), Some(Path::new("n")));
    assert_eq!(
        queue
            .upcoming_take(10)
            .into_iter()
            .map(|e| e.path)
            .collect::<Vec<_>>(),
        vec![PathBuf::from("n"), PathBuf::from("d"), PathBuf::from("b")]
    );

    // Clear leaves current intact and empties upcoming.
    assert!(queue.clear_upcoming());
    assert!(!queue.clear_upcoming());
    assert_eq!(queue.current(), Some(Path::new("a")));
    assert_eq!(queue.upcoming_len(), 0);
    assert_eq!(queue.peek_next(), None);

    // Selecting restores the full underlying list.
    assert_eq!(queue.select(0), Some(Path::new("d")));
    assert_eq!(queue.upcoming_len(), 3);
}

#[test]
fn prev_track_after_play_next_returns_to_underlying_position() {
    // Index 0 with RepeatMode::Off returns to index 0, then stops.
    let mut q = queue();
    q.enqueue_next("x".into());
    assert_eq!(q.next_track(), Some(Path::new("x")));
    assert_eq!(q.peek_previous(), Some(Path::new("a")));
    assert_eq!(q.prev_track(), Some(Path::new("a")));
    assert_eq!(q.current(), Some(Path::new("a")));
    assert_eq!(q.current_index(), Some(0));
    assert_eq!(q.peek_next(), Some(Path::new("b")));
    assert_eq!(q.peek_previous(), None);
    assert_eq!(q.prev_track(), None);
    assert_eq!(q.current(), Some(Path::new("a")));

    // Index 0 with RepeatMode::All returns to index 0 before wrapping to end.
    let mut q = queue();
    q.set_repeat(RepeatMode::All);
    q.enqueue_next("x".into());
    assert_eq!(q.next_track(), Some(Path::new("x")));
    assert_eq!(q.peek_previous(), Some(Path::new("a")));
    assert_eq!(q.prev_track(), Some(Path::new("a")));
    assert_eq!(q.current(), Some(Path::new("a")));
    assert_eq!(q.peek_previous(), Some(Path::new("c")));
    assert_eq!(q.prev_track(), Some(Path::new("c")));
    assert_eq!(q.current(), Some(Path::new("c")));

    // Middle index with RepeatMode::Off and RepeatMode::All restores position without decrementing.
    for mode in [RepeatMode::Off, RepeatMode::All] {
        let mut q = queue();
        q.set_repeat(mode);
        q.select(1);
        q.enqueue_next("x".into());
        assert_eq!(q.next_track(), Some(Path::new("x")));
        assert_eq!(q.peek_previous(), Some(Path::new("b")));
        assert_eq!(q.prev_track(), Some(Path::new("b")));
        assert_eq!(q.current(), Some(Path::new("b")));
        assert_eq!(q.current_index(), Some(1));
        assert_eq!(q.peek_previous(), Some(Path::new("a")));
        assert_eq!(q.prev_track(), Some(Path::new("a")));
        assert_eq!(q.current_index(), Some(0));
    }

    // Repeated Play Next items preserve remaining up_next when going back.
    let mut q = queue();
    q.select(1);
    q.enqueue_next("x".into());
    q.enqueue_next("y".into());
    assert_eq!(q.next_track(), Some(Path::new("y")));
    assert_eq!(q.peek_previous(), Some(Path::new("b")));
    assert_eq!(q.prev_track(), Some(Path::new("b")));
    assert_eq!(q.peek_next(), Some(Path::new("x")));
    assert_eq!(q.next_track(), Some(Path::new("x")));
    assert_eq!(q.peek_previous(), Some(Path::new("b")));
    assert_eq!(q.prev_track(), Some(Path::new("b")));
    assert_eq!(q.peek_next(), Some(Path::new("c")));

    // Filtered-out current track (position == None) keeps current_override on None prev_track.
    let mut q = QueueManager::with_current(vec!["b".into(), "c".into()], Some(Path::new("a")));
    q.enqueue_next("x".into());
    assert_eq!(q.next_track(), Some(Path::new("x")));
    assert_eq!(q.peek_previous(), None);
    assert_eq!(q.prev_track(), None);
    assert_eq!(q.current(), Some(Path::new("x")));
}

#[test]
fn upcoming_iter_matches_upcoming_take_across_modes_and_limits() {
    let assert_matches = |q: &QueueManager, limits: &[usize]| {
        for &limit in limits {
            let from_iter: Vec<UpcomingTrack> = q
                .upcoming_iter(limit)
                .map(|(path, kind)| UpcomingTrack {
                    path: path.to_owned(),
                    kind,
                })
                .collect();
            assert_eq!(from_iter, q.upcoming_take(limit), "limit={limit}");
        }
    };

    let empty = QueueManager::new(Vec::new());
    assert_matches(&empty, &[0, 5]);

    let mut q = QueueManager::new(["a", "b", "c", "d"].map(PathBuf::from).into());
    q.enqueue_next("x".into());
    q.enqueue_next("y".into());
    assert_matches(&q, &[0, 1, 2, 3, 5, 10]);

    q.set_shuffle(true);
    assert_matches(&q, &[0, 1, 2, 3, 4, 5, 6]);

    let mut hidden = QueueManager::with_current(
        ["a", "b", "c"].map(PathBuf::from).into(),
        Some(Path::new("missing")),
    );
    hidden.enqueue_next("n".into());
    assert_matches(&hidden, &[0, 1, 2, 4, 10]);

    assert_eq!(q.remove_upcoming(0), Some("y".into()));
    assert_matches(&q, &[0, 1, 2, 5]);
    assert!(q.move_upcoming(2, 0));
    assert_matches(&q, &[0, 1, 2, 5]);
    assert!(q.clear_upcoming());
    assert_matches(&q, &[0, 1, 5]);
}

#[test]
fn reordering_duplicate_playlist_paths_preserves_shuffle_and_custom_order() {
    let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
    let playback = |q: &QueueManager| {
        q.order
            .as_ref()
            .unwrap()
            .iter()
            .map(|&i| q.tracks[i].clone())
            .collect::<Vec<_>>()
    };

    // Shuffle history.
    let mut queue = QueueManager::new(paths(&["a", "b", "a", "c"]));
    queue.set_shuffle(true);
    queue.select(2);
    queue.next_track();
    let (before, position) = (playback(&queue), queue.position);
    let current = queue.current().unwrap().to_owned();
    let next = queue.peek_next().map(Path::to_owned);
    let old_index = queue.current_index().unwrap();
    assert!(queue.replace_range(0..4, paths(&["c", "a", "b", "a"]), Some(&current)));
    assert_eq!(playback(&queue), before);
    assert_eq!(queue.position, position);
    assert_eq!(queue.current(), Some(current.as_path()));
    assert_eq!(queue.peek_next(), next.as_deref());
    assert_eq!(queue.current_index(), Some([1, 2, 3, 0][old_index]));

    // Custom Queue Drawer order without shuffle.
    let mut queue = QueueManager::new(paths(&["a", "b", "a", "c"]));
    queue.select(0);
    assert!(queue.move_upcoming(2, 0)); // order [0, 3, 1, 2]
    assert!(queue.replace_range(0..4, paths(&["a", "a", "b", "c"]), Some(Path::new("a"))));
    assert_eq!(queue.order, Some(vec![0, 3, 2, 1]));
    assert_eq!(queue.current_index(), Some(0));
    assert_eq!(queue.peek_next(), Some(Path::new("c")));
    assert_eq!(
        queue
            .upcoming_iter(10)
            .map(|(p, _)| p.to_owned())
            .collect::<Vec<_>>(),
        paths(&["c", "b", "a"])
    );
}

#[test]
fn repeat_one_honors_active_play_next_override() {
    // position == Some(1), up_next empty.
    let mut q = queue();
    q.select(1);
    q.set_repeat(RepeatMode::One);
    q.enqueue_next("x".into());
    assert_eq!(q.next_track(), Some(Path::new("x")));
    assert_eq!(q.peek_next(), Some(Path::new("x")));
    assert_eq!(q.next_track(), Some(Path::new("x")));
    assert_eq!(q.peek_previous(), Some(Path::new("x")));
    assert_eq!(q.prev_track(), Some(Path::new("x")));
    assert_eq!(q.current(), Some(Path::new("x")));
    assert_eq!(q.current_index(), Some(1));

    // Switching back to Off/All restores M21 override behavior.
    q.set_repeat(RepeatMode::Off);
    assert_eq!(q.peek_previous(), Some(Path::new("b")));
    assert_eq!(q.peek_next(), Some(Path::new("c")));
    assert_eq!(q.prev_track(), Some(Path::new("b")));
    q.enqueue_next("x".into());
    assert_eq!(q.next_track(), Some(Path::new("x")));
    q.set_repeat(RepeatMode::All);
    assert_eq!(q.peek_previous(), Some(Path::new("b")));
    assert_eq!(q.next_track(), Some(Path::new("c")));

    // position == Some(1), up_next non-empty: prev repeats current override without
    // touching up_next; next advances into up_next and then repeats the new override.
    let mut q = queue();
    q.select(1);
    q.set_repeat(RepeatMode::One);
    q.enqueue_next("x".into());
    assert_eq!(q.next_track(), Some(Path::new("x")));
    q.enqueue_next("y".into());
    assert_eq!(q.peek_previous(), Some(Path::new("x")));
    assert_eq!(q.prev_track(), Some(Path::new("x")));
    assert_eq!(q.up_next_len(), 1);
    assert_eq!(q.peek_next(), Some(Path::new("y")));
    assert_eq!(q.next_track(), Some(Path::new("y")));
    assert_eq!(q.peek_next(), Some(Path::new("y")));
    assert_eq!(q.next_track(), Some(Path::new("y")));
    assert_eq!(q.peek_previous(), Some(Path::new("y")));
    assert_eq!(q.prev_track(), Some(Path::new("y")));

    // position == None (filtered-out current track), up_next empty and non-empty.
    let mut q = QueueManager::with_current(vec!["b".into(), "c".into()], Some(Path::new("a")));
    q.set_repeat(RepeatMode::One);
    q.enqueue_next("x".into());
    assert_eq!(q.next_track(), Some(Path::new("x")));
    assert_eq!(q.peek_next(), Some(Path::new("x")));
    assert_eq!(q.next_track(), Some(Path::new("x")));
    assert_eq!(q.peek_previous(), Some(Path::new("x")));
    assert_eq!(q.prev_track(), Some(Path::new("x")));
    assert_eq!(q.current(), Some(Path::new("x")));
    assert_eq!(q.current_index(), None);

    q.enqueue_next("y".into());
    assert_eq!(q.peek_previous(), Some(Path::new("x")));
    assert_eq!(q.prev_track(), Some(Path::new("x")));
    assert_eq!(q.peek_next(), Some(Path::new("y")));
    assert_eq!(q.next_track(), Some(Path::new("y")));
    assert_eq!(q.peek_next(), Some(Path::new("y")));
    assert_eq!(q.prev_track(), Some(Path::new("y")));
}
