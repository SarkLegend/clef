# Clef

**Minimal native Rust desktop music player with gapless playback, real-time 10-band EQ, virtualized scrolling, and system tray.**

[![Rust 2024](https://img.shields.io/badge/Rust-2024-orange.svg)](https://www.rust-lang.org/)
[![Iced 0.14](https://img.shields.io/badge/Iced-0.14-3B82F6.svg)](https://iced.rs/)
[![Platform](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-x64-0078D6.svg)](#requirements)
[![Database / WebView](https://img.shields.io/badge/DB%20%2F%20WebView-Zero-2ea44f.svg)](#architecture)
[![Portable Binary](https://img.shields.io/badge/Clef.exe-7.66%20MiB-1f6feb.svg)](#quick-start)

Clef browses local folders directly from the filesystem, decodes audio on a dedicated Symphonia thread into a lock-free `ringbuf` SPSC buffer, and renders a dark native Iced interface with zero database, zero webview, zero JavaScript, and zero WebAssembly.

---

## Key Features

- **Folder-First Library** — Open any root folder to list your collection recursively in natural album and track order. Select any sidebar folder to narrow to that subtree with slash-separated relative folder labels, while keeping loaded tags cached across intra-root switches (capped at 50,000 entries).
- **Zero-Message Virtualized Scrolling** — Custom `TrackList` and `FolderTree` widgets (`lists.rs` via `iced/advanced`) perform O(1) layout, viewport-only drawing, and bounded LRU paragraph caching (256 track rows, 128 folder rows) with UTF-8-safe ellipsis fitting and `Shaping::Auto`. Scrolling emits zero Elm messages and averages `5.89 ms/frame` across 5,000 tracks on CPU `tiny-skia`.
- **Gapless Multi-Format Playback** — Plays `.flac`, `.mp3`, `.wav` (PCM), `.ogg` (Vorbis), and `.m4a` (ISO-MP4, AAC-LC, ALAC) via `symphonia 0.6.1`, validating probed containers against extensions. Supports mixed-format gapless transitions, `CancelPreload` without reopening the active track, and post-EOF ISO-MP4 seeking.
- **Glitch-Free Transitions & Device Recovery** — Stack-allocated ~5 ms linear micro-fades smooth pause, resume, stop, seek, and EQ enable/bypass toggles with zero fade across gapless track boundaries. Fatal stream errors drop the broken stream, preserve track position, and park idle until an explicit **Reconnect** or play command.
- **Real-Time 10-Band Graphic EQ** — Lock-free stereo RBJ peaking biquad filter bank (ISO 31 Hz to 16 kHz, `-12.0` to `+12.0` dB) with preamp, bit-exact settled bypass, subnormal flushing, `tanh` soft-clipping limiter, 7 presets (`Flat`, `Bass Boost`, `Vocal`, `Acoustic`, `Electronic`, `Rock`, `Custom`), and 400 ms idle-debounced persistence.
- **Instant Quick Filter** — Case-insensitive search across titles, artists, albums, filenames, and relative folder labels with a zero-allocation ASCII fast path and `BATCH = 48` lazy tag loading.
- **System Tray & OS Media Controls** — Native Windows notification-area tray icon (`tray.rs` via `windows-sys`) with embedded multi-size `.ico` PE resource (`build.rs`), dynamic UTF-16-safe tooltip (`Clef — <title>` when playing/paused, `Clef` when stopped), hide-to-tray on close, and OS media keys via `souvlaki`.
- **Atomic Persistence & Bounded Art Cache** — Saves folder, track, position, volume, shuffle, repeat, and EQ settings to `state.json` via atomic file replacement in the OS app data directory (`Clef`, with read-only fallback from `Local Music Player`). Caches up to 24 rounded 192px album covers (`~3.38 MiB` of RGBA pixels).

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
| `M` | Toggle mute (restores previous non-zero volume) |
| `Ctrl+E` / `Cmd+E` | Toggle equalizer drawer |
| `Ctrl+O` / `Cmd+O` | Open folder |
| `Ctrl+F` / `Cmd+F` | Focus quick filter |

---

## Quick Start

### Requirements

- **OS:** Windows 10 / 11 (x64) for the prebuilt standalone binary, or Linux / macOS when built from source
- **Runtime (Windows):** None — `Clef.exe` links the MSVC CRT statically and imports only standard Windows system libraries
- **System Tray:** Windows-only for now; on Linux and macOS, closing the window exits cleanly

### Usage

1. Download `Clef.exe` from the [GitHub Releases](../../releases) page and place it in any folder.
2. Run `Clef.exe` and click **Open Folder** (or press `Ctrl+O`) to select your music directory.
3. Double-click any track (or press `Enter`) to start playback. Click **EQ** (`Ctrl+E`) to toggle the 10-band equalizer.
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
```

### Linux / macOS

```sh
cargo build --locked --release -p player-ui
```

On Linux, `rfd` uses the `xdg-portal` backend without GTK3.

### Verification

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

All 123 tests pass (`41` `audio-engine`, `37` `player-core`, `45` `player-ui`).

---

## Performance & Binary Size

Clef keeps `[profile.release]` at `opt-level = "z"` (`lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`) so cold crates stay compact, while compiling `audio-engine`, `player-ui`, and the CPU rendering/text crates (`tiny-skia`, `tiny-skia-path`, `iced_tiny_skia`, `iced_graphics`, `iced_widget`, `iced_core`, `cosmic-text`, `swash`, `harfrust`, `zeno`, `kurbo:0.10.4`, `skrifa:0.37.0`, `skrifa:0.50.0`) at `opt-level = 3`.

| Milestone | Standalone Windows `Clef.exe` | Notable Changes |
| --- | ---: | --- |
| M8 (untrimmed) | 11,164,160 B (10.65 MiB) | Default release profile, FLAC + MP3 |
| M9 (`v0.1.0`) | 5,494,784 B (5.24 MiB) | `opt-level = "z"`, feature trimming, system tray + `.ico` |
| M10 | 6,765,056 B (6.45 MiB) | Added WAV, OGG/Vorbis, M4A (AAC-LC/ALAC), micro-fades, recovery |
| M11 (`v0.2.0`) | 8,028,160 B (7.66 MiB) | Virtualized widgets + `opt-level = 3` render/text hot crates |

- **5,000-track headless scroll (release):** `5.89 ms/frame` average across 60 frames (including offscreen `1060x680` screenshot readback).
- **Scrolling Elm message churn:** `0` messages emitted during track-list and sidebar wheel scrolling.
- **Audio callback allocations:** `0` allocations measured across all 12 sample formats, fades, and live EQ updates.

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
    │       ├── metadata.rs     # Lazy lofty tag/cover loading with bounded LRU cache
    │       ├── queue.rs        # QueueManager (shuffle, repeat, non-consuming peek)
    │       ├── eq.rs           # EqSettings, EqPreset, validation, serde defaults
    │       └── state.rs        # Atomic state.json persistence with legacy fallback
    ├── audio-engine/           # Real-time audio engine, zero UI dependencies
    │   └── src/
    │       ├── lib.rs          # AudioCommand, AudioEvent, AudioError
    │       ├── decode.rs       # Symphonia probing, validation, seek, resampling
    │       ├── eq.rs           # Lock-free 10-band stereo RBJ biquad EQ + micro-fade
    │       ├── output.rs       # Real-time-safe cpal callback + linear micro-fades
    │       ├── pipeline.rs     # Gapless decoder/ringbuf pipeline, CancelPreload, rebuild
    │       └── engine.rs       # AudioEngine handle, bounded channels, device recovery
    └── player-ui/              # Native Iced 0.14 desktop binary (`clef`)
        ├── build.rs            # Procedural multi-size Windows .ico PE resource generator
        └── src/
            ├── main.rs         # Elm app state, update loop, shortcuts, debounced EQ save
            ├── view.rs         # Pure layout (sidebar, header, EQ drawer, bottom bar)
            ├── lists.rs        # Custom virtualized TrackList and FolderTree widgets
            ├── library.rs      # Worker scans, tag batching, cover downscaling, ASCII filter
            ├── playback.rs     # Player/engine bridge, preload sync, error recovery
            ├── icons.rs        # Cached static SVG handles + procedural 64x64 RGBA icon
            ├── record.svg      # Placeholder artwork vector
            ├── media.rs        # Background souvlaki OS media controls bridge
            └── tray.rs         # Native Windows system tray icon and dynamic tooltips
```

### Real-Time & Architecture Invariants

- **Strict callback safety:** The `cpal` audio callback never allocates, locks, panics, logs, accesses channels, or performs I/O.
- **No blocking UI work:** Filesystem scans, tag/cover reads, `state.json` saves, media controls, and audio teardown run on worker threads and communicate via `iced::Task`.
- **Clean crate boundaries:** Neither `player-core` nor `audio-engine` depends on `iced`, `rfd`, or `souvlaki`.
- **Error propagation:** Production code uses `thiserror` and avoids `.unwrap()` / `.expect()`.
