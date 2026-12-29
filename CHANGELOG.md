# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
uses [Semantic Versioning](https://semver.org/). crates.io has 0.3.0 and
later; 0.1.0 and 0.2.0 exist as repository history only.

## [Unreleased]

### Security scan, 2026-12-29 (not released)

- fix(security): address the 2026-12-28 scan findings (#24)
- build(deps): bump the github_actions group with 4 updates (#25)


## [0.4.0] - 2026-12-27

### Added

- CI: CodeQL analysis of the Rust code on pull requests, pushes to main and weekly.
- `stream` example: reads a file with `SegmentReader` and prints segment counts per type.

### Changed

- EDIFACT: the repetition separator in UNA position 5 is now used only when UNB declares syntax version 4. For other versions the position is reserved and ignored, so elements containing that character are no longer split.

## [0.3.1] - 2026-12-24

No change to the library or its behavior; you can skip this release if you are on 0.3.0.

### Changed

- README: install from crates.io (`cargo install x12-edifact-parser`, `x12-edifact-parser = "0.3"`) and status badges. The README shipped with 0.3.0 still said nothing was published and installed from git.

## [0.3.0] - 2026-12-10

### Changed

- Renamed from `x12-edifact-zero` to `x12-edifact-parser` (repository, package). GitHub redirects the old repository URL.

### Added

- EDIFACT repetition separator: UNA position 5, or `*` for syntax version 4
  without UNA. `Element::repetitions()` now splits EDIFACT elements too.
- `Interchange::parse_all` and `parse_all_with` for several interchanges in
  one input; `Interchange::offset()` and `as_str()`.
- `ParseOptions` with `numeric_control_numbers` (`0001` equals `1`).
- `LocatedError` (byte offset plus `Error`) from `parse_with` and
  `parse_all_with`.
- `SegmentReader`: streaming reader over `BufRead` with a segment size limit,
  per-interchange delimiter detection and envelope checks.
- `validate` CLI subcommand that prints errors with byte offsets.
- Hostile-input test with 10,000 mutated inputs; tests for each new feature.
- CI on Linux, Windows and macOS, an MSRV job (Rust 1.82) and a docs job;
  Dependabot; contributing guide, issue and pull request templates.

### Changed

- `dump` accepts files with several interchanges.
- `Error` is `#[non_exhaustive]` and has two new variants, `SegmentTooLong`
  and `InvalidUtf8` (used by `SegmentReader`).
- Error offsets now count a leading UTF-8 BOM, so they are offsets into the
  input as given.

## [0.2.0] - 2026-12-10

### Changed

- Rewrite. The earlier code was a placeholder; 0.2.0 is the first version
  that tokenizes real interchanges: format detection, X12 delimiters from
  the ISA header, EDIFACT UNA handling and release characters, envelope
  control and count checks with typed errors, and a `dump` CLI. Tested
  against hand-written X12 850/810 and EDIFACT ORDERS/INVOIC samples.

## [0.1.0] - 2026-12-06

### Added

- Initial repository with a placeholder implementation.
