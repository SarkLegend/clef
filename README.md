# Clef

Clef is a fast, minimal, native Rust desktop music player that browses local folders directly. It has no database, no webview, no JavaScript, and no WebAssembly.

## Features

- **Folder-first library**: Open any root folder to browse your whole collection recursively in natural album and track order. Select any sidebar folder to focus on that subtree with slash-separated relative folder labels.
- **Instant quick filter**: Case-insensitive search across titles, artists, albums, filenames, and relative folder labels with a zero-allocation ASCII fast path.
- **Gapless playback**: Dedicated Symphonia decode thread + preallocated `ringbuf` SPSC buffer + real-time-safe `cpal` output callback. Preloads the next track for seamless transitions across FLAC and MP3 files.
- **Real-time 10-band graphic EQ**: Stack-allocated stereo RBJ peaking biquad filter bank (ISO 31 Hz to 16 kHz, `-12.0` to `+12.0` dB) with preamp, bit-exact bypass, `tanh` soft-clipping limiter, lock-free atomic parameter updates, and 7 built-in presets (`Flat`, `Bass Boost`, `Vocal`, `Acoustic`, `Electronic`, `Rock`, `Custom`).
- **System tray & OS media controls**: Native Windows system tray icon (`Show Clef` / `Hide to Tray`, `Play` / `Pause`, `Previous`, `Next`, `Quit`) with embedded multi-size `.ico` PE resource, plus OS media key integration via `souvlaki`. Closing the window hides Clef to the tray when the tray icon is active; tray **Quit** exits cleanly.
- **Lightweight dark UI**: Pure Iced 0.14 interface with an inline vector logo mark, viewport-windowed track list for 5,000+ track libraries, bounded rounded cover art cache (24 x 192px handles, ~3.4 MiB pixels), and 8 Hz position polling only while playing.
- **Atomic persistence**: Saves last folder, selection, track, position, volume, shuffle, repeat, and EQ settings to `state.json` via atomic file replacement in the OS application data directory (`Clef`), with read-only fallback from the legacy `Local Music Player` directory.

## Supported Formats

- **Library browsing & metadata**: `.flac`, `.mp3`, `.wav`, `.ogg`, `.m4a`, `.opus` (via `lofty`).
- **Audio playback**: `.flac` and `.mp3` (via `symphonia` 0.6.1).

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Space` | Play / Pause |
| `Enter` | Play selected track (or first playable track) |
| `ArrowLeft` / `ArrowRight` | Seek back / forward 5 seconds |
| `Ctrl+O` / `Cmd+O` | Open folder |
| `Ctrl+F` / `Cmd+F` | Focus quick filter |

## Download

Grab the standalone Windows x64 executable (`Clef.exe`) from the [Releases](https://github.com/ss0061232-afk/clef/releases) page. It links the MSVC CRT statically and requires only standard Windows system libraries.

## Workspace Architecture

- [`crates/player-core`](crates/player-core): Domain model, `FolderScanner`, bounded `MetadataCache` (`lofty` + `lru`), `QueueManager` (shuffle/repeat/non-consuming peek), `EqSettings`/`EqPreset`, and atomic `PersistedState` (`state.json`).
- [`crates/audio-engine`](crates/audio-engine): Real-time audio engine with bounded command/event channels, Symphonia decoder thread, linear resampler, `ringbuf` SPSC buffer, lock-free 10-band RBJ biquad EQ, and zero-allocation `cpal` output callback.
- [`crates/player-ui`](crates/player-ui): Native Iced 0.14 desktop UI, inline Clef SVG logo, procedural RGBA icon, `build.rs` multi-size Windows `.ico` resource, `rfd` async folder picker, `souvlaki` media controls, and native Windows system tray (`windows-sys`).

## Build from Source

Requires the stable Rust toolchain declared in `rust-toolchain.toml`.

### Windows (standalone release)

```powershell
cargo rustc --locked --release -p player-ui --bin clef -- -C link-arg=/SUBSYSTEM:WINDOWS -C link-arg=/ENTRY:mainCRTStartup -C target-feature=+crt-static
```

The built binary is written to `target/release/clef.exe`. If the Windows SDK `rc.exe` is installed, `crates/player-ui/build.rs` automatically embeds the multi-size Clef `.ico` resource.

### Linux / macOS

```sh
cargo build --locked --release -p player-ui
```

On Linux, `rfd` uses the `xdg-portal` backend without GTK3. System tray integration is Windows-only for now; on other platforms, closing the window exits cleanly.

## Performance & Binary Size (M9)

Release profile uses `opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, and `panic = "abort"`, while keeping `audio-engine` at `opt-level = 3` so decoding and DSP stay fast.

| Build | Before (M8) | `opt-level = "s"` | After (`opt-level = "z"`) | Reduction |
| --- | ---: | ---: | ---: | ---: |
| Plain `cargo build --release -p player-ui` | 10,983,936 B (10.48 MiB) | 5,887,488 B (5.61 MiB) | 5,320,704 B (5.07 MiB) | -51.6% |
| Standalone Windows `Clef.exe` (static CRT) | 11,164,160 B (10.65 MiB) | 6,061,568 B (5.78 MiB) | 5,494,784 B (5.24 MiB) | -50.8% |

Note: the optimized M9 binary includes the newly added Windows system tray and embedded multi-size `.ico` resource.

Additional optimizations:
- Trimmed unused features: removed `iced/thread-pool` (redundant with `tokio`), `tokio/sync`, and `symphonia/ape` (`all-meta` replaced with `id3v1`, `id3v2`); disabled default features on `thiserror`, `crossbeam-channel`, `ringbuf`, `serde`, `serde_json`, and `rand`.
- Viewport-windowed track list rendering + zero-allocation ASCII case-insensitive filtering + `BATCH = 48` metadata loading + fast-path UI messages (`Scroll`, `Height`, `ToggleEq`, `Collapse`, `FocusFilter`, `Dismiss`) that skip `PersistedState` cloning and audio polling.
- Zero allocations measured in the `cpal` output callback across all 12 sample formats and live EQ parameter updates.

## Verification

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
