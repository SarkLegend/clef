# Clef

**Minimal native Rust desktop music player with gapless playback, real-time 10-band EQ, virtualized scrolling, and system tray.**

[![Rust 2024](https://img.shields.io/badge/Rust-2024-orange.svg)](https://www.rust-lang.org/)
[![Iced 0.14](https://img.shields.io/badge/Iced-0.14-3B82F6.svg)](https://iced.rs/)
[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-x64-0078D6.svg)](#requirements)
[![Database / WebView](https://img.shields.io/badge/DB%20%2F%20WebView-Zero-2ea44f.svg)](#architecture)
[![Portable Binary](https://img.shields.io/badge/Clef.exe-7.98%20MiB-1f6feb.svg)](#quick-start)

Clef browses local folders directly from the filesystem, decodes audio on a dedicated Symphonia thread into a lock-free `ringbuf` SPSC buffer, and renders a dark native Iced interface with zero database, zero webview, zero JavaScript, and zero WebAssembly.

---

## Key Features

- **Folder-First Library** — Open any root folder to list your collection recursively in natural album and track order. Select any sidebar folder to narrow to that subtree with slash-separated relative folder labels, while keeping loaded tags cached across intra-root switches (capped at 50,000 entries).
- **Zero-Message Virtualized Scrolling** — Custom `TrackList` and `FolderTree` widgets (`lists.rs` via `iced/advanced`) perform O(1) layout, viewport-only drawing, and bounded LRU paragraph caching (256 track rows, 128 folder rows) with UTF-8-safe ellipsis fitting and `Shaping::Auto`. Scrolling emits zero Elm messages and averages `5.89 ms/frame` across 5,000 tracks on CPU `tiny-skia`.
- **Gapless Multi-Format Playback & Resampling** — Plays `.flac`, `.mp3`, `.wav` (PCM), `.ogg` (Vorbis), and `.m4a` (ISO-MP4, AAC-LC, ALAC) via `symphonia 0.6.1`, validating probed containers against extensions. Supports mixed-format and mixed-rate gapless transitions using a 16-tap Blackman-windowed sinc polyphase resampler (with a 1:1 native-rate passthrough fast path), `CancelPreload` without reopening the active track, and post-EOF ISO-MP4 seeking.
- **ReplayGain Loudness Normalization** — Reads ReplayGain track and album gain/peak tags via `lofty`, cycles `Off` / `Track` / `Album` from the bottom bar (`RG` / `RG T` / `RG A`), persists mode in `state.json`, and multiplies gain into the single lock-free `AtomicU32` gain path with peak clipping prevention and zero callback allocations.
- **Glitch-Free Transitions & Device Recovery** — Stack-allocated ~5 ms linear micro-fades smooth pause, resume, stop, seek, and EQ enable/bypass toggles with zero fade across gapless track boundaries. Fatal stream errors drop the broken stream, preserve track position, and park idle until an explicit **Reconnect** or play command.
- **Real-Time 10-Band Graphic EQ** — Lock-free stereo RBJ peaking biquad filter bank (ISO 31 Hz to 16 kHz, `-12.0` to `+12.0` dB) with preamp, bit-exact settled bypass, compacted active bands, dirty-checked recalculation, subnormal flushing, `tanh` soft-clipping limiter, 7 presets (`Flat`, `Bass Boost`, `Vocal`, `Acoustic`, `Electronic`, `Rock`, `Custom`), and 400 ms idle-debounced persistence.
- **Desktop UX & Context Menu** — Launch with a folder, track, or playlist path (`Clef.exe <path>`), drag and drop files, playlists (`.m3u` / `.m3u8`), or folders onto the window, right-click track rows for **Play**, **Play Next**, **Reveal in Explorer** / Finder / file manager, and **Copy path**, and jump through long lists with `Home`, `End`, `PageUp`, and `PageDown`.
- **Playlists & Queue Drawer** — Load and save plain-text UTF-8 `.m3u` and `.m3u8` playlists (**Load M3U** / **Save M3U**) with relative or absolute paths, `#`-prefixed filename escaping, missing-entry reporting, and atomic replacement. Press `Ctrl+U` / `Cmd+U` (or click **Queue**) to toggle the right-side queue drawer showing up to 100 upcoming tracks with **NEXT** badges, click-to-play, move up/down, remove, and **Clear**, kept in sync with `PreloadNext` and `CancelPreload`.
- **Instant Quick Filter & Parallel Tag Loading** — Case-insensitive search across titles, artists, albums, filenames, and relative folder labels with a zero-allocation ASCII fast path, `BATCH = 48` lazy tag loading across 2–4 scoped worker threads with cancellation, `fs::read_dir` scanning with precomputed sort keys, O(1) queue lookup, and an optional on-disk `TagCache` (`tag-cache.bin`, mtime- and size-keyed, FNV-1a64 checksum, bounded to 50,000 entries and 16 MiB) delivering 8.5× faster warm reloads.
- **System Tray & OS Media Controls** — Native Windows notification-area tray icon (`tray.rs` via `windows-sys`) with embedded multi-size `.ico` PE resource (`build.rs`), dynamic UTF-16-safe tooltip (`Clef — <title>` when playing/paused, `Clef` when stopped), hide-to-tray on close, OS media keys via `souvlaki`, and active album cover art (`cover_url` via a single cleaned-up temp PNG updated only when cover bytes change).
- **Atomic Persistence & Bounded Art Cache** — Saves folder, track, position, volume, shuffle, repeat, EQ, `replay_gain`, and `tag_cache` settings to `state.json` via atomic file replacement in the OS app data directory (`Clef`, with read-only fallback from `Local Music Player`). Caches up to 24 rounded 192px album covers (`~3.38 MiB` of RGBA pixels).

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
| `Ctrl+J` / `Cmd+J` | Jump to the current track if it appears in the list |

Click the cover art to jump to the current track without changing the filter or queue. Playlist search results update as tags load. Click **×** beside the filter to show the full list again.

---

## Quick Start

### Requirements

- **OS:** Windows 10 / 11 (x64) for the prebuilt standalone binary, or Linux / macOS when built from source
- **Runtime (Windows):** None — `Clef.exe` links the MSVC CRT statically and imports only standard Windows system libraries
- **System Tray:** Windows-only for now; on Linux and macOS, closing the window exits cleanly

### Usage

1. Download `Clef.exe` from the [GitHub Releases](../../releases) page and place it in any folder.
2. Run `Clef.exe` (optionally `Clef.exe <folder-track-or-playlist-path>`), drag and drop a folder, audio file, or `.m3u`/`.m3u8` playlist onto the window, or click **Open Folder** (or **Load M3U** / `Ctrl+O`) to select your music directory.
3. Double-click any track (or press `Enter`) to start playback. Right-click a track row for **Play**, **Play Next**, **Reveal in Explorer** / Finder / file manager, or **Copy path**. Click **RG** to cycle ReplayGain (`Off` / `Track` / `Album`), **Queue** (`Ctrl+U`) to edit upcoming tracks, **Save M3U** to export the current list, or **EQ** (`Ctrl+E`) to toggle the 10-band equalizer.
4. Closing the window hides Clef to the system tray while active; use tray **Quit** to exit cleanly.

---

## Build from Source

Requires the stable Rust toolchain declared in `rust-toolchain.toml`.

### Windows (standalone static-CRT release)

```powershell
# Build optimized GUI executable (embeds multi-size .ico if Windows SDK rc.exe is installed)
cargo rustc --locked --release -p player-ui --bin clef -- -C link-arg=/SUBSYSTEM:WINDOWS -C link-arg=/ENTRY:mainCRTStartup -C target-feature=+crt-static

# Copy to repository root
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

On Linux, `rfd` uses the `xdg-portal` backend without GTK3. Default builds remain strictly CPU `tiny-skia` for compact binary size and universal portability; enable `--features wgpu` when you want hardware-accelerated rendering on 1440p/4K HiDPI displays (`+2.75 MiB` binary size).

### Verification

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

All 177 tests pass with 1 ignored HiDPI benchmark (`51` `audio-engine`, `57` `player-core`, `69` `player-ui`).

### CI & Releases

- **`.github/workflows/ci.yml`** runs on pushes to `main` and pull requests across `windows-latest`, `ubuntu-latest` (installing `pkg-config`, `libasound2-dev`, and `libdbus-1-dev`), and `macos-latest`, activating the toolchain from `rust-toolchain.toml` with Cargo caching. It runs locked workspace `cargo check --all-targets`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`, plus `cargo fmt --all -- --check` and `player-ui --features wgpu` `check`/`clippy` on Windows.
- **`.github/workflows/release.yml`** runs on `v*` tags (`windows-latest`), builds both static-CRT `Clef.exe` (default `tiny-skia`) and `Clef-wgpu.exe` (`--features wgpu` with `tiny-skia` fallback), writes LF-delimited `SHA256SUMS.txt`, and publishes them via `softprops/action-gh-release`.

---

## Performance & Binary Size

Clef keeps `[profile.release]` at `opt-level = "z"` (`lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`) so cold crates stay compact, while compiling `audio-engine`, `player-ui`, and the CPU rendering/text crates (`tiny-skia`, `tiny-skia-path`, `iced_tiny_skia`, `iced_graphics`, `iced_widget`, `iced_core`, `cosmic-text`, `swash`, `harfrust`, `zeno`, `kurbo:0.10.4`, `skrifa:0.37.0`, `skrifa:0.50.0`) at `opt-level = 3`.

| Milestone | Standalone Windows `Clef.exe` | Notable Changes |
| --- | ---: | --- |
| M8 (untrimmed) | 11,164,160 B (10.65 MiB) | Default release profile, FLAC + MP3 |
| M9 (`v0.1.0`) | 5,494,784 B (5.24 MiB) | `opt-level = "z"`, feature trimming, system tray + `.ico` |
| M10 | 6,765,056 B (6.45 MiB) | Added WAV, OGG/Vorbis, M4A (AAC-LC/ALAC), micro-fades, recovery |
| M11 | 8,028,160 B (7.66 MiB) | Virtualized widgets + `opt-level = 3` render/text hot crates |
| M12 | 8,048,128 B (7.68 MiB) | Low-level decode/EQ/output, `fs::read_dir` scanner, O(1) queue index map, parallel cold tags |
| M13 (`v0.2.0`) | 8,227,840 B (7.85 MiB) | ReplayGain, 16-tap windowed-sinc resampler, CLI/drop open, context menu, media cover art, list navigation |
| M14 | 8,323,584 B (7.94 MiB) | `.m3u`/`.m3u8` playlists, queue drawer, optional binary `TagCache`, split test modules |
| M15 (`v0.3.0`) | 8,323,584 B (7.94 MiB) | Opt-in `--features wgpu` (`11,210,240 B` / `10.69 MiB` with `tiny-skia` fallback); default stays `tiny-skia` |
| M16 (`v0.3.1`) | 8,325,632 B (7.94 MiB) | Live playlist search updates, clear filter button, and jump to current track |
| M17–M19 (`v0.3.2`) | 8,368,128 B (7.98 MiB) | Gapless ReplayGain boundary sync, centralized `formats.rs`, Unicode filter & intra-root drop polish, CI/release workflows (`Clef-wgpu.exe`: `11,256,832 B` / `10.74 MiB`) |

- **5,000-track headless scroll (release, default `tiny-skia`):** `5.89 ms/frame` average across 60 frames (`1060x680@1.0x`, including offscreen readback).
- **Warm `TagCache` reload (release):** `27.7 ms` (5,000 tracks) / `110.8 ms` (20,000 tracks) — 8.5× faster than cold parallel tag loading.
- **Idle CPU & wake-ups (live Windows `Clef.exe`):** `0.000%` CPU and `0–1` context switches over 15 s when stopped, paused mid-track, or hidden to tray (`~31 MiB` working set).
- **Scrolling Elm message churn:** `0` messages emitted during track-list and sidebar wheel scrolling.
- **Audio callback allocations:** `0` allocations measured in release across all 12 sample formats, fades, live EQ updates, and ReplayGain.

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
    │       ├── metadata.rs     # Lazy lofty tag, ReplayGain, and cover loading with bounded LRU cache
    │       ├── queue.rs        # QueueManager (shuffle, repeat, editable upcoming order, non-consuming peek)
    │       ├── playlist.rs     # Plain-text UTF-8 .m3u / .m3u8 playlist load and atomic save
    │       ├── tag_cache.rs    # Optional mtime/size-keyed binary tag cache (FNV-1a64 checksum)
    │       ├── eq.rs           # EqSettings, EqPreset, validation, serde defaults
    │       └── state.rs        # Atomic state.json persistence with legacy fallback
    ├── audio-engine/           # Real-time audio engine, zero UI dependencies
    │   └── src/
    │       ├── lib.rs          # AudioCommand, AudioEvent, AudioError
    │       ├── decode.rs       # Symphonia probing, validation, seek, 16-tap windowed-sinc resampling
    │       ├── eq.rs           # Lock-free 10-band stereo RBJ biquad EQ + micro-fade
    │       ├── output.rs       # Real-time-safe cpal callback + linear micro-fades
    │       ├── pipeline.rs     # Gapless decoder/ringbuf pipeline, CancelPreload, rebuild
    │       └── engine.rs       # AudioEngine handle, bounded channels, device recovery
    └── player-ui/              # Native Iced 0.14 desktop binary (`clef`)
        ├── build.rs            # Procedural multi-size Windows .ico PE resource generator
        └── src/
            ├── main.rs         # Elm app state, update loop, shortcuts, debounced EQ save
            ├── view.rs         # Pure layout (sidebar, header, EQ drawer, bottom bar)
            ├── lists.rs        # Custom virtualized TrackList, TrackMenuOverlay, and FolderTree widgets
            ├── library.rs      # Worker scans, tag batching, cover downscaling, ASCII filter
            ├── playback.rs     # Player/engine bridge, preload sync, error recovery
            ├── icons.rs        # Cached static SVG handles + procedural 64x64 RGBA icon
            ├── record.svg      # Placeholder artwork vector
            ├── media.rs        # Background souvlaki OS media controls and temp cover art bridge
            └── tray.rs         # Native Windows system tray icon and dynamic tooltips
```

### Real-Time & Architecture Invariants

- **Strict callback safety:** The `cpal` audio callback never allocates, locks, panics, logs, accesses channels, or performs I/O.
- **No blocking UI work:** Filesystem scans, tag/cover reads, `state.json` saves, media controls, and audio teardown run on worker threads and communicate via `iced::Task`.
- **Clean crate boundaries:** Neither `player-core` nor `audio-engine` depends on `iced`, `rfd`, or `souvlaki`.
- **Error propagation:** Production code uses `thiserror` and avoids `.unwrap()` / `.expect()`.
