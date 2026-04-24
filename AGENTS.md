# Repository Guidelines

## Project Structure & Module Organization

This is a small Rust service with a single Axum entrypoint in `src/main.rs`.
Search adapters live under `src/engines/`:

- `src/engines/mod.rs`: shared trait and helper functions
- `src/engines/brave.rs`: Brave Search adapter
- `src/engines/duckduckgo.rs`: DuckDuckGo adapter

`Cargo.toml` defines dependencies and `Cargo.lock` is committed. There are no
extra assets or frontend files.

## Build, Test, and Development Commands

- `cargo run --release`: run the service locally with optimized settings
- `cargo check`: type-check and compile without producing a binary
- `cargo fmt`: format the code using `rustfmt`
- `cargo test`: run tests if and when they are added

The server listens on `SAACHI_BIND` or defaults to `0.0.0.0:3000`.

## Coding Style & Naming Conventions

Follow standard Rust formatting: 4-space indentation, `snake_case` for
functions/modules, `CamelCase` for types, and `SCREAMING_SNAKE_CASE` only for
constants. Keep new code ASCII-only unless a non-ASCII source requires
otherwise. Prefer small, focused modules over large inline blocks.

Use `cargo fmt` before sending changes. Keep dependencies tight; this repo is
intended to stay small for edge deployment.

## Testing Guidelines

There is no dedicated test suite yet. When adding tests, prefer unit tests next
to the code they cover and keep names descriptive, for example
`parses_duckduckgo_results`. Run `cargo test` for test execution and
`cargo check` for a quick sanity pass.

## Commit & Pull Request Guidelines

The history currently only shows the initial commit, so there is no established
message convention yet. Use short, imperative commit messages such as
`add duckduckgo adapter`.

Pull requests should summarize the behavior change, list verification commands,
and note any upstream scraping risks or dependency changes.

## Configuration Tips

The service is configured through environment variables only. Common settings
include `SAACHI_BIND`, `SAACHI_REQUEST_TIMEOUT_SECS`, and
`SAACHI_MAX_RESULTS_PER_ENGINE`. Keep these defaults conservative so the
service remains usable on constrained hardware.
