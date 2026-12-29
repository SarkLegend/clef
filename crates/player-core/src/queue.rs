use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
    path::{Path, PathBuf},
};

use rand::seq::SliceRandom;

use crate::RepeatMode;

/// Identifies whether an upcoming entry came from explicit Play Next actions
/// or from the regular queue order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueEntryKind {
    UpNext,
    Queued,
}

/// One upcoming track shown in the queue drawer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpcomingTrack {
    pub path: PathBuf,
    pub kind: QueueEntryKind,
}

/// Navigation uses a fixed order so preloading and backtracking never draw
/// another random index. Repeat-all wraps through that same order.
pub struct QueueManager {
    tracks: Vec<PathBuf>,
    indices: HashMap<PathBuf, usize>,
    shuffle: bool,
    order: Option<Vec<usize>>,
    position: Option<usize>,
    repeat: RepeatMode,
    up_next: VecDeque<PathBuf>,
    current_override: Option<PathBuf>,
}

fn build_indices(tracks: &[PathBuf]) -> HashMap<PathBuf, usize> {
    let mut indices = HashMap::with_capacity(tracks.len());
    for (index, path) in tracks.iter().enumerate() {
        indices.entry(path.clone()).or_insert(index);
    }
    indices
}

impl QueueManager {
    /// Selects the first entry if the queue is nonempty.
    #[must_use]
    pub fn new(tracks: Vec<PathBuf>) -> Self {
        let indices = build_indices(&tracks);
        Self {
            position: (!tracks.is_empty()).then_some(0),
            tracks,
            indices,
            shuffle: false,
            order: None,
            repeat: RepeatMode::Off,
            up_next: VecDeque::new(),
            current_override: None,
        }
    }

    /// Follow the current track in a new list. If it is hidden or there is no
    /// current track, the first visible entry is next, not already playing.
    #[must_use]
    pub fn with_current(tracks: Vec<PathBuf>, current: Option<&Path>) -> Self {
        let mut queue = Self::new(tracks);
        queue.position = current.and_then(|path| queue.index_of(path));
        queue
    }

    #[must_use]
    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.indices.get(path).copied()
    }

    /// Replace the part of a filtered list affected by a metadata update.
    /// Playlists may repeat paths; each occurrence keeps its own slot. Preserve
    /// shuffle history when the same files are reordered, and start a new shuffle
    /// if membership changes. Returns whether any entries changed.
    ///
    /// # Panics
    /// Panics if the range is outside the current list.
    pub fn replace_range(
        &mut self,
        range: Range<usize>,
        replacement: Vec<PathBuf>,
        current: Option<&Path>,
    ) -> bool {
        let previous = &self.tracks[range.clone()];
        if previous == replacement {
            return false;
        }
        let position = match self.current_index() {
            Some(i) if i < range.start => Some(i),
            Some(i) if i >= range.end => Some(i - range.len() + replacement.len()),
            _ => current.and_then(|path| {
                replacement
                    .iter()
                    .position(|p| p == path)
                    .map(|i| range.start + i)
            }),
        };
        let mut reshuffle = self.shuffle;
        let mut preserved_order = false;
        if let Some(order) = &mut self.order
            && previous.len() == replacement.len()
        {
            // Playlists may repeat a path, so remap each occurrence 1-to-1.
            let mut indices: HashMap<&PathBuf, VecDeque<usize>> =
                HashMap::with_capacity(replacement.len());
            for (i, path) in replacement.iter().enumerate() {
                indices.entry(path).or_default().push_back(range.start + i);
            }
            if let Some(remap) = previous
                .iter()
                .map(|path| indices.get_mut(path)?.pop_front())
                .collect::<Option<Vec<_>>>()
            {
                for index in order.iter_mut().filter(|i| range.contains(i)) {
                    *index = remap[*index - range.start];
                }
                reshuffle = false;
                preserved_order = true;
            }
        }
        let range_start = range.start;
        let range_len = previous.len();
        let all_unique = self.indices.len() == self.tracks.len();
        let same_len = range_len == replacement.len();
        if all_unique && same_len {
            for old in previous {
                self.indices.remove(old);
            }
            self.tracks.splice(range, replacement);
            let end = range_start + range_len;
            for (offset, path) in self.tracks[range_start..end].iter().enumerate() {
                let index = range_start + offset;
                self.indices
                    .entry(path.clone())
                    .and_modify(|existing| *existing = (*existing).min(index))
                    .or_insert(index);
            }
        } else {
            self.tracks.splice(range, replacement);
            self.indices = build_indices(&self.tracks);
        }
        if reshuffle {
            self.shuffle_from(position);
        } else if !preserved_order {
            self.order = None;
            self.position = position;
        }
        true
    }

    fn order_len(&self) -> usize {
        self.order.as_ref().map_or(self.tracks.len(), Vec::len)
    }

    fn ensure_order(&mut self) -> &mut Vec<usize> {
        let len = self.tracks.len();
        self.order.get_or_insert_with(|| (0..len).collect())
    }

    fn index_at(&self, position: usize) -> Option<usize> {
        match &self.order {
            Some(order) => order.get(position).copied(),
            None => (position < self.tracks.len()).then_some(position),
        }
    }

    fn upcoming_tail_start(&self) -> usize {
        self.position.map_or(0, |position| position + 1)
    }

    /// Number of upcoming entries including explicit Play Next items.
    #[must_use]
    pub fn upcoming_len(&self) -> usize {
        self.up_next.len() + self.order_len().saturating_sub(self.upcoming_tail_start())
    }

    /// Number of explicitly queued Play Next entries.
    #[must_use]
    pub fn up_next_len(&self) -> usize {
        self.up_next.len()
    }

    /// Iterates up to `limit` upcoming tracks in playback order without cloning paths.
    pub fn upcoming_iter(&self, limit: usize) -> impl Iterator<Item = (&Path, QueueEntryKind)> {
        let up_next = self
            .up_next
            .iter()
            .map(|path| (path.as_path(), QueueEntryKind::UpNext));
        let start = self.upcoming_tail_start();
        let end = self.order_len();
        let queued = (start..end).filter_map(|pos| {
            let track_idx = self.index_at(pos)?;
            let path = self.tracks.get(track_idx)?;
            Some((path.as_path(), QueueEntryKind::Queued))
        });
        up_next.chain(queued).take(limit)
    }

    /// Returns up to `limit` upcoming tracks in playback order.
    #[must_use]
    pub fn upcoming_take(&self, limit: usize) -> Vec<UpcomingTrack> {
        let mut out = Vec::with_capacity(self.upcoming_len().min(limit));
        out.extend(self.upcoming_iter(limit).map(|(path, kind)| UpcomingTrack {
            path: path.to_owned(),
            kind,
        }));
        out
    }

    /// Peeks at upcoming slot `index` without changing queue state.
    #[must_use]
    pub fn peek_upcoming(&self, index: usize) -> Option<&Path> {
        if let Some(path) = self.up_next.get(index) {
            return Some(path.as_path());
        }
        let pos = self
            .upcoming_tail_start()
            .checked_add(index - self.up_next.len())?;
        self.tracks.get(self.index_at(pos)?).map(PathBuf::as_path)
    }

    /// Jumps directly to upcoming slot `index`, consuming earlier Play Next entries.
    pub fn jump_to_upcoming(&mut self, index: usize) -> Option<&Path> {
        if index < self.up_next.len() {
            self.up_next.drain(..index);
            let target = self.up_next.pop_front()?;
            self.current_override = Some(target);
            return self.current();
        }
        let pos = self
            .upcoming_tail_start()
            .checked_add(index - self.up_next.len())?;
        if pos >= self.order_len() {
            return None;
        }
        self.up_next.clear();
        self.current_override = None;
        self.position = Some(pos);
        self.current()
    }

    /// Removes upcoming slot `index` without disturbing `tracks` indices.
    pub fn remove_upcoming(&mut self, index: usize) -> Option<PathBuf> {
        if index < self.up_next.len() {
            return self.up_next.remove(index);
        }
        let offset = index - self.up_next.len();
        let order_pos = self.upcoming_tail_start().checked_add(offset)?;
        if order_pos >= self.order_len() {
            return None;
        }
        let track_idx = self.ensure_order().remove(order_pos);
        self.tracks.get(track_idx).cloned()
    }

    /// Reorders upcoming slot `from` to slot `to`. Returns whether anything moved.
    pub fn move_upcoming(&mut self, from: usize, to: usize) -> bool {
        let total = self.upcoming_len();
        if from >= total || to >= total || from == to {
            return false;
        }
        let up_len = self.up_next.len();
        let start = self.upcoming_tail_start();
        if from < up_len && to < up_len {
            if let Some(item) = self.up_next.remove(from) {
                self.up_next.insert(to, item);
                return true;
            }
            return false;
        }
        if from >= up_len && to >= up_len {
            let from_pos = start + (from - up_len);
            let to_pos = start + (to - up_len);
            let order = self.ensure_order();
            let item = order.remove(from_pos);
            order.insert(to_pos, item);
            return true;
        }
        if from >= up_len && to < up_len {
            let from_pos = start + (from - up_len);
            let track_idx = self.ensure_order().remove(from_pos);
            if let Some(path) = self.tracks.get(track_idx).cloned() {
                self.up_next.insert(to, path);
                return true;
            }
            return false;
        }
        // Moving from `up_next` past the boundary promotes the intervening
        // queued entries into `up_next` so the displayed order matches playback.
        let promote = to - up_len + 1;
        let drained: Vec<usize> = self.ensure_order().drain(start..start + promote).collect();
        for track_idx in drained {
            if let Some(path) = self.tracks.get(track_idx).cloned() {
                self.up_next.push_back(path);
            }
        }
        if let Some(item) = self.up_next.remove(from) {
            self.up_next.insert(to.min(self.up_next.len()), item);
            return true;
        }
        false
    }

    /// Clears all upcoming tracks while keeping the current track active.
    pub fn clear_upcoming(&mut self) -> bool {
        let start = self.upcoming_tail_start();
        let had_upcoming = !self.up_next.is_empty() || start < self.order_len();
        if !had_upcoming {
            return false;
        }
        self.up_next.clear();
        if start < self.order_len() {
            self.ensure_order().truncate(start);
        }
        true
    }

    /// Index in the original track list, even during shuffle.
    #[must_use]
    pub fn current_index(&self) -> Option<usize> {
        self.index_at(self.position?)
    }

    pub fn current(&self) -> Option<&Path> {
        if let Some(path) = self.current_override.as_deref() {
            return Some(path);
        }
        self.tracks.get(self.current_index()?).map(PathBuf::as_path)
    }

    /// Queue a track to play immediately after the current track.
    pub fn enqueue_next(&mut self, path: PathBuf) {
        self.up_next.push_front(path);
    }

    /// Selects by original index and starts a fresh order if shuffle is on.
    pub fn select(&mut self, index: usize) -> Option<&Path> {
        self.tracks.get(index)?;
        self.current_override = None;
        if self.shuffle {
            self.shuffle_from(Some(index));
        } else {
            self.order = None;
            self.position = Some(index);
        }
        self.current()
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
    }

    pub fn set_shuffle(&mut self, enabled: bool) {
        if self.shuffle == enabled {
            return;
        }
        self.shuffle = enabled;
        let current = self.current_index();
        if enabled {
            self.shuffle_from(current);
        } else {
            self.order = None;
            self.position = current;
        }
    }

    fn shuffle_from(&mut self, index: Option<usize>) {
        let mut order: Vec<_> = (0..self.tracks.len()).collect();
        if let Some(index) = index {
            order.swap(0, index);
            order[1..].shuffle(&mut rand::rng());
        } else {
            order.shuffle(&mut rand::rng());
        }
        self.order = Some(order);
        self.position = index.map(|_| 0);
    }

    #[must_use]
    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    #[must_use]
    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    fn next_position(&self) -> Option<usize> {
        let last = self.order_len().checked_sub(1)?;
        let Some(position) = self.position else {
            return Some(0);
        };
        match self.repeat {
            RepeatMode::One => Some(position),
            _ if position < last => Some(position + 1),
            RepeatMode::All => Some(0),
            RepeatMode::Off => None,
        }
    }

    /// Returns the next path for preloading without moving the selection.
    pub fn peek_next(&self) -> Option<&Path> {
        if let Some(path) = self.up_next.front() {
            return Some(path.as_path());
        }
        if self.repeat == RepeatMode::One
            && let Some(path) = self.current_override.as_deref()
        {
            return Some(path);
        }
        self.tracks
            .get(self.index_at(self.next_position()?)?)
            .map(PathBuf::as_path)
    }

    /// Leaves the last selection intact when playback reaches the end.
    pub fn next_track(&mut self) -> Option<&Path> {
        if let Some(path) = self.up_next.pop_front() {
            self.current_override = Some(path);
            return self.current();
        }
        if self.repeat == RepeatMode::One && self.current_override.is_some() {
            return self.current();
        }
        self.current_override = None;
        self.position = Some(self.next_position()?);
        self.current()
    }

    fn previous_position(&self) -> Option<usize> {
        let position = self.position?;
        if self.current_override.is_some() {
            return Some(position);
        }
        match self.repeat {
            RepeatMode::One => Some(position),
            RepeatMode::All if position == 0 => self.order_len().checked_sub(1),
            _ => position.checked_sub(1),
        }
    }

    /// Check the previous path before committing a transport command.
    pub fn peek_previous(&self) -> Option<&Path> {
        if self.repeat == RepeatMode::One
            && let Some(path) = self.current_override.as_deref()
        {
            return Some(path);
        }
        self.tracks
            .get(self.index_at(self.previous_position()?)?)
            .map(PathBuf::as_path)
    }

    /// Retraces the playback order. Repeat-one keeps the current selection.
    pub fn prev_track(&mut self) -> Option<&Path> {
        if self.repeat == RepeatMode::One && self.current_override.is_some() {
            return self.current();
        }
        let position = self.previous_position()?;
        self.tracks.get(self.index_at(position)?)?;
        self.current_override = None;
        self.position = Some(position);
        self.current()
    }
}

#[cfg(test)]
mod tests;
