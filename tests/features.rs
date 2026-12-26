//! Repetition separator, several interchanges per input, numeric control
//! numbers and byte offsets in errors.

use x12_edifact_parser::{Error, Format, Interchange, LocatedError, ParseOptions};

const X12_850: &str = include_str!("fixtures/x12_850.edi");
const X12_810: &str = include_str!("fixtures/x12_810.edi");
const ORDERS: &str = include_str!("fixtures/edifact_orders.edi");
const INVOIC: &str = include_str!("fixtures/edifact_invoic.edi");

fn reps(ic: &Interchange<'_>, tag: &str, n: usize) -> Vec<String> {
    let seg = ic.segments().find(|s| s.tag() == tag).unwrap();
    seg.element(n)
        .unwrap()
        .repetitions()
        .map(|e| e.unescape().into_owned())
        .collect()
}

#[test]
fn edifact_una_position_5_is_the_repetition_separator() {
    let text = "UNA:+.?*'UNB+UNOC:4+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'\
                FTX+AAI+++A*B?*C*D'UNT+3+1'UNZ+1+R1'";
    let ic = Interchange::parse(text).unwrap();
    assert_eq!(ic.delimiters().repetition, Some(b'*'));
    // `?*` is a released (literal) asterisk, not a repetition break.
    assert_eq!(reps(&ic, "FTX", 4), ["A", "B*C", "D"]);
    // Components inside a repetition still split.
    let text = "UNA:+.?*'UNB+UNOC:4+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'\
                NAD+BY+A:1*B:2'UNT+3+1'UNZ+1+R1'";
    let ic = Interchange::parse(text).unwrap();
    let nad = ic.segments().find(|s| s.tag() == "NAD").unwrap();
    let second = nad.element(2).unwrap().repetitions().nth(1).unwrap();
    let comps: Vec<&str> = second.components().map(|c| c.as_str()).collect();
    assert_eq!(comps, ["B", "2"]);
}

#[test]
fn edifact_una_space_in_position_5_means_no_repetition() {
    let ic = Interchange::parse(ORDERS).unwrap();
    assert_eq!(ic.delimiters().repetition, None);
    let text = "UNA:+.? 'UNB+UNOC:3+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'\
                FTX+AAI+++A*B'UNT+3+1'UNZ+1+R1'";
    let ic = Interchange::parse(text).unwrap();
    assert_eq!(reps(&ic, "FTX", 4), ["A*B"]);
}

#[test]
fn edifact_syntax_version_4_without_una_defaults_to_asterisk() {
    let v4 = "UNB+UNOC:4+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'\
              FTX+AAI+++A*B'UNT+3+1'UNZ+1+R1'";
    let ic = Interchange::parse(v4).unwrap();
    assert_eq!(ic.delimiters().repetition, Some(b'*'));
    assert_eq!(reps(&ic, "FTX", 4), ["A", "B"]);
    // Version 3 has no repetition separator.
    let v3 = v4.replace("UNOC:4", "UNOC:3");
    let ic = Interchange::parse(&v3).unwrap();
    assert_eq!(ic.delimiters().repetition, None);
    assert_eq!(reps(&ic, "FTX", 4), ["A*B"]);
    // The INVOIC fixture is version 3.
    assert_eq!(
        Interchange::parse(INVOIC).unwrap().delimiters().repetition,
        None
    );
}

#[test]
fn edifact_repetition_separator_must_differ_from_other_delimiters() {
    let text = "UNA:+.?:'UNB+UNOC:4+S+R+261210:1200+R1'UNZ+0+R1'";
    assert!(matches!(
        Interchange::parse(text).unwrap_err(),
        Error::InvalidDelimiter(_)
    ));
}

#[test]
fn parse_all_reads_several_interchanges_of_mixed_formats() {
    let text = format!("{X12_850}{ORDERS}\r\n{X12_810}{INVOIC}");
    let all = Interchange::parse_all(&text).unwrap();
    let formats: Vec<Format> = all.iter().map(|ic| ic.format()).collect();
    assert_eq!(
        formats,
        [Format::X12, Format::Edifact, Format::X12, Format::Edifact]
    );
    let ctrl: Vec<&str> = all.iter().map(|ic| ic.control_number()).collect();
    assert_eq!(ctrl, ["000000101", "REF0001", "000000102", "REF0002"]);
    assert_eq!(all[0].offset(), 0);
    assert_eq!(all[1].offset(), X12_850.len());
    assert!(all[1].as_str().starts_with("UNA:+.? '"));
    assert_eq!(all[1].una(), Some("UNA:+.? '"));
    // Each interchange iterates only its own segments.
    let counts: Vec<usize> = all.iter().map(|ic| ic.segments().count()).collect();
    assert_eq!(counts, [12, 17, 12, 17]);
    assert_eq!(all[0].segments().last().unwrap().tag(), "IEA");
    // A single interchange is one element.
    assert_eq!(Interchange::parse_all(X12_850).unwrap().len(), 1);
}

#[test]
fn parse_still_rejects_concatenated_interchanges() {
    let text = format!("{X12_850}{X12_810}");
    assert!(matches!(
        Interchange::parse(&text).unwrap_err(),
        Error::UnexpectedSegment { ref tag, index: 12 } if tag == "ISA"
    ));
}

#[test]
fn parse_all_reports_errors_in_later_interchanges_with_offsets() {
    let bad_second = INVOIC.replace("UNZ+1+REF0002", "UNZ+1+REF0003");
    let text = format!("{X12_850}{bad_second}");
    let err = Interchange::parse_all_with(&text, ParseOptions::default()).unwrap_err();
    assert_eq!(err.offset as usize, text.find("UNZ").unwrap());
    assert!(matches!(
        err.error,
        Error::ControlMismatch {
            trailer: "UNZ02",
            ..
        }
    ));
    // Junk after a complete interchange is an unknown format at its offset.
    let text = format!("{X12_850}  \n");
    let err = Interchange::parse_all_with(&text, ParseOptions::default()).unwrap_err();
    assert_eq!(
        err,
        LocatedError {
            offset: X12_850.len() as u64,
            error: Error::UnknownFormat
        }
    );
    // The plain form returns the same error without the offset.
    assert_eq!(
        Interchange::parse_all(&text).unwrap_err(),
        Error::UnknownFormat
    );
    assert_eq!(Interchange::parse_all("\r\n").unwrap_err(), Error::Empty);
}

#[test]
fn numeric_control_numbers_option() {
    let x12 = X12_850
        .replace("IEA*1*000000101", "IEA*1*101")
        .replace("SE*8*0001", "SE*8*1")
        .replace("GE*1*101", "GE*1*0101");
    assert!(matches!(
        Interchange::parse(&x12).unwrap_err(),
        Error::ControlMismatch { .. }
    ));
    let on = ParseOptions::default().numeric_control_numbers(true);
    assert!(on.is_numeric_control_numbers());
    assert!(!ParseOptions::default().is_numeric_control_numbers());
    assert!(Interchange::parse_with(&x12, on).is_ok());

    let edi = INVOIC
        .replace("UNH+INV1", "UNH+0007")
        .replace("UNT+15+INV1", "UNT+15+7")
        .replace("+REF0002'\nUNH", "+00042'\nUNH")
        .replace("UNZ+1+REF0002", "UNZ+1+42");
    assert!(Interchange::parse(&edi).is_err());
    assert!(Interchange::parse_with(&edi, on).is_ok());
    // Zero in different widths.
    let zero = "UNB+UNOC:3+S+R+261210:1200+0'UNZ+0+000'";
    assert!(Interchange::parse_with(zero, on).is_ok());
    // Non-digit values are still compared as text.
    let alnum = "UNB+UNOC:3+S+R+261210:1200+A1'UNZ+0+A01'";
    assert!(matches!(
        Interchange::parse_with(alnum, on).unwrap_err().error,
        Error::ControlMismatch { .. }
    ));
    // Different numbers still differ.
    let diff = "UNB+UNOC:3+S+R+261210:1200+0001'UNZ+0+2'";
    assert!(Interchange::parse_with(diff, on).is_err());
}

#[test]
fn located_errors_point_at_the_offending_bytes() {
    let opts = ParseOptions::default();
    // Count mismatch at the SE segment.
    let text = X12_850.replace("SE*8*", "SE*7*");
    let err = Interchange::parse_with(&text, opts).unwrap_err();
    assert_eq!(err.offset as usize, text.find("SE*7").unwrap());
    // Missing trailer: offset is the end of the input.
    let cut = &X12_850[..X12_850.find("IEA").unwrap()];
    let err = Interchange::parse_with(cut, opts).unwrap_err();
    assert_eq!(err.offset as usize, cut.len());
    assert_eq!(err.error, Error::MissingSegment { tag: "IEA" });
    // Header problems point at the start of the interchange.
    let short = X12_850.replacen("SENDERID       ", "SENDERID      ", 1);
    let err = Interchange::parse_with(&short, opts).unwrap_err();
    assert_eq!(
        (err.offset, err.error),
        (0, Error::IsaLength { found: 105 })
    );
    // Offsets count the UTF-8 BOM.
    let bom = format!("\u{feff}{}", INVOIC.replace("UNT+15+", "UNT+14+"));
    let err = Interchange::parse_with(&bom, opts).unwrap_err();
    assert_eq!(err.offset as usize, bom.find("UNT").unwrap());
    // Display and source.
    assert!(err
        .to_string()
        .starts_with(&format!("byte {}: UNT01", err.offset)));
    let src = std::error::Error::source(&err).unwrap();
    assert_eq!(src.to_string(), err.error.to_string());
    // Unterminated data carries its own offset.
    let text = "UNB+UNOC:3+S+R+261210:1200+R1'UNZ+0+R1";
    let err = Interchange::parse_with(text, opts).unwrap_err();
    assert_eq!(
        err,
        LocatedError {
            offset: 30,
            error: Error::UnterminatedSegment { offset: 30 }
        }
    );
}

#[test]
fn edifact_una_position_5_depends_on_the_syntax_version() {
    // The same UNA in front of a version 3 and a version 4 interchange.
    let v4 = "UNA:+.?*'UNB+UNOC:4+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'\
              FTX+AAI+++A*B'UNT+3+1'UNZ+1+R1'";
    let v3 = v4.replace("UNOC:4", "UNOC:3");

    let ic = Interchange::parse(v4).unwrap();
    assert_eq!(ic.delimiters().repetition, Some(b'*'));
    assert_eq!(reps(&ic, "FTX", 4), ["A", "B"]);

    let ic = Interchange::parse(&v3).unwrap();
    assert_eq!(ic.delimiters().repetition, None);
    assert_eq!(reps(&ic, "FTX", 4), ["A*B"]);

    // The version is read per interchange.
    let both = format!("{v3}\n{v4}");
    let all = Interchange::parse_all(&both).unwrap();
    assert_eq!(all[0].delimiters().repetition, None);
    assert_eq!(all[1].delimiters().repetition, Some(b'*'));
}
