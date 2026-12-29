# Clef

**Minimal native Rust desktop music player with gapless playback, real-time 10-band EQ, virtualized scrolling, and system tray.**

[![Rust 2024](docs/badge-rust.svg)](https://www.rust-lang.org/)
[![Iced 0.14](docs/badge-ui.svg)](https://iced.rs/)
[![Platform: Win | Linux | macOS](docs/badge-platform.svg)](#requirements)
[![DB / WebView: Zero](docs/badge-deps.svg)](#architecture)
[![Clef.exe: 8.01 MiB](docs/badge-clef-size.svg)](#download)
[![Version v0.4.0](docs/badge-version.svg)](https://github.com/SarkLegend/clef/releases/tag/v0.4.0)

Clef browses local folders straight from the filesystem, decodes audio on a dedicated Symphonia thread into a lock-free `ringbuf` SPSC buffer, and renders a dark native Iced interface with zero database, zero webview, zero JavaScript, and zero WebAssembly.

[Features](#features) · [Download](#download) · [Formats](#supported-formats) · [Shortcuts](#keyboard-shortcuts) · [Build](#build-from-source) · [Performance](#performance-and-binary-size) · [Architecture](#architecture)

---

## Features

- **Folder-first library** — Open any root folder recursively in natural album and track order, narrow to any subtree from the sidebar, and keep loaded tags cached across folder switches (up to 50,000 entries).
- **Smooth virtualized scrolling** — Custom `TrackList` and `FolderTree` widgets draw only visible rows with zero Elm message churn during scrolling (`5.89 ms/frame` across 5,000 tracks on CPU `tiny-skia`).
- **Gapless playback & resampling** — Plays `.flac`, `.mp3`, `.wav`, `.ogg`, and `.m4a` (AAC-LC and ALAC), including mixed-format and mixed-rate gapless transitions with a 16-tap windowed-sinc polyphase resampler and post-EOF ISO-MP4 seeking.
- **ReplayGain normalization** — Reads track and album gain/peak tags, cycles `Off` / `Track` / `Album` from the bottom bar (`RG` / `RG T` / `RG A`), prevents peak clipping, and applies gain lock-free with zero callback allocations.
- **Glitch-free transitions & recovery** — Subtle ~5 ms micro-fades smooth pause, resume, stop, seek, and EQ toggles with zero fade across gapless boundaries. Device errors preserve position and wait cleanly for **Reconnect** or play.
- **Real-time 10-band graphic EQ** — Lock-free stereo biquad filter bank (ISO 31 Hz – 16 kHz, `-12.0` to `+12.0` dB) with preamp, soft-clipping limiter, bit-exact settled bypass, 7 presets (`Flat`, `Bass Boost`, `Vocal`, `Acoustic`, `Electronic`, `Rock`, `Custom`), and debounced persistence.
- **Playlists & queue drawer** — Load and save UTF-8 `.m3u` / `.m3u8` playlists atomically, and manage up to 100 upcoming tracks in the queue drawer (**NEXT** badges, click-to-play, reorder, remove, **Clear**).
- **Instant search & fast warm reloads** — Case-insensitive filtering across title, artist, album, filename, and relative folder path, parallel lazy tag loading, and an optional on-disk binary `TagCache` (`8.5×` faster warm reloads).
- **Desktop integration & system tray** — Launch with `Clef.exe <path>`, drag and drop folders, tracks, or playlists, right-click rows for **Play**, **Play Next**, **Reveal in Explorer** / Finder / file manager, or **Copy path**, plus Windows system tray, dynamic tooltips, OS media keys, and active cover art.
- **Atomic state & bounded cache** — Persists folder, track, position, volume, shuffle, repeat, EQ, ReplayGain, and cache preferences atomically to `state.json`, with a bounded 24-cover LRU art cache (`~3.38 MiB` RGBA).

---

## Download

| Asset | Size | Recommended For |
| --- | ---: | --- |
| [Clef.exe](https://github.com/SarkLegend/clef/releases/latest/download/Clef.exe) | 8.01 MiB | Most Windows PCs — default CPU `tiny-skia`, smallest binary (`v0.4.0`) |
| [Clef-wgpu.exe](https://github.com/SarkLegend/clef/releases/latest/download/Clef-wgpu.exe) | 10.77 MiB | 1440p / 4K HiDPI — GPU `wgpu` with automatic `tiny-skia` fallback (`v0.4.0`) |
| [SHA256SUMS.txt](https://github.com/SarkLegend/clef/releases/latest/download/SHA256SUMS.txt) | 155 B | SHA-256 checksums for both binaries |

Verify the download in PowerShell:

```powershell
Get-FileHash .\Clef.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
```

Browse all versions on [GitHub Releases](https://github.com/SarkLegend/clef/releases).

### Requirements

- **OS:** Windows 10 / 11 (x64) for prebuilt binaries, or Linux / macOS when built from source
- **Runtime (Windows):** None — release binaries link the MSVC CRT statically and import only standard Windows system libraries
- **System tray:** Windows-only for now; on Linux and macOS, closing the window exits cleanly

### Usage

1. Download `Clef.exe` (or `Clef-wgpu.exe`) and place it in any folder.
2. Open it directly or pass a path (`Clef.exe <folder-track-or-playlist-path>`). You can also drag and drop a folder, audio file, or `.m3u` / `.m3u8` playlist onto the window, or click **Open Folder** / **Load M3U** (`Ctrl+O`).
3. Double-click any track (or press `Enter`) to play. Right-click a row for **Play**, **Play Next**, **Reveal in Explorer** / Finder / file manager, or **Copy path**.
4. Use **RG** for ReplayGain, **Queue** (`Ctrl+U`) to edit upcoming tracks, **Save M3U** to export the list, and **EQ** (`Ctrl+E`) for the 10-band equalizer.
5. On Windows, closing the window hides Clef to the system tray while active; choose tray **Quit** to exit.

---

## Supported Formats

| Extension | Browsing & Tags (`lofty`) | Playback (`symphonia 0.6.1`) | Notes |
| --- | --- | --- | --- |
| `.flac` | Yes | Yes | Lossless, gapless |
| `.mp3` | Yes | Yes | ID3v1 / ID3v2, gapless delay handling |
| `.wav` | Yes | Yes | PCM |
| `.ogg` | Yes | Yes | Vorbis |
| `.m4a` | Yes | Yes | ISO-MP4 container, AAC-LC and ALAC |
| `.opus` | Yes | No | Browsable with an unsupported-playback notice |

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Space` | Play / Pause |
| `Enter` | Play selected track (or first playable track) |
| `ArrowLeft` / `ArrowRight` | Seek back / forward 5 seconds |
| `ArrowUp` / `ArrowDown` | Raise / lower volume by 5% (clamped 0–100%) |
| `Home` / `End` | Jump to first / last visible track |
| `PageUp` / `PageDown` | Move track selection up / down by 10 rows |
| `M` | Toggle mute (restores previous non-zero volume) |
| `Ctrl+E` / `Cmd+E` | Toggle equalizer drawer |
| `Ctrl+U` / `Cmd+U` | Toggle queue drawer |
| `Ctrl+O` / `Cmd+O` | Open folder |
| `Ctrl+F` / `Cmd+F` | Focus quick filter |
| `Ctrl+J` / `Cmd+J` | Jump to the current track if visible in the list |

**Mouse & Navigation Tips**

- Click the album cover art to jump to the current track without changing the active filter or queue.
- Playlist search results update live as background tags finish loading.
- Click **×** beside the filter field to restore the full track list.

---

## Build from Source

Requires the stable Rust toolchain declared in `rust-toolchain.toml`.

### Windows (standalone static-CRT release)

```powershell
# Default CPU tiny-skia build (embeds multi-size .ico if Windows SDK rc.exe is installed)
cargo rustc --locked --release -p player-ui --bin clef -- -C link-arg=/SUBSYSTEM:WINDOWS -C link-arg=/ENTRY:mainCRTStartup -C target-feature=+crt-static
Copy-Item -Force target\release\clef.exe Clef.exe

# Optional GPU-accelerated build (adds iced/wgpu with tiny-skia fallback for 1440p/4K HiDPI)
cargo rustc --locked --release -p player-ui --bin clef --features wgpu -- -C link-arg=/SUBSYSTEM:WINDOWS -C link-arg=/ENTRY:mainCRTStartup -C target-feature=+crt-static
```

### Linux / macOS

```sh
cargo build --locked --release -p player-ui

# Optional GPU-accelerated build (adds iced/wgpu with tiny-skia fallback)
cargo build --locked --release -p player-ui --features wgpu
```

On Linux, `rfd` uses the `xdg-portal` backend without GTK3. Default builds stay strictly CPU `tiny-skia` for compact binary size and portability; `--features wgpu` adds hardware acceleration at `+2.75 MiB`.

### Verification

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

All 226 tests pass with 1 ignored HiDPI benchmark (`60` `audio-engine`, `72` `player-core`, `94` `player-ui`).

### CI and Releases

- **CI (`.github/workflows/ci.yml`):** Runs on `windows-latest` for pushes to `main` and pull requests using `rust-toolchain.toml` and Cargo caching (`fmt`, locked workspace `check`/`clippy`/`test`, plus `player-ui --features wgpu` `check`/`clippy`).
- **Release (`.github/workflows/release.yml`):** Triggered by `v*` tags on `windows-latest`; builds static-CRT `Clef.exe` and `Clef-wgpu.exe`, writes LF-delimited `SHA256SUMS.txt`, and publishes them to GitHub Releases.

---

## Performance and Binary Size

Clef compiles `[profile.release]` with `opt-level = "z"` (`lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`) while promoting `audio-engine`, `player-ui`, and CPU render/text hot crates (`tiny-skia`, `tiny-skia-path`, `iced_tiny_skia`, `iced_graphics`, `iced_widget`, `iced_core`, `cosmic-text`, `swash`, `harfrust`, `zeno`, `kurbo:0.10.4`, `skrifa:0.37.0`, `skrifa:0.50.0`) to `opt-level = 3`.

| Metric | Result |
| --- | --- |
| 5,000-track headless scroll (`tiny-skia`, `1060x680@1.0x`) | `5.89 ms/frame` avg (60 frames, incl. readback) |
| Warm `TagCache` reload (5,000 / 20,000 tracks) | `27.7 ms` / `110.8 ms` (`8.5×` faster than cold load) |
| Idle CPU & wake-ups (stopped / paused / tray) | `0.000%` CPU, `0–1` ctx switches / 15 s (`~31 MiB` WS) |
| Scrolling Elm message churn | `0` messages during track-list & sidebar scrolling |
| Audio callback heap allocations | `0` across all 12 sample formats, fades, EQ, and ReplayGain |

| Milestone | Standalone Windows `Clef.exe` | Notable Changes |
| --- | ---: | --- |
| M8 (untrimmed) | 11,164,160 B (10.65 MiB) | Default release profile, FLAC + MP3 |
| M9 (`v0.1.0`) | 5,494,784 B (5.24 MiB) | `opt-level = "z"`, feature trimming, system tray + `.ico` |
| M10 | 6,765,056 B (6.45 MiB) | Added WAV, OGG/Vorbis, M4A (AAC-LC/ALAC), micro-fades, recovery |
| M11 | 8,028,160 B (7.66 MiB) | Virtualized widgets + `opt-level = 3` render/text hot crates |
| M12 | 8,048,128 B (7.68 MiB) | Low-level decode/EQ/output, `fs::read_dir` scanner, O(1) queue map, parallel cold tags |
| M13 (`v0.2.0`) | 8,227,840 B (7.85 MiB) | ReplayGain, 16-tap windowed-sinc resampler, CLI/drop open, context menu, media art |
| M14 | 8,323,584 B (7.94 MiB) | `.m3u`/`.m3u8` playlists, queue drawer, optional binary `TagCache`, split tests |
| M15 (`v0.3.0`) | 8,323,584 B (7.94 MiB) | Opt-in `--features wgpu` (`11,210,240 B` / `10.69 MiB` with `tiny-skia` fallback) |
| M16 (`v0.3.1`) | 8,325,632 B (7.94 MiB) | Live playlist search updates, clear filter button, jump to current track |
| M17–M19 (`v0.3.2`) | 8,368,128 B (7.98 MiB) | Gapless ReplayGain boundary sync, `formats.rs`, Unicode filter & CI/release (`Clef-wgpu.exe`: `11,256,832 B` / `10.74 MiB`) |
| M20–M27 (`v0.4.0`) | 8,399,360 B (8.01 MiB) | Column sorting, sidecar art cache, hover highlights, resilient rebuild & stamp reuse (`Clef-wgpu.exe`: `11,289,088 B` / `10.77 MiB`) |

---

## Architecture

```text
clef/
├── Cargo.toml                  # Workspace definition and hybrid release profile
├── rust-toolchain.toml         # Pinned stable Rust toolchain
├── docs/
│   ├── SPEC.md                 # Product and interface specification
│   └── PLAN.md                 # Milestones, optimization strategy, and handoff log
└── crates/
    ├── player-core/            # Domain model, zero UI dependencies
    │   └── src/
    │       ├── lib.rs          # Core types and CoreError
    │       ├── scanner.rs      # Recursive FolderScanner and natural album/track ordering
    │       ├── metadata.rs     # Lazy lofty tag, ReplayGain, and cover loading + LRU cache
    │       ├── queue.rs        # QueueManager (shuffle, repeat, editable order, peek)
    │       ├── playlist.rs     # UTF-8 .m3u / .m3u8 playlist load and atomic save
    │       ├── tag_cache.rs    # Optional mtime/size-keyed binary tag cache (FNV-1a64)
    │       ├── eq.rs           # EqSettings, EqPreset, validation, serde defaults
    │       └── state.rs        # Atomic state.json persistence with legacy fallback
    ├── audio-engine/           # Real-time audio engine, zero UI dependencies
    │   └── src/
    │       ├── lib.rs          # AudioCommand, AudioEvent, AudioError
    │       ├── decode.rs       # Symphonia probing, validation, seek, 16-tap sinc resampler
    │       ├── eq.rs           # Lock-free 10-band stereo RBJ biquad EQ + micro-fade
    │       ├── output.rs       # Real-time-safe cpal callback + linear micro-fades
    │       ├── pipeline.rs     # Gapless decoder/ringbuf pipeline, CancelPreload, rebuild
    │       └── engine.rs       # AudioEngine handle, bounded channels, device recovery
    └── player-ui/              # Native Iced 0.14 desktop binary (`clef`)
        ├── build.rs            # Procedural multi-size Windows .ico PE resource generator
        └── src/
            ├── main.rs         # Elm app state, update loop, shortcuts, debounced EQ save
            ├── view.rs         # Pure layout (sidebar, header, EQ drawer, bottom bar)
            ├── lists.rs        # Custom virtualized TrackList, TrackMenuOverlay, FolderTree
            ├── library.rs      # Worker scans, tag batching, cover downscale, ASCII filter
            ├── playback.rs     # Player/engine bridge, preload sync, error recovery
            ├── icons.rs        # Cached static SVG handles + procedural 64x64 RGBA icon
            ├── record.svg      # Placeholder artwork vector
            ├── media.rs        # Background souvlaki OS media controls + temp cover bridge
            └── tray.rs         # Native Windows system tray icon and dynamic tooltips
```

### Real-Time and Architecture Invariants

- **Strict callback safety:** The `cpal` audio callback never allocates, locks, panics, logs, accesses channels, or performs I/O.
- **No blocking UI work:** Filesystem scans, tag/cover reads, `state.json` saves, media controls, and audio teardown run on worker threads and communicate via `iced::Task`.
- **Clean crate boundaries:** Neither `player-core` nor `audio-engine` depends on `iced`, `rfd`, or `souvlaki`.
- **Error propagation:** Production code uses `thiserror` and avoids `.unwrap()` / `.expect()`.
- **Storage note:** `state.json` lives in the OS app data directory (`Clef`, with read-only fallback from `Local Music Player`); optional `tag-cache.bin` is bounded to 50,000 entries and 16 MiB.

### Documentation

- [docs/SPEC.md](docs/SPEC.md) — Product and interface specification
- [docs/PLAN.md](docs/PLAN.md) — Milestones, optimization strategy, and handoff log
