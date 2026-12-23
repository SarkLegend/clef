---
name: iced-player-ui
description: 'Use when creating or editing `crates/player-ui` or any Iced GUI code in the native Rust player.'
---

# Iced player UI

- Follow the Elm flow `State` → `Message` → `update` → `view`. Put state transitions and business logic in `update()` so they can be tested without opening a window. Have `view()` render from state.
- Keep all blocking I/O out of `view()` and synchronous `update()`. Use `iced::Task` for folder selection with `rfd::AsyncFileDialog`, directory traversal, and lazy `lofty` tag and cover loading. Run blocking filesystem and metadata calls on a worker and return results as messages. Keep library data local, with no SQLite or MCP servers.
- Cache decoded album covers as `iced::widget::image::Handle` with a memory bound and eviction. Reuse handles on redraw.
- Enable the playback position polling `Subscription` at about 4–10 Hz only while playing. Disable it when paused or stopped so idle CPU usage stays near zero.
- Before writing Iced code, follow the dependency checks in `AGENTS.md`. Check the exact `iced` version in `Cargo.lock` and verify `iced::application`, `Task`, `Subscription`, `Theme`, and widget styling in the matching Cargo registry source or versioned docs.rs pages. Recheck after minor version changes.
