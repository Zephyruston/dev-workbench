# Repository Guidelines

## Project Structure & Module Organization

`src/domain/` contains platform-independent models and business rules; `src/store/` handles JSON persistence, seed data, and recovery; `src/feed.rs` fetches and parses the credits feed. `src/feishu/` contains the optional Feishu Base sync (device-flow auth, field mapping, sync planner, background worker). `src/app.rs` owns application state and key handling, `src/ui/` renders ratatui views, and `src/lib.rs` runs the terminal loop. `src/main.rs` is the binary entry point.

Integration tests live in `tests/e2e.rs`. `assets/seed.json` supplies the bundled offer catalog, while `assets/workflow.toml` defines the default seven-stage workflow. User documentation is in `docs/` (including `docs/feishu.md` for Base setup); current and proposed OpenSpec artifacts are in `openspec/specs/` and `openspec/changes/`.

## Build, Test, and Development Commands

- `cargo run` — build and launch the TUI; the terminal must be at least 48×14 (100×30 recommended).
- `DEV_WORKBENCH_DATA=/path/to/dir cargo run` — run against an isolated data directory.
- `cargo fmt --check` — verify default rustfmt formatting.
- `cargo clippy --all-targets -- -D warnings` — lint code and tests with warnings denied.
- `cargo test` — run unit, integration, and end-to-end tests.

## Coding Style & Naming Conventions

Use Rust 2024 and default rustfmt (four-space indentation). Follow `snake_case` for functions, modules, and tests; `PascalCase` for types and variants; and `SCREAMING_SNAKE_CASE` for constants. Keep domain logic free of terminal and UI dependencies. Preserve existing Chinese user-facing strings and serde field names unless a schema change is intentional.

## Change Compatibility & Breaking Changes

Before changing the `state.json` schema, `workflow.toml` format, keybindings, or persistence behavior, assess backward compatibility. If a change requires migration, reset, field removal, or altered data semantics, discuss the options and impact with maintainers before coding. Do not silently add compatibility shims or destructive migrations. When a breaking change is explicitly chosen, document its consequences.

## Testing Guidelines

Co-locate unit tests in `#[cfg(test)] mod tests` blocks and use behavior-oriented `snake_case` names. Put cross-module tests in `tests/`. Prefer deterministic fixtures such as `FixedClock`, `App::for_test`, `TestBackend`, and `tempfile`. Cover domain time calculations, storage recovery, feed parsing, rendering at 80/100/120 columns, and claim-to-readiness flows. No coverage threshold is configured.

## Commit & Pull Request Guidelines

Use Conventional Commits for new commits: `type(scope): summary`, with a short imperative English subject. Examples: `feat(feed): add refresh retry` and `fix(store): preserve corrupted state backup`. Before submitting, run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`. PRs should describe user-visible behavior and rationale, link relevant issues or OpenSpec changes, call out data/schema or keymap changes, and list validation commands and results. Include terminal output or screenshots for TUI-visible changes.
