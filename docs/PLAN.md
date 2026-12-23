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
