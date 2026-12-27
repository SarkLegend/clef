use std::{borrow::Cow, path::Path};

/// File extensions supported for gapless local playback.
pub const PLAYABLE_EXTENSIONS: [&str; 5] = ["flac", "mp3", "wav", "ogg", "m4a"];

/// File extensions listed when scanning folders and loading playlists.
pub const BROWSABLE_EXTENSIONS: [&str; 6] = ["flac", "mp3", "wav", "ogg", "m4a", "opus"];

/// Known local audio file formats recognized by extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    Flac,
    Mp3,
    Wav,
    Ogg,
    M4a,
    Opus,
}

impl AudioFormat {
    /// Recognizes an audio format from a path's ASCII case-insensitive extension.
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?;
        if ext.eq_ignore_ascii_case("flac") {
            Some(Self::Flac)
        } else if ext.eq_ignore_ascii_case("mp3") {
            Some(Self::Mp3)
        } else if ext.eq_ignore_ascii_case("wav") {
            Some(Self::Wav)
        } else if ext.eq_ignore_ascii_case("ogg") {
            Some(Self::Ogg)
        } else if ext.eq_ignore_ascii_case("m4a") {
            Some(Self::M4a)
        } else if ext.eq_ignore_ascii_case("opus") {
            Some(Self::Opus)
        } else {
            None
        }
    }

    /// Lowercase canonical file extension without a leading dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
            Self::Ogg => "ogg",
            Self::M4a => "m4a",
            Self::Opus => "opus",
        }
    }

    /// Uppercase display label for UI badges and summaries.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Flac => "FLAC",
            Self::Mp3 => "MP3",
            Self::Wav => "WAV",
            Self::Ogg => "OGG",
            Self::M4a => "M4A",
            Self::Opus => "OPUS",
        }
    }

    /// Returns whether this format is supported by the playback engine.
    #[must_use]
    pub const fn is_playable(self) -> bool {
        !matches!(self, Self::Opus)
    }
}

/// Returns whether the path uses a browsable audio extension.
#[must_use]
pub fn is_browsable_path(path: &Path) -> bool {
    AudioFormat::from_path(path).is_some()
}

/// Returns whether the path uses a playable audio extension.
#[must_use]
pub fn is_playable_path(path: &Path) -> bool {
    AudioFormat::from_path(path).is_some_and(AudioFormat::is_playable)
}

/// Returns whether the path has an `.opus` extension.
#[must_use]
pub fn is_opus_path(path: &Path) -> bool {
    AudioFormat::from_path(path) == Some(AudioFormat::Opus)
}

/// Returns a static uppercase label for known formats, an empty borrowed string
/// when no extension is present, or an owned uppercase label otherwise.
#[must_use]
pub fn format_label(path: &Path) -> Cow<'static, str> {
    if let Some(format) = AudioFormat::from_path(path) {
        return Cow::Borrowed(format.label());
    }
    let Some(ext) = path.extension() else {
        return Cow::Borrowed("");
    };
    Cow::Owned(ext.to_string_lossy().to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_lists_match_audio_format_classification() {
        for ext in BROWSABLE_EXTENSIONS {
            let path = Path::new("track").with_extension(ext);
            let format = AudioFormat::from_path(&path).expect("known browsable extension");
            assert_eq!(format.extension(), ext);
            assert!(is_browsable_path(&path));
            assert_eq!(is_playable_path(&path), PLAYABLE_EXTENSIONS.contains(&ext));
            assert_eq!(is_opus_path(&path), ext == "opus");
        }
        assert_eq!(BROWSABLE_EXTENSIONS.len(), PLAYABLE_EXTENSIONS.len() + 1);
    }

    #[test]
    fn classifies_case_insensitively_and_keeps_opus_browsable_only() {
        for path in [
            "a/song.flac",
            "a/song.FLAC",
            "a/song.Mp3",
            "a/song.wav",
            "a/song.OGG",
            "a/song.m4a",
        ] {
            let p = Path::new(path);
            assert!(is_browsable_path(p), "{path}");
            assert!(is_playable_path(p), "{path}");
            assert!(!is_opus_path(p), "{path}");
        }

        for opus in ["a/song.opus", "a/song.OPUS"] {
            let p = Path::new(opus);
            assert!(is_browsable_path(p), "{opus}");
            assert!(!is_playable_path(p), "{opus}");
            assert!(is_opus_path(p), "{opus}");
        }

        for other in ["a/song.aac", "a/cover.png", "a/notes", "a/song.mp3.txt"] {
            let p = Path::new(other);
            assert!(!is_browsable_path(p), "{other}");
            assert!(!is_playable_path(p), "{other}");
            assert!(!is_opus_path(p), "{other}");
        }
    }

    #[test]
    fn format_label_borrows_known_and_empty_extensions() {
        for (path, expected) in [
            ("a/song.flac", "FLAC"),
            ("a/song.FLAC", "FLAC"),
            ("a/song.mp3", "MP3"),
            ("a/song.wav", "WAV"),
            ("a/song.OGG", "OGG"),
            ("a/song.m4a", "M4A"),
            ("a/song.opus", "OPUS"),
            ("a/song", ""),
        ] {
            let result = format_label(Path::new(path));
            assert!(matches!(result, Cow::Borrowed(_)), "path={path}");
            assert_eq!(result.as_ref(), expected);
        }
        let unknown = format_label(Path::new("a/song.aiff"));
        assert!(matches!(unknown, Cow::Owned(_)));
        assert_eq!(unknown.as_ref(), "AIFF");
    }
}
