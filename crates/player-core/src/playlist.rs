use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf, Prefix},
};

use tempfile::NamedTempFile;

use crate::{CoreError, FileStamp};

/// Controls whether saved playlist entries are written relative to the playlist
/// file or as normalized absolute paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistPathMode {
    Relative,
    Absolute,
}

/// A parsed plain-text `.m3u` or `.m3u8` playlist resolved against disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub path: PathBuf,
    pub entries: Vec<PathBuf>,
    pub missing: Vec<PathBuf>,
}

/// Returns whether the path has an `.m3u` or `.m3u8` extension.
#[must_use]
pub fn is_playlist_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("m3u") || ext.eq_ignore_ascii_case("m3u8"))
}

impl Playlist {
    /// Loads a UTF-8 `.m3u` or `.m3u8` playlist and separates existing files
    /// from missing or non-file entries.
    ///
    /// # Errors
    /// Returns an I/O error if the playlist file cannot be read as UTF-8 text.
    pub fn load(path: &Path) -> Result<Self, CoreError> {
        Self::load_inner(path, None)
    }

    /// Loads a UTF-8 `.m3u` or `.m3u8` playlist and collects modification time
    /// and file size stamps for every existing file entry.
    ///
    /// # Errors
    /// Returns an I/O error if the playlist file cannot be read as UTF-8 text.
    pub fn load_with_stamps(path: &Path) -> Result<(Self, HashMap<PathBuf, FileStamp>), CoreError> {
        let mut stamps = HashMap::new();
        let playlist = Self::load_inner(path, Some(&mut stamps))?;
        Ok((playlist, stamps))
    }

    fn load_inner(
        path: &Path,
        mut stamps: Option<&mut HashMap<PathBuf, FileStamp>>,
    ) -> Result<Self, CoreError> {
        let content = fs::read_to_string(path).map_err(|source| CoreError::io(path, source))?;
        let base = path.parent().unwrap_or_else(|| Path::new(""));
        let stripped = content.strip_prefix('\u{feff}').unwrap_or(&content);
        let mut entries = Vec::new();
        let mut missing = Vec::new();

        for raw_line in stripped.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let entry_path = Path::new(line);
            let resolved = if entry_path.is_absolute() {
                normalize_path(entry_path)
            } else {
                normalize_path(&base.join(entry_path))
            };
            match fs::metadata(&resolved) {
                Ok(meta) if meta.is_file() => {
                    if let Some(map) = stamps.as_deref_mut()
                        && let Some(stamp) = FileStamp::from_metadata(&meta)
                    {
                        if let Some(slot) = map.get_mut(&resolved) {
                            *slot = stamp;
                        } else {
                            map.insert(resolved.clone(), stamp);
                        }
                    }
                    entries.push(resolved);
                }
                _ => missing.push(resolved),
            }
        }

        Ok(Self {
            path: path.to_owned(),
            entries,
            missing,
        })
    }

    /// Saves entries as a UTF-8 `#EXTM3U` playlist, replacing the target file
    /// atomically.
    ///
    /// # Errors
    /// Returns an error if an entry contains a newline or the destination cannot
    /// be created or replaced.
    pub fn save(path: &Path, entries: &[PathBuf], mode: PlaylistPathMode) -> Result<(), CoreError> {
        let dir = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut content = String::from("#EXTM3U\n");
        for entry in entries {
            let entry_text = entry.to_string_lossy();
            if entry_text.contains('\n') || entry_text.contains('\r') {
                return Err(CoreError::io(
                    entry,
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "playlist entry path contains newline",
                    ),
                ));
            }
            let line = match mode {
                PlaylistPathMode::Relative => relative_path(dir, entry)
                    .unwrap_or_else(|| normalize_path(entry).to_string_lossy().into_owned()),
                PlaylistPathMode::Absolute => normalize_path(entry).to_string_lossy().into_owned(),
            };
            content.push_str(&line);
            content.push('\n');
        }

        fs::create_dir_all(dir).map_err(|source| CoreError::io(dir, source))?;
        let mut temp = NamedTempFile::new_in(dir).map_err(|source| CoreError::io(dir, source))?;
        temp.write_all(content.as_bytes())
            .and_then(|()| temp.as_file().sync_all())
            .map_err(|source| CoreError::io(temp.path(), source))?;
        temp.persist(path)
            .map_err(|error| CoreError::io(path, error.error))?;
        Ok(())
    }
}

fn normalized_components(path: &Path) -> Vec<Component<'_>> {
    let mut out = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match out.last() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                Some(Component::ParentDir) | None => out.push(component),
                Some(Component::CurDir) => {}
            },
            other => out.push(other),
        }
    }
    out
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in normalized_components(path) {
        out.push(component.as_os_str());
    }
    out
}

fn prefixes_match(a: Prefix<'_>, b: Prefix<'_>) -> bool {
    match (a, b) {
        (Prefix::Disk(da), Prefix::Disk(db))
        | (Prefix::VerbatimDisk(da), Prefix::VerbatimDisk(db)) => da.eq_ignore_ascii_case(&db),
        _ => a == b,
    }
}

fn relative_path(base_dir: &Path, target: &Path) -> Option<String> {
    let base_parts = normalized_components(base_dir);
    let target_parts = normalized_components(target);

    let mut i = 0;
    while i < base_parts.len() && i < target_parts.len() {
        let same = match (base_parts[i], target_parts[i]) {
            (Component::Prefix(a), Component::Prefix(b)) => prefixes_match(a.kind(), b.kind()),
            (a, b) => a == b,
        };
        if !same {
            break;
        }
        i += 1;
    }

    // Cannot form a relative path across differing prefixes or root types.
    if i == 0 {
        let base_has_root = matches!(
            base_parts.first(),
            Some(Component::Prefix(_) | Component::RootDir)
        );
        let target_has_root = matches!(
            target_parts.first(),
            Some(Component::Prefix(_) | Component::RootDir)
        );
        if base_has_root || target_has_root {
            return None;
        }
    } else if matches!(
        base_parts.get(i),
        Some(Component::Prefix(_) | Component::RootDir)
    ) || matches!(
        target_parts.get(i),
        Some(Component::Prefix(_) | Component::RootDir)
    ) {
        return None;
    }

    let mut segments = Vec::new();
    for part in &base_parts[i..] {
        match part {
            Component::Normal(_) => segments.push("..".to_owned()),
            Component::ParentDir => return None,
            _ => {}
        }
    }
    for part in &target_parts[i..] {
        match part {
            Component::Normal(name) => segments.push(name.to_string_lossy().into_owned()),
            Component::ParentDir => segments.push("..".to_owned()),
            _ => {}
        }
    }
    if segments.is_empty() {
        return None;
    }
    let joined = segments.join("/");
    if joined.starts_with('#') {
        Some(format!("./{joined}"))
    } else {
        Some(joined)
    }
}

#[cfg(test)]
mod tests;
