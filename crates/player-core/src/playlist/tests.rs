use std::{fs, path::PathBuf};

use tempfile::tempdir;

use super::*;

#[test]
fn detects_m3u_and_m3u8_extensions_case_insensitively() {
    assert!(is_playlist_path(Path::new("favorites.m3u")));
    assert!(is_playlist_path(Path::new("favorites.M3U8")));
    assert!(is_playlist_path(Path::new("dir/mix.m3u8")));
    assert!(!is_playlist_path(Path::new("song.mp3")));
    assert!(!is_playlist_path(Path::new("notes.txt")));
    assert!(!is_playlist_path(Path::new("m3u8")));
}

#[test]
fn relative_and_absolute_round_trips_preserve_order_and_escape_hash_names() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let songs = root.join("albums/disc 1");
    let playlists = root.join("lists");
    fs::create_dir_all(&songs).unwrap();
    fs::create_dir_all(&playlists).unwrap();

    let t1 = songs.join("01 Intro.flac");
    let t2 = playlists.join("#1 Opening.mp3");
    let t3 = root.join("bonus.wav");
    for path in [&t1, &t2, &t3] {
        fs::write(path, []).unwrap();
    }
    let entries = vec![t1.clone(), t2.clone(), t3.clone()];

    let rel_path = playlists.join("mix.m3u8");
    Playlist::save(&rel_path, &entries, PlaylistPathMode::Relative).unwrap();
    let raw_rel = fs::read_to_string(&rel_path).unwrap();
    assert_eq!(
        raw_rel,
        "#EXTM3U\n../albums/disc 1/01 Intro.flac\n./#1 Opening.mp3\n../bonus.wav\n"
    );
    let loaded_rel = Playlist::load(&rel_path).unwrap();
    assert_eq!(loaded_rel.path, rel_path);
    assert_eq!(loaded_rel.entries, entries);
    assert!(loaded_rel.missing.is_empty());

    let abs_path = playlists.join("abs.m3u");
    Playlist::save(&abs_path, &entries, PlaylistPathMode::Absolute).unwrap();
    let loaded_abs = Playlist::load(&abs_path).unwrap();
    assert_eq!(loaded_abs.entries, entries);
    assert!(loaded_abs.missing.is_empty());
}

#[test]
fn separates_missing_entries_and_handles_utf8_bom_comments_and_crlf() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let utf8_dir = root.join("Été 日本語");
    fs::create_dir_all(&utf8_dir).unwrap();
    let present = utf8_dir.join("01 Track 🎵.flac");
    let missing_rel = utf8_dir.join("gone.mp3");
    let missing_abs = root.join("nowhere/absent.wav");
    fs::write(&present, []).unwrap();

    let pl_path = root.join("unicode.m3u8");
    let body = format!(
        "\u{feff}#EXTM3U\r\n\r\n#EXTINF:123,Artist - Song\r\nÉté 日本語/01 Track 🎵.flac\r\nÉté 日本語/gone.mp3\r\n{}\r\n",
        missing_abs.display()
    );
    fs::write(&pl_path, body).unwrap();

    let loaded = Playlist::load(&pl_path).unwrap();
    assert_eq!(loaded.entries, vec![present]);
    assert_eq!(loaded.missing, vec![missing_rel, missing_abs]);
}

#[test]
fn save_replaces_playlist_atomically_and_rejects_newlines() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let track = root.join("a.mp3");
    fs::write(&track, []).unwrap();
    let pl_path = root.join("out.m3u8");
    let link_path = root.join("previous.m3u8");

    Playlist::save(
        &pl_path,
        std::slice::from_ref(&track),
        PlaylistPathMode::Relative,
    )
    .unwrap();
    let first = fs::read_to_string(&pl_path).unwrap();
    fs::hard_link(&pl_path, &link_path).unwrap();

    let second_track = root.join("b.flac");
    fs::write(&second_track, []).unwrap();
    Playlist::save(
        &pl_path,
        std::slice::from_ref(&second_track),
        PlaylistPathMode::Relative,
    )
    .unwrap();
    assert_eq!(fs::read_to_string(&link_path).unwrap(), first);
    assert_eq!(
        Playlist::load(&pl_path).unwrap().entries,
        vec![second_track]
    );

    // Only a.mp3, b.flac, out.m3u8, and previous.m3u8 should exist (no temp files).
    assert_eq!(fs::read_dir(root).unwrap().count(), 4);

    let bad = PathBuf::from("bad\nname.mp3");
    assert!(Playlist::save(&pl_path, &[bad], PlaylistPathMode::Relative).is_err());
    assert_eq!(fs::read_to_string(&pl_path).unwrap(), "#EXTM3U\nb.flac\n");
}

#[test]
fn load_with_stamps_collects_existing_file_stamps_and_omits_missing_or_dirs() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    let a = root.join("a.flac");
    let b = sub.join("b.mp3");
    let missing = root.join("missing.wav");
    fs::write(&a, b"audio-a").unwrap();
    fs::write(&b, b"audio-b-longer").unwrap();

    let pl_path = root.join("mix.m3u8");
    let content = format!(
        "#EXTM3U\na.flac\n{}\nsub\nmissing.wav\na.flac\n",
        b.to_string_lossy()
    );
    fs::write(&pl_path, content).unwrap();

    let expected_playlist = Playlist::load(&pl_path).unwrap();
    let (loaded, stamps) = Playlist::load_with_stamps(&pl_path).unwrap();
    assert_eq!(loaded, expected_playlist);
    assert_eq!(loaded.entries, vec![a.clone(), b.clone(), a.clone()]);
    assert_eq!(loaded.missing, vec![sub.clone(), missing.clone()]);
    assert_eq!(stamps.len(), 2);
    assert_eq!(stamps.get(&a), FileStamp::from_path(&a).as_ref());
    assert_eq!(stamps.get(&b), FileStamp::from_path(&b).as_ref());
    assert!(!stamps.contains_key(&sub));
    assert!(!stamps.contains_key(&missing));
}
