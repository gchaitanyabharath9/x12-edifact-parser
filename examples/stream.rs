//! Streams an X12 or EDIFACT file with [`SegmentReader`] and prints how many
//! segments of each type it holds. The file is never held in memory as a whole.
//!
//! Run with: cargo run --example stream -- tests/fixtures/x12_850.edi
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use std::process::ExitCode;

use x12_edifact_parser::SegmentReader;

fn main() -> ExitCode {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("usage: stream <file>");
        return ExitCode::from(2);
    };
    let file = match File::open(&path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{}: {e}", path.to_string_lossy());
            return ExitCode::FAILURE;
        }
    };

    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut reader = SegmentReader::new(BufReader::new(file));
    // `by_ref` keeps the reader usable for its totals after the loop.
    for item in reader.by_ref() {
        match item {
            Ok(seg) => *counts.entry(seg.segment().tag().to_owned()).or_default() += 1,
            // The error message includes the byte offset. Reading stops here.
            Err(e) => {
                eprintln!("{}: {e}", path.to_string_lossy());
                return ExitCode::FAILURE;
            }
        }
    }

    for (tag, n) in &counts {
        println!("{tag:<4} {n}");
    }
    println!(
        "total: {} segment(s) in {} interchange(s)",
        reader.segment_count(),
        reader.interchange_count()
    );
    ExitCode::SUCCESS
}
