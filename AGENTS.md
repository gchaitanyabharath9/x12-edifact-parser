# AGENTS.md

Tokenizer for ANSI X12 and UN/EDIFACT interchanges. Rust library and CLI, Rust 1.82 or newer.

## Build, test, lint

```sh
cargo build
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps

# fuzzing (nightly, cargo-fuzz 0.13.2)
cargo +nightly fuzz run parse -- -max_total_time=60 -max_len=65536
cargo +nightly fuzz run stream -- -max_total_time=60 -max_len=65536
```

## Layout

- `src/`: library and CLI. `tests/`: tests and made-up sample files in `tests/fixtures/`.
- `examples/stream.rs`: streaming example. `fuzz/`: `parse` and `stream` targets.
- `.github/workflows/`: CI, fuzz, CodeQL and Scorecard.

## Scanning

- CodeQL, fuzzing and OpenSSF Scorecard run from `.github/workflows/`.
- `cargo audit` and `cargo deny` are run locally; CI has no advisory job.

The tools used for the last recorded scan are listed in [SECURITY.md](SECURITY.md).

A clean run shows that no known pattern was found, not that the code has no flaws.

## Rules for AI agents

- Every public item needs a doc comment (`#![warn(missing_docs)]`).
- Test data uses made-up party IDs only; tests must not use the network.
- This is a tokenizer with envelope checks, not implementation-guide validation.
- Add an entry under `[Unreleased]` in `CHANGELOG.md`.
- Do not delete, weaken or `#[ignore]` an existing test to make a change pass.
- Do not edit `LICENSE`. Do not commit or print secrets.
- Keep LF line endings (`.gitattributes`).
- Put only numbers and claims that a command or file in this repository supports.
- Commit, push, publish or merge only when the maintainer asks.
