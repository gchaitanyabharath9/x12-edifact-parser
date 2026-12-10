# x12-edifact-zero

Borrowing tokenizer for ANSI X12 and UN/EDIFACT interchanges with delimiter detection and envelope checks.

The parser returns `&str` slices of your input for segments, elements and components. The "zero" in the crate name refers to a design goal of no allocation per segment; it is not a guarantee (envelope checks keep a few small owned values, errors own their strings, and `unescape()` allocates when a release character is present).

## What it does today

- **Format detection.** `Interchange::parse(&str)` treats input starting with `ISA` as X12 and input starting with `UNA` or `UNB` as EDIFACT. A leading UTF-8 BOM is skipped.
- **X12 delimiters from the ISA header.** Element separator = byte 3, repetition separator = ISA11 (only when it is a single non-alphanumeric character; a letter such as `U` means "none"), component separator = ISA16, segment terminator = the byte right after ISA16.
- **ISA length check.** The ISA segment must be exactly 106 bytes including its terminator (any trailing newline is not counted); otherwise `Error::IsaLength { found }`.
- **EDIFACT delimiters.** An optional `UNA` service string advice sets component, element, decimal mark, release character, (reserved) and segment terminator. Without `UNA` the defaults `:+.? '` apply. A space in the release position means "no release character".
- **Release character.** `?+` is a literal `+`, `??` a literal `?`, `?'` a literal `'`. Splitting honours releases; iteration still returns the raw borrowed text, and `unescape()` (on `Element`, `Component`, or the free function) returns a `Cow<str>` that only allocates when a release character is present.
- **Optional CR/LF** after any segment terminator is skipped, so one-line files, LF files and CRLF files tokenize the same.
- **Iteration.** `segments()` -> `Segment` (`tag()`, `element(n)`, `elements()`), `Element` (`components()`, `component(n)`, `repetitions()`), `Component`. Element 0 is the tag, so `element(13)` of the ISA segment is ISA13.
- **Envelope checks with typed errors** (`Error::ControlMismatch`, `Error::CountMismatch`, `Error::MissingSegment`, `Error::UnexpectedSegment`):
  - X12: ISA13 = IEA02, IEA01 = number of GS groups; GS06 = GE02, GE01 = number of ST; ST02 = SE02, SE01 = segments from ST to SE inclusive.
  - EDIFACT: UNB05 = UNZ02, UNZ01 = number of UNG groups if any, else number of UNH messages; UNG05 = UNE02, UNE01 = number of UNH; UNH01 = UNT02, UNT01 = segments from UNH to UNT inclusive.
  - Also rejected: unterminated trailing data, empty or non-alphanumeric segment tags, data segments outside a transaction/message, anything after IEA/UNZ, and delimiters that are non-ASCII, alphanumeric, a space, or duplicated.
- **CLI.** `x12-edifact-zero dump <file>` prints one segment per line with element indexes (raw values, release characters kept). Exit status: 0 success, 1 read or parse error, 2 usage error.

## Library example

```rust
use x12_edifact_zero::{Format, Interchange};

let edi = "UNB+UNOC:3+SENDER+RECEIVER+261210:1200+REF1'\
           UNH+1+ORDERS:D:96A:UN'FTX+AAI+++Call ahead?+confirm'UNT+3+1'\
           UNZ+1+REF1'";
let ic = Interchange::parse(edi).unwrap();
assert_eq!(ic.format(), Format::Edifact);
let ftx = ic.segments().find(|s| s.tag() == "FTX").unwrap();
assert_eq!(ftx.element(4).unwrap().as_str(), "Call ahead?+confirm");
assert_eq!(ftx.element(4).unwrap().unescape(), "Call ahead+confirm");
```

(This is the crate's doc-test; `cargo test` runs it.)

## CLI example

Output below was produced by running the commands in this repository (`cargo run -q -- ...`):

```text
$ x12-edifact-zero dump tests/fixtures/x12_850.edi
ISA [1]="00" [2]="          " [3]="00" [4]="          " [5]="ZZ" [6]="SENDERID       " [7]="ZZ" [8]="RECEIVERID     " [9]="261210" [10]="1200" [11]="^" [12]="00501" [13]="000000101" [14]="0" [15]="T" [16]=":"
GS [1]="PO" [2]="SENDERID" [3]="RECEIVERID" [4]="20261210" [5]="1200" [6]="101" [7]="X" [8]="005010"
ST [1]="850" [2]="0001"
BEG [1]="00" [2]="SA" [3]="PO-4521" [4]="" [5]="20261210"
REF [1]="DP" [2]="038"
N1 [1]="ST" [2]="EXAMPLE WAREHOUSE" [3]="92" [4]="0042"
PO1 [1]="1" [2]="24" [3]="EA" [4]="9.95" [5]="" [6]="VP" [7]="WIDGET-A"
PO1 [1]="2" [2]="6" [3]="CA" [4]="42.50" [5]="" [6]="VP" [7]="GADGET-B"
CTT [1]="2"
SE [1]="8" [2]="0001"
GE [1]="1" [2]="101"
IEA [1]="1" [2]="000000101"

$ x12-edifact-zero dump bad.edi      # UNB+UNOC:3+S+R+261210:1200+R1'UNZ+2+R1'
error: bad.edi: UNZ01 declares "2" but 0 were counted
```

The sample files in `tests/fixtures/` (X12 850 and 810, EDIFACT ORDERS and INVOIC) were written for this repository following the public segment structure of those messages; the party IDs and values are made up.

## Build and test

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The output of the last local run is in `upgrade-evidence/gates.txt`.

## Limitations

- **Tokenizer only.** No implementation-guide or segment-dictionary validation: it does not know which segments or elements an 850 or an ORDERS message requires, element data types, min/max lengths or code lists.
- **Input must be `&str` (UTF-8).** EDIFACT syntax levels such as UNOA-UNOC are Latin-1 or similar byte encodings; decode them to UTF-8 before parsing. Delimiters must be ASCII.
- **One interchange per input.** Concatenated interchanges (several ISA...IEA or UNB...UNZ in one string) are rejected after the first trailer.
- **No EDIFACT repetition separator** (syntax version 4 `*`); UNA does not carry it, and it is not split.
- **No EDIFACT UIH/UIZ (interactive) envelopes, no UNO/UNP packages.** X12 TA1 is accepted between groups but not checked.
- **Control values are compared as trimmed text**, not numerically (`0001` and `1` differ). Counts are parsed as unsigned integers.
- **CR and LF are skipped after any segment terminator**, including runs of several blank lines; whitespace elsewhere is data.
- The whole interchange is checked before you can iterate it, so `parse` reads the input twice (once to validate, once when you iterate). There is no streaming/incremental API.
- No benchmarks are published.

## License

Apache-2.0 (see `LICENSE-APACHE`). © Chaitanya Bharath Gopu.
