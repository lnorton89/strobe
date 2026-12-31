# Strobe agent instructions

Read [`CLAUDE.md`](CLAUDE.md) first. It is the hub: what every session
needs, and one line on each page. Open the one your task is about.

Before you finish a piece of work:

1. Run the gates (`cargo xtask ci` runs CI's own lanes, D533):
   `cargo fmt --all -- --check`,
   `cargo clippy --workspace --all-targets --all-features -- -D warnings`,
   `cargo test --workspace`, and the Windows cross-check
   (`--target x86_64-pc-windows-msvc`).
2. If you touched a per-frame path, run `strobe-bench` before and after
   and record the delta in `docs/BENCHMARKS.md`.
3. Update `docs/ROADMAP.md` with what is now done and what is next, and tick `docs/STATUS_AUDIT.md` items only with evidence.
4. Log any non-obvious choice as a new file in `docs/decisions/` (see `docs/DECISIONS.md`). If you verified or
   disproved something in `docs/OPEN_QUESTIONS.md`, move it there.

Preserve unrelated changes in a dirty worktree, and never revert another
contributor's edits.
