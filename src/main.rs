#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::process::ExitCode;

use x12_edifact_zero::Interchange;

const USAGE: &str = "usage: x12-edifact-zero dump <file>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = match args.as_slice() {
        [cmd, path] if cmd == "dump" => path,
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: cannot read {path}: {e}");
            return ExitCode::from(1);
        }
    };
    let ic = match Interchange::parse(&text) {
        Ok(ic) => ic,
        Err(e) => {
            eprintln!("error: {path}: {e}");
            return ExitCode::from(1);
        }
    };
    match dump(&ic, &mut io::stdout().lock()) {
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
