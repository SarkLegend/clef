use std::{
    collections::HashMap,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{CoreError, FileStamp};

/// One directory with its immediate subfolders and track paths in natural order.
#[derive(Debug, Default)]
pub struct Folder {
    pub path: PathBuf,
    pub children: Vec<Folder>,
    pub tracks: Vec<PathBuf>,
    /// Includes all descendants so the sidebar never has to count them on redraw.
    pub track_count: usize,
}

/// One row in a recursive selection. Tracks in the same folder share a label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedTrack {
    pub path: PathBuf,
    /// Slash-separated path from the selection, empty for its own tracks.
    pub relative_folder: Arc<str>,
}

impl Folder {
    #[must_use]
    pub fn find(&self, path: &Path) -> Option<&Self> {
        let mut folder = self;
        while folder.path != path {
            folder = folder.children.iter().find(|f| path.starts_with(&f.path))?;
        }
        Some(folder)
    }

    /// List this subtree in natural path order without touching the filesystem.
    #[must_use]
    pub fn recursive_tracks(&self) -> Vec<ListedTrack> {
        let mut tracks = Vec::with_capacity(self.track_count);
        self.collect_tracks(&self.path, &mut tracks);
        tracks
    }

    fn collect_tracks(&self, base: &Path, tracks: &mut Vec<ListedTrack>) {
        // The scanner already sorted each directory. Visit direct files before
        // child directories to keep every album together without a global sort.
        if !self.tracks.is_empty() {
            let relative = self.path.strip_prefix(base).unwrap_or(&self.path);
            let label: Arc<str> = relative
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
                .into();
            tracks.extend(self.tracks.iter().map(|path| ListedTrack {
                path: path.clone(),
                relative_folder: label.clone(),
            }));
        }
        for child in &self.children {
            child.collect_tracks(base, tracks);
        }
    }
}

impl ListedTrack {
    /// Refine a naturally sorted folder once its tags are available. Equal or
    /// missing numbers retain filename order. Returns whether the order changed.
    pub fn sort_by_track_number(
        folder: &mut [Self],
        number: impl Fn(&Path) -> Option<u32>,
    ) -> bool {
        let key = |track: &Self| {
            number(&track.path).unwrap_or_else(|| {
                track
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map_or(u32::MAX, leading_number)
            })
        };
        if folder.is_sorted_by_key(key) {
            return false;
        }
        folder.sort_by_key(key);
        true
    }
}

// Compare padded and unpadded filenames by the same numeric prefix.
/// Extracts a leading ASCII decimal track number prefix, if present.
#[must_use]
pub fn leading_track_number(name: &str) -> Option<u32> {
    let name = name.trim_start();
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    name[..digits].parse().ok()
}

fn leading_number(name: &str) -> u32 {
    leading_track_number(name).unwrap_or(u32::MAX)
}

/// Compares two strings naturally and case-insensitively.
#[must_use]
pub fn compare_natural_ci(a: &str, b: &str) -> std::cmp::Ordering {
    natord::compare_ignore_case(a, b)
}

struct SortEntry {
    path: PathBuf,
    file_name: OsString,
    leading: u32,
    lower: String,
}

impl SortEntry {
    fn new(path: PathBuf, file_name: OsString) -> Self {
        let lossy = file_name.to_string_lossy();
        let leading = leading_number(&lossy);
        let lower = if lossy.is_ascii() {
            lossy.to_ascii_lowercase()
        } else {
            lossy.to_lowercase()
        };
        Self {
            path,
            file_name,
            leading,
            lower,
        }
    }

    fn cmp_key(&self, other: &Self) -> std::cmp::Ordering {
        self.leading
            .cmp(&other.leading)
            .then_with(|| natord::compare(&self.lower, &other.lower))
            .then_with(|| self.file_name.cmp(&other.file_name))
    }
}

pub struct FolderScanner;

impl FolderScanner {
    /// Scans by extension alone. Links inside the tree are skipped.
    ///
    /// # Errors
    /// Returns the failing path if the root is not a directory or traversal fails.
    pub fn scan(root: &Path) -> Result<Folder, CoreError> {
        Self::scan_dir(root, None)
    }

    /// Scans by extension alone and collects modification time and file size
    /// stamps for every supported file discovered.
    ///
    /// # Errors
    /// Returns the failing path if the root is not a directory or traversal fails.
    pub fn scan_with_stamps(
        root: &Path,
    ) -> Result<(Folder, HashMap<PathBuf, FileStamp>), CoreError> {
        let mut stamps = HashMap::new();
        let folder = Self::scan_dir(root, Some(&mut stamps))?;
        Ok((folder, stamps))
    }

    fn scan_dir(
        root: &Path,
        mut stamps: Option<&mut HashMap<PathBuf, FileStamp>>,
    ) -> Result<Folder, CoreError> {
        let mut folder = Folder {
            path: root.to_owned(),
            ..Folder::default()
        };
        let entries = fs::read_dir(root).map_err(|source| CoreError::io(root, source))?;
        let mut dirs = Vec::new();
        let mut files = Vec::new();

        for entry in entries {
            let entry = entry.map_err(|source| CoreError::io(root, source))?;
            let path = entry.path();
            let file_type = entry
                .file_type()
                .map_err(|source| CoreError::io(&path, source))?;
            if file_type.is_dir() {
                dirs.push(SortEntry::new(path, entry.file_name()));
            } else if file_type.is_file() && crate::is_browsable_path(&path) {
                if let Some(map) = stamps.as_deref_mut()
                    && let Some(stamp) = entry
                        .metadata()
                        .ok()
                        .and_then(|m| FileStamp::from_metadata(&m))
                {
                    map.insert(path.clone(), stamp);
                }
                files.push(SortEntry::new(path, entry.file_name()));
            }
        }

        dirs.sort_by(SortEntry::cmp_key);
        files.sort_by(SortEntry::cmp_key);

        folder.tracks = files.into_iter().map(|entry| entry.path).collect();
        folder.track_count = folder.tracks.len();
        folder.children.reserve(dirs.len());
        for dir in dirs {
            let child = Self::scan_dir(&dir.path, stamps.as_deref_mut())?;
            folder.track_count += child.track_count;
            folder.children.push(child);
        }
        Ok(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn lists_only_supported_files_in_natural_order_without_reading_tags() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        for name in [
            "010 Song.mp3",
            "2 Song.mp3",
            "track10.FLAC",
            "Track2.mp3",
            "Track1.wav",
            "track4.OGG",
            "track5.m4a",
            "track6.opus",
            "track3.aac",
            "cover.png",
            "track7.mp3.txt",
            "notes",
        ] {
            fs::write(root.join(name), []).unwrap();
        }
        let folder = FolderScanner::scan(root).unwrap();
        assert_eq!(folder.path, root);
        assert_eq!(
            folder.tracks,
            [
                "2 Song.mp3",
                "010 Song.mp3",
                "Track1.wav",
                "Track2.mp3",
                "track4.OGG",
                "track5.m4a",
                "track6.opus",
                "track10.FLAC",
            ]
            .map(|name| root.join(name))
        );
    }

    #[test]
    fn keeps_empty_and_nested_folders_with_their_own_tracks() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("Disc 10")).unwrap();
        let nested = root.join("Disc 2").join("Live.wav");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("song.wav"), []).unwrap();
        fs::write(root.join("Disc 2").join("demo.mp3"), []).unwrap();

        let folder = FolderScanner::scan(root).unwrap();
        assert_eq!(folder.tracks, [] as [PathBuf; 0]);
        assert_eq!(folder.children.len(), 2);
        let disc = &folder.children[0];
        assert_eq!(disc.path, root.join("Disc 2"));
        assert_eq!(disc.tracks, [root.join("Disc 2").join("demo.mp3")]);
        assert_eq!(disc.children[0].path, nested);
        assert_eq!(disc.children[0].tracks, [nested.join("song.wav")]);
        assert_eq!(folder.children[1].path, root.join("Disc 10"));
    }

    #[test]
    fn recursive_selections_group_albums_and_rebase_labels_without_rescanning() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let files = [
            "intro.wav",
            "Artist 2/demo.mp3",
            "Artist 2/Album 2/Track 2.FLAC",
            "Artist 2/Album 2/track 10.mp3",
            "Artist 2/Album 10/01.opus",
            "Artist 10/01.m4a",
        ];
        for file in files.iter().rev() {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, []).unwrap();
        }
        fs::create_dir_all(root.join("Artist 2/Empty/Deeper")).unwrap();
        fs::write(root.join("Artist 2/Empty/image.png"), []).unwrap();
        let tree = FolderScanner::scan(root).unwrap();
        fs::remove_file(root.join(files[0])).unwrap();
        let tracks = tree.recursive_tracks();
        assert_eq!(tree.track_count, files.len());
        assert!(
            tracks
                .iter()
                .map(|t| &t.path)
                .eq(files.map(|name| root.join(name)).iter())
        );
        assert_eq!(tracks[0].relative_folder.as_ref(), "");
        assert_eq!(tracks[2].relative_folder.as_ref(), "Artist 2/Album 2");
        assert!(Arc::ptr_eq(
            &tracks[2].relative_folder,
            &tracks[3].relative_folder
        ));

        let artist = tree.find(&root.join("Artist 2")).unwrap();
        assert_eq!(artist.track_count, 4);
        let subset = artist.recursive_tracks();
        assert_eq!(subset[0].relative_folder.as_ref(), "");
        assert_eq!(subset[1].relative_folder.as_ref(), "Album 2");
        assert_eq!(subset[3].path, root.join(files[4]));
        let empty = artist.find(&root.join("Artist 2/Empty")).unwrap();
        assert_eq!(empty.recursive_tracks(), [] as [ListedTrack; 0]);
        assert_eq!(empty.track_count, 0);
        assert!(artist.find(&root.join("Artist 10")).is_none());
    }

    #[test]
    fn tag_numbers_override_filename_numbers_with_natural_ties_and_fallbacks() {
        let dir = tempdir().unwrap();
        let names = [
            "Z.mp3",
            "02 Intro.mp3",
            "10.mp3",
            "Take 2.mp3",
            "Take 10.mp3",
        ];
        for name in names {
            fs::write(dir.path().join(name), []).unwrap();
        }
        let mut tracks = FolderScanner::scan(dir.path()).unwrap().recursive_tracks();
        let number = |path: &Path| match path.file_name()?.to_str()? {
            "Z.mp3" => Some(1),
            "02 Intro.mp3" => Some(4),
            "Take 2.mp3" | "Take 10.mp3" => Some(12),
            _ => None,
        };
        assert!(ListedTrack::sort_by_track_number(&mut tracks, number));
        assert!(!ListedTrack::sort_by_track_number(&mut tracks, number));
        assert!(
            tracks
                .iter()
                .map(|t| &t.path)
                .eq(names.map(|name| dir.path().join(name)).iter())
        );
    }

    #[test]
    fn reports_the_path_of_a_missing_root_or_file() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("song.wav"), []).unwrap();
        for name in ["missing", "song.wav"] {
            let root = dir.path().join(name);
            assert!(
                matches!(FolderScanner::scan(&root), Err(CoreError::Io {path, ..}) if path == root)
            );
        }
    }

    #[test]
    fn bench_folder_scanner_scan() {
        use std::time::Instant;

        #[cfg(debug_assertions)]
        const ITERS: u32 = 1;
        #[cfg(not(debug_assertions))]
        const ITERS: u32 = 5;

        let dir = tempdir().unwrap();
        let root = dir.path();
        for album in 0..50 {
            let album_dir = root.join(format!("Album {album:02}"));
            fs::create_dir(&album_dir).unwrap();
            for track in 1..=40 {
                let name = if track % 2 == 0 {
                    format!("{track:02} Track.mp3")
                } else {
                    format!("{track:02} Track.FLAC")
                };
                fs::write(album_dir.join(name), []).unwrap();
            }
            fs::write(album_dir.join("cover.png"), []).unwrap();
        }
        let warm = FolderScanner::scan(root).unwrap();
        assert_eq!(warm.track_count, 2_000);

        let start = Instant::now();
        for _ in 0..ITERS {
            let scanned = FolderScanner::scan(root).unwrap();
            assert_eq!(scanned.track_count, 2_000);
            std::hint::black_box(scanned);
        }
        let elapsed = start.elapsed();
        eprintln!(
            "FolderScanner::scan bench ({ITERS} iters, 50 albums, 2000 tracks): {:.2} ms/scan",
            elapsed.as_secs_f64() * 1000.0 / f64::from(ITERS)
        );
    }
}
