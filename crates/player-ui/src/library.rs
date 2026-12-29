use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fmt::Write as _,
    io::Cursor,
    num::NonZeroUsize,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

use iced::{Task, widget::image::Handle};
use image::{ImageFormat, ImageReader, Limits};
use lru::LruCache;
use player_core::{
    CoverKey, FileStamp, Folder, FolderScanner, ListedTrack, MetadataCache, PlaybackState,
    Playlist, QueueManager, TagCache, TrackMetadata, compare_natural_ci, format_label,
    is_browsable_path, is_playable_path, is_playlist_path, leading_track_number,
};

use crate::{Message, Player, UiError, worker};

const BATCH: usize = 48;
const ART_SIZE: u32 = 192;
pub(crate) const MAX_CACHED_TAGS: usize = 50_000;
// Each cached handle owns at most 192 * 192 * 4 bytes, for 3.375 MiB total.
fn cover_count() -> NonZeroUsize {
    NonZeroUsize::new(24).unwrap_or(NonZeroUsize::MIN)
}

// Share decoded sidecar covers across tracks in the same folder without
// retaining unbounded extra pixel buffers.
fn sidecar_cover_count() -> NonZeroUsize {
    NonZeroUsize::new(8).unwrap_or(NonZeroUsize::MIN)
}

struct FolderNode {
    path: Arc<Path>,
    name: Arc<str>,
    depth: u32,
    track_count: usize,
    has_children: bool,
    subtree_end: usize,
}

pub struct VisibleFolder {
    pub path: Arc<Path>,
    pub name: Arc<str>,
    pub depth: u32,
    pub track_count: usize,
    pub has_children: bool,
    pub expanded: bool,
}

#[derive(Clone)]
pub struct Listing {
    root: Option<Arc<Folder>>,
    selected: PathBuf,
    playlist: Option<PathBuf>,
    missing_entries: usize,
    tracks: Vec<ListedTrack>,
    rows: Vec<usize>,
    queued_rows: Vec<usize>,
    paths: Vec<PathBuf>,
    cached_tags: Vec<TrackMetadata>,
    stamps: Option<Arc<HashMap<PathBuf, FileStamp>>>,
}

impl Listing {
    pub fn new(root: Arc<Folder>, selected: Option<&Path>) -> Self {
        let folder = selected.and_then(|path| root.find(path)).unwrap_or(&root);
        let tracks = folder.recursive_tracks();
        let rows: Vec<_> = (0..tracks.len()).collect();
        let (queued_rows, paths) = queue_entries(&tracks, &rows);
        Self {
            selected: folder.path.clone(),
            playlist: None,
            missing_entries: 0,
            tracks,
            rows,
            queued_rows,
            paths,
            cached_tags: Vec::new(),
            stamps: None,
            root: Some(root),
        }
    }

    fn from_scan(
        root: Arc<Folder>,
        selected: Option<&Path>,
        stamps: Arc<HashMap<PathBuf, FileStamp>>,
        cache_ctx: Option<&(Arc<Mutex<Option<TagCache>>>, PathBuf)>,
    ) -> Self {
        let mut listing = Self::new(root, selected);
        if let Some((slot, dir)) = cache_ctx
            && let Ok(mut guard) = slot.lock()
        {
            let cache = guard.get_or_insert_with(|| TagCache::load_from(dir));
            for track in &listing.tracks {
                if let Some(&stamp) = stamps.get(&track.path)
                    && let Some(meta) = cache.get(&track.path, stamp)
                {
                    listing.cached_tags.push(meta.clone());
                }
            }
        }
        listing.stamps = Some(stamps);
        listing
    }

    fn from_playlist(
        playlist: Playlist,
        stamps: Option<Arc<HashMap<PathBuf, FileStamp>>>,
        cache_ctx: Option<&(Arc<Mutex<Option<TagCache>>>, PathBuf)>,
    ) -> Self {
        let base = playlist
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let tracks: Vec<ListedTrack> = playlist
            .entries
            .into_iter()
            .filter(|p| is_browsable_path(p))
            .map(|path| {
                let relative_folder: Arc<str> = path
                    .parent()
                    .and_then(|parent| {
                        parent.strip_prefix(base).ok().map(|rel| {
                            rel.to_string_lossy()
                                .replace(std::path::MAIN_SEPARATOR, "/")
                        })
                    })
                    .unwrap_or_default()
                    .into();
                ListedTrack {
                    path,
                    relative_folder,
                }
            })
            .collect();
        let rows: Vec<_> = (0..tracks.len()).collect();
        let (queued_rows, paths) = queue_entries(&tracks, &rows);
        let mut cached_tags = Vec::new();
        if let (Some((slot, dir)), Some(map)) = (cache_ctx, stamps.as_deref())
            && let Ok(mut guard) = slot.lock()
        {
            let cache = guard.get_or_insert_with(|| TagCache::load_from(dir));
            for track in &tracks {
                if let Some(&stamp) = map.get(&track.path)
                    && let Some(meta) = cache.get(&track.path, stamp)
                {
                    cached_tags.push(meta.clone());
                }
            }
        }
        Self {
            root: None,
            selected: playlist.path.clone(),
            playlist: Some(playlist.path),
            missing_entries: playlist.missing.len(),
            tracks,
            rows,
            queued_rows,
            paths,
            cached_tags,
            stamps,
        }
    }

    #[cfg(test)]
    pub fn with_cached_tags(mut self, cached_tags: Vec<TrackMetadata>) -> Self {
        self.cached_tags = cached_tags;
        self
    }
}

fn queue_entries(tracks: &[ListedTrack], rows: &[usize]) -> (Vec<usize>, Vec<PathBuf>) {
    rows.iter()
        .copied()
        .filter(|&i| is_playable_path(&tracks[i].path))
        .map(|i| (i, tracks[i].path.clone()))
        .unzip()
}

pub(crate) struct SidecarCoverCache {
    epoch: u64,
    pub(crate) lru: LruCache<PathBuf, (FileStamp, Option<CachedCover>)>,
}

impl SidecarCoverCache {
    fn new() -> Self {
        Self {
            epoch: 0,
            lru: LruCache::new(sidecar_cover_count()),
        }
    }

    fn sync_epoch(&mut self, epoch: u64) {
        if self.epoch != epoch {
            self.lru.clear();
            self.epoch = epoch;
        }
    }
}

#[derive(Clone)]
pub struct CachedCover {
    pub handle: Handle,
    pub png: Arc<[u8]>,
    pub hash: u64,
}

#[derive(Clone)]
pub enum ExternalOpen {
    Folder(Arc<Listing>),
    Playlist(Arc<Listing>),
    Track {
        listing: Arc<Listing>,
        track: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    TrackNumber,
    Title,
    Artist,
    Format,
    Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TrackSort {
    #[default]
    Default,
    By {
        column: SortColumn,
        direction: SortDirection,
    },
}

impl TrackSort {
    #[must_use]
    pub fn toggle(self, column: SortColumn) -> Self {
        match self {
            Self::By {
                column: current,
                direction: SortDirection::Ascending,
            } if current == column => Self::By {
                column,
                direction: SortDirection::Descending,
            },
            Self::By {
                column: current,
                direction: SortDirection::Descending,
            } if current == column => Self::Default,
            _ => Self::By {
                column,
                direction: SortDirection::Ascending,
            },
        }
    }

    #[must_use]
    pub fn direction_for(self, column: SortColumn) -> Option<SortDirection> {
        match self {
            Self::By {
                column: current,
                direction,
            } if current == column => Some(direction),
            Self::Default | Self::By { .. } => None,
        }
    }
}

pub struct Library {
    pub root: Option<Arc<Folder>>,
    folder_nodes: Vec<FolderNode>,
    pub visible_folders: Vec<VisibleFolder>,
    pub folders_revision: u64,
    pub active_playlist: Option<PathBuf>,
    pub tracks: Vec<ListedTrack>,
    pub expanded: HashSet<PathBuf>,
    pub filter: String,
    pub(crate) filter_query: String,
    pub sort: TrackSort,
    pub selected: Option<PathBuf>,
    pub rows: Vec<usize>,
    pub row_count_caption: (usize, String),
    pub list_revision: u64,
    // Both index lists are sorted by source row, so a tag batch can update
    // just the affected slice even when some formats are not playable.
    queued_rows: Vec<usize>,
    pub tags: HashMap<PathBuf, TrackMetadata>,
    stamps: Arc<HashMap<PathBuf, FileStamp>>,
    playlist_stamps: Arc<HashMap<PathBuf, FileStamp>>,
    pub covers: LruCache<PathBuf, Option<CachedCover>>,
    pub(crate) sidecar_covers: Arc<Mutex<SidecarCoverCache>>,
    pub(crate) sidecar_epoch: Arc<AtomicU64>,
    #[cfg(test)]
    pub(crate) cover_decodes: Arc<AtomicUsize>,
    pub scanning: bool,
    pub picking: bool,
    pub loading_cover: bool,
    metadata: Arc<Mutex<MetadataCache>>,
    pub tag_cache: Arc<Mutex<Option<TagCache>>>,
    pub tag_cache_dir: Option<PathBuf>,
    pub request: u64,
    generation: u64,
    pub active_generation: Arc<AtomicU64>,
    ordered: usize,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            root: None,
            folder_nodes: Vec::new(),
            visible_folders: Vec::new(),
            folders_revision: 0,
            active_playlist: None,
            tracks: Vec::new(),
            expanded: HashSet::new(),
            filter: String::new(),
            filter_query: String::new(),
            sort: TrackSort::Default,
            selected: None,
            rows: Vec::new(),
            row_count_caption: (0, "0 tracks".to_owned()),
            list_revision: 0,
            queued_rows: Vec::new(),
            tags: HashMap::new(),
            stamps: Arc::default(),
            playlist_stamps: Arc::default(),
            covers: LruCache::new(cover_count()),
            sidecar_covers: Arc::new(Mutex::new(SidecarCoverCache::new())),
            sidecar_epoch: Arc::new(AtomicU64::new(0)),
            #[cfg(test)]
            cover_decodes: Arc::new(AtomicUsize::new(0)),
            scanning: false,
            picking: false,
            loading_cover: false,
            // Only the active cover needs its encoded bytes. Thumbnails have a separate LRU.
            metadata: Arc::new(Mutex::new(MetadataCache::new(NonZeroUsize::MIN))),
            tag_cache: Arc::new(Mutex::new(None)),
            tag_cache_dir: None,
            request: 0,
            generation: 0,
            active_generation: Arc::new(AtomicU64::new(0)),
            ordered: 0,
        }
    }
}

pub fn name_cow(path: &Path) -> Cow<'_, str> {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}

#[cfg(test)]
pub fn name(path: &Path) -> String {
    name_cow(path).into_owned()
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Thumbnail coordinates fit in 192 pixels and rounded alpha is clamped to 0..=255"
)]
pub(super) fn decode_cover(bytes: &[u8]) -> Option<CachedCover> {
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
    let thumb = square.thumbnail_exact(ART_SIZE, ART_SIZE);
    let mut png = Vec::new();
    thumb
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .ok()?;
    let hash = fnv1a64(&png);
    let mut rgba = thumb.into_rgba8();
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
    Some(CachedCover {
        handle: Handle::from_rgba(rgba.width(), rgba.height(), rgba.into_raw()),
        png: Arc::from(png),
        hash,
    })
}

pub(super) fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() {
        return needle_lower.is_ascii()
            && haystack
                .as_bytes()
                .windows(needle_lower.len())
                .any(|window| window.eq_ignore_ascii_case(needle_lower.as_bytes()));
    }
    let mut needle = needle_lower.chars();
    let Some(first) = needle.next() else {
        return true;
    };
    let mut chars = haystack.chars().flat_map(char::to_lowercase);
    while let Some(ch) = chars.next() {
        if ch == first {
            let mut probe = chars.clone();
            if needle
                .clone()
                .all(|expected| probe.next() == Some(expected))
            {
                return true;
            }
        }
    }
    false
}

pub(super) fn prune_cached_tags(
    tags: &mut HashMap<PathBuf, TrackMetadata>,
    current: Option<&Path>,
    listing: &[ListedTrack],
    limit: usize,
) {
    if tags.len() <= limit {
        return;
    }
    let mut excess = tags.len() - limit;
    let keep: HashSet<&Path> = listing.iter().map(|track| track.path.as_path()).collect();
    tags.retain(|path, _| {
        if excess == 0 || current == Some(path.as_path()) || keep.contains(path.as_path()) {
            true
        } else {
            excess -= 1;
            false
        }
    });
}

fn build_folder_listing(
    root: Arc<Folder>,
    folder: &Path,
    stamps: Arc<HashMap<PathBuf, FileStamp>>,
    cache_ctx: Option<(Arc<Mutex<Option<TagCache>>>, PathBuf)>,
) -> Listing {
    if let Some(ctx) = cache_ctx
        && !stamps.is_empty()
    {
        Listing::from_scan(root, Some(folder), stamps, Some(&ctx))
    } else {
        Listing::new(root, Some(folder))
    }
}

fn load_playlist_listing(
    path: &Path,
    cache_ctx: Option<&(Arc<Mutex<Option<TagCache>>>, PathBuf)>,
) -> Result<Listing, UiError> {
    if let Some(ctx) = cache_ctx {
        let (playlist, stamps) = Playlist::load_with_stamps(path)?;
        Ok(Listing::from_playlist(
            playlist,
            Some(Arc::new(stamps)),
            Some(ctx),
        ))
    } else {
        let playlist = Playlist::load(path)?;
        Ok(Listing::from_playlist(playlist, None, None))
    }
}

impl Library {
    pub fn sync_row_count_caption(&mut self) {
        let count = self.rows.len();
        if self.row_count_caption.0 == count {
            return;
        }
        self.row_count_caption.0 = count;
        self.row_count_caption.1.clear();
        if count == 1 {
            self.row_count_caption.1.push_str("1 track");
        } else {
            let _ = write!(self.row_count_caption.1, "{count} tracks");
        }
    }

    fn rebuild_folder_nodes(&mut self) {
        self.folder_nodes.clear();
        if let Some(root) = self.root.clone() {
            Self::push_folder_node(&root, 0, &mut self.folder_nodes);
        }
    }

    fn push_folder_node(folder: &Folder, depth: u32, out: &mut Vec<FolderNode>) {
        let index = out.len();
        out.push(FolderNode {
            path: Arc::from(folder.path.as_path()),
            name: Arc::from(name_cow(&folder.path)),
            depth,
            track_count: folder.track_count,
            has_children: !folder.children.is_empty(),
            subtree_end: index + 1,
        });
        for child in &folder.children {
            Self::push_folder_node(child, depth + 1, out);
        }
        out[index].subtree_end = out.len();
    }

    pub fn rebuild_visible_folders(&mut self) {
        self.visible_folders.clear();
        let mut index = 0;
        while index < self.folder_nodes.len() {
            let node = &self.folder_nodes[index];
            let expanded = self.expanded.contains(node.path.as_ref());
            self.visible_folders.push(VisibleFolder {
                path: Arc::clone(&node.path),
                name: Arc::clone(&node.name),
                depth: node.depth,
                track_count: node.track_count,
                has_children: node.has_children,
                expanded,
            });
            index = if expanded {
                index + 1
            } else {
                node.subtree_end
            };
        }
        self.folders_revision = self.folders_revision.wrapping_add(1);
    }

    fn cache_ctx(&self, enabled: bool) -> Option<(Arc<Mutex<Option<TagCache>>>, PathBuf)> {
        if !enabled {
            return None;
        }
        self.tag_cache_dir
            .clone()
            .map(|dir| (Arc::clone(&self.tag_cache), dir))
    }

    pub fn scan(
        &mut self,
        root: PathBuf,
        selected: Option<PathBuf>,
        use_tag_cache: bool,
    ) -> Task<Message> {
        let cache_ctx = self.cache_ctx(use_tag_cache);
        self.list(move || {
            if let Some(ctx) = cache_ctx {
                let (tree, stamps) = FolderScanner::scan_with_stamps(&root)?;
                Ok(Listing::from_scan(
                    Arc::new(tree),
                    selected.as_deref(),
                    Arc::new(stamps),
                    Some(&ctx),
                ))
            } else {
                let tree = Arc::new(FolderScanner::scan(&root)?);
                Ok(Listing::new(tree, selected.as_deref()))
            }
        })
    }

    pub fn set_filter(&mut self, query: String) {
        self.filter_query = query.trim().to_lowercase();
        self.filter = query;
    }

    pub fn clear_filter(&mut self) {
        self.filter.clear();
        self.filter_query.clear();
    }

    pub fn folder_for_track(&self, path: &Path) -> Option<PathBuf> {
        let folder = self.root.as_ref()?.find(path.parent()?)?;
        folder
            .tracks
            .iter()
            .any(|track| track == path)
            .then(|| folder.path.clone())
    }

    pub fn select_folder(&mut self, path: PathBuf, use_tag_cache: bool) -> Task<Message> {
        let Some(root) = self.root.clone() else {
            return Task::none();
        };
        let stamps = Arc::clone(&self.stamps);
        let cache_ctx = self.cache_ctx(use_tag_cache);
        self.list(move || Ok(build_folder_listing(root, &path, stamps, cache_ctx)))
    }

    pub fn select_folder_for_track(
        &mut self,
        folder: PathBuf,
        track: PathBuf,
        use_tag_cache: bool,
    ) -> Task<Message> {
        let Some(root) = self.root.clone() else {
            return Task::none();
        };
        let stamps = Arc::clone(&self.stamps);
        let cache_ctx = self.cache_ctx(use_tag_cache);
        self.scanning = true;
        self.request += 1;
        let request = self.request;
        worker(
            move || {
                let listing = build_folder_listing(root, &folder, stamps, cache_ctx);
                Ok(ExternalOpen::Track {
                    listing: Arc::new(listing),
                    track,
                })
            },
            move |result| Message::ExternalOpened(request, result),
        )
    }

    pub fn open_playlist(&mut self, path: PathBuf, use_tag_cache: bool) -> Task<Message> {
        let cache_ctx = self.cache_ctx(use_tag_cache);
        self.scanning = true;
        self.request += 1;
        let request = self.request;
        worker(
            move || {
                Ok(ExternalOpen::Playlist(Arc::new(load_playlist_listing(
                    &path,
                    cache_ctx.as_ref(),
                )?)))
            },
            move |result| Message::ExternalOpened(request, result),
        )
    }

    pub fn open_external(&mut self, path: PathBuf, use_tag_cache: bool) -> Task<Message> {
        let cache_ctx = self.cache_ctx(use_tag_cache);
        self.scanning = true;
        self.request += 1;
        let request = self.request;
        worker(
            move || open_external_path_with_cache(path, cache_ctx.as_ref()),
            move |result| Message::ExternalOpened(request, result),
        )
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
        let file_name = name_cow(path);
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

    pub fn current_track_row(&self) -> Option<usize> {
        let path = self.state.track.as_ref()?;
        let library = &self.library;
        // Prefer the playing occurrence in a playlist. Play Next can override the queue cursor.
        let source = self
            .queue
            .current_index()
            .and_then(|i| library.queued_rows.get(i))
            .filter(|&&row| library.tracks[row].path == *path)
            .or_else(|| library.queued_rows.get(self.queue.index_of(path)?))?;
        if library.sort == TrackSort::Default {
            library.rows.binary_search(source).ok()
        } else {
            library.rows.iter().position(|&row| row == *source)
        }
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
        let is_playlist = listing.playlist.is_some();
        if is_playlist {
            self.library.active_playlist = listing.playlist;
            self.library.playlist_stamps = listing.stamps.unwrap_or_default();
            if listing.missing_entries == 1 {
                self.error = Some("Loaded playlist (1 missing entry skipped).".into());
            } else if listing.missing_entries > 1 {
                self.error = Some(format!(
                    "Loaded playlist ({} missing entries skipped).",
                    listing.missing_entries
                ));
            } else {
                self.error = None;
            }
        } else if let Some(root) = listing.root {
            let same_root = self
                .library
                .root
                .as_ref()
                .is_some_and(|existing| Arc::ptr_eq(existing, &root));
            if !same_root {
                self.library.expanded.clear();
                self.library.covers.clear();
                let epoch = self
                    .library
                    .sidecar_epoch
                    .fetch_add(1, Ordering::AcqRel)
                    .wrapping_add(1);
                if let Ok(mut sidecars) = self.library.sidecar_covers.try_lock() {
                    sidecars.sync_epoch(epoch);
                }
                self.library.tags.clear();
                self.library.stamps = listing.stamps.unwrap_or_default();
            }
            for parent in listing.selected.ancestors() {
                self.library.expanded.insert(parent.to_owned());
            }
            self.library.active_playlist = None;
            self.library.playlist_stamps = Arc::default();
            self.state.root_folder = Some(root.path.clone());
            self.state.selected_folder = Some(listing.selected);
            self.library.root = Some(root);
            if !same_root {
                self.library.rebuild_folder_nodes();
            }
            self.library.rebuild_visible_folders();
        } else {
            return Task::none();
        }
        for tag in listing.cached_tags {
            self.library.tags.insert(tag.path.clone(), tag);
        }
        self.library.generation = request;
        self.library
            .active_generation
            .store(request, Ordering::Release);
        self.library.ordered = 0;
        self.library.tracks = listing.tracks;
        self.library.rows = listing.rows;
        self.library.sync_row_count_caption();
        self.library.queued_rows = listing.queued_rows;
        self.library.clear_filter();
        self.library.sort = TrackSort::Default;
        self.library.selected = None;
        self.library.list_revision = self.library.list_revision.wrapping_add(1);
        self.queue = QueueManager::with_current(listing.paths, self.state.track.as_deref());
        self.queue.set_shuffle(self.state.shuffle);
        self.queue.set_repeat(self.state.repeat);
        // Sort fully cached folders first so only the final successor is preloaded.
        let batch = self.load_batch(0);
        self.preload();
        if self.playback == PlaybackState::Stopped && self.queue.current().is_none() {
            self.state.track = None;
            self.state.position = std::time::Duration::ZERO;
            self.engine_duration = None;
            self.preview = None;
        }
        // Fully cached listings skip `Message::Tags`, so apply cached ReplayGain now.
        self.sync_replay_gain();
        prune_cached_tags(
            &mut self.library.tags,
            self.state.track.as_deref(),
            &self.library.tracks,
            MAX_CACHED_TAGS,
        );
        Task::batch([batch, self.load_cover(), crate::reset_scroll()])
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
            let active_generation = Arc::clone(&self.library.active_generation);
            let cache_ctx = self.library.cache_ctx(self.state.tag_cache);
            let active_stamps = if self.library.active_playlist.is_some() {
                &self.library.playlist_stamps
            } else {
                &self.library.stamps
            };
            let stamps = (cache_ctx.is_some() && !active_stamps.is_empty())
                .then(|| Arc::clone(active_stamps));
            return worker(
                move || {
                    Ok(read_metadata_batch_cached(
                        &paths,
                        generation,
                        &active_generation,
                        cache_ctx.as_ref(),
                        stamps.as_deref(),
                    )
                    .into())
                },
                move |result| Message::Tags(generation, offset..end, result),
            );
        }
        if self.tag_cache_dirty && self.state.tag_cache && self.library.tag_cache_dir.is_some() {
            return self.save_tag_cache();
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
            if self.state.tag_cache && self.library.tag_cache_dir.is_some() {
                self.tag_cache_dirty = true;
            }
        }
        let end = batch.end;
        self.order_completed_folders(batch);
        self.load_batch(end)
    }

    fn order_completed_folders(&mut self, batch: Range<usize>) {
        // Never reorder an explicit playlist unless the user activated a column sort.
        if self.library.active_playlist.is_some() {
            if !self.library.filter_query.is_empty() || self.library.sort != TrackSort::Default {
                self.refresh_tracks(batch, false);
            }
            return;
        }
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
        if reordered || !library.filter_query.is_empty() || library.sort != TrackSort::Default {
            self.refresh_tracks(start..end, reordered);
        }
    }

    fn refresh_tracks(&mut self, range: Range<usize>, reordered: bool) {
        let library = &mut self.library;
        let full_rebuild = library.sort != TrackSort::Default
            || (range.start == 0 && range.end == library.tracks.len());
        if full_rebuild {
            let mut matches: Vec<usize> = (0..library.tracks.len())
                .filter(|&i| library.matches(&library.tracks[i], &library.filter_query))
                .collect();
            if let TrackSort::By { column, direction } = library.sort {
                sort_rows(
                    &library.tracks,
                    &library.tags,
                    column,
                    direction,
                    &mut matches,
                );
            }
            if !reordered && library.rows == matches {
                return;
            }
            let (playable_rows, paths) = queue_entries(&library.tracks, &matches);
            let changed = self.queue.replace_range(
                0..library.queued_rows.len(),
                paths,
                self.state.track.as_deref(),
            );
            library.rows = matches;
            library.sync_row_count_caption();
            library.queued_rows = playable_rows;
            library.list_revision = library.list_revision.wrapping_add(1);
            if changed {
                self.preload();
            }
            return;
        }
        let affected = |rows: &[usize]| {
            rows.partition_point(|&i| i < range.start)..rows.partition_point(|&i| i < range.end)
        };
        let visible = affected(&library.rows);
        let queued = affected(&library.queued_rows);
        let matches: Vec<_> = range
            .filter(|&i| library.matches(&library.tracks[i], &library.filter_query))
            .collect();
        if !reordered && library.rows[visible.clone()] == matches {
            return;
        }
        let (playable_rows, paths) = queue_entries(&library.tracks, &matches);
        let changed = self
            .queue
            .replace_range(queued.clone(), paths, self.state.track.as_deref());
        library.rows.splice(visible, matches);
        library.sync_row_count_caption();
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
        let sidecar_covers = Arc::clone(&self.library.sidecar_covers);
        let sidecar_epoch = Arc::clone(&self.library.sidecar_epoch);
        let expected_epoch = sidecar_epoch.load(Ordering::Acquire);
        #[cfg(test)]
        let cover_decodes = Arc::clone(&self.library.cover_decodes);
        let source = path.clone();
        worker(
            move || {
                let mut reused: Option<Option<CachedCover>> = None;
                let track = {
                    let mut cache = cache.lock().map_err(|_| UiError::Metadata)?;
                    cache.resolve_track(&source, |sidecar_path, stamp| {
                        if let Ok(mut sidecars) = sidecar_covers.lock() {
                            let current_epoch = sidecar_epoch.load(Ordering::Acquire);
                            sidecars.sync_epoch(current_epoch);
                            if current_epoch == expected_epoch
                                && let Some((cached_stamp, cached)) = sidecars.lru.get(sidecar_path)
                                && *cached_stamp == stamp
                            {
                                reused = Some(cached.clone());
                                return true;
                            }
                        }
                        false
                    })?
                };
                if let Some(cached) = reused {
                    return Ok((track.metadata, cached));
                }
                let decoded = track.cover_art.as_deref().and_then(|bytes| {
                    #[cfg(test)]
                    cover_decodes.fetch_add(1, Ordering::Relaxed);
                    decode_cover(bytes)
                });
                if let Some(CoverKey::Sidecar { path, stamp }) = track.cover_key
                    && let Ok(mut sidecars) = sidecar_covers.lock()
                {
                    let current_epoch = sidecar_epoch.load(Ordering::Acquire);
                    sidecars.sync_epoch(current_epoch);
                    if current_epoch == expected_epoch {
                        sidecars.lru.put(path, (stamp, decoded.clone()));
                    }
                }
                Ok((track.metadata, decoded))
            },
            move |result| Message::Cover(path, result),
        )
    }
}

fn cmp_opt<T>(
    a: Option<T>,
    b: Option<T>,
    direction: SortDirection,
    cmp: impl FnOnce(T, T) -> std::cmp::Ordering,
) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Some(x), Some(y)) => match direction {
            SortDirection::Ascending => cmp(x, y),
            SortDirection::Descending => cmp(y, x),
        },
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

pub(crate) fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

pub(crate) fn display_title<'a>(path: &'a Path, tag: Option<&'a TrackMetadata>) -> Cow<'a, str> {
    non_empty(tag.and_then(|t| t.title.as_deref())).map_or_else(|| name_cow(path), Cow::Borrowed)
}

enum SortKey<'a> {
    TrackNumber(Option<u32>),
    Title,
    Artist(Option<&'a str>),
    Format(Option<Cow<'static, str>>),
    Duration(Option<std::time::Duration>),
}

struct SortRow<'a> {
    idx: usize,
    title: Cow<'a, str>,
    folder: &'a str,
    key: SortKey<'a>,
}

fn sort_rows(
    tracks: &[ListedTrack],
    tags: &HashMap<PathBuf, TrackMetadata>,
    column: SortColumn,
    direction: SortDirection,
    rows: &mut Vec<usize>,
) {
    if rows.len() <= 1 {
        return;
    }
    let mut entries: Vec<SortRow<'_>> = rows
        .iter()
        .map(|&idx| {
            let track = &tracks[idx];
            let tag = tags.get(&track.path);
            let title = display_title(&track.path, tag);
            let key = match column {
                SortColumn::TrackNumber => {
                    SortKey::TrackNumber(tag.and_then(|t| t.track_number).or_else(|| {
                        track
                            .path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .and_then(leading_track_number)
                    }))
                }
                SortColumn::Title => SortKey::Title,
                SortColumn::Artist => {
                    SortKey::Artist(non_empty(tag.and_then(|t| t.artist.as_deref())))
                }
                SortColumn::Format => {
                    let label = format_label(&track.path);
                    SortKey::Format((!label.is_empty()).then_some(label))
                }
                SortColumn::Duration => SortKey::Duration(tag.and_then(|t| t.duration)),
            };
            SortRow {
                idx,
                title,
                folder: track.relative_folder.as_ref(),
                key,
            }
        })
        .collect();
    entries.sort_by(|a, b| {
        let primary = match (&a.key, &b.key) {
            (&SortKey::TrackNumber(x), &SortKey::TrackNumber(y)) => {
                cmp_opt(x, y, direction, |x, y| x.cmp(&y))
            }
            (SortKey::Title, SortKey::Title) => {
                let ord = compare_natural_ci(&a.title, &b.title);
                match direction {
                    SortDirection::Ascending => ord,
                    SortDirection::Descending => ord.reverse(),
                }
            }
            (&SortKey::Artist(x), &SortKey::Artist(y)) => {
                cmp_opt(x, y, direction, compare_natural_ci)
            }
            (SortKey::Format(x), SortKey::Format(y)) => {
                cmp_opt(x.as_deref(), y.as_deref(), direction, compare_natural_ci)
            }
            (&SortKey::Duration(x), &SortKey::Duration(y)) => {
                cmp_opt(x, y, direction, |x, y| x.cmp(&y))
            }
            _ => std::cmp::Ordering::Equal,
        };
        primary
            .then_with(|| {
                if column == SortColumn::Title {
                    a.title.cmp(&b.title)
                } else {
                    compare_natural_ci(&a.title, &b.title).then_with(|| a.title.cmp(&b.title))
                }
            })
            .then_with(|| compare_natural_ci(a.folder, b.folder))
            .then_with(|| a.idx.cmp(&b.idx))
    });
    rows.clear();
    rows.extend(entries.into_iter().map(|row| row.idx));
}

#[cfg(test)]
pub(crate) fn open_external_path(path: PathBuf) -> Result<ExternalOpen, UiError> {
    open_external_path_with_cache(path, None)
}

pub(crate) fn open_external_path_with_cache(
    path: PathBuf,
    cache_ctx: Option<&(Arc<Mutex<Option<TagCache>>>, PathBuf)>,
) -> Result<ExternalOpen, UiError> {
    let meta = std::fs::metadata(&path).map_err(|source| {
        UiError::Core(player_core::CoreError::Io {
            path: path.clone(),
            source,
        })
    })?;
    if meta.is_dir() {
        let listing = if let Some(ctx) = cache_ctx {
            let (tree, stamps) = FolderScanner::scan_with_stamps(&path)?;
            Listing::from_scan(Arc::new(tree), None, Arc::new(stamps), Some(ctx))
        } else {
            let tree = Arc::new(FolderScanner::scan(&path)?);
            Listing::new(tree, None)
        };
        return Ok(ExternalOpen::Folder(Arc::new(listing)));
    }
    if meta.is_file() {
        if is_playlist_path(&path) {
            return Ok(ExternalOpen::Playlist(Arc::new(load_playlist_listing(
                &path, cache_ctx,
            )?)));
        }
        if !is_browsable_path(&path) {
            return Err(UiError::Core(player_core::CoreError::UnsupportedFormat(
                path,
            )));
        }
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let listing = if let Some(ctx) = cache_ctx {
            let (tree, stamps) = FolderScanner::scan_with_stamps(parent)?;
            Listing::from_scan(Arc::new(tree), None, Arc::new(stamps), Some(ctx))
        } else {
            let tree = Arc::new(FolderScanner::scan(parent)?);
            Listing::new(tree, None)
        };
        return Ok(ExternalOpen::Track {
            listing: Arc::new(listing),
            track: path,
        });
    }
    Err(UiError::Core(player_core::CoreError::UnsupportedFormat(
        path,
    )))
}

#[cfg(test)]
pub(crate) fn read_metadata_batch(
    paths: &[PathBuf],
    generation: u64,
    active_generation: &AtomicU64,
) -> Vec<TrackMetadata> {
    read_metadata_batch_cached(paths, generation, active_generation, None, None)
}

pub(crate) fn read_metadata_batch_cached(
    paths: &[PathBuf],
    generation: u64,
    active_generation: &AtomicU64,
    cache_ctx: Option<&(Arc<Mutex<Option<TagCache>>>, PathBuf)>,
    stamps: Option<&HashMap<PathBuf, FileStamp>>,
) -> Vec<TrackMetadata> {
    if paths.is_empty() || active_generation.load(Ordering::Acquire) != generation {
        return Vec::new();
    }
    let workers = std::thread::available_parallelism()
        .map(NonZeroUsize::get)
        .unwrap_or(2)
        .clamp(2, 4)
        .min(paths.len());
    let results = if workers <= 1 {
        let mut results = Vec::with_capacity(paths.len());
        for path in paths {
            if active_generation.load(Ordering::Acquire) != generation {
                break;
            }
            if let Ok(tag) = TrackMetadata::read(path) {
                results.push(tag);
            }
        }
        results
    } else {
        let cursor = AtomicUsize::new(0);
        let read_slice = || {
            let mut local = Vec::new();
            loop {
                if active_generation.load(Ordering::Acquire) != generation {
                    break;
                }
                let idx = cursor.fetch_add(1, Ordering::Relaxed);
                let Some(path) = paths.get(idx) else {
                    break;
                };
                // Unreadable tags leave a usable filename row.
                if let Ok(tag) = TrackMetadata::read(path) {
                    local.push(tag);
                }
            }
            local
        };

        let mut results = Vec::with_capacity(paths.len());
        std::thread::scope(|scope| {
            let handles: Vec<_> = (1..workers).map(|_| scope.spawn(read_slice)).collect();
            results.extend(read_slice());
            for handle in handles {
                if let Ok(local) = handle.join() {
                    results.extend(local);
                }
            }
        });
        results
    };
    if let Some((slot, dir)) = cache_ctx
        && !results.is_empty()
        && let Ok(mut guard) = slot.lock()
    {
        let cache = guard.get_or_insert_with(|| TagCache::load_from(dir));
        for tag in &results {
            if let Some(stamp) = stamps
                .and_then(|map| map.get(&tag.path).copied())
                .or_else(|| FileStamp::from_path(&tag.path))
            {
                cache.insert(stamp, tag.clone());
            }
        }
    }
    results
}
