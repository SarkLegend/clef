use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
};

use rand::seq::SliceRandom;

use crate::RepeatMode;

/// Navigation uses a fixed order so preloading and backtracking never draw
/// another random index. Repeat-all wraps through that same order.
pub struct QueueManager {
    tracks: Vec<PathBuf>,
    shuffled: Option<Vec<usize>>,
    position: Option<usize>,
    repeat: RepeatMode,
}

impl QueueManager {
    /// Selects the first entry if the queue is nonempty.
    #[must_use]
    pub fn new(tracks: Vec<PathBuf>) -> Self {
        Self {
            position: (!tracks.is_empty()).then_some(0),
            tracks,
            shuffled: None,
            repeat: RepeatMode::Off,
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
        self.tracks.iter().position(|p| p == path)
    }

    /// Replace the part of a filtered list affected by a metadata update.
    /// Paths in a folder listing are unique. Preserve shuffle history when
    /// the same files are reordered, and start a new shuffle if membership changes.
    /// Returns whether any entries changed.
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
        let mut reshuffle = self.shuffle();
        if let Some(order) = &mut self.shuffled
            && previous.len() == replacement.len()
        {
            let mut indices: HashMap<_, _> = replacement
                .iter()
                .enumerate()
                .map(|(i, path)| (path, range.start + i))
                .collect();
            if let Some(remap) = previous
                .iter()
                .map(|path| indices.remove(path))
                .collect::<Option<Vec<_>>>()
            {
                for index in order.iter_mut().filter(|i| range.contains(i)) {
                    *index = remap[*index - range.start];
                }
                reshuffle = false;
            }
        }
        self.tracks.splice(range, replacement);
        if reshuffle {
            self.shuffle_from(position);
        } else if !self.shuffle() {
            self.position = position;
        }
        true
    }

    fn index_at(&self, position: usize) -> Option<usize> {
        match &self.shuffled {
            Some(order) => order.get(position).copied(),
            None => (position < self.tracks.len()).then_some(position),
        }
    }

    /// Index in the original track list, even during shuffle.
    #[must_use]
    pub fn current_index(&self) -> Option<usize> {
        self.index_at(self.position?)
    }

    pub fn current(&self) -> Option<&Path> {
        self.tracks.get(self.current_index()?).map(PathBuf::as_path)
    }

    /// Selects by original index and starts a fresh order if shuffle is on.
    pub fn select(&mut self, index: usize) -> Option<&Path> {
        self.tracks.get(index)?;
        if self.shuffle() {
            self.shuffle_from(Some(index));
        } else {
            self.position = Some(index);
        }
        self.current()
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
    }

    pub fn set_shuffle(&mut self, enabled: bool) {
        if self.shuffle() == enabled {
            return;
        }
        let current = self.current_index();
        if enabled {
            self.shuffle_from(current);
        } else {
            self.shuffled = None;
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
        self.shuffled = Some(order);
        self.position = index.map(|_| 0);
    }

    #[must_use]
    pub fn shuffle(&self) -> bool {
        self.shuffled.is_some()
    }

    #[must_use]
    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    fn next_position(&self) -> Option<usize> {
        let last = self.tracks.len().checked_sub(1)?;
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
        self.tracks
            .get(self.index_at(self.next_position()?)?)
            .map(PathBuf::as_path)
    }

    /// Leaves the last selection intact when playback reaches the end.
    pub fn next_track(&mut self) -> Option<&Path> {
        self.position = Some(self.next_position()?);
        self.current()
    }

    fn previous_position(&self) -> Option<usize> {
        let position = self.position?;
        match self.repeat {
            RepeatMode::One => Some(position),
            RepeatMode::All if position == 0 => self.tracks.len().checked_sub(1),
            _ => position.checked_sub(1),
        }
    }

    /// Check the previous path before committing a transport command.
    pub fn peek_previous(&self) -> Option<&Path> {
        self.tracks
            .get(self.index_at(self.previous_position()?)?)
            .map(PathBuf::as_path)
    }

    /// Retraces the playback order. Repeat-one keeps the current selection.
    pub fn prev_track(&mut self) -> Option<&Path> {
        self.position = Some(self.previous_position()?);
        self.current()
    }
}

#[cfg(test)]
mod tests;
