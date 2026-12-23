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
}
