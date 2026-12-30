# Architecture

| File | Role |
| :--- | :--- |
| `src/lib.rs` | format and delimiter detection, envelope checks, `Interchange`, segments |
| `src/stream.rs` | `SegmentReader` over any `BufRead` |
| `src/main.rs` | CLI: `dump` and `validate` |

## Two ways to read

- `Interchange::parse` / `parse_all` take a `&str`, check the whole input, then iterate
  segments, elements and components as slices of it.
- `SegmentReader` holds at most one partial segment plus one read chunk, checks envelopes as
  segments arrive, and refuses a segment longer than `max_segment_len` (default 1 MiB).

## Detection

Input starting with `ISA` is X12, with delimiters read from the ISA header. Input starting
with `UNA` or `UNB` is EDIFACT, with delimiters from `UNA` or the defaults.

Input must be UTF-8 and delimiters ASCII. Segment dictionaries, data types and code lists
are not validated.
