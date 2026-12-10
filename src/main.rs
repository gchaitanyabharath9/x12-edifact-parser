#![forbid(unsafe_code)]

use std::fs::File;
use std::io::{self, BufReader, Write};
use std::process::ExitCode;

use x12_edifact_parser::{Interchange, ParseOptions, SegmentReader, StreamError};

const USAGE: &str = "usage: x12-edifact-parser dump <file>
       x12-edifact-parser validate [--numeric-control-numbers] <file>...";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((cmd, [path])) if cmd == "dump" => run_dump(path),
        Some((cmd, rest)) if cmd == "validate" => run_validate(rest),
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn run_dump(path: &str) -> ExitCode {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: cannot read {path}: {e}");
            return ExitCode::from(1);
        }
    };
    let all = match Interchange::parse_all(&text) {
        Ok(all) => all,
        Err(e) => {
            eprintln!("error: {path}: {e}");
            return ExitCode::from(1);
        }
    };
    let mut out = io::stdout().lock();
    match all.iter().try_for_each(|ic| dump(ic, &mut out)) {
        Ok(()) => ExitCode::SUCCESS,
        // A closed pipe (e.g. `| head`) is not worth an error message.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: writing output: {e}");
            ExitCode::from(1)
        }
    }
}

/// One line per segment: the tag, then `[n]="value"` for each element (raw,
/// release characters kept), with element indexes in standard numbering.
fn dump(ic: &Interchange<'_>, out: &mut impl Write) -> io::Result<()> {
    for seg in ic.segments() {
        write!(out, "{}", seg.tag())?;
        for (i, el) in seg.elements().enumerate().skip(1) {
            write!(out, " [{i}]={:?}", el.as_str())?;
        }
        writeln!(out)?;
    }
    out.flush()
}

/// Stream each file through the envelope checks. Prints one line per file:
/// `<file>: ok (...)` or `<file>: byte <offset>: <error>`. Exit status 0 if
/// every file is valid, 1 otherwise, 2 for usage errors.
fn run_validate(args: &[String]) -> ExitCode {
    let mut opts = ParseOptions::default();
    let mut paths = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--numeric-control-numbers" => opts = opts.numeric_control_numbers(true),
            s if s.starts_with("--") => return usage(),
            _ => paths.push(arg.as_str()),
        }
    }
    if paths.is_empty() {
        return usage();
    }
    let mut all_ok = true;
    let mut out = io::stdout().lock();
    for path in paths {
        let line = match validate_file(path, opts) {
            Ok((interchanges, segments)) => {
                format!("{path}: ok ({interchanges} interchange(s), {segments} segment(s))")
            }
            Err(msg) => {
                all_ok = false;
                format!("{path}: {msg}")
            }
        };
        if let Err(e) = writeln!(out, "{line}") {
            if e.kind() == io::ErrorKind::BrokenPipe {
                break;
            }
            eprintln!("error: writing output: {e}");
            return ExitCode::from(1);
        }
    }
    if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn validate_file(path: &str, opts: ParseOptions) -> Result<(u64, u64), String> {
    let file = File::open(path).map_err(|e| format!("cannot read: {e}"))?;
    let mut reader = SegmentReader::with_options(BufReader::new(file), opts);
    for seg in reader.by_ref() {
        match seg {
            Ok(_) => {}
            Err(StreamError::Io(e)) => return Err(format!("cannot read: {e}")),
            Err(StreamError::Parse(e)) => return Err(e.to_string()),
        }
    }
    Ok((reader.interchange_count(), reader.segment_count()))
}
