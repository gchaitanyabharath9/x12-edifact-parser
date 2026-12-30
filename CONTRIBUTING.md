# Contributing

Issues and pull requests are welcome. Please keep changes small and focused,
and add a test for every behaviour change.

## Gates

Every change must pass these on stable Rust:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
```

CI runs `cargo test` on Linux, Windows and macOS and on the MSRV (1.82); it runs format,
Clippy and documentation checks on Linux only.

## Guidelines

- No new dependencies without a clear need; say why in the pull request.
- Every public item needs a doc comment (`#![warn(missing_docs)]`).
- Tests must not use the network. Test data uses made-up party IDs only.
- Keep line endings LF.
- Add an entry under `[Unreleased]` in `CHANGELOG.md`.
