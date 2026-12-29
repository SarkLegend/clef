# Implementation plan

## M1 — Workspace and interfaces

- [x] M1.1 Create the three-crate Cargo workspace, core domain types, audio command and event stubs, and typed errors.
- [x] M1.2 Provide a runnable dark Iced window titled “Local Music Player”.

## M2 — Library and state

- [x] M2.1 Build the folder tree and list supported tracks with `FolderScanner`. Test nested folders and filtering.
- [x] M2.2 Load metadata and covers lazily with `lofty` and a bounded `lru` `MetadataCache`. Test misses and eviction.
- [x] M2.3 Implement and test `QueueManager` with shuffle, repeat, and a non-consuming peek for gapless playback.
- [x] M2.4 Save and restore `state.json` atomically with `directories` and `serde_json`. Test round trips, missing files, and invalid state.

## M3 — Audio engine

- [x] M3.1 Build the headless Symphonia decode, resample, and `ringbuf` pipeline with gapless preloading. Limit playback to FLAC and MP3.
- [x] M3.2 Add the `AudioEngine` handle, bounded command and event transport, and real-time-safe `cpal` output with atomic gain.
- [x] M3.3 Test playback, seeking, underruns, gain, and gapless transitions headlessly with synthetic WAV, FLAC, and MP3 fixtures.

## M4 — Desktop player

- [x] M4.1 Implement the dark Iced layout and player state, including library navigation, now-playing details, and transport controls.
- [x] M4.2 Use `Task` for folder selection with `rfd`, scanning, and metadata loading. Cache `image::Handle` values with a memory bound.
- [x] M4.3 Poll position with a `Subscription` only while playing. Wire shortcuts and `souvlaki` media controls.
- [x] M4.4 Unit-test `update()` without opening a window.

## M5 — Safety and polish

- [x] M5.1 Audit real-time and UI safety, error paths, and edge cases across the workspace.
- [x] M5.2 Review `clippy::pedantic` findings, clean up the code, and rerun workspace verification.

## M6 — Recursive track listing

- [x] M6.1 List every supported track under the selected folder, with natural album and track order, relative folder labels, and tests for nested and empty folders.
- [x] M6.2 Load root and sidebar selections on workers. Filter the recursive list by title, artist, filename, and relative folder.
- [x] M6.3 Keep the playback queue and gapless preload in sync with visible playable tracks. Test navigation, filtering, and late worker results.

## M7 — App branding and custom icon

- [x] M7.1 Brand the window title, sidebar header, OS media controls, and Cargo metadata as Clef, keeping `player-ui` workspace conventions and `state.json` fallback from the legacy directory.
- [x] M7.2 Render the minimalist Clef vector mark in the sidebar header with inline SVG and wire a matching 64x64 procedural anti-aliased RGBA icon into `iced::window::Settings::icon`.
- [x] M7.3 Verify Clef branding, icon pixel output, legacy state fallback, and workspace checks.

## M8 — Real-time 10-band equalizer

- [x] M8.1 Add `EqSettings`, `EqPreset` (Flat, Bass Boost, Vocal, Acoustic, Electronic, Rock, Custom), validation, and backward-compatible `PersistedState` persistence in `player-core`.
- [x] M8.2 Implement the lock-free, stack-allocated 10-band stereo RBJ peaking biquad filter bank with preamp, bit-exact bypass, soft-clipping limiter, and TDD DSP unit tests in `audio-engine`.
- [x] M8.3 Add the toggleable EQ drawer in `player-ui` with 10 vertical sliders, preamp, bypass toggle, preset selector, reset button, instant engine updates, save-on-release persistence, and `update()` tests.

## M9 — System tray, optimization, and release

- [x] M9.1 Add an embedded multi-size Windows `.ico` PE resource (`build.rs`) and a native Windows system tray icon (`tray.rs` via existing `windows-sys`) with show/hide, play/pause, previous, next, and quit. Hide to tray on window close when the tray is active.
- [x] M9.2 Measure release binary baselines, trim unused dependency features, configure `[profile.release]` (`opt-level = "z"`, fat LTO, `codegen-units = 1`, `strip = true`, `panic = "abort"`) with `audio-engine` at `opt-level = 3`, and compare `opt-level = "z"` vs `"s"`.
- [x] M9.3 Optimize filtering (zero-allocation ASCII fast path), metadata batching (`BATCH = 48`), and UI-only message handling (skip state cloning and audio polling). Verify 5,000-track virtualized view, 2048x1536 cover downscaling, all four checks, README, and GitHub `v0.1.0` release.

## M10 — Expanded format playback, glitch-free transitions, device recovery, and UX polish

- [x] M10.1 Enable Symphonia 0.6.1 features for WAV/PCM, OGG/Vorbis, and M4A (ISO-MP4, AAC-LC, ALAC) alongside FLAC and MP3, validate probed container against file extension, fix seeking across priming packets, non-sample-rate timescales, and post-EOF ISO-MP4 reopen, update `playable()` and unsupported messages, and keep `.opus` browsable (evaluated and deferred).
- [x] M10.2 Add `AudioCommand::CancelPreload` in `audio-engine` and update `Player::preload()` to drop preloaded successors without reopening the active track from disk.
- [x] M10.3 Add stack-allocated ~5 ms linear micro-fades in `Output` and `Equalizer` for pause/resume/stop, seek, and EQ enable/bypass toggles while keeping settled bypass bit-exact and zero allocations across all 12 sample formats.
- [x] M10.4 Expose `Equalizer::set_sample_rate` in production, atomically sync `Status` clock and sample rate, and add explicit-only output-stream rebuild/reconnect (`AudioCommand::Reconnect` or playback command) with preserved track position and no spin loop.
- [x] M10.5 Add dynamic Windows tray tooltip (`NIM_MODIFY` with `NIF_TIP`, safe 127-UTF-16-unit truncation), shortcuts (`Ctrl/Cmd+E`, `M` mute with restore, `ArrowUp`/`ArrowDown` ±5% volume), debounced EQ save (~400 ms idle flush), error-banner Reconnect button, and headless audio/UI unit tests.

## M11 — Smooth scrolling and performance optimization

- [x] M11.1 Keep `[profile.release]` at `opt-level = "z"` for compact cold crates while overriding `opt-level = 3` for the CPU renderer, text shaping, glyph rasterizing, and UI hot crates (`player-ui`, `tiny-skia`, `tiny-skia-path`, `iced_tiny_skia`, `iced_graphics`, `iced_widget`, `iced_core`, `cosmic-text`, `swash`, `harfrust`, `zeno`, `kurbo:0.10.4`, `skrifa:0.37.0`, `skrifa:0.50.0`), and enable `iced/advanced` with zero added crates.
- [x] M11.2 Cache static `LazyLock<svg::Handle>` instances in `icons.rs` (including `record.svg`) to eliminate per-frame SVG byte hashing and heap allocation.
- [x] M11.3 Flatten the visible sidebar folder tree in `library.rs`, track `list_revision` / `folders_revision`, retain loaded track tags across intra-root folder switches (capped at 50,000 entries), skip worker reads for cached tag batches, and guard `order_completed_folders` against already-ordered batches.
- [x] M11.4 Implement custom virtualized `TrackList` and `FolderTree` widgets (`lists.rs`) with O(1) layout, viewport-only drawing, bounded LRU paragraph caches (256 track rows, 128 folder rows), `Shaping::Auto`, UTF-8-safe binary-searched ellipsis fitting (avoiding full-window `tiny_skia::Mask` clip clears), background quads skipped on normal rows, and zero-message scrolling with scroll-accurate click/double-click and hover tracking.
- [x] M11.5 Remove `Message::Scroll`, `Message::Height`, and `window::resize_events()`, optimize `Message::Tick` to avoid cloning `PersistedState` or formatting tray tooltips without a transition, restrict non-tick tray tooltip syncs to relevant state changes, and add headless `UserInterface` scroll/click, folder tree, UTF-8 fitting, and tag-cache reuse tests.

## M12 — Maximum low-level optimization

- [x] M12.1 Audio engine (`crates/audio-engine`): add 1:1 native-rate fast path and zero-copy `decoder.last_decoded()` batch decoding (`fill_frames`) in `decode.rs` (skipping `following` priming and `self.samples` copies), compact active non-flat EQ bands and dirty-check `bands_db`/`preamp_db` in `eq.rs` (preserving `f64` biquads), remove full-buffer equilibrium pre-fills and hoist steady-state playing loops in `output.rs` (zeroing only unfilled tails), and push decoded frames to `ringbuf` in batches (`push_slice`) in `pipeline.rs`. Keep 0 callback allocations across all 12 sample formats, fades, and live EQ updates.
- [x] M12.2 Core (`crates/player-core`): replace `WalkDir::new(root).max_depth(1)` with `fs::read_dir` and precomputed `(leading_number, lowercase_key)` sort keys in `scanner.rs` (dropping `walkdir`), and maintain an O(1) path-to-index `HashMap` in `QueueManager` across `new`, `with_current`, `replace_range`, and `select`.
- [x] M12.3 UI (`crates/player-ui`): reuse `FitScratch` and label buffers inside `TrackRowCache`/`FolderRowCache`, use a single `tags.get(path)` lookup, return `Cow<'static, str>` from `format(path)` (and evaluate badge pill `fill_quad` cost: `~0.03 ms/frame`, kept for visual quality), store `Arc<Path>`/`Arc<str>` in `VisibleFolder` with a flat `FolderNode` table, parallelize cold `load_batch` metadata reading across 2–4 scoped threads with stale-generation cancellation, cache static dB/percent/hint labels and `pos_label`/`dur_label`/`row_count_caption`, and diff `media.rs` `Details` before cloning strings on 1-second ticks.
- [x] M12.4 Verify all four `/rust-verify-loop` checks (134 tests passing), benchmark before vs after in release mode (EQ 3-band/10-band/sync, `FolderScanner::scan`, `QueueManager::index_of`, 5,000-track scroll), and rebuild standalone static-CRT `target/release/clef.exe`.

## M13 — Playback quality, UX polish, and hygiene

- [x] M13.1 Bump `[workspace.package] version` to `0.2.0` in `Cargo.toml` and sync `README.md` (supported formats, `.opus` browsable notice, keyboard shortcuts, test counts, and binary size/optimization table).
- [x] M13.2 Add ReplayGain loudness normalization (`ReplayGainMode`, `ReplayGain`, `lofty` parsing in `player-core`, `#[serde(default)]` persistence in `PersistedState`, `AudioCommand::SetReplayGain` multiplied into the single existing `AtomicU32` gain path in `audio-engine` with zero callback allocations, integer output clamping, bottom-bar UI toggle, and unit tests).
- [x] M13.3 Upgrade decoder-thread resampling to a lazy pure-Rust 16-tap Blackman-windowed sinc polyphase resampler (`SincResampler` in `decode.rs`) keeping the 1:1 native-rate passthrough fast path, exact integer-aligned frames when `fc = 1.0`, zero callback allocations, and unit tests for sine phase continuity, >40 dB aliasing attenuation, and gapless mixed-rate transitions.
- [x] M13.4 Add desktop UX polish: CLI path argument (`Clef.exe <path>`), window file/folder drag-and-drop (`FileHovered`/`FilesHoveredLeft`/`FileDropped` with hover overlay), right-click track context menu (`TrackMenuOverlay` in `lists.rs`: Play, Play Next for playable tracks via `QueueManager::enqueue_next`, Reveal in file manager, Copy path), active album cover art in `media.rs` (`souvlaki` `cover_url` via single RAII temp PNG updated only on hash change), and `Home`/`End`/`PageUp`/`PageDown` keyboard track-list navigation respecting captured text-input focus.
- [x] M13.5 Pass all four `/rust-verify-loop` checks (146 tests, zero warnings, zero production `.unwrap()`/`.expect()`), rebuild standalone static-CRT `target/release/clef.exe`, and update `docs/SPEC.md` and `docs/PLAN.md`.

## M14 — Filesystem playlists, queue drawer, cold-start scaling, and test hygiene

- [x] M14.1 Add plain-text UTF-8 `.m3u` / `.m3u8` playlist load/save (`Playlist`, `PlaylistPathMode`, `is_playlist_path`) in `player-core` with relative/absolute paths, `#`-prefixed filename escaping, missing-entry reporting, newline rejection, atomic replace, and sidebar/CLI/drag-drop integration in `player-ui` preserving explicit playlist order.
- [x] M14.2 Extend `QueueManager` with `QueueEntryKind`, `UpcomingTrack`, `upcoming_len`, `up_next_len`, `upcoming_take`, `peek_upcoming`, `jump_to_upcoming`, `remove_upcoming`, `move_upcoming`, and `clear_upcoming`, and add the toggleable right-side queue drawer (`Ctrl/Cmd+U`, capped at 100 preview rows) with Play, Play Next, reorder, remove, and Clear actions kept in sync with `AudioCommand::PreloadNext` and `AudioCommand::CancelPreload`.
- [x] M14.3 Add optional on-disk `TagCache` (`tag-cache.bin` in the `Clef` app data dir, keyed by path, mtime, and file size, FNV-1a64 checksum, bounded to 50,000 entries / 16 MiB, atomic replace, corrupt-file safe fallback), `FolderScanner::scan_with_stamps`, and `PersistedState::tag_cache` (`#[serde(default = "default_tag_cache")]` = `true`), hydrating reopened libraries immediately and persisting dirty batches on workers.
- [x] M14.4 Split oversized `crates/audio-engine/src/tests.rs` (42 tests) and `crates/player-ui/src/tests.rs` (54 tests) into focused topic modules under `tests/` with zero lost coverage, fix the eager `idx - 1` underflow in `view.rs` `queue_drawer`, and add new M14 unit tests across core and UI.
- [x] M14.5 Evaluate optional `wgpu` backend, `-C target-cpu=x86-64-v3`, and PGO (report only — none enabled by default) on 5,000-track scroll at 1080p-window, 1440p HiDPI, and 4K HiDPI resolutions plus static-CRT binary size and portability.
- [x] M14.6 Pass all four `/rust-verify-loop` checks (162 tests, zero warnings, zero production `.unwrap()`/`.expect()`), rebuild standalone static-CRT `Clef.exe`, and update `docs/SPEC.md` and `docs/PLAN.md`.

## M14.5 — Profiling & Audit (measurement-only)

Ran a measurement-only pass on the post-M14 working tree (`main`) with zero production code, `Cargo.toml`, or `Cargo.lock` changes. Temporary release harnesses and the temporary `target/audit-bloat` build were removed afterward.

- **Environment:** AMD Ryzen 5 5600 (6C/12T), AMD Radeon RX 5700 XT, 32 GiB RAM, Windows 11 Pro (`10.0.26300`), non-elevated shell (`Administrator = False`), Rust stable `1.100.1` (`x86_64-pc-windows-msvc`), LLVM `23.1.5`.
- **Tooling availability:** `samply`, `cargo-flamegraph`, `xperf`, `wpa`, `cargo-bloat`, `ffmpeg`, `twiggy`, and `bloaty` are not installed. `wpr.exe` is present, but `wpr -start CPU` failed without elevation (`Error code: 0xc5585011` — *"Failed to enable the policy to profile system performance"*). CPU traces therefore could not be captured; release timing harnesses, live Win32/WMI process sampling, `llvm-size`, and an MSVC `/MAP` build (`clef.map`, 100% `.text` coverage across 12,203 unique addresses) were used without adding repository dependencies.

### 1. Frame & scroll profiling (`tiny-skia`, release, 60 frames after 5 warm frames)

Budgets: **60 Hz = `16.67 ms`**, **120 Hz = `8.33 ms`**. Scroll emitted zero Elm messages across every run.

| Tracks | Mode (physical px) | `upd` avg | `draw` avg / p95 / max | `shot` avg | `total` avg / p95 / max | 60 Hz (p95) | 120 Hz (p95) |
| --- | --- | ---: | ---: | ---: | ---: | :---: | :---: |
| 5,000 | `1060x680@1.0x` (`1060x680`) | `0.006 ms` | `0.60 / 0.91 / 0.97 ms` | `5.18 ms` | `5.78 / 6.19 / 6.76 ms` | PASS | PASS |
| 5,000 | `1920x1080@1.0x` (`1920x1080`) | `0.006 ms` | `0.23 / 0.30 / 0.37 ms` | `12.58 ms` | `12.82 / 13.81 / 16.20 ms` | PASS | MISS |
| 5,000 | `1707x960@1.5x` (`2561x1440`) | `0.016 ms` | `0.27 / 0.35 / 0.46 ms` | `18.45 ms` | `18.73 / 23.03 / 27.27 ms` | MISS | MISS |
| 5,000 | `2560x1440@1.0x` (`2560x1440`) | `0.017 ms` | `0.27 / 0.39 / 0.46 ms` | `20.43 ms` | `20.72 / 22.77 / 29.21 ms` | MISS | MISS |
| 5,000 | `1920x1080@2.0x` (`3840x2160`) | `0.019 ms` | `0.30 / 0.42 / 0.47 ms` | `37.30 ms` | `37.62 / 49.84 / 58.90 ms` | MISS | MISS |
| 5,000 | `3840x2160@1.0x` (`3840x2160`) | `0.018 ms` | `0.31 / 0.38 / 0.52 ms` | `41.75 ms` | `42.08 / 46.90 / 57.47 ms` | MISS | MISS |
| 20,000 | `1060x680@1.0x` (`1060x680`) | `0.006 ms` | `0.58 / 0.84 / 0.92 ms` | `5.35 ms` | `5.94 / 7.30 / 7.55 ms` | PASS | PASS |
| 20,000 | `1920x1080@1.0x` (`1920x1080`) | `0.007 ms` | `0.24 / 0.33 / 0.37 ms` | `12.81 ms` | `13.06 / 15.51 / 18.12 ms` | PASS | MISS |
| 20,000 | `1707x960@1.5x` (`2561x1440`) | `0.016 ms` | `0.27 / 0.44 / 0.53 ms` | `18.45 ms` | `18.74 / 20.70 / 26.50 ms` | MISS | MISS |
| 20,000 | `2560x1440@1.0x` (`2560x1440`) | `0.016 ms` | `0.28 / 0.37 / 0.44 ms` | `20.49 ms` | `20.79 / 22.21 / 29.63 ms` | MISS | MISS |
| 20,000 | `1920x1080@2.0x` (`3840x2160`) | `0.019 ms` | `0.29 / 0.40 / 0.50 ms` | `37.39 ms` | `37.70 / 50.44 / 57.48 ms` | MISS | MISS |
| 20,000 | `3840x2160@1.0x` (`3840x2160`) | `0.018 ms` | `0.32 / 0.43 / 0.55 ms` | `41.42 ms` | `41.75 / 46.39 / 56.91 ms` | MISS | MISS |

- **Virtualization check:** 5k and 20k tracks render in essentially identical time across every resolution.
- **Hotspot isolation (5k tracks, avg / p95 ms):**
  - `1920x1080@1.0x`: forward LRU miss `draw=0.25/0.44`, `total=13.01/15.87`; reverse LRU hit `draw=0.03/0.04`, `total=12.57/13.55`; cold full-viewport miss `draw=0.81/2.31`, `total=14.21/15.73`.
  - `1920x1080@2.0x` (4K): forward LRU miss `draw=0.30/0.43`, `total=37.37/45.32`; reverse LRU hit `draw=0.07/0.12`, `total=37.14/46.01`; cold full-viewport miss `draw=0.99/2.38`, `total=43.84/60.26`.
  - **Takeaway:** `tiny-skia` software rasterization (`shot`) accounts for **98–99.8%** of frame time at 1080p–4K; row shaping and layout (`draw`) are `0.03–0.32 ms` steady-state (`0.81–0.99 ms` on a full-viewport cold invalidation). Note that headless `screenshot()` also includes the full-frame framebuffer pixel pass, so live partial-damage presentation is lower when only small regions change, while full-list scrolling still repaints most of the viewport.

### 2. Audio & DSP profiling (`audio-engine`, release, 1024-frame `fill_frames` batches)

Synthetic ~10 s `44,100 Hz` fixtures. Asterisked codecs (`*`) use minimal silent packets (zero side-info MP3, minimal codebook OGG Vorbis, silent ICS AAC-LC), so their numbers represent container/framework upper-bound throughput rather than full entropy-coded real music. WAV, FLAC (verbatim blocks), and ALAC (uncompressed packets) carry full sine-wave PCM.

| Format (44.1 kHz input) | Output rate | Frames (`audio_secs`) | `open+dec` (x RT) | Steady `dec` (x RT) | `dec` ms / 10 s audio |
| --- | ---: | ---: | ---: | ---: | ---: |
| WAV PCM16 | `44,100 Hz` (1:1) | `441,000` (`10.00 s`) | `4,585.8x` | `4,707.0x` | `2.12 ms` |
| WAV PCM16 | `48,000 Hz` (sinc) | `480,000` (`10.00 s`) | `799.8x` | `805.0x` | `12.42 ms` |
| FLAC verbatim | `44,100 Hz` (1:1) | `442,368` (`10.03 s`) | `2,316.5x` | `2,346.5x` | `4.26 ms` |
| FLAC verbatim | `48,000 Hz` (sinc) | `481,489` (`10.03 s`) | `678.9x` | `703.7x` | `14.21 ms` |
| MP3 silent* | `44,100 Hz` (1:1) | `441,216` (`10.00 s`) | `1,011.8x` | `1,017.1x` | `9.83 ms` |
| MP3 silent* | `48,000 Hz` (sinc) | `480,236` (`10.00 s`) | `509.8x` | `508.1x` | `19.68 ms` |
| OGG Vorbis* | `44,100 Hz` (1:1) | `440,992` (`10.00 s`) | `1,839.6x` | `1,982.0x` | `5.05 ms` |
| OGG Vorbis* | `48,000 Hz` (sinc) | `479,992` (`10.00 s`) | `640.1x` | `657.7x` | `15.20 ms` |
| M4A AAC-LC* | `44,100 Hz` (1:1) | `441,344` (`10.01 s`) | `6,346.2x` | `6,148.9x` | `1.63 ms` |
| M4A AAC-LC* | `48,000 Hz` (sinc) | `480,375` (`10.01 s`) | `831.2x` | `868.3x` | `11.52 ms` |
| M4A ALAC | `44,100 Hz` (1:1) | `442,368` (`10.03 s`) | `4,703.6x` | `4,680.9x` | `2.14 ms` |
| M4A ALAC | `48,000 Hz` (sinc) | `481,489` (`10.03 s`) | `831.0x` | `834.3x` | `11.99 ms` |

10-band EQ throughput (`48 kHz`, `480,000` frames = `10.0 s`, median of 5 runs):

| EQ mode | Median / avg ms per 10 s | ns / frame | x real-time | % of 1 core |
| --- | ---: | ---: | ---: | ---: |
| Bypassed (`enabled = false`) | `1.580 / 1.580 ms` | `3.29 ns` | `6,330x` | `0.0158%` |
| 0 active bands (`enabled = true`) | `2.280 / 2.279 ms` | `4.75 ns` | `4,387x` | `0.0228%` |
| 3 active bands | `5.275 / 5.280 ms` | `10.99 ns` | `1,896x` | `0.0528%` |
| 10 active bands | `13.296 / 13.298 ms` | `27.70 ns` | `752x` | `0.1330%` |

- **Callback allocation check:** `callback_does_not_allocate_for_any_output_format` (all 12 sample formats, live EQ updates, and fades), `eq_callback_does_not_allocate_and_applies_live_updates`, and `replay_gain_scales_output_and_preserves_snapshot_volume_and_zero_allocations` all passed in release with **`0` allocations**.
- **Takeaway:** `SincResampler` adds ~`10 ms` per 10 s of audio (`~0.1%` of one CPU core). Even with all 10 EQ bands active, DSP uses `0.133%` of one core.

### 3. Cold scan, tag-cache & quick-filter benchmark (release, synthetic RIFF INFO WAVs)

| Tracks (layout) | Phase | Wall time | CPU time | Working Set / Peak WS / Private |
| --- | --- | ---: | ---: | --- |
| 5,000 (`250 × 20`) | Cold scan + list | `24.48 ms` | `15.62 ms` | `10.8 / 10.8 / 4.6 MiB` |
| 5,000 (`250 × 20`) | Cold parallel tag load (`BATCH=48`) + save (`946,024 B`) | `230.14 + 5.72 ms` | `500.00 ms` | `18.4 / 19.4 / 12.3 MiB` |
| 5,000 (`250 × 20`) | Warm reload (`5,000/5,000` hits; scan/load/lookup) | `27.69 ms` (`19.96 / 4.56 / 3.17`) | `31.25 ms` | `26.2 / 26.2 / 20.1 MiB` |
| 20,000 (`1,000 × 20`) | Cold scan + list | `96.66 ms` | `93.75 ms` | `21.4 / 31.9 / 15.2 MiB` |
| 20,000 (`1,000 × 20`) | Cold parallel tag load (`BATCH=48`) + save (`3,784,024 B`) | `947.22 + 16.55 ms` | `2,421.88 ms` | `45.3 / 50.3 / 39.2 MiB` |
| 20,000 (`1,000 × 20`) | Warm reload (`20,000/20,000` hits; scan/load/lookup) | `110.75 ms` (`78.76 / 18.07 / 13.92`) | `109.38 ms` | `78.2 / 78.2 / 72.8 MiB` |

Quick-filter latency (20 iterations per query; `PeakWS` stayed `31.9 MiB` on 5k and `98.7 MiB` on 20k):

| Query (5k / 20k matches) | 5k avg / p95 / max (CPU×20) | 20k avg / p95 / max (CPU×20) |
| --- | ---: | ---: |
| Miss `'zzzz_no_match'` (`0 / 0`) | `1.53 / 2.37 / 2.38 ms` (`46.9 ms`) | `6.16 / 7.54 / 8.01 ms` (`234.4 ms`) |
| Selective `'Album 042'` (`20 / 20`) | `1.40 / 1.40 / 1.42 ms` (`62.5 ms`) | `6.28 / 7.42 / 7.73 ms` (`250.0 ms`) |
| Broad `'Track 07'` (`250 / 1,000`) | `1.48 / 1.46 / 1.82 ms` (`46.9 ms`) | `6.48 / 7.56 / 7.59 ms` (`250.0 ms`) |
| Non-ASCII `'été'` (`500 / 2,000`) | `2.60 / 2.63 / 2.66 ms` (`78.1 ms`) | `11.65 / 13.14 / 15.49 ms` (`359.4 ms`) |
| Clear `''` (`5,000 / 20,000`) | `1.20 / 1.21 / 1.35 ms` (`46.9 ms`) | `6.02 / 6.20 / 6.38 ms` (`234.4 ms`) |

- **Takeaway:** Warm reload is **8.5× faster** than cold tag loading on both 5k (`27.69 ms` vs `235.86 ms`) and 20k (`110.75 ms` vs `963.77 ms`). Non-ASCII filtering is **1.9× slower** than ASCII because `contains_ignore_case` allocates a lowercase `String` per haystack field when the query contains non-ASCII characters (still `11.65 ms` avg at 20k tracks).

### 4. Live Windows `Clef.exe` idle CPU, wake-up & memory (RSS) audit

Tested release static-CRT `C:\slark\Clef.exe` against a 60 s silent `44.1 kHz` stereo WAV (`%APPDATA%\Clef\data\state.json` backed up and verified restored byte-for-byte via SHA-256 `BBE60BEEB1B99878DE2F2D88996BB8A32BFF3E791F0A75193DC60BE7EAA181FE`). Each window ran after a 3 s settle period. Context switches came from unlocalized `Win32_PerfRawData_PerfProc_Thread.ContextSwitchesPersec`.

| State (duration) | CPU ms | CPU % (1 core / system) | Threads | Working Set (peak) | Private Bytes | Context switches | `state.json` changed |
| --- | ---: | ---: | :---: | ---: | ---: | ---: | :---: |
| a. Idle stopped (`15.64 s`) | `0.0` | `0.000% / 0.000%` | `29–31` | `30.93 MiB` (`30.98`) | `9.15 MiB` | `0` (`0.0/s`) | `False` |
| b. Paused mid-track at `19.142 s` (`15.56 s`) | `0.0` | `0.000% / 0.000%` | `29–31` | `31.76 MiB` (`31.82`) | `9.49 MiB` | `1` (`0.1/s`) | `False` |
| c. Hidden to system tray (`15.58 s`) | `0.0` | `0.000% / 0.000%` | `29` | `31.75 MiB` (`31.82`) | `9.46 MiB` | `0` (`0.0/s`) | `False` |
| d1. Playing, EQ off (`15.55 s`) | `203.1` | `1.306% / 0.109%` | `30–32` | `31.77 MiB` (`31.82`) | `9.53 MiB` | `3,537` (`227.4/s`) | `False` |
| d2. Playing, EQ on, 10 bands (`15.52 s`) | `250.0` | `1.611% / 0.134%` | `31–33` | `31.70 MiB` (`31.74`) | `9.49 MiB` | `3,549` (`228.7/s`) | `False` |

- **Wake-up source audit:** Confirmed zero stray timers or polling when idle:
  - `main.rs` `clock` (`125 ms` `Message::Tick`) runs only while `playback == PlaybackState::Playing && closing.is_none()`.
  - `main.rs` `eq_flush` (`400 ms` `Message::EqFlush`) runs only while `eq_dirty && closing.is_none()` and clears `eq_dirty` after 1–2 ticks or on commit/toggle/preset/reset/hide.
  - `tray.rs` blocks on `GetMessageW`; `WM_TRAY_UPDATE_TIP` fires only when tooltip text changes.
  - `media.rs` blocks on `receiver.recv()`; `publish_media` fires only on transitions, 1 s playback boundaries, or user actions.
  - `engine.rs` pauses the stream after the 100 ms–1 s drain window and blocks indefinitely on `commands.recv()`.
- **Note:** Total resident process count stays `29–33` OS threads (mostly WASAPI/Tokio/winit/Win32 runtime pools), with zero idle wake-ups.

### 5. Binary size & dependency audit

- **Baseline static-CRT `Clef.exe` (`target/release/clef.exe`):** `8,323,584 B` (`7.94 MiB`), SHA-256 `755CE418C2818CD7B401CD48FD71AFA174D7E9F99358D8D150B1690BAEEF06DA`.
  - History: M9 `5,494,784 B` → M10 `6,765,056 B` (`+23.1%`) → M11 `8,028,160 B` (`+18.7%`) → M12 `8,048,128 B` (`+0.25%`) → M13 `8,227,840 B` (`+2.23%`) → M14 `8,323,584 B` (`+1.16%`).
- **PE sections (`llvm-size -A`):** `.text` `6,884,752 B` (`82.7%`), `.rdata` `1,225,284 B` (`14.7%`), `.pdata` `113,832 B`, `.reloc` `38,172 B`, `.rsrc` `32,336 B`, `.data` `26,112 B`, `.fptable` `256 B` (total `8,320,744 B` before PE alignment).
- **Top 20 defining crates by linked `.text` (`clef.map`, `6,884,752 / 6,884,752 B` covered; exact match to `Clef.exe`):**
  1. `rustfft` — `692,474 B` (`10.06%` `.text`, `8.32%` exe) — **gated solely on `symphonia/opt-simd`** (`opt-simd-avx`/`sse`/`neon` → `rustfft/{avx,sse,neon}`).
  2. `core` — `570,479 B` (`8.29%` `.text`)
  3. `zune_jpeg` — `477,415 B` (`6.93%` `.text`) — **both `0.4.21` (64 syms, via `resvg`) and `0.5.17` (404 syms, via `image`) are linked**.
  4. `harfrust` — `364,707 B` (`5.30%` `.text`)
  5. `lofty` — `294,863 B` (`4.28%` `.text`)
  6. `skrifa` — `266,960 B` (`3.88%` `.text`)
  7. `image_webp` — `255,544 B` (`3.71%` `.text`) — embedded WebP album covers only (`player-ui` enables `image/webp`).
  8. `zeno` — `210,250 B` (`3.05%` `.text`)
  9. `clef` — `208,512 B` (`3.03%` `.text`)
  10. `std` — `203,171 B` (`2.95%` `.text`)
  11. `alloc` — `188,914 B` (`2.74%` `.text`)
  12. `tiny_skia` — `185,032 B` (`2.69%` `.text`)
  13. `usvg` — `174,446 B` (`2.53%` `.text`)
  14. `tokio` — `156,345 B` (`2.27%` `.text`)
  15. `read_fonts` — `151,722 B` (`2.20%` `.text`)
  16. `rustybuzz` — `147,409 B` (`2.14%` `.text`)
  17. `image` — `127,741 B` (`1.86%` `.text`)
  18. `audio_engine` — `120,160 B` (`1.75%` `.text`)
  19. `iced_winit` — `117,780 B` (`1.71%` `.text`)
  20. `iced_widget` — `117,671 B` (`1.71%` `.text`)
- **Top 20 individual functions by linked `.text` (`clef.map`, abbreviated mangled names):**
  1. `94,941 B` (`1.38%`) `lofty::id3::v2::read::read_all_frames_into_list`
  2. `68,096 B` (`0.99%`) `iced_winit::run_instance<Application>`
  3. `51,817 B` (`0.75%`) `lofty::probe::Probe<BufReader<File>>::...`
  4. `45,440 B` (`0.66%`) `iced_graphics::image::load`
  5. `44,624 B` (`0.65%`) `skrifa::outline::glyf::hint::engine::dispatch::Engine::run`
  6. `44,000 B` (`0.64%`) `image_webp::lossy::Vp8Decoder::...`
  7. `42,544 B` (`0.62%`) `clef::view::view`
  8. `39,280 B` (`0.57%`) `iced_tiny_skia::Renderer::draw`
  9. `38,144 B` (`0.55%`) `zeno::mask::Mask::...`
  10. `34,592 B` (`0.50%`) `harfrust::hb::ot_shape_plan::hb_ot_shape_plan_t::new`
  11. `33,552 B` (`0.49%`) `zeno::path_data::apply`
  12. `29,493 B` (`0.43%`) `rustybuzz::hb::ot_shape::shape_internal`
  13. `29,429 B` (`0.43%`) `zune_jpeg::mcu::JpegDecoder::...`
  14. `29,088 B` (`0.42%`) `zeno::scratch::Inner::apply`
  15. `25,738 B` (`0.37%`) `resvg::render::render_nodes`
  16. `25,104 B` (`0.36%`) `clef::main`
  17. `24,768 B` (`0.36%`) `harfrust::hb::aat::AatCache::new`
  18. `22,828 B` (`0.33%`) `resvg::filter::apply_inner`
  19. `22,827 B` (`0.33%`) `rustfft::sse::sse_common::sse_fft_helper_outofplace_unroll2x`
  20. `22,827 B` (`0.33%`) `rustfft::sse::sse_common::sse_fft_helper_immut_unroll2x`
  (Also just behind top 20: `usvg::text::convert` `22,791 B`, `rustfft::sse::sse_common::sse_fft_helper_inplace_unroll2x` `22,756 B`, `symphonia_format_isomp4::atoms::stsd::StsdAtom::read` `22,624 B`, `cosmic_text::font::Font::new` `22,304 B`.)

- **Duplicate crates (`cargo tree -d --workspace`, 13 groups):**

| Crate | Versions | Root dependency paths | Classification |
| --- | --- | --- | --- |
| `bitflags` | `1.3.2` / `2.13.2` | `png 0.17` (`tiny-skia`/`resvg`) vs `iced`/`symphonia`/`png 0.18`/`rustybuzz` | Locked transitively |
| `font-types` | `0.10.1` / `0.12.7` | `harfrust`/`skrifa 0.37` vs `skrifa 0.50` (`swash`) via `cosmic-text` | Locked transitively |
| `kurbo` | `0.10.4` / `0.11.3` | `iced_tiny_skia 0.14.1` vs `usvg`/`resvg 0.45.1` | Locked transitively |
| `miniz_oxide` | `0.8.9` / `0.9.1` | `png 0.17`/`0.18` vs `flate2` (`lofty`, `usvg`) | Locked transitively |
| `png` | `0.17.16` / `0.18.1` | `tiny-skia`/`resvg` vs `image 0.25.10` | Locked transitively (avoidable only via dropping `resvg` or `image/png`) |
| `read-fonts` | `0.35.0` / `0.47.0` | `harfrust`/`skrifa 0.37` vs `skrifa 0.50` (`swash`) | Locked transitively |
| `rustc-hash` | `1.1.0` / `2.1.5` | `cosmic-text 0.15.0` vs `iced_*` | Locked transitively |
| `skrifa` | `0.37.0` / `0.50.0` | `cosmic-text 0.15.0` vs `swash 0.2.11` | Locked transitively |
| `syn` | `2.0.119` / `3.0.10` | `windows-*`/`zerocopy-derive` vs `serde`/`thiserror`/`lofty`/`bytemuck` | Locked transitively (proc-macro only, 0 runtime bytes) |
| `windows-link` | `0.2.1` / `0.101.0` | `windows-sys 0.61` vs `dirs-sys 0.5` (`directories 6`) | Locked transitively |
| `windows-sys` | `0.52.0` / `0.61.2` / `0.101.0` | `winit 0.30.13` vs `player-ui`/`rfd`/`softbuffer` vs `dirs-sys 0.5` | Locked transitively (FFI bindings, minimal codegen) |
| `zune-core` | `0.4.12` / `0.5.5` | `zune-jpeg 0.4.21` (`resvg`) vs `zune-jpeg 0.5.17` (`image`) | Locked transitively |
| `zune-jpeg` | `0.4.21` / `0.5.17` | `resvg 0.45.1` (default features) vs `image 0.25.10` | Locked transitively (both linked in `Clef.exe`; only avoidable if `resvg` or `image/jpeg` removed) |

### 6. Evidence-backed M15 recommendation

**Ranked candidate M15 items (gain vs complexity/binary-size cost):**

1. **Optional `wgpu` build flag (`--features iced/wgpu`):** **GO (opt-in only, keep `tiny-skia` default).**
   - Fresh M14.5 data confirms `tiny-skia` **misses 60 Hz at 1440p and 4K** (`p95 = 20.7–23.0 ms` at 1440p, `46.4–50.4 ms` at 4K; `98–99.8%` rasterization) and misses 120 Hz at 1080p (`p95 = 13.8–15.5 ms`). In M14's Tier-2 evaluation, `wgpu` delivered **1.49× faster frames at 1440p (`13.75 ms`, passes 60 Hz)** and **1.56× at 4K (`26.68 ms`)**, even including GPU-to-CPU screenshot readback. Keep it opt-in because it adds `+2.89 MB` (`+34.7%`, `11.21 MB` total) and GPU driver requirements.
2. **Test removing/narrowing `symphonia/opt-simd` (`rustfft`):** **GO (small experiment worth measuring in M15).**
   - `rustfft` is the **#1 largest crate in `Clef.exe` at `692,474 B` (`10.06%` of `.text`, `8.32%` of exe)** and is gated solely on `symphonia/opt-simd` (`opt-simd-avx`/`sse`/`neon`). Verify decode CPU on *real* entropy-coded MP3/OGG/AAC tracks first; if CPU stays <1–2% of one core without `opt-simd` (or with `opt-simd-sse` only), removing AVX/NEON kernels can save **~300–690 KB** with zero feature loss.
3. **Evaluate dropping `image/webp` (optional small size trim):** **CONDITIONAL (low priority).**
   - `image_webp` adds `255,544 B` (`3.71%` of `.text`) solely for embedded WebP album covers. Only drop if WebP cover art is not needed; otherwise keep.
4. **Non-ASCII quick-filter optimization (`contains_ignore_case`):** **LOW PRIORITY / optional.**
   - Avoids per-field `String` allocation on non-ASCII queries (`11.65 ms` vs `6.02–6.48 ms` at 20k tracks). Worth a tiny patch only if touching `library.rs` anyway, since `11.65 ms` is already under one 60 Hz frame.

**Explicit Go / No-Go verdicts:**

- **PGO (Profile-Guided Optimization): NO-GO.** M14 measured `1–4.7%` *slower* frames on pixel-fill-bound `tiny-skia`, `+184 KB` (`+2.2%`) larger binary, and complex multi-pass CI with 2,004 missing-function warnings.
- **Optional `wgpu` backend: GO (opt-in feature flag only; keep `tiny-skia` default).** Only tested change that actually fixes 1440p/4K HiDPI scroll frame budgets while preserving compact `7.94 MiB` portable default builds.
- **`-C target-cpu=x86-64-v3`: NO-GO.** Only `1.2–2.6%` faster frames at the cost of breaking pre-Haswell x64 CPUs; not worth a separate build target.
- **Hotspots from traces/bloat map:**
  - `tiny-skia` software fill (`98–99.8%` of 1080p–4K scroll time) → addressed by opt-in `wgpu` above, not Rust micro-tuning.
  - `rustfft` (`692 KB`, `10.06%` `.text`) → evaluate `symphonia/opt-simd` narrowing in M15 (Item 2 above).
  - `zune_jpeg` duplicate (`0.4.21` + `0.5.17`) & `png` duplicate (`0.17` + `0.18`) → locked by `resvg 0.45.1` defaults (pulled by `iced_tiny_skia`); only removable if `iced` upgrades `resvg` or removes default codecs.
  - `lofty` (`295 KB`), `harfrust` (`365 KB`), `skrifa` (`267 KB`), `zeno` (`210 KB`) → core tag/text-shaping/glyph functionality; do not touch.

**Explicitly skip (already meets targets):**
- **Idle CPU, timers, tray, and SMTC wake-ups:** `0.000%` CPU and `0–1` context switches across 15 s stopped, paused mid-track, and hidden-to-tray windows.
- **Audio decode, `SincResampler`, 10-band EQ, and callback allocation safety:** 508×–6,149× real-time synthetic throughput, `0.133%` of one core for 10 active EQ bands, `1.31–1.61%` of one core live WASAPI playback (EQ off vs on), and `0` callback allocations across all 12 sample formats.
- **Virtualized list layout, `shape_fitted_with` caching, and 5k→20k scaling:** `draw` is `0.03–0.32 ms` steady-state (`0.81–0.99 ms` full cold invalidation) and flat between 5k and 20k tracks.
- **Folder scanning & `TagCache`:** `27.7 ms` (5k) / `110.8 ms` (20k) warm reload (8.5× faster than cold tag loading); ASCII filtering is `1.2–1.5 ms` (5k) / `6.0–6.5 ms` (20k).
- **Working set / RSS:** `30.9–31.8 MiB` WS (`9.2–9.5 MiB` private) live; well within desktop budgets.

## M15 — Opt-in wgpu backend, Symphonia SIMD audit, and release v0.3.0

- [x] M15.1 Add opt-in Cargo feature `wgpu = ["iced/wgpu"]` in `crates/player-ui/Cargo.toml` (keeping default builds strictly `tiny-skia` only via `iced_renderer 0.14.0` fallback renderer when enabled), verify `cargo tree` isolation, `cargo check`/`clippy -p player-ui --features wgpu --all-targets`, and document the build flag in `README.md` and `docs/SPEC.md`.
- [x] M15.2 Audit `symphonia/opt-simd` (`rustfft v6.4.1`, `692,474 B` / `10.06%` `.text`): leave `opt-simd` unchanged because no real entropy-coded MP3, OGG Vorbis, or M4A AAC-LC fixtures are available locally, and confirm release `allocation_counter` tests report `0` allocations across all 12 sample formats.
- [x] M15.3 Bump `[workspace.package] version` to `0.3.0` in `Cargo.toml`, update `README.md`, `docs/SPEC.md`, and `docs/PLAN.md`, pass all four `/rust-verify-loop` checks (162 passed, 1 ignored, zero warnings), and rebuild standalone static-CRT `Clef.exe`.
- [x] M15.4 Commit M12–M15 changes on `main`, tag `v0.3.0`, push `main` and the tag, and publish the GitHub release with default `tiny-skia` `Clef.exe` attached.

### M15 audit & measurements

- **`Cargo.lock` note:** Exposing `wgpu = ["iced/wgpu"]` caused Cargo to lock 29 dormant optional `wgpu 27.0.1` backend crates (`ash`, `glow`, `glutin_wgl_sys`, `gpu-allocator`, `metal`, `windows 0.58.0`, etc.) so `--locked --features wgpu` stays reproducible. Zero existing crates were upgraded, and `cargo tree -p player-ui -i wgpu` emits `warning: nothing to print.` on default builds.
- **`symphonia/opt-simd` local fixture audit:** `C:\MUsic` contains 578 `.flac` files and zero `.mp3`, `.ogg`, or `.m4a` tracks. The only `.mp3` files found are silent synthetic smoke-test fixtures in `%TEMP%\slark*`, the only `.m4a` files are 3 small Steam UI chimes (23–54 KB), zero `.ogg` Vorbis files exist locally, and no encoders (`ffmpeg`, `lame`, `oggenc`, `qaac`, `sox`) are installed. Registry inspection of `symphonia 0.6.1` confirmed only `symphonia-codec-vorbis` and `symphonia-codec-aac` call `symphonia_core::dsp::mdct::Imdct` (`rustfft`); `mp3`, `flac`, and `alac` do not. Per the M15 rule against relying on silent synthetic fixtures, `opt-simd` was left unchanged.
- **Release `allocation_counter` check:** `cargo test --release -p audio-engine allocation` (`replay_gain_scales_output_and_preserves_snapshot_volume_and_zero_allocations`) and `cargo test --release -p audio-engine allocate` (`callback_does_not_allocate_for_any_output_format`, `eq_callback_does_not_allocate_and_applies_live_updates`) all passed with `0` allocations.
- **Static-CRT Windows binaries (`-C link-arg=/SUBSYSTEM:WINDOWS -C link-arg=/ENTRY:mainCRTStartup -C target-feature=+crt-static`):**

| Build | Size | Delta vs M14 baseline | SHA-256 |
| --- | ---: | ---: | --- |
| M14 baseline (`tiny-skia`, `v0.2.0`) | `8,323,584 B` (`7.94 MiB`) | — | `755CE418C2818CD7B401CD48FD71AFA174D7E9F99358D8D150B1690BAEEF06DA` |
| M15 opt-in `--features wgpu` (`v0.3.0`) | `11,210,240 B` (`10.69 MiB`) | `+2,886,656 B` (`+34.68%`) | `9687BC0D2DDACA5BF57F08E5925A3D1A145FAA1340E36221DAB5DCB0F7B5CC79` |
| M15 default `tiny-skia` (`C:\slark\Clef.exe`, `v0.3.0`) | `8,323,584 B` (`7.94 MiB`) | `0 B` (`0.00%`) | `C3D357F2620EC2AAD4329A43CD1F560D29E3738153FC6F2CDE551BA9EC130678` |

- **Explicitly skipped (NO-GO / already meets targets):** PGO, `-C target-cpu=x86-64-v3`, dropping `image/webp`, and refactoring idle timers, tray, SMTC, EQ/resampler/callback, virtualized lists, `FolderScanner`, `TagCache`, or non-ASCII filtering.

### Performance Optimization Strategy

- **Tier 1 (implemented in M11–M14):** Eliminate Elm message churn and positional `Paragraph` thrashing during scrolling via custom viewport-virtualized widgets; eliminate full-window `tiny_skia::Mask` clip-mask clears via cached width-fitted `Shaping::Auto` paragraphs; reuse row scratch buffers, static SVG/label tables, and cached captions/timestamps; retain intra-root tags and skip idle-tick allocations; parallelize cold tag batches (2–4 threads with cancellation); persist optional mtime+size-keyed `tag-cache.bin` (20k tracks: `3,128,914 B`, `save=15.95 ms`, `load=28.07 ms`, `lookup=4.29 ms` in release); optimize the native-rate decode, ringbuf batch push, output loop, EQ band compaction/dirty-check, `fs::read_dir` scanner, and O(1) queue index map; compile the audio, CPU rendering, text, and UI hot crates at `opt-level = 3`.
- **Tier 2 M14 evaluation (measured, NOT enabled by default; Ryzen 5 5600 / RX 5700 XT, 60 warm 5,000-track scroll frames):**

| Configuration | Static-CRT size | Delta vs baseline | `1060x680@1.0x` (draw / draw+shot) | `1440p@1.5x` (draw / draw+shot) | `4K@2.0x` (draw / draw+shot) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Baseline (`tiny-skia`, `x86-64`) | `8,322,560` B | — | `0.71` / `6.16 ms` | `0.50` / `20.48 ms` | `0.54` / `41.64 ms` |
| Optional `wgpu` (`--features iced/wgpu` + fallback) | `11,209,728` B | `+2,887,168` B (`+34.7%`) | `0.68` / `4.88 ms` (`1.26x`) | `0.42` / `13.75 ms` (`1.49x`) | `0.46` / `26.68 ms` (`1.56x`) |
| `-C target-cpu=x86-64-v3` | `7,862,784` B | `-459,776` B (`-5.5%`) | `0.71` / `6.01 ms` (`-2.4%`) | `0.49` / `20.23 ms` (`-1.2%`) | `0.54` / `40.55 ms` (`-2.6%`) |
| PGO (`profile-use`, `tiny-skia`) | `8,506,880` B | `+184,320` B (`+2.2%`) | `0.68` / `6.22 ms` (`+1.0%`) | `0.48` / `21.38 ms` (`+4.4%`) | `0.53` / `43.60 ms` (`+4.7%`) |

- **Recommendation:** Keep default `tiny-skia` + `x86-64` without PGO for compact size (~7.94 MiB) and universal CPU/GPU portability. Offer `wgpu` only as an opt-in build flag (`--features iced/wgpu`) for 1440p/4K HiDPI users — it is the only option delivering a meaningful speedup (1.49x at 1440p, 1.56x at 4K even including synchronous GPU-to-CPU screenshot readback) at the cost of +2.75 MiB and GPU driver dependencies. Skip `x86-64-v3` (1–3% gain, breaks pre-Haswell CPUs) and skip PGO (slightly slower on pixel-fill-bound `tiny-skia`, +2.2% size, complex multi-pass CI, 2,004 missing-function warnings).

## M16 — Playlist search and track navigation

- [x] M16.1 Refresh filtered playlists as tags arrive, preserving playlist order and keeping the upcoming track in sync. Skip unnecessary lowercase conversions in search.
- [x] M16.2 Show a one-click clear action when the quick filter contains text.
- [x] M16.3 Let listeners jump to the current track from the artwork or Ctrl/Cmd+J without changing the filter, queue, or playback.
- [x] M16.4 Verify the v0.3.1 workspace, build the standalone Windows executable, and publish the tagged release on GitHub.

## M17 — Gapless ReplayGain boundary sync and centralized audio formats

- [x] M17.1 Carry the preloaded track's ReplayGain multiplier in `AudioCommand::PreloadNext { path, replay_gain }`, switch combined `volume * replay_gain` atomically at the exact gapless boundary frame in `Output::render` with zero callback allocations or boundary fade, update buffered gain on same-path preload refreshes and `SetVolume`, and keep `Player::preload()` synced on `ReplayGainMode` changes and late tag/cover updates.
- [x] M17.2 Centralize supported and playable audio extensions (`AudioFormat`, `PLAYABLE_EXTENSIONS`, `BROWSABLE_EXTENSIONS`, `is_browsable_path`, `is_playable_path`, `is_opus_path`, `format_label`) in `crates/player-core/src/formats.rs` and reuse them across `player-core`, `audio-engine`, and `player-ui` with `.opus` remaining browsable-only.

## M18 — Quick-filter, intra-root drop, and bounded tag cache eviction

- [x] M18.1 Guard `contains_ignore_case` against empty needles, replace per-field non-ASCII `to_lowercase()` allocations with streaming Unicode lowercase matching (keeping the zero-allocation ASCII fast path), and cache `filter_query` on `Library` via `set_filter` / `clear_filter` so metadata batches do not re-trim or re-lowercase the active filter.
- [x] M18.2 Preserve the active library root in `Message::ExternalDrop` for playable tracks that are already in the current listing (clearing the filter and revealing the track) or under another subfolder of `Library::root` (via `folder_for_track` / `select_folder_for_track` reusing cached tags and scan stamps), keeping existing behavior for outside paths, playlists, and folders.
- [x] M18.3 Replace cliff eviction of `Library::tags` in `Player::install` with `prune_cached_tags` across both `same_root` folder switches and playlist loads, retaining the active track and entries belonging to the newly installed listing while pruning only excess over `MAX_CACHED_TAGS`.

## M19 — CI/release workflows and `symphonia/opt-simd` audit

- [x] M19.1 Add `.github/workflows/ci.yml` (`push` to `main` / `pull_request`, cross-platform matrix `windows-latest`, `ubuntu-latest`, `macos-latest` with `fail-fast: false`, `pkg-config`/`libasound2-dev`/`libdbus-1-dev` on Linux, `rustup show` from `rust-toolchain.toml`, `Swatinem/rust-cache@v2`, workspace `check`/`clippy -D warnings`/`test`, plus Windows `fmt` and `player-ui --features wgpu` `check`/`clippy`) and `.github/workflows/release.yml` (`v*` tags building static-CRT `Clef.exe` and `Clef-wgpu.exe` plus LF `SHA256SUMS.txt` via `softprops/action-gh-release@v3`), keeping dependencies unchanged and documenting both briefly in `README.md`.
- [x] M19.2 Audit `symphonia/opt-simd` (`rustfft v6.4.1`, `692,474 B` / `10.06%` `.text`): confirm no real (non-silent) OGG Vorbis or full-length M4A AAC-LC fixtures or local encoders exist (`C:\MUsic` has 591 `.flac` files; only 5 tiny 9–54 KB Steam UI chime `.m4a` files exist), confirm `symphonia-core 0.6.1` falls back to scalar `dsp::fft::no_simd` without `opt-simd*`, confirm all 4 release `allocation_counter` tests report `0` callback allocations, and leave `opt-simd` unchanged until real local fixtures are available.

## M20 — Compact minimum-height sidebar, track-list column sorting, and sidecar cover art

- [x] M20.1 Fix minimum-height sidebar layout in `crates/player-ui/src/view.rs` so the folder tree stays comfortably scrollable at `800×490` without degrading `1060×680`, and add a headless layout test asserting usable folder-tree height at both sizes.
- [x] M20.2 Add clickable `#`, `TITLE`, `ARTIST`, `FORMAT`, and `TIME` track-list column sorting (`Default` / `Ascending` / `Descending` with subtle active indicator) across `player-core` and `player-ui`, preserving explicit playlist order until sorted, keeping `QueueManager`/`PreloadNext`/`CancelPreload` aligned, re-applying active sort on late tag batches, and adding unit tests for missing metadata, natural ties, direction toggling, and queue/preload sync.
- [x] M20.3 Add case-insensitive sidecar album artwork fallback (`cover`/`folder`/`front`/`album` × `.jpg`/`.jpeg`/`.png`/`.webp`, bounded by `MAX_COVER_BYTES`) in `crates/player-core/src/metadata.rs` when no embedded picture fits, running exclusively on worker threads through the existing 24-cover LRU `image::Handle` cache and `souvlaki` temp PNG bridge, with unit tests for embedded priority, sidecar fallback, oversized rejection, and missing files.
- [x] M20.4 Run light optimization pass on touched files, verify zero-message scrolling, pass all four `rust-verify-loop` checks, update `docs/SPEC.md` and `docs/PLAN.md` handoff log, and generate the next 3-improvement prompt.

## M21 — Play Next Previous fix, shared sidecar cover cache, and track-list hover highlight

- [x] M21.1 Fix `QueueManager::prev_track` / `peek_previous` after `Play Next` so `RepeatMode::Off` and `RepeatMode::All` return to `self.position` without skipping the prior track or clearing `current_override` when returning `None` (preserving `RepeatMode::One` behavior), with regression tests.
- [x] M21.2 Expose `CoverKey` (`Embedded` / `Sidecar { path, stamp }`) and directory caching in `player-core` `MetadataCache`, and share decoded sidecar `CachedCover` handles in a bounded LRU inside `player-ui/src/library.rs` with invalidation and priority tests.
- [x] M21.3 Add `hovered: Option<usize>` row hover highlight to virtualized `TrackList` (`crates/player-ui/src/lists.rs`) with zero Elm messages on hover and scroll, plus headless `UserInterface` tests verifying redraw requests, clearing, and pixel changes.
- [x] M21.4 Run light optimization audit on touched files, verify zero-message scroll/hover, pass all four `rust-verify-loop` checks plus `player-ui --features wgpu` `check`, update `docs/SPEC.md` and `docs/PLAN.md` handoff log, and generate the next 3-improvement prompt.

## M22 — Windows SMTC cover path normalization, Cover tag-diff guard, and borrowed queue iteration

- [x] M22.1 Normalize Windows `cover_file_url` paths for `souvlaki 0.9.3`'s `StorageFile::GetFileFromPathAsync` (strip `\\?\` / convert `\\?\UNC\` to `\\`, normalize `/` to `\`, collapse duplicate `\` and `.`/`..`, keep spaces/`#`/`%`/Unicode raw, and retain RFC 8089 percent-encoding on non-Windows) with cross-platform unit tests in `crates/player-ui/src/tests/desktop.rs`.
- [x] M22.2 Guard `Message::Cover` in `crates/player-ui/src/main.rs` so unchanged `TrackMetadata` skips `tags.insert`, `list_revision` bump (`TrackRowCache` invalidation), `sync_replay_gain`, and `refilter` while still caching covers and retrying pending preloads, with unit tests in `crates/player-ui/src/tests/library.rs`.
- [x] M22.3 Add borrowed `QueueManager::upcoming_iter` in `crates/player-core/src/queue.rs` (reused by `upcoming_take`), switch `queue_drawer` in `crates/player-ui/src/view.rs` to iterate borrowed `(&Path, QueueEntryKind)` entries without cloning `PathBuf`s or untagged filenames, and add unit tests in `crates/player-core/src/queue/tests.rs`.
- [x] M22.4 Run light optimization audit on touched files, verify zero-message scroll/hover, pass all four `rust-verify-loop` checks plus `player-ui --features wgpu` `check`, update `docs/SPEC.md` and `docs/PLAN.md`, and generate the next 3-improvement prompt.

## M23 — Negative sidecar dir cache, buffered preload replacement, and scroll-accurate list hover

- [x] M23.1 Fix broken negative sidecar directory caching in `MetadataCache::resolve_track` and `read_track_with_dir_cache` (`crates/player-core/src/metadata.rs`, `crates/player-core/src/metadata/tests.rs`) so folders without sidecar art are scanned once per directory mtime while still detecting added sidecars and falling back on deleted/stale cached candidates.
- [x] M23.2 Replace already-buffered preloaded successors in `Pipeline::apply(AudioCommand::PreloadNext)` (`crates/audio-engine/src/pipeline.rs`, `crates/audio-engine/src/tests/pipeline.rs`) by sharing `discard_preload` with `CancelPreload`, discarding obsolete successor PCM even if opening the replacement fails, and keeping gapless playback contiguous with zero callback allocations.
- [x] M23.3 Derive painted hover rows in `TrackList::draw` and `FolderTree::draw` (`crates/player-ui/src/lists.rs`, `crates/player-ui/src/tests/lists.rs`) from `cursor.position_over(*viewport)` (suppressing `TrackList` hover when `context_menu` is open), syncing `state.hovered` via `Cell<Option<usize>>` so wheel scrolls and list mutations stay accurate with zero Elm messages.
- [x] M23.4 Run light optimization audit on touched files, verify release `allocation_counter` tests (`0` allocations across all 12 sample formats), pass all four `rust-verify-loop` checks plus `player-ui --features wgpu` `check`, update `docs/SPEC.md` and `docs/PLAN.md`, and generate the next 3-improvement prompt.

## M24 — Cached install ReplayGain/preload sync, duplicate-safe queue remap, and shared Win32 path normalization

- [x] M24.1 Run `load_batch(0)` before `preload()` in `Player::install` (`crates/player-ui/src/library.rs`) so fully `TagCache`-hydrated listings send only the sorted `PreloadNext`, and call `sync_replay_gain()` after cached tags are hydrated, with unit tests in `crates/player-ui/src/tests/library.rs`.
- [x] M24.2 Remap `QueueManager::replace_range` (`crates/player-core/src/queue.rs`) through per-path `VecDeque<usize>` index queues so playlists with duplicate paths keep custom Queue Drawer order and shuffle history on pure reorders, with unit tests in `crates/player-core/src/queue/tests.rs`.
- [x] M24.3 Extract `normalize_windows_path` from `windows_cover_url` (`crates/player-ui/src/media.rs`) and reuse it in `reveal_track_in_os` (`crates/player-ui/src/main.rs`), and clear `CoverTempFile` on write failure, with unit tests in `crates/player-ui/src/tests/desktop.rs`.
- [x] M24.4 Run light optimization audit on touched files, verify zero-message scroll/hover, pass all four `rust-verify-loop` checks plus `player-ui --features wgpu` `check`, update `docs/SPEC.md` and `docs/PLAN.md`, and generate the next 3-improvement prompt.

## M25 — Sidecar epoch invalidation, CoverTempFile delete retry, and precomputed sort keys

- [x] M25.1 Track a root epoch (`AtomicU64` + `SidecarCoverCache`) in `crates/player-ui/src/library.rs` incremented on `!same_root` in `Player::install` without blocking `update()`, clearing stale sidecar LRU entries lazily on worker access and skipping `put` when a stale worker's epoch no longer matches, with tests in `crates/player-ui/src/tests/library.rs`.
- [x] M25.2 Track `CoverTempFile` on-disk vs published state (`CoverFileState`) in `crates/player-ui/src/media.rs` so non-`NotFound` `fs::remove_file` failures suppress `active_url()` while retrying deletion on the next `clear()` / `Drop`, and `ErrorKind::NotFound` clears state cleanly, with tests in `crates/player-ui/src/tests/desktop.rs`.
- [x] M25.3 Precompute per-row sort keys (`SortRow` / `SortKey` with borrowed `&str` / `Cow<'_, str>`) once in `sort_rows` (`crates/player-ui/src/library.rs`) to eliminate O(n log n) `display_title`/`format_label`/filename lookups while keeping identical ordering semantics, with extended unit tests in `crates/player-ui/src/tests/library.rs`.
- [x] M25.4 Run light optimization audit on touched files, verify zero-message scroll/hover, pass all four `rust-verify-loop` checks plus `player-ui --features wgpu` `check`, update `docs/PLAN.md`, and generate the next 3-improvement prompt.

## M26 — Reconnect generation sync, blank tag normalization, and scan stamp reuse

- [x] M26.1 Keep `Pipeline.generation` synchronized with `AudioEngine.generation` when stream auto-reconnect fails on `Play` / `Restart` (`crates/audio-engine/src/pipeline.rs`, `crates/audio-engine/src/engine.rs`, `crates/audio-engine/src/tests/engine.rs`).
- [x] M26.2 Normalize empty/whitespace-only `title`/`artist`/`album` tags in `parse_track` and UI/media/tray display fallbacks (`crates/player-core/src/metadata.rs`, `crates/player-core/src/metadata/tests.rs`, `crates/player-ui/src/library.rs`, `crates/player-ui/src/lists.rs`, `crates/player-ui/src/view.rs`, `crates/player-ui/src/media.rs`, `crates/player-ui/src/main.rs`, `crates/player-ui/src/tray.rs`, `crates/player-ui/src/tests/`).
- [x] M26.3 Reuse scanned `Library::stamps` in `read_metadata_batch_cached` for folders while keeping fresh `FileStamp::from_path` for playlists and missing entries (`crates/player-ui/src/library.rs`, `crates/player-ui/src/tests/library.rs`).
- [x] M26.4 Run light optimization audit on touched files, verify zero-message scroll/hover and release `allocation_counter` (`0` allocations across 12 formats), pass all four `rust-verify-loop` checks plus `player-ui --features wgpu` `check`, update `docs/PLAN.md`, and generate the M27 prompt.

## M27 — Resilient stream rebuild, RepeatMode::One Play Next override, and playlist stamp reuse

- [x] M27.1 Make `Pipeline::rebuild` resilient to unreadable `current`/`next` tracks, initialize `Writer::with_shared` directly at `new_rate`, and always publish synchronized `Status` on reconnect (`crates/audio-engine/src/pipeline.rs`, `crates/audio-engine/src/tests/pipeline.rs`, `crates/audio-engine/src/tests/engine.rs`).
- [x] M27.2 Honor `RepeatMode::One` when a `Play Next` override (`current_override`) is active in `QueueManager` (`crates/player-core/src/queue.rs`, `crates/player-core/src/queue/tests.rs`).
- [x] M27.3 Add `Playlist::load_with_stamps`, reuse collected stamps in `Listing::from_playlist`, store them in `Library::playlist_stamps` without overwriting root `Library::stamps`, and pass them from `Player::load_batch` (`crates/player-core/src/playlist.rs`, `crates/player-core/src/playlist/tests.rs`, `crates/player-ui/src/library.rs`, `crates/player-ui/src/tests/library.rs`).
- [x] M27.4 Run light optimization audit on touched files, verify zero-message scroll/hover and release `allocation_counter` (`0` allocations across all 12 formats), pass all four `rust-verify-loop` checks plus `player-ui --features wgpu` `check`, update `docs/SPEC.md` and `docs/PLAN.md`, and generate the M28 prompt.

## Handoff Log

- **2026-12-22 — M1.1–M1.2.** The workspace uses owned paths and absolute `Duration` positions. The audio crate defines messages and errors only.
  Run `cargo run -p player-ui` to open the Iced 0.14.0 placeholder. All four Cargo checks passed. A headless test verified the title and dark theme, but visual inspection was interrupted.
  Context7 and Cargo checks covered `lofty` 0.26.0, `symphonia` 0.6.1, `cpal` 0.18.2, `ringbuf` 0.6.0, `rfd` 0.18.0, and `souvlaki` 0.9.3. M3 needs a separate Opus decoder with this Symphonia release.

- **2026-12-22 — M2.1–M2.4.** Each folder lists its own tracks in natural order. `MetadataCache::get` loads tags and artwork on demand and keys entries by path and modification time.
  Use `peek_next()` for preloading and call `next_track()` once on `TrackChanged`. Shuffle keeps a fixed order for `prev_track()` and repeat-all.
  `PersistedState::load()` returns defaults for a missing file and reports invalid data. `save()` atomically replaces `state.json` in the application data directory. All four workspace checks passed.

- **2026-12-22 — M3.1–M3.3.** Playback is limited to FLAC and MP3. WAV is enabled only for tests. The folder scanner still lists other formats.
  Use `AudioEngine::send()` for commands, poll `snapshot()` for elapsed time, and drain `try_event()` regularly. Advance the queue once per `TrackChanged` when output reaches the preloaded track.
  All four workspace checks passed, including 22 headless audio tests. Physical output was not tested.

- **2026-12-22 — M4.1–M4.4.** The player restores the last track without autoplay, polls at 8 Hz only during playback, and caches up to 24 rounded 192-pixel covers.
  The queue skips formats other than FLAC and MP3. If a mode change removes a preloaded successor, the UI reopens the current track at its position because the engine has no cancel command.
  All four workspace checks passed, including 16 headless UI tests. A Windows smoke test used silent MP3 files. Physical media keys and audible output remain unverified.

- **2026-12-23 — M5.1, audio.** The line-by-line audit found no locks, panic paths, channel operations, logging or I/O in the output callback. The test-only allocation counter measured zero allocations across all 12 sample formats. Mono mixing now avoids overflow and frame offsets use checked conversions.
  Failed selections silence old PCM, failed preloads clear obsolete choices, and Play and Stop supersede stale events. The decoder sleeps while idle and skips queued opens on shutdown. It allows 100 ms to 1 s for the device to drain before pausing. Backends without pause support continue rendering silence.
  Under queue pressure, rejected skips and volume changes preserve the accepted state. `play_at` groups restart, seek and pause in one slot. The UI drains idle events on interaction, retries rejected preloads and advances if a short track ends before retry.

- **2026-12-23 — M5.1, UI and library.** No blocking I/O was found in `view` or synchronous `update`. Scans, tags, covers, saves, media calls and audio teardown run on workers. Close now waits for late audio startup, decoder shutdown, media detach and the final save.
  Folder rows skip artwork. One cover job runs at a time and stale results yield to the latest selection. The UI retains one encoded cover up to 4 MiB and 24 decoded 192-pixel handles (3.375 MiB of pixels). Tests cover deleted files, corrupt tags, oversized art, empty folders and rapid skips.
  Two instrumented Windows runs with a silent MP3 measured no redraws or CPU time during five paused and seven stopped seconds per run. Both cleanly handled window close. Earlier intermittent CPU activity did not recur in those runs. Audible output and physical media keys remain unverified.

- **2026-12-23 — M5.2.** Strict pedantic Clippy passed after numeric, error documentation, state handling and readability fixes. Local lint exceptions explain bounded pixel conversions, media gain precision and the exhaustive Iced dispatch.
  All four verification commands passed with 83 tests (29 audio, 28 core and 26 UI). Context7 and the locked sources were checked against the stable releases. Playback remains limited to FLAC and MP3.

- **2026-12-23 — Windows release.** Built the x64 GUI with `cargo rustc --locked --release -p player-ui --bin player-ui -- -C link-arg=/SUBSYSTEM:WINDOWS -C link-arg=/ENTRY:mainCRTStartup -C target-feature=+crt-static` and copied `target/release/player-ui.exe` to `Local Music Player.exe` in the workspace root.
  The executable imports only Windows system libraries. It opened from a different working directory, responded and closed with exit code 0. All four checks passed, including 83 tests.

- **2026-12-23 — M6.1–M6.3.** Workers build each selection with `Folder::recursive_tracks()` from the scanned tree. Labels are relative to the selected folder. Track numbers refine natural filename order as each folder finishes loading tags.
  The queue and `PreloadNext` follow visible FLAC and MP3 rows. A hidden playing track can finish before the first visible entry in queue order. Late selections and tag batches cannot replace a newer listing.
  All four workspace checks and strict pedantic Clippy passed, including 91 tests across the workspace. The Windows executable was rebuilt. UI and playback tests ran headlessly.

- **2026-12-23 — Shared agent workflow.** Codex and Antigravity use the root `AGENTS.md` and the skills under `.agents/skills/`.
  The dependency checks use crate sources and versioned docs when Context7 is unavailable. All four workspace checks passed with 91 tests.

- **2026-12-23 — M7.** Branded the app as Clef across window title, sidebar header, `souvlaki` (`dbus_name: "clef"`, `display_name: "Clef"`), crate descriptions, and the `clef` binary target while keeping the `player-ui` package name. `PersistedState::load` reads from `Clef` and falls back to `Local Music Player` only when the primary `state.json` is missing; `save` writes atomically to `Clef`.
  Used inline SVG instead of `iced::widget::canvas` because `svg` was already enabled while `canvas` would pull in `lyon_path`, and wired a matching 64x64 procedural anti-aliased RGBA icon into `window::Settings::icon` with no file I/O or new dependencies.
  All four verification commands passed with 93 tests (29 audio, 34 core, 30 UI) and `Cargo.lock` unchanged. Rebuilt the Windows release binary as `Clef.exe` in the workspace root (`--bin clef`, static CRT, `WINDOWS` subsystem); the old `Local Music Player.exe` remains until deleted.

- **2026-12-23 — M8.** Added `EqSettings` and `EqPreset` (Flat, Bass Boost, Vocal, Acoustic, Electronic, Rock, Custom) in `player-core` with `#[serde(default)]` persistence in `PersistedState` and `-12.0..=12.0` dB validation.
  Implemented a stack-allocated 10-band stereo RBJ peaking biquad filter bank (`Q = sqrt(2)`, ISO 31 Hz to 16 kHz) in `audio-engine` with lock-free `AtomicU32`/generation updates, bit-exact bypass, subnormal flushing, and a `tanh` soft-clipping limiter (knee `0.85`). The TDD DSP tests failed against the stub and then passed; `allocation_counter` measured zero allocations with live EQ updates.
  Added a toggleable EQ drawer in `player-ui` using Iced `vertical_slider`, `toggler`, and `pick_list` (instant `AudioEngine::set_eq` updates, save on release/toggle/preset/reset). All four verification commands passed with 103 tests (34 audio, 37 core, 32 UI) and `Cargo.lock` unchanged. Rebuilt the Windows release binary as `Clef.exe` (11,164,160 bytes) in the workspace root.

- **2026-12-23 — M9.** Added an embedded multi-size (16/32/48/64) Windows `.ico` PE resource via `crates/player-ui/build.rs` and `rc.exe`, plus a native Windows system tray icon (`crates/player-ui/src/tray.rs`, reusing `windows-sys` 0.61) with show/hide, play/pause, previous, next, and quit. Closing the window hides Clef to the tray when the tray icon is active; tray **Quit** exits cleanly.
  Trimmed unused features (`iced/thread-pool`, `tokio/sync`, `symphonia/ape`, default features on `thiserror`, `crossbeam-channel`, `ringbuf`, `serde`, `serde_json`, `rand`) and set `[profile.release]` to `opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"` with `audio-engine` at `opt-level = 3`. Plain release dropped from 10,983,936 B to 5,320,704 B (-51.6%); `opt-level = "s"` was 5,887,488 B. Standalone static-CRT `Clef.exe` dropped from 11,164,160 B to 5,494,784 B (-50.8%; `opt-level = "s"` was 6,061,568 B), SHA-256 `10E3F275380AEDDAB53F56E0F44C8D05E2E399277EAD3E1FA2E88789AEEC2C3E`. Transitive `png 0.17` / `zune-jpeg 0.4` remain because `iced_tiny_skia` enables `resvg` defaults.
  Added zero-allocation ASCII case-insensitive filtering, `BATCH = 48` metadata loading, and a fast path in `Player::update` for UI-only messages (`Scroll`, `Height`, `ToggleEq`, `Collapse`, `FocusFilter`, `Dismiss`). All four verification commands passed with 107 tests (34 audio, 37 core, 36 UI), including 5,000-track virtualized view and 2048x1536 cover downscaling checks.

- **2026-12-23 — M10.** Enabled `symphonia 0.6.1` features `wav`, `pcm`, `ogg`, `vorbis`, `isomp4`, `aac`, and `alac` alongside `flac` and `mp3` (removed duplicate dev-dep; `Cargo.lock` added only those 5 Symphonia crates, zero new external deps). Kept `.opus` browsable with an unsupported-playback notice because `symphonia 0.6.1` lacks Opus, `symphonia-adapter-libopus` requires a C toolchain, `symphonia-adapter-oporus` (`oporus 0.2.4`) is LGPL-2.1 and bundles encoder tables, `symphonia-adapter-opus-rs 0.1.1` leaves `AudioDecoder::reset()` unimplemented (breaking seek) and pulls `ruopus` default `spectrograms`/`realfft`, and `ruopus 0.2.0` compiles ~1.3 MB of source including the encoder under `std` with no decoder-only feature. Reopened `FORMAT_ID_ISOMP4` readers when seeking after EOF because `symphonia-format-isomp4 0.6.1` pops `iter.pending` at EOF and otherwise fails subsequent seeks with `"isomp4: no atom pending read"`.
  Added `AudioCommand::CancelPreload` (discards queued successor PCM only when `next_at.is_some()`, keeping the open track at its exact position without reopening from disk), stack-allocated ~5 ms linear micro-fades in `Output` and `Equalizer` (zero allocations across all 12 sample formats, bit-exact settled EQ bypass, no fade across gapless boundaries), production `Equalizer::set_sample_rate`, atomic `Status` clock/rate swap, and explicit-only `AudioCommand::Reconnect` / play-retry stream rebuild using `Clock::take_failed()` so disconnected streams park idle without spinning.
  Added dynamic tray tooltip updates (`NIM_MODIFY`/`NIF_TIP`, safe 127-UTF-16-unit truncation), shortcuts (`Ctrl/Cmd+E`, `M` mute restore, `ArrowUp`/`ArrowDown` ±5% clamped), 400 ms idle-debounced EQ save, clickable mute and Reconnect buttons, and expanded tests. All four verification commands passed with 119 tests (41 audio, 37 core, 41 UI). Rebuilt standalone static-CRT `Clef.exe` at `6,765,056` B (+1,270,272 B / +23.1% vs M9 baseline `5,494,784` B), SHA-256 `BBAD05E0980ED177548C7AE93A3562286A4A063A26D6FEDAB1F2AAE716A50CD6`.

- **2026-12-23 — M11.** Fixed scroll lag by removing `scrollable.on_scroll` (`Message::Scroll`, `Message::Height`, `window::resize_events`) and replacing positional track/folder columns with custom virtualized `TrackList` and `FolderTree` widgets (`crates/player-ui/src/lists.rs`, `iced/advanced` only, zero added crates). Each widget uses O(1) layout, viewport-only drawing, bounded LRU caches of width-fitted `Shaping::Auto` paragraphs (256 track rows, 128 folder rows) that prevent full-window `tiny_skia::Mask` clip clears, skipped background quads on normal rows, and scroll-accurate hit-testing with zero Elm messages while scrolling.
  Cached static `LazyLock<svg::Handle>` icons (including `record.svg`), flattened visible folders, retained intra-root track tags (50,000-entry cap) with worker-skipping `load_batch` and a guard in `order_completed_folders` against already-ordered batches, stopped cloning `PersistedState` or building tray tooltips on idle 8 Hz ticks, and set `opt-level = 3` on the CPU rendering/text/UI hot crates while keeping `[profile.release]` at `opt-level = "z"`.
  All four verification commands passed with 123 tests (41 audio, 37 core, 45 UI). Release headless 5,000-track scroll averaged `5.89 ms/frame` over 60 frames (including offscreen `1060x680` screenshot readback). Rebuilt standalone static-CRT `Clef.exe` at `8,028,160` B (+1,263,104 B / +18.7% vs M10 baseline `6,765,056` B; +2,533,376 B vs M9 `5,494,784` B), SHA-256 `DD740C7F6EBF051CF2091FB752B06E5592908B33BCB032172A283B2BADDBA9F8`. Interactive scroll feel in a live window remains unverified by this headless run.

- **2026-12-23 — M12.** Applied low-level optimizations across all three crates: `decode.rs` 1:1 native-rate fast path + zero-copy `decoder.last_decoded()` batch `fill_frames` (dropping `self.samples`), `eq.rs` compacted active non-flat bands + dirty-checked `recalculate()` (`f64` biquads preserved), `output.rs` tail-only equilibrium zeroing + hoisted steady-state playing loop, `pipeline.rs` batched `push_slice`; `scanner.rs` `fs::read_dir` + precomputed `(leading, lower)` sort keys (removed `walkdir` from `Cargo.toml`/`Cargo.lock`) and O(1) `HashMap` `index_of` in `QueueManager`; `player-ui` scratch/label reuse in `lists.rs`, single `tags.get(path)`, `Cow<'static, str>` `format(path)`, `Arc<Path>`/`Arc<str>` `VisibleFolder` backed by flat `FolderNode`s, bounded 2–4 thread `read_metadata_batch` with stale-generation cancellation, static `DB_LABELS`/`PERCENT_LABELS`/shortcut hints and cached time/count captions, and borrow-first `media::diff_details`.
  All four verification commands passed with 134 tests (45 audio, 40 core, 49 UI) and 0 callback allocations across all 12 sample formats. Release benchmarks (before → after): EQ 3-band `17.707 ms` (`36.9 ns/f`) → `8.842 ms` (`18.4 ns/f`), EQ 10-band `18.078 ms` (`37.7 ns/f`) → `17.167 ms` (`35.8 ns/f`), EQ 1-band sync (20k) `5.747 ms` (`287.4 ns/sync`) → `1.117 ms` (`55.9 ns/sync`), `FolderScanner::scan` (2,000 tracks) `6.92` → `5.00 ms/scan`, `QueueManager::index_of` (100k in 5,000) `18,810.1 ms` (`188,101.1 ns`) → `9.674 ms` (`96.7 ns`), 5,000-track scroll `6.22 ms/frame` → `6.27 ms/frame` median (`6.27`/`6.40`/`6.17`; badge pill `fill_quad` measured `~0.03 ms/frame` and kept for visual quality).
  Rebuilt standalone static-CRT `target/release/clef.exe` at `8,048,128` B (+19,968 B / +0.25% vs `8,028,160` B), SHA-256 `F75EBEFCDBC3553164E634DA6D88802804822E6DAFD93E7ADF1EA82FA7C8686A`. Copying to `C:\slark\Clef.exe` was blocked because Clef (PID 956) is currently running; close it and copy `target/release/clef.exe` over `Clef.exe`.

- **2026-12-23 — M13.** Bumped workspace version to `0.2.0` (`Cargo.lock` changed only workspace crate versions; zero added dependencies). Added ReplayGain (`lofty 0.26.0` `ItemKey::ReplayGain*` — note `lofty 0.26.0` has no `ItemKey::Unknown` variant — persisted in `PersistedState::replay_gain` with `#[serde(default)]`, multiplied into the single `Clock.gain: AtomicU32` path while preserving `PlaybackSnapshot.volume` in `0.0..=1.0`, integer clamping, and bottom-bar `RG` toggle). Replaced linear resampling with a lazy 16-tap Blackman-windowed sinc polyphase resampler (`decode.rs`, exact Kronecker delta at `p == 0 && fc == 1.0`, untouched 1:1 fast path).
  Added CLI path launch (`std::env::args_os().nth(1)`), window drag-and-drop (`FileHovered`/`FilesHoveredLeft`/`FileDropped` via `iced 0.14.0` + hover overlay), right-click `TrackMenuOverlay` in `lists.rs` (Play, Play Next via `QueueManager::enqueue_next`, Reveal in Explorer/Finder/file manager, Copy path), active album art in `media.rs` (`souvlaki` `cover_url` via one RAII `CoverTempFile` PNG rewritten only on FNV-1a hash change), and `Home`/`End`/`PageUp`/`PageDown` list navigation respecting captured text-input focus.
  All four verification commands passed with zero warnings, zero production `.unwrap()`/`.expect()`, 0 callback allocations across all 12 sample formats, and 146 tests (49 audio, 43 core, 54 UI). Rebuilt standalone static-CRT `target/release/clef.exe` at `8,227,840` B (+179,712 B / +2.23% vs M12 `8,048,128` B), SHA-256 `106802EA832159B9F636FB3470347529017383A14D625D98E8B195A8CCA38123`. Copying to `C:\slark\Clef.exe` was blocked because `Clef.exe` is currently running; close it and copy `target/release/clef.exe` over `Clef.exe`.

- **2026-12-24 — M14.** Added plain-text UTF-8 `.m3u`/`.m3u8` playlists (`Playlist`, `PlaylistPathMode`, `is_playlist_path`), optional binary `TagCache` (`tag-cache.bin`, mtime+size keyed, FNV-1a64 checksum, known-flag validation, 50k/16 MiB bounded, atomic replace, corrupt-file safe fallback; `PersistedState::tag_cache` defaults `true`; release 20k tracks: `3,128,914` B, save `15.95 ms`, load `28.07 ms`, lookup `4.29 ms`), and editable `QueueManager` upcoming order backing the toggleable queue drawer (`Ctrl/Cmd+U`, 100-row preview, Play/Play Next/move/remove/Clear synced with `PreloadNext`/`CancelPreload`).
  Retained root scan `FileStamp`s across intra-root `Library::select_folder` switches so reopening on a subfolder still hydrates sibling and root views from `TagCache` without rereading files, rejected unknown `flags` bits (`!KNOWN_FLAGS`) during `TagCache` decoding, split `crates/audio-engine/src/tests.rs` (42 tests) and `crates/player-ui/src/tests.rs` (54 tests) into topic modules under `tests/` with zero lost coverage, removed premature `order_completed_folders` on partial cache hydration, and fixed eager `idx - 1` underflow in `view.rs` `queue_drawer`. Evaluated optional `wgpu` (`11.21 MB`, 1.49x at 1440p / 1.56x at 4K even with screenshot readback), `x86-64-v3` (`7.86 MB`, 1–3% faster, breaks pre-Haswell CPUs), and PGO (`8.51 MB`, 1–5% slower); kept default `tiny-skia` + `x86-64` without PGO.
  All four verification commands passed with zero warnings, zero production `.unwrap()`/`.expect()`, zero new dependencies, and 162 tests (49 audio, 54 core, 59 UI + 1 ignored HiDPI benchmark). Rebuilt standalone static-CRT `Clef.exe` (and copied `target/release/clef.exe` to `C:\slark\Clef.exe`) at `8,323,584` B (+95,744 B / +1.16% vs M13 `8,227,840` B), SHA-256 `755CE418C2818CD7B401CD48FD71AFA174D7E9F99358D8D150B1690BAEEF06DA`.

- **2026-12-24 — M14.5.** Completed measurement-only profiling and audit pass (no production, `Cargo.toml`, or `Cargo.lock` changes; temp harnesses and `target/audit-bloat` removed; user `state.json` verified untouched). `samply`/`cargo-flamegraph`/`xperf`/`wpa`/`cargo-bloat` are missing and `wpr -start CPU` returned `0xc5585011` (non-elevated), so measurements used release harnesses, live Win32/WMI sampling, `llvm-size`, and an MSVC `/MAP` build (`clef.map`).
  Measured `tiny-skia` scroll p95 at `6.19–7.30 ms` (`1060x680`, passes 120 Hz), `13.81–15.51 ms` (`1080p`, passes 60 Hz / misses 120 Hz), `20.70–23.03 ms` (`1440p`, misses 60 Hz), and `46.39–50.44 ms` (`4K`, misses 60 Hz) on both 5k and 20k tracks (`98–99.8%` rasterization; `draw` `0.03–0.32 ms`). Audio passed `0` callback allocations across 12 formats (`10`-band EQ `0.133%` of 1 core; live `Clef.exe` playing `1.31–1.61%` of 1 core; idle stopped/paused/tray `0.000%` CPU, `0–1` csw/15 s, `~31 MiB` WS / `~9.5 MiB` private). Warm `TagCache` reload took `27.7 ms` (5k) / `110.8 ms` (20k); `rustfft` (`692,474 B`, `10.06%` `.text`) is the #1 crate and gated solely on `symphonia/opt-simd`.
  M15 verdict: **GO** for opt-in `wgpu` (`--features iced/wgpu`, keeping `tiny-skia` default) and evaluating `symphonia/opt-simd` narrowing on real music; **NO-GO** for PGO and `-C target-cpu=x86-64-v3`; skip idle/DSP/scanner/TagCache/list-widget work (all already meet targets).

- **2026-12-24 — M15.** Added opt-in `wgpu = ["iced/wgpu"]` to `crates/player-ui/Cargo.toml` (keeping default builds strictly `tiny-skia` only via `iced_renderer 0.14.0` fallback when enabled; `Cargo.lock` added 29 dormant optional `wgpu 27.0.1` backend crates with zero upgrades), bumped workspace version to `0.3.0`, and documented the opt-in build flag and M12–M15 features in `README.md` and `docs/SPEC.md`. Left `symphonia/opt-simd` unchanged because `C:\MUsic` has only `.flac` (578 files) with no real local MP3/OGG/AAC fixtures or encoders, and verified `0` allocations across all 12 sample formats, live EQ, and ReplayGain in release mode.
  All four `/rust-verify-loop` checks plus `player-ui --features wgpu` check/clippy passed with zero warnings and 162 tests (49 audio, 54 core, 59 UI + 1 ignored HiDPI benchmark). Rebuilt standalone static-CRT `C:\slark\Clef.exe` (`tiny-skia` default) at `8,323,584` B (`0 B` delta vs M14 `8,323,584` B), SHA-256 `C3D357F2620EC2AAD4329A43CD1F560D29E3738153FC6F2CDE551BA9EC130678`; opt-in `--features wgpu` measured `11,210,240` B (`+2,886,656` B / `+34.68%`), SHA-256 `9687BC0D2DDACA5BF57F08E5925A3D1A145FAA1340E36221DAB5DCB0F7B5CC79`.
  Re-run the `symphonia/opt-simd` comparison once real entropy-coded MP3, OGG Vorbis, and M4A AAC-LC tracks are available locally (only `vorbis` and `aac` use `rustfft`). Committed M12–M15 on `main`, tagged `v0.3.0`, and published the release with default `Clef.exe` attached.

- **2026-12-27 — M16.1–M16.3.** Playlist tag batches refresh matching rows without sorting. The clear button uses the existing filter action. Artwork and Ctrl/Cmd+J locate the current occurrence only within the visible results, including Play Next overrides.
  For `été` over 100,000 mostly ASCII fields, the median matching time fell from 6.07 ms to 0.52 ms over 31 runs. All four checks passed with 167 tests and one ignored benchmark. The optional wgpu check and Clippy passed. Headless checks at 800×490 and 1060×680 verified clicks and scrolling. The existing sidebar leaves only 2.3 px for folders at minimum height.
  Rebuilt the standalone Windows `Clef.exe` (8,325,632 bytes) and verified the previous build at `Clef-before-M16.exe`. No dependency or audio engine changes. Physical audio output was not tested.

- **2026-12-27 — M16.4.** The `v0.3.1` release includes the playlist search and navigation changes. All four workspace checks passed with 167 tests and one ignored benchmark.
  The standalone Windows x64 `Clef.exe` measures 8,325,632 bytes. Its SHA-256 is `20D389BA6AD6C28BCB5C8A2C3F5E1AF6802B6532A56F208298E429A6FF4F1584`.

- **2026-12-27 — M17.1–M17.2.** `AudioCommand::PreloadNext` now carries `{ path, replay_gain }` so `Clock` schedules the successor's combined `volume * replay_gain` at `next_gain_at` and switches atomically inside `Output::render` with zero callback allocations and no boundary fade. `Player::preload()` refreshes same-path preload gain on `CycleReplayGain`, `Tags`, and `Cover`, and `TrackChanged` tracks the preloaded gain without redundant `SetReplayGain` sends.
  Audio extension checks moved into `crates/player-core/src/formats.rs` (`AudioFormat`, `PLAYABLE_EXTENSIONS`, `BROWSABLE_EXTENSIONS`, `is_browsable_path`, `is_playable_path`, `is_opus_path`, `format_label`) and are reused across `scanner.rs`, `decode.rs`, and `player-ui` with `.opus` kept browsable-only.
  All four verification commands passed with zero warnings and 173 tests (51 audio, 57 core, 65 UI + 1 ignored benchmark). `Cargo.toml`/`Cargo.lock` unchanged; `Clef.exe` was not rebuilt and physical audio output was not tested.

- **2026-12-27 — M18.1–M18.3.** `contains_ignore_case` now returns `true` for empty needles, keeps the zero-allocation ASCII fast path, and uses streaming `chars().flat_map(char::to_lowercase)` matching on non-ASCII haystacks; `Library::filter_query` caches `filter.trim().to_lowercase()` via `set_filter`/`clear_filter` across `main.rs` and `library.rs` (`view.rs` still reads `library.filter` so whitespace filters keep the clear button).
  `Message::ExternalDrop` keeps the fast `play_from` path for queued tracks, reveals filtered-out playable tracks in place by clearing the filter, and switches to another subfolder of `Library::root` via `folder_for_track`/`select_folder_for_track` without replacing the root or dropping cached tags/stamps; outside files, playlists, and folders still use `open_external`.
  `Player::install` now runs `prune_cached_tags` on both `same_root` folder switches and playlist loads, keeping `state.track` and new-listing entries while trimming only excess over `MAX_CACHED_TAGS` (50,000). All four checks passed with zero warnings and 177 tests (51 audio, 57 core, 69 UI + 1 ignored benchmark); `Clef.exe` was not rebuilt and live drag-and-drop/audio output were not tested.

- **2026-12-27 — M19.1–M19.2.** Added `.github/workflows/ci.yml` (push/PR to `main`, `windows-latest`, `rustup show` reading `rust-toolchain.toml`, locked workspace `fmt`/`check`/`clippy -D warnings`/`test` plus `player-ui --features wgpu` `check`/`clippy`) and `.github/workflows/release.yml` (`v*` tags building static-CRT `Clef.exe` and `Clef-wgpu.exe`, `SHA256SUMS.txt`, and publishing via `gh release`). Documented both in `README.md`; `Cargo.toml` and `Cargo.lock` are unchanged.
  Left `symphonia/opt-simd` (`rustfft v6.4.1`, `692,474 B` / `10.06%` `.text`) unchanged: no real OGG Vorbis or full-length M4A AAC-LC fixtures or local encoders exist (`C:\MUsic` has 591 `.flac` files; only 5 small 9–54 KB Steam UI chime `.m4a` files were found). Confirmed `symphonia-core 0.6.1` uses scalar `dsp::fft::no_simd` without `opt-simd*`, and all 4 release `allocation_counter` tests passed with `0` allocations.
  All four `AGENTS.md` checks plus `player-ui --features wgpu` `check`/`clippy` passed with zero warnings and 177 tests (51 audio, 57 core, 69 UI + 1 ignored benchmark). Workflows have not run live on GitHub Actions yet.

- **2026-12-27 — M19.1 follow-up (CI/Release workflows).** Expanded `.github/workflows/ci.yml` to a cross-platform matrix (`windows-latest`, `ubuntu-latest` with `pkg-config`/`libasound2-dev`/`libdbus-1-dev`, `macos-latest`, `fail-fast: false`), removed the `pull_request` branch filter, upgraded checkout to `actions/checkout@v6`, and switched `.github/workflows/release.yml` to `softprops/action-gh-release@v3` with LF-delimited `SHA256SUMS.txt` and `fail_on_unmatched_files: true`.
  No app code, `Cargo.toml`, or `Cargo.lock` changed. Release packaging remains Windows static-CRT (`Clef.exe` + `Clef-wgpu.exe`) to match `README.md`; Linux/macOS CI jobs and live GitHub Actions execution remain unverified locally.

- **2026-12-27 — v0.3.2 release prep.** Bumped `[workspace.package] version` to `0.3.2` in `Cargo.toml` (updating `Cargo.lock`) and synced the test summary count (`177` passed, `1` ignored) in `README.md` for committing M17–M19 and tagging `v0.3.2`.

- **2026-12-27 — v0.3.2 published.** Pushed `main` (`fb8496d`) and tag `v0.3.2` as `SarkLegend`. GitHub Actions `Release` (`#52145033251`) published `Clef.exe` (`8,368,128 B`, SHA-256 `0170449ab49097ce49f4ce8e537a70fa587d2af82d367b379d04327a24d3cc3d`), `Clef-wgpu.exe` (`11,256,832 B`, SHA-256 `d963d7ac844f7cf0812aff72423933b6f66063ad2b424dafeb7218d80cc87eb7`), and `SHA256SUMS.txt`. Updated local `C:\slark\Clef.exe` from the release (SHA-256 verified) plus the badge and size table in `README.md`.
  Note: `CI` (`#52145033153`) passed on `windows-latest`; `ubuntu-latest` and `macos-latest` passed `cargo check` and hit 3 `dead_code` Clippy warnings in Windows-only tray code (`main.rs:191`, `tray.rs:5,23`).

- **2026-12-27 — CI Windows-only.** Removed `ubuntu-latest` and `macos-latest` from `.github/workflows/ci.yml` (and synced `README.md`) because CI/releases target Windows only.

- **2026-12-28 — M20.1–M20.4.** Compacted the sidebar (`[14, 16]` padding, `spacing(8)`, grouped actions, 2×2 `Ctrl+O/F/E/U` footer) so both folder tree and track list stay >= 120 px and scrollable at `800×490` (with zero Elm messages). Added clickable `#`/`TITLE`/`ARTIST`/`FORMAT`/`TIME` column sorting (`padding(0)` to preserve `800×490` track-list height, `leading_track_number`/`compare_natural_ci` in `player-core`, missing values always last, case-insensitive ties breaking by display title, playlist order preserved until sorted and restored on `Default`, queue/preload synced on sort and late tag/cover batches) and case-insensitive sidecar cover fallback (`cover`/`folder`/`front`/`album` × `.jpg`/`.jpeg`/`.png`/`.webp`, bounded by `MAX_COVER_BYTES = 4 MiB`, `read_track` only). Removed per-frame `String` clones in `view.rs` `queue_drawer`; `audio-engine` and `Message::Tick` untouched. All four `rust-verify-loop` checks plus `player-ui --features wgpu` `check` passed with zero warnings and 187 tests (51 audio, 61 core, 75 UI + 1 ignored benchmark). `Clef.exe` was not rebuilt and live GUI/audio output were not tested.

- **2026-12-28 — M21.1–M21.4.** Fixed `QueueManager::previous_position` / `prev_track` so `Play Next` overrides return to `self.position` under `RepeatMode::Off` and `RepeatMode::All` without decrementing or clearing `current_override` on `None` (preserving `RepeatMode::One`). Added `Hash` to `FileStamp`, exposed `CoverKey` (`Embedded` / `Sidecar { path, stamp }`), cached the last sidecar directory scan in `MetadataCache`, added `MetadataCache::resolve_track`, and shared decoded sidecar `CachedCover` handles (`Handle::id()` and PNG `Arc`) in a bounded 8-entry `SidecarCoverCache` LRU in `player-ui/src/library.rs` (cleared on root switch, invalidated on sidecar mtime/size change, embedded priority intact). Added `hovered: Option<usize>` row highlight to virtualized `TrackList` (`Color { a: 0.6, ..RAISED }`, redraw only on row change, zero Elm messages on hover and scroll). All four `rust-verify-loop` checks plus `player-ui --features wgpu` `check` passed with zero warnings and 192 tests (51 audio, 64 core, 77 UI + 1 ignored benchmark); `Clef.exe` was not rebuilt and live GUI/audio output were not tested.

- **2026-12-28 — M22.1–M22.4.** Important `souvlaki 0.9.3` finding: its Windows backend strips `file://` and calls `StorageFile::GetFileFromPathAsync` directly (rejecting `/C:/...`, `/`, `\\?\`, duplicate `\`, and `.`/`..` with `0x800700A1`/`0x80070057`, and skipping percent-decoding), while WinRT `CreateFromUri` rejects `file:///`; `windows_cover_url` therefore keeps `file://` with a normalized raw Win32 backslash path (stripping `\\?\`, converting `\\?\UNC\` case-insensitively to `\\`, collapsing separators and `.`/`..`) while `unix_cover_url` preserves RFC 8089 percent-encoding. Guarded `Message::Cover` against unchanged `TrackMetadata` (skipping `tags.insert`, `list_revision` bump, `sync_replay_gain`, and `refilter`, while still caching covers and retrying failed preloads via `Preload::needs_retry`), added borrowed `QueueManager::upcoming_iter` (reused by `upcoming_take`) and switched `queue_drawer` to zero-clone iteration, and updated `tray_tooltip` to borrow via `name_cow` (`library::name` marked `#[cfg(test)]`). All four `rust-verify-loop` checks plus `player-ui --features wgpu` `check` passed with zero warnings and 196 tests (51 audio, 65 core, 80 UI + 1 ignored benchmark); `Cargo.toml`/`Cargo.lock`, `audio-engine`, and `Clef.exe` are untouched, and live SMTC thumbnails/audio output remain untested.

- **2026-12-28 — M23.1–M23.4.** Unified `MetadataCache::resolve_track` and `read_track_with_dir_cache` into `resolve_track_with_dir_cache` so negative sidecar cache hits avoid redundant `fs::read_dir` scans while preserving mtime invalidation and deleted/oversized fallback. Extracted `Pipeline::discard_preload` and reused it in `AudioCommand::PreloadNext` so replacing an already-buffered successor discards obsolete PCM and rewinds the open track without reopening from disk, clearing the old successor even if opening the replacement fails. Switched `TrackListState`/`FolderTreeState` hover tracking to `Cell<Option<usize>>` derived from `cursor.position_over(*viewport)` in `draw()` (suppressing `TrackList` hover when `context_menu` is open) with zero Elm messages on wheel scroll and list mutations.
  All four `rust-verify-loop` checks plus `player-ui --features wgpu` `check` passed with zero warnings and 203 tests (53 audio, 68 core, 82 UI + 1 ignored benchmark); all 4 release `allocation_counter` tests reported `0` callback allocations across all 12 sample formats. `Cargo.toml`/`Cargo.lock` and `Clef.exe` are untouched; live GUI hover feel and physical audio output remain untested.

- **2026-12-28 — M24.1–M24.4.** Reordered `Player::install` to run `load_batch(0)` before `preload()` and call `sync_replay_gain()` after cached tag hydration so fully `TagCache`-hydrated listings send only the sorted `PreloadNext` and apply active/preloaded ReplayGain immediately (added `#[cfg(test)] Listing::with_cached_tags`). Switched `QueueManager::replace_range` remap table to `HashMap<&PathBuf, VecDeque<usize>>` so duplicate playlist entries preserve custom Queue Drawer order and shuffle history 1-to-1 on pure reorders (one small `VecDeque` allocation per unique path during remap). Extracted `media::normalize_windows_path` / `push_normalized_windows_path` for reuse between `windows_cover_url` and `reveal_track_in_os`, and updated `CoverTempFile::write` to call `self.clear()` on write failure.
  All four `rust-verify-loop` checks plus `player-ui --features wgpu` `check` passed with zero warnings and 207 tests (53 audio, 69 core, 85 UI + 1 ignored benchmark); all zero-message scroll/hover tests passed. `Cargo.toml`/`Cargo.lock`, `audio-engine`, and `Clef.exe` are untouched (skipped release `allocation_counter` and `Clef.exe` rebuild); live Explorer reveal, SMTC artwork, and physical audio output remain untested.

- **2026-12-28 — M25.1–M25.4.** Added `sidecar_epoch: Arc<AtomicU64>` and wrapped the 8-entry sidecar LRU in `SidecarCoverCache { epoch, lru }` (`crates/player-ui/src/library.rs`) so `!same_root` switches in `Player::install` bump the epoch without blocking, workers sync/clear lazily while reading the epoch under the lock, and stale workers skip cache reads/inserts while still returning decoded art for a still-playing track. Replaced `CoverTempFile::exists: bool` with `CoverFileState { Absent, Published, PendingDelete }` (`crates/player-ui/src/media.rs`) so non-`NotFound` `remove_file` errors suppress `active_url()` and retry deletion on subsequent `clear()`/`Drop`. Refactored `sort_rows` to precompute `SortRow`/`SortKey` once per row using a single `sort_by` monomorphization and reused `name_cow` in `Library::matches`.
  All four `rust-verify-loop` checks plus `player-ui --features wgpu` `check` passed with zero warnings and 212 tests (53 audio, 69 core, 90 UI + 1 ignored benchmark), including all zero-message scroll/hover checks. `docs/SPEC.md`, `Cargo.toml`/`Cargo.lock`, `audio-engine`, and `Clef.exe` are untouched (skipped release `allocation_counter` and `Clef.exe` rebuild); live SMTC file-lock recovery and physical audio output remain untested.

- **2026-12-29 — M26.1–M26.4.** Added `Pipeline::advance_generation` and called it on failed auto-reconnect for `AudioCommand::Play(_)` and `Request::Restart` (not `Resume`) so `Pipeline.generation` stays synchronized with `AudioEngine.generation` and subsequent `Snapshot`, `TrackChanged`, and `EndOfTrack` events are not dropped. Added `first_non_empty` in `player-core` `parse_track` so empty or whitespace-only primary tags fall back to secondary tags or `None`, and reused `library::non_empty` and `library::display_title` across `library.rs`, `lists.rs`, `view.rs` (`header_labels`, `queue_row_labels`), `media.rs`, `main.rs`, and `tray.rs`. Passed `Option<Arc<HashMap<PathBuf, FileStamp>>>` from `Player::load_batch` into `read_metadata_batch_cached` for folder listings (`None` for playlists) to eliminate redundant NTFS `stat` calls while falling back to `FileStamp::from_path` when a stamp is absent.
  All four `rust-verify-loop` checks, `player-ui --features wgpu` `check`, zero-message scroll/hover tests, and release `allocation_counter` tests (4/4, `0` allocations across all 12 sample formats) passed with zero warnings and 219 tests (56 audio, 70 core, 93 UI + 1 ignored benchmark). `docs/SPEC.md`, `Cargo.toml`/`Cargo.lock`, and `Clef.exe` are untouched; physical audio output, live SMTC artwork, and live GUI behavior remain untested.

- **2026-12-29 — M27.1–M27.4.** `Pipeline::rebuild` now initializes `Writer::with_shared` directly at `new_rate`, recovers from unreadable `current` (resetting state/offset/next) or preloaded `next` (clearing preload/gain) tracks, preserves `writer.play(self.state == PlaybackState::Playing)`, and always publishes synchronized `Status` with any captured error; note `Play`/`play_at` advance generation before rebuild so the superseded `current` `Open` error is filtered while the new track plays at `new_rate`. `QueueManager` now honors `RepeatMode::One` for an active `current_override` across `peek_next`/`next_track` (when `up_next` is empty) and `peek_previous`/`prev_track`, preserving M21 `Off`/`All` behavior. Added `Playlist::load_with_stamps` (single `fs::metadata` per entry, duplicate-safe key reuse), reused stamps via `load_playlist_listing` and `Listing::from_playlist`, and stored them in `Library::playlist_stamps` separately from root `Library::stamps` for `Player::load_batch`.
  All four `rust-verify-loop` checks, `player-ui --features wgpu` `check`, zero-message scroll/hover tests, and release `allocation_counter` tests (4/4, `0` allocations across all 12 sample formats) passed with zero warnings and 226 tests (60 audio, 72 core, 94 UI + 1 ignored benchmark); `docs/SPEC.md` updated. `Cargo.toml`/`Cargo.lock` and `Clef.exe` are untouched; physical audio output, live SMTC artwork, and live GUI behavior remain untested.

- **2026-12-29 — v0.4.0 release prep.** Bumped `[workspace.package] version` to `0.4.0` in `Cargo.toml` (updating `Cargo.lock`), updated `docs/badge-version.svg`, and synced the `README.md` version link and test count (`226` passed, `1` ignored: `60` audio, `72` core, `94` UI) for committing M20–M27 and tagging `v0.4.0`.
  All four `rust-verify-loop` checks plus locked `player-ui --features wgpu` `check` and `clippy -D warnings` passed with zero warnings.

- **2026-12-29 — v0.4.0 published.** Pushed `main` (`67b9095`) and tag `v0.4.0` as `SarkLegend`. GitHub Actions `Release` (`#52608265667`) and `CI` (`#52608265646`) both passed, publishing `Clef.exe` (`8,399,360 B`, SHA-256 `0af498b0126363583bf67d757df83e9b94c27957f3018e3f3f2a3ca1ee87722a`), `Clef-wgpu.exe` (`11,289,088 B`, SHA-256 `51c6ec595188bf02c7a819283b2ee94bb6ea9e28cc0336c5b4f28540c6a50e32`), and `SHA256SUMS.txt` (`155 B`).
  Updated `docs/badge-clef-size.svg` and `README.md` sizes/version table. Local `C:\slark\Clef.exe` was not overwritten because PID 2792 is currently running; verified `v0.4.0` `Clef.exe` is ready in scratch or from GitHub Releases.
