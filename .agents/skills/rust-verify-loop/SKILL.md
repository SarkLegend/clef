---
name: rust-verify-loop
description: 'Run at the end of every implementation task, before reporting completion, to verify the Rust workspace and update the project handoff.'
---

# Rust verification loop

Run these standard Cargo commands in order from the workspace root. Use Cargo directly without assuming `just` or `cargo-nextest` is installed.

1. `cargo fmt --all -- --check`
2. `cargo check --workspace --all-targets`
3. `cargo clippy --workspace --all-targets -- -D warnings`
4. `cargo test --workspace`

Fix formatting failures, compiler errors, Clippy warnings, and failing tests before finishing. Rerun the sequence after fixes until all four commands pass. Keep fixes within task scope and avoid refactoring unrelated crates.

After verification passes, check off the completed task ID in `docs/PLAN.md` and append a 2–3 line entry under `## Handoff Log` with key decisions, API details, or gotchas for the next chat session.
