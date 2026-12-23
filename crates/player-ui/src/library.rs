use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    num::NonZeroUsize,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use iced::{Task, widget::image::Handle};
use image::{ImageReader, Limits};
use lru::LruCache;
use player_core::{
    Folder, FolderScanner, ListedTrack, MetadataCache, PlaybackState, QueueManager, TrackMetadata,
};

use crate::{Message, Player, UiError, worker};

const BATCH: usize = 48;
const ART_SIZE: u32 = 192;
const MAX_CACHED_TAGS: usize = 50_000;
// Each cached handle owns at most 192 * 192 * 4 bytes, for 3.375 MiB total.
fn cover_count() -> NonZeroUsize {
    NonZeroUsize::new(24).unwrap_or(NonZeroUsize::MIN)
}

pub struct VisibleFolder {
    pub path: PathBuf,
    pub name: String,
    pub depth: u32,
    pub track_count: usize,
    pub has_children: bool,
    pub expanded: bool,
}

#[derive(Clone)]
pub struct Listing {
    root: Arc<Folder>,
    selected: PathBuf,
    tracks: Vec<ListedTrack>,
    rows: Vec<usize>,
    queued_rows: Vec<usize>,
    paths: Vec<PathBuf>,
}

impl Listing {
    pub fn new(root: Arc<Folder>, selected: Option<&Path>) -> Self {
        let folder = selected.and_then(|path| root.find(path)).unwrap_or(&root);
        let tracks = folder.recursive_tracks();
        let rows: Vec<_> = (0..tracks.len()).collect();
        let (queued_rows, paths) = queue_entries(&tracks, &rows);
        Self {
            selected: folder.path.clone(),
            tracks,
            rows,
            queued_rows,
            paths,
            root,
        }
    }
}

fn queue_entries(tracks: &[ListedTrack], rows: &[usize]) -> (Vec<usize>, Vec<PathBuf>) {
    rows.iter()
        .copied()
        .filter(|&i| playable(&tracks[i].path))
        .map(|i| (i, tracks[i].path.clone()))
        .unzip()
}

pub struct Library {
    pub root: Option<Arc<Folder>>,
    pub visible_folders: Vec<VisibleFolder>,
    pub folders_revision: u64,
    pub tracks: Vec<ListedTrack>,
    pub expanded: HashSet<PathBuf>,
    pub filter: String,
    pub selected: Option<PathBuf>,
    pub rows: Vec<usize>,
    pub list_revision: u64,
    // Both index lists are sorted by source row, so a tag batch can update
    // just the affected slice even when some formats are not playable.
    queued_rows: Vec<usize>,
    pub tags: HashMap<PathBuf, TrackMetadata>,
    pub covers: LruCache<PathBuf, Option<Handle>>,
    pub scanning: bool,
    pub picking: bool,
    pub loading_cover: bool,
    metadata: Arc<Mutex<MetadataCache>>,
    pub request: u64,
    generation: u64,
    ordered: usize,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            root: None,
            visible_folders: Vec::new(),
            folders_revision: 0,
            tracks: Vec::new(),
            expanded: HashSet::new(),
            filter: String::new(),
            selected: None,
            rows: Vec::new(),
            list_revision: 0,
            queued_rows: Vec::new(),
            tags: HashMap::new(),
            covers: LruCache::new(cover_count()),
            scanning: false,
            picking: false,
            loading_cover: false,
            // Only the active cover needs its encoded bytes. Thumbnails have a separate LRU.
            metadata: Arc::new(Mutex::new(MetadataCache::new(NonZeroUsize::MIN))),
            request: 0,
            generation: 0,
            ordered: 0,
        }
    }
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub fn format(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_uppercase()
}

pub fn playable(path: &Path) -> bool {
    const EXTENSIONS: [&str; 5] = ["flac", "mp3", "wav", "ogg", "m4a"];
    path.extension().is_some_and(|ext| {
        EXTENSIONS
            .iter()
            .any(|candidate| ext.eq_ignore_ascii_case(candidate))
    })
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Thumbnail coordinates fit in 192 pixels and rounded alpha is clamped to 0..=255"
)]
pub(super) fn decode_cover(bytes: &[u8]) -> Option<Handle> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let side = image.width().min(image.height());
    if side == 0 {
        return None;
    }
    let square = image.crop_imm(
        (image.width() - side) / 2,
        (image.height() - side) / 2,
        side,
        side,
    );
    let mut rgba = square.thumbnail_exact(ART_SIZE, ART_SIZE).into_rgba8();
    // The tiny-skia backend in Iced 0.14 ignores border_radius on raster
    // images. Bake the antialiased corners into the thumbnail once.
    let radius = ART_SIZE as f32 / 8.0;
    for (x, y, pixel) in rgba.enumerate_pixels_mut() {
        let dx = radius - x.min(ART_SIZE - 1 - x) as f32 - 0.5;
        let dy = radius - y.min(ART_SIZE - 1 - y) as f32 - 0.5;
        if dx > 0.0 && dy > 0.0 {
            let coverage = (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
            pixel[3] = (f32::from(pixel[3]) * coverage).round() as u8;
        }
    }
    Some(Handle::from_rgba(
        rgba.width(),
        rgba.height(),
        rgba.into_raw(),
    ))
}

fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_ascii() && haystack.is_ascii() {
        return haystack
            .as_bytes()
            .windows(needle_lower.len())
            .any(|window| window.eq_ignore_ascii_case(needle_lower.as_bytes()));
    }
    haystack.to_lowercase().contains(needle_lower)
}

impl Library {
    pub fn rebuild_visible_folders(&mut self) {
        self.visible_folders.clear();
        if let Some(root) = self.root.clone() {
            Self::push_visible_folder(&root, 0, &self.expanded, &mut self.visible_folders);
        }
        self.folders_revision = self.folders_revision.wrapping_add(1);
    }

    fn push_visible_folder(
        folder: &Folder,
        depth: u32,
        expanded: &HashSet<PathBuf>,
        out: &mut Vec<VisibleFolder>,
    ) {
        let is_expanded = expanded.contains(&folder.path);
        let has_children = !folder.children.is_empty();
        out.push(VisibleFolder {
            path: folder.path.clone(),
            name: name(&folder.path),
            depth,
            track_count: folder.track_count,
            has_children,
            expanded: is_expanded,
        });
        if is_expanded {
            for child in &folder.children {
                Self::push_visible_folder(child, depth + 1, expanded, out);
            }
        }
    }

    pub fn scan(&mut self, root: PathBuf, selected: Option<PathBuf>) -> Task<Message> {
        self.list(move || {
            let tree = Arc::new(FolderScanner::scan(&root)?);
            Ok(Listing::new(tree, selected.as_deref()))
        })
    }

    pub fn select_folder(&mut self, path: PathBuf) -> Task<Message> {
        let Some(root) = self.root.clone() else {
            return Task::none();
        };
        self.list(move || Ok(Listing::new(root, Some(&path))))
    }

    fn list(
        &mut self,
        load: impl FnOnce() -> Result<Listing, UiError> + Send + 'static,
    ) -> Task<Message> {
        self.scanning = true;
        self.request += 1;
        let request = self.request;
        worker(
            move || load().map(Arc::new),
            move |result| Message::Listed(request, result),
        )
    }

    fn matches(&self, track: &ListedTrack, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let path = &track.path;
        let file_name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        contains_ignore_case(&file_name, query)
            || contains_ignore_case(&track.relative_folder, query)
            || self.tags.get(path).is_some_and(|info| {
                [&info.title, &info.artist, &info.album]
                    .into_iter()
                    .flatten()
                    .any(|value| contains_ignore_case(value, query))
            })
    }
}

impl Player {
    pub fn visible_tracks(&self) -> impl Iterator<Item = &PathBuf> {
        self.library
            .rows
            .iter()
            .map(|&index| &self.library.tracks[index].path)
    }

    pub fn refilter(&mut self) {
        self.refresh_tracks(0..self.library.tracks.len(), false);
    }

    pub fn install(&mut self, request: u64, result: Result<Arc<Listing>, String>) -> Task<Message> {
        if request != self.library.request {
            return Task::none();
        }
        self.library.scanning = false;
        let listing = match result {
            Ok(listing) => Arc::unwrap_or_clone(listing),
            Err(error) => {
                self.error = Some(error);
                return Task::none();
            }
        };
        // Keep the previous rows and queue together until the new selection is ready.
        if !self
            .library
            .root
            .as_ref()
            .is_some_and(|root| Arc::ptr_eq(root, &listing.root))
        {
            self.library.expanded.clear();
            self.library.covers.clear();
            self.library.tags.clear();
        } else if self.library.tags.len() > MAX_CACHED_TAGS {
            self.library
                .tags
                .retain(|p, _| Some(p) == self.state.track.as_ref());
        }
        for parent in listing.selected.ancestors() {
            self.library.expanded.insert(parent.to_owned());
        }
        self.state.root_folder = Some(listing.root.path.clone());
        self.state.selected_folder = Some(listing.selected);
        self.library.root = Some(listing.root);
        self.library.rebuild_visible_folders();
        self.library.generation = request;
        self.library.ordered = 0;
        self.library.tracks = listing.tracks;
        self.library.rows = listing.rows;
        self.library.queued_rows = listing.queued_rows;
        self.library.filter.clear();
        self.library.selected = None;
        self.library.list_revision = self.library.list_revision.wrapping_add(1);
        self.queue = QueueManager::with_current(listing.paths, self.state.track.as_deref());
        self.queue.set_shuffle(self.state.shuffle);
        self.queue.set_repeat(self.state.repeat);
        self.preload();
        if self.playback == PlaybackState::Stopped && self.queue.current().is_none() {
            self.state.track = None;
            self.state.position = std::time::Duration::ZERO;
            self.engine_duration = None;
            self.preview = None;
        }
        Task::batch([self.load_batch(0), self.load_cover(), crate::reset_scroll()])
    }

    // Only the active folder is read. Returning to update between batches lets a
    // folder change stop the old work and gives now-playing artwork priority.
    pub fn load_batch(&mut self, mut offset: usize) -> Task<Message> {
        while offset < self.library.tracks.len() {
            let end = (offset + BATCH).min(self.library.tracks.len());
            let paths: Vec<_> = self.library.tracks[offset..end]
                .iter()
                .filter(|track| !self.library.tags.contains_key(&track.path))
                .map(|track| track.path.clone())
                .collect();
            if paths.is_empty() {
                self.order_completed_folders(offset..end);
                offset = end;
                continue;
            }
            let generation = self.library.generation;
            return worker(
                move || {
                    // Unreadable tags leave a usable filename row.
                    Ok(paths
                        .into_iter()
                        .filter_map(|path| TrackMetadata::read(&path).ok())
                        .collect::<Vec<_>>()
                        .into())
                },
                move |result| Message::Tags(generation, offset..end, result),
            );
        }
        Task::none()
    }

    pub fn accept_tags(
        &mut self,
        generation: u64,
        batch: Range<usize>,
        result: Result<Arc<[TrackMetadata]>, String>,
    ) -> Task<Message> {
        if generation != self.library.generation {
            return Task::none();
        }
        let tags = match result {
            Ok(tags) => tags,
            Err(error) => {
                self.error = Some(error);
                return Task::none();
            }
        };
        if !tags.is_empty() {
            for tag in tags.iter() {
                self.library.tags.insert(tag.path.clone(), tag.clone());
            }
            self.library.list_revision = self.library.list_revision.wrapping_add(1);
        }
        let end = batch.end;
        self.order_completed_folders(batch);
        self.load_batch(end)
    }

    fn order_completed_folders(&mut self, batch: Range<usize>) {
        // Only sort complete folders. Reordering an unread row could skip it
        // or read it twice when an album spans two metadata batches.
        let mut start = batch.start;
        let mut reordered = false;
        let end = batch.end;
        let library = &mut self.library;
        for index in batch {
            if library.ordered > index {
                continue;
            }
            if let Some(next) = library.tracks.get(index + 1)
                && Arc::ptr_eq(
                    &library.tracks[index].relative_folder,
                    &next.relative_folder,
                )
            {
                continue;
            }
            let group = &mut library.tracks[library.ordered..=index];
            if ListedTrack::sort_by_track_number(group, |path| library.tags.get(path)?.track_number)
            {
                start = start.min(library.ordered);
                reordered = true;
            }
            library.ordered = index + 1;
        }
        if reordered || !library.filter.is_empty() {
            self.refresh_tracks(start..end, reordered);
        }
    }

    fn refresh_tracks(&mut self, range: Range<usize>, reordered: bool) {
        let library = &mut self.library;
        let query = library.filter.trim().to_lowercase();
        let affected = |rows: &[usize]| {
            rows.partition_point(|&i| i < range.start)..rows.partition_point(|&i| i < range.end)
        };
        let visible = affected(&library.rows);
        let queued = affected(&library.queued_rows);
        let matches: Vec<_> = range
            .filter(|&i| library.matches(&library.tracks[i], &query))
            .collect();
        if !reordered && library.rows[visible.clone()] == matches {
            return;
        }
        let (playable_rows, paths) = queue_entries(&library.tracks, &matches);
        let changed = self
            .queue
            .replace_range(queued.clone(), paths, self.state.track.as_deref());
        library.rows.splice(visible, matches);
        library.queued_rows.splice(queued, playable_rows);
        library.list_revision = library.list_revision.wrapping_add(1);
        if changed {
            self.preload();
        }
    }

    pub fn load_cover(&mut self) -> Task<Message> {
        let Some(path) = self.state.track.clone() else {
            return Task::none();
        };
        if self.library.loading_cover
            || (self.library.covers.get(&path).is_some() && self.library.tags.contains_key(&path))
        {
            return Task::none();
        }
        // A stale completion schedules only the latest selection. Never fan
        // out multiple large decodes on the blocking pool during rapid skips.
        self.library.loading_cover = true;
        let cache = self.library.metadata.clone();
        let source = path.clone();
        worker(
            move || {
                let mut cache = cache.lock().map_err(|_| UiError::Metadata)?;
                let track = cache.get(&source)?;
                Ok((
                    track.metadata.clone(),
                    track.cover_art.as_deref().and_then(decode_cover),
                ))
            },
            move |result| Message::Cover(path, result),
        )
    }
}
