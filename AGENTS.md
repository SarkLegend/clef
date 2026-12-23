# Local Music Player

## Workspace setup

- Open the workspace root, the folder containing `Cargo.toml`, in Codex or Google Antigravity. Both use this `AGENTS.md` and the project skills in `.agents/skills/`.
- Read the matching skill file directly if the current agent does not discover it automatically.
  - Use [iced-player-ui](.agents/skills/iced-player-ui/SKILL.md) for Iced UI work.
  - Use [rust-audio-realtime](.agents/skills/rust-audio-realtime/SKILL.md) for audio engine and real-time playback work.
  - Use [rust-verify-loop](.agents/skills/rust-verify-loop/SKILL.md) for verification and handoff.

## Session workflow

- Read [docs/SPEC.md](docs/SPEC.md) and [docs/PLAN.md](docs/PLAN.md) before making changes. Work only on the requested milestone or task ID. Avoid unrelated refactors.
- Keep tasks, progress, and handoffs in `docs/PLAN.md` so sessions can resume in either agent. Keep that file as the sole project plan, including when using a planning skill.

## Dependency checks and tool fallbacks

- Before coding, check the current stable releases and relevant APIs for `iced`, `symphonia`, `cpal`, `ringbuf`, `lofty`, `rfd`, and `souvlaki`. Use Context7 MCP when available. Otherwise, use crates.io for release versions and docs.rs or the upstream crate documentation for APIs.
- Use `Cargo.lock` to identify the versions this workspace builds. Verify signatures against those versions in the local Cargo registry source or the corresponding versioned docs.rs pages. Keep dependency upgrades within the requested task.
- Use context-mode for large crate docs, long test output, and `clippy::pedantic` output when available. Otherwise, extract the relevant sections with the shell. Preserve short `cargo check` diagnostics verbatim.
- Keep MCP configuration in the agent's user settings and out of the repository.

## Implementation rules

- Keep the player native and written in Rust. Use the filesystem for the library. Do not add a database, webview, JavaScript, or WebAssembly.
- Neither `player-core` nor `audio-engine` may depend on `iced`, `rfd`, or `souvlaki`. Keep those dependencies in `player-ui`.
- Never allocate on the heap, lock, panic, log, access channels, or perform I/O in the `cpal` audio callback.
- Keep blocking I/O out of `view()` and synchronous `update()`. Run filesystem and metadata work on workers and return results through `iced::Task`.
- Use `thiserror` and propagate errors. Never call `.unwrap()` or `.expect()` in production code.
- Write code, comments, and handoff notes in clear, normal English.

## Before finishing

Use the stable toolchain from `rust-toolchain.toml`. Follow `rust-verify-loop` from the workspace root. Fix failures and repeat these commands in order until all four pass.

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Check off completed items in `docs/PLAN.md` and append a two- or three-line entry under `## Handoff Log` with the decisions or caveats the next session needs.
