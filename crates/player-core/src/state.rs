use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use directories::ProjectDirs;
use tempfile::NamedTempFile;

use crate::{CoreError, PersistedState};

const APP_NAME: &str = "Clef";
const LEGACY_APP_NAME: &str = "Local Music Player";

fn app_data_directory(name: &str) -> Result<PathBuf, CoreError> {
    ProjectDirs::from("", "", name)
        .map(|dirs| dirs.data_dir().to_owned())
        .ok_or(CoreError::NoDataDirectory)
}

pub(crate) fn clef_data_dir() -> Result<PathBuf, CoreError> {
    app_data_directory(APP_NAME)
}

/// Returns the Clef application data directory.
///
/// # Errors
/// Returns [`CoreError::NoDataDirectory`] if the platform data directory cannot be located.
pub fn app_data_dir() -> Result<PathBuf, CoreError> {
    clef_data_dir()
}

impl PersistedState {
    /// Loads the last selection and settings, falling back to the legacy app
    /// directory if the new state file does not exist yet.
    ///
    /// # Errors
    /// Returns an error if the data directory is unknown or the file is unreadable or invalid.
    pub fn load() -> Result<Self, CoreError> {
        let primary = app_data_directory(APP_NAME)?;
        let legacy = app_data_directory(LEGACY_APP_NAME).ok();
        Self::load_with_fallback(&primary, legacy.as_deref())
    }

    /// Atomically replaces state.json in the application data directory.
    ///
    /// # Errors
    /// Reports invalid settings, unavailable storage or a failed atomic replacement.
    pub fn save(&self) -> Result<(), CoreError> {
        self.save_to(&app_data_directory(APP_NAME)?)
    }

    fn validate(&self) -> Result<(), CoreError> {
        if !(0.0..=1.0).contains(&self.volume) {
            return Err(CoreError::InvalidVolume(self.volume));
        }
        self.eq.validate()?;
        Ok(())
    }

    fn load_optional(directory: &Path) -> Result<Option<Self>, CoreError> {
        let path = directory.join("state.json");
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(CoreError::io(&path, e)),
        };
        let state: Self = serde_json::from_slice(&bytes)
            .map_err(|source| CoreError::StateJson { path, source })?;
        state.validate()?;
        Ok(Some(state))
    }

    fn load_with_fallback(primary: &Path, legacy: Option<&Path>) -> Result<Self, CoreError> {
        if let Some(state) = Self::load_optional(primary)? {
            return Ok(state);
        }
        if let Some(legacy) = legacy
            && let Some(state) = Self::load_optional(legacy)?
        {
            return Ok(state);
        }
        Ok(Self::default())
    }

    #[cfg(test)]
    fn load_from(directory: &Path) -> Result<Self, CoreError> {
        Ok(Self::load_optional(directory)?.unwrap_or_default())
    }

    fn save_to(&self, directory: &Path) -> Result<(), CoreError> {
        self.validate()?;
        let path = directory.join("state.json");
        let bytes = serde_json::to_vec_pretty(self).map_err(|source| CoreError::StateJson {
            path: path.clone(),
            source,
        })?;
        fs::create_dir_all(directory).map_err(|e| CoreError::io(directory, e))?;
        // Keep the temporary file on the same filesystem for atomic rename.
        let mut temp = NamedTempFile::new_in(directory).map_err(|e| CoreError::io(directory, e))?;
        temp.write_all(&bytes)
            .and_then(|()| temp.as_file().sync_all())
            .map_err(|e| CoreError::io(temp.path(), e))?;
        temp.persist(&path)
            .map_err(|e| CoreError::io(&path, e.error))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
