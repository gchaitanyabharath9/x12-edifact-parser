# x12-edifact-parser

Borrowing tokenizer for ANSI X12 and UN/EDIFACT interchanges, with delimiter detection, envelope checks and a streaming reader.

[![ci](https://github.com/gchaitanyabharath9/x12-edifact-parser/actions/workflows/ci.yml/badge.svg)](https://github.com/gchaitanyabharath9/x12-edifact-parser/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/x12-edifact-parser.svg)](https://crates.io/crates/x12-edifact-parser)
[![docs.rs](https://docs.rs/x12-edifact-parser/badge.svg)](https://docs.rs/x12-edifact-parser)
[![license](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![OpenSSF Scorecard](https://api.securityscorecards.dev/projects/github.com/gchaitanyabharath9/x12-edifact-parser/badge)](https://securityscorecards.dev/viewer/?uri=github.com/gchaitanyabharath9/x12-edifact-parser)

The slice parser returns `&str` slices of your input for segments, elements and components. Not allocating per segment is a design goal, not a guarantee (envelope checks keep a few small owned values, errors own their strings, `unescape()` allocates when a release character is present, and the streaming reader copies each segment into a `String`).

## Install

Install the CLI from crates.io:

```bash
cargo install x12-edifact-parser
```

or add the library in `Cargo.toml`:

```toml
[dependencies]
x12-edifact-parser = "0.4"
```

Minimum supported Rust version: 1.82.

## Quick start

From a clone of this repository (output pasted from a local run):

```text
$ x12-edifact-parser validate tests/fixtures/x12_850.edi tests/fixtures/edifact_invoic.edi
tests/fixtures/x12_850.edi: ok (1 interchange(s), 12 segment(s))
tests/fixtures/edifact_invoic.edi: ok (1 interchange(s), 17 segment(s))

$ cat tests/fixtures/x12_850.edi tests/fixtures/edifact_orders.edi > both.edi
$ sed 's/UNT+15+1/UNT+14+1/' tests/fixtures/edifact_orders.edi > bad.edi
$ x12-edifact-parser validate both.edi bad.edi
both.edi: ok (2 interchange(s), 29 segment(s))
bad.edi: byte 325: UNT01 declares "14" but 15 were counted
$ echo $?
1

$ x12-edifact-parser dump tests/fixtures/edifact_invoic.edi | head -4
UNB [1]="UNOC:3" [2]="SENDER01:14" [3]="RECEIVER01:14" [4]="261210:1300" [5]="REF0002"
UNH [1]="INV1" [2]="INVOIC:D:96A:UN"
BGM [1]="380" [2]="INV-7781" [3]="9"
DTM [1]="137:20261210:102"
```

Library:

```rust
use x12_edifact_parser::{Format, Interchange};

let edi = "UNB+UNOC:3+SENDER+RECEIVER+261210:1200+REF1'\
           UNH+1+ORDERS:D:96A:UN'FTX+AAI+++Call ahead?+confirm'UNT+3+1'\
           UNZ+1+REF1'";
let ic = Interchange::parse(edi).unwrap();
assert_eq!(ic.format(), Format::Edifact);
let ftx = ic.segments().find(|s| s.tag() == "FTX").unwrap();
assert_eq!(ftx.element(4).unwrap().as_str(), "Call ahead?+confirm");
assert_eq!(ftx.element(4).unwrap().unescape(), "Call ahead+confirm");
```

Streaming a large file:

```rust,no_run
use std::{fs::File, io::BufReader};
use x12_edifact_parser::SegmentReader;

let file = File::open("big.edi").unwrap();
for seg in SegmentReader::new(BufReader::new(file)).max_segment_len(64 * 1024) {
    let seg = seg.unwrap(); // errors carry a byte offset
    println!("{} at byte {}", seg.segment().tag(), seg.offset());
}
```

[`examples/stream.rs`](examples/stream.rs) streams a file and prints how many segments of each type it holds:

```bash
cargo run --example stream -- tests/fixtures/x12_850.edi
```

## Features

- **Format detection.** Input starting with `ISA` is X12; input starting with `UNA` or `UNB` is EDIFACT. A leading UTF-8 BOM is skipped.
- **X12 delimiters from the ISA header.** Element separator = byte 3, repetition separator = ISA11 (only when it is a single non-alphanumeric character), component separator = ISA16, segment terminator = the byte after ISA16. The ISA segment must be exactly 106 bytes including its terminator.
- **EDIFACT delimiters.** The optional `UNA` sets component, element, decimal mark, release character, repetition separator (position 5) and segment terminator. Position 5 is used only when UNB01 declares syntax version 4; for other versions it is reserved and ignored. Without `UNA` the defaults `:+.? '` apply, plus `*` as repetition separator when UNB01 declares syntax version 4. A space in the release or repetition position means "none".
- **Release character.** `?+` is a literal `+`, `??` a literal `?`. Splitting honours releases; `unescape()` returns a `Cow<str>` that only allocates when a release character is present.
- **Iteration.** `segments()` -> `Segment` (`tag()`, `element(n)`), `Element` (`components()`, `repetitions()`), `Component`. Element 0 is the tag, so `element(13)` of ISA is ISA13.
- **Envelope checks with typed errors:**
  - X12: ISA13 = IEA02, IEA01 = number of GS groups; GS06 = GE02, GE01 = number of ST; ST02 = SE02, SE01 = segments from ST to SE inclusive.
  - EDIFACT: UNB05 = UNZ02, UNZ01 = number of UNG groups if any, else UNH messages; UNG05 = UNE02, UNE01 = number of UNH; UNH01 = UNT02, UNT01 = segments from UNH to UNT inclusive.
  - Also rejected: unterminated data, empty or non-alphanumeric tags, data segments outside a transaction/message, and unusable or duplicated delimiters.
- **Several interchanges per input.** `Interchange::parse_all` reads ISA...IEA and UNB...UNZ interchanges one after another (CR/LF between them allowed; formats may be mixed). `Interchange::parse` still accepts exactly one.
- **Byte offsets in errors.** `parse_with` / `parse_all_with` return a `LocatedError { offset, error }`.
- **Numeric control numbers (option).** `ParseOptions::default().numeric_control_numbers(true)` treats `0001` and `1` as equal when both are all digits. Off by default.
- **Streaming reader.** `SegmentReader` reads from any `BufRead`, holding at most one partial segment plus one read chunk. Segments longer than `max_segment_len` (default 1 MiB) give `Error::SegmentTooLong`. Envelope checks run as segments arrive (`check_envelope(false)` to only tokenize).
- **CLI.** `dump <file>` prints one segment per line with element indexes. `validate [--numeric-control-numbers] <file>...` streams each file and prints `ok` or the first error with its byte offset. Exit status: 0 success, 1 invalid input or read error, 2 usage error.

The sample files in `tests/fixtures/` (X12 850 and 810, EDIFACT ORDERS and INVOIC) were written for this repository following the public segment structure of those messages; the party IDs and values are made up.

## Limitations

- **Tokenizer only.** No implementation-guide or segment-dictionary validation: it does not know which segments an 850 or an ORDERS message requires, element data types, lengths or code lists.
- **UTF-8 only.** `parse` takes `&str`; `SegmentReader` rejects segments that are not valid UTF-8. EDIFACT syntax levels such as UNOA-UNOC are Latin-1 or similar byte encodings; decode them first. Delimiters must be ASCII.
- **No EDIFACT UIH/UIZ (interactive) envelopes, no UNO/UNP packages.** X12 TA1 is accepted between groups but not checked.
- **Validation stops at the first error** in a file; there is no error recovery.
- **CR and LF are skipped after any segment terminator** and between interchanges; whitespace elsewhere is data.
- `Interchange::parse` checks the whole input before you can iterate it, so it reads the input twice. Use `SegmentReader` for large files.
- No benchmarks are published.

## Security

Report vulnerabilities privately, as described in [SECURITY.md](SECURITY.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). In short, these must pass:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
```

Changes are listed in [CHANGELOG.md](CHANGELOG.md). The output of the last local gate run is in `upgrade-evidence/gates.txt`.

## Licence

Apache-2.0 (see `LICENSE`). © Chaitanya Bharath Gopu.
