use std::borrow::Cow;
use x12_edifact_parser::{unescape, Error, Format, Interchange, ISA_LEN};

const X12_850: &str = include_str!("fixtures/x12_850.edi");
const X12_810: &str = include_str!("fixtures/x12_810.edi");
const ORDERS: &str = include_str!("fixtures/edifact_orders.edi");
const INVOIC: &str = include_str!("fixtures/edifact_invoic.edi");

/// Build an ISA segment (with terminator) using the given delimiters.
fn isa(e: char, rep: char, comp: char, term: char, ctrl: &str) -> String {
    let fields = [
        "00",
        "          ",
        "00",
        "          ",
        "ZZ",
        "SENDERID       ",
        "ZZ",
        "RECEIVERID     ",
        "261210",
        "1200",
        &rep.to_string(),
        "00501",
        ctrl,
        "0",
        "T",
        &comp.to_string(),
    ];
    let mut s = String::from("ISA");
    for f in fields {
        s.push(e);
        s.push_str(f);
    }
    s.push(term);
    s
}

/// Minimal X12 interchange with one group holding one transaction.
fn x12_minimal(e: char, rep: char, comp: char, t: char, sep_after: &str) -> String {
    let body = [
        isa(e, rep, comp, t, "000000007"),
        format!("GS{e}PO{e}S{e}R{e}20261210{e}1200{e}7{e}X{e}005010{t}"),
        format!("ST{e}850{e}0001{t}"),
        format!("REF{e}ZZ{e}A{comp}B{e}X{rep}Y{t}"),
        format!("SE{e}3{e}0001{t}"),
        format!("GE{e}1{e}7{t}"),
        format!("IEA{e}1{e}000000007{t}"),
    ];
    body.join(sep_after)
}

#[test]
fn x12_850_purchase_order() {
    let ic = Interchange::parse(X12_850).unwrap();
    assert_eq!(ic.format(), Format::X12);
    let d = ic.delimiters();
    assert_eq!(
        (d.element, d.repetition, d.component, d.segment),
        (b'*', Some(b'^'), b':', b'~')
    );
    assert_eq!(ic.control_number(), "000000101");
    let tags: Vec<&str> = ic.segments().map(|s| s.tag()).collect();
    assert_eq!(
        tags,
        ["ISA", "GS", "ST", "BEG", "REF", "N1", "PO1", "PO1", "CTT", "SE", "GE", "IEA"]
    );
    let beg = ic.segments().find(|s| s.tag() == "BEG").unwrap();
    assert_eq!(beg.element(3).unwrap().as_str(), "PO-4521");
    assert!(beg.element(4).unwrap().is_empty());
    assert_eq!(beg.len(), 6);
    let isa = ic.segments().next().unwrap();
    assert_eq!(isa.as_str().len(), ISA_LEN - 1);
    assert_eq!(isa.element(6).unwrap().as_str(), "SENDERID       ");
}

#[test]
fn x12_810_invoice() {
    let ic = Interchange::parse(X12_810).unwrap();
    let it1: Vec<_> = ic.segments().filter(|s| s.tag() == "IT1").collect();
    assert_eq!(it1.len(), 2);
    assert_eq!(it1[1].element(4).unwrap().as_str(), "42.50");
    assert!(it1[1].element(5).unwrap().is_empty());
    let tds = ic.segments().find(|s| s.tag() == "TDS").unwrap();
    assert_eq!(tds.element(1).unwrap().as_str(), "49380");
}

#[test]
fn x12_crlf_and_no_newline_variants_tokenize_identically() {
    let lf: Vec<String> = Interchange::parse(X12_850)
        .unwrap()
        .segments()
        .map(|s| s.as_str().to_owned())
        .collect();
    let crlf_text = X12_850.replace('\n', "\r\n");
    let flat_text = X12_850.replace('\n', "");
    for text in [&crlf_text, &flat_text] {
        let ic = Interchange::parse(text).unwrap();
        let got: Vec<&str> = ic.segments().map(|s| s.as_str()).collect();
        assert_eq!(got, lf);
    }
}

#[test]
fn x12_custom_delimiters_components_and_repetitions() {
    let text = x12_minimal('|', '!', '>', '\n', "");
    let ic = Interchange::parse(&text).unwrap();
    let d = ic.delimiters();
    assert_eq!(
        (d.element, d.repetition, d.component, d.segment),
        (b'|', Some(b'!'), b'>', b'\n')
    );
    let r = ic.segments().find(|s| s.tag() == "REF").unwrap();
    let comps: Vec<&str> = r
        .element(2)
        .unwrap()
        .components()
        .map(|c| c.as_str())
        .collect();
    assert_eq!(comps, ["A", "B"]);
    let reps: Vec<&str> = r
        .element(3)
        .unwrap()
        .repetitions()
        .map(|e| e.as_str())
        .collect();
    assert_eq!(reps, ["X", "Y"]);
}

#[test]
fn x12_isa11_letter_means_no_repetition_separator() {
    // Pre-4020 interchanges put the standards identifier `U` in ISA11.
    let text = x12_minimal('*', 'U', ':', '~', "\n");
    let ic = Interchange::parse(&text).unwrap();
    assert_eq!(ic.delimiters().repetition, None);
    let r = ic.segments().find(|s| s.tag() == "REF").unwrap();
    // `^` is just data here, and a non-repeating element yields itself once.
    assert_eq!(r.element(3).unwrap().repetitions().count(), 1);
}

#[test]
fn x12_isa_too_short_or_too_long_is_rejected() {
    let short = X12_850.replacen("SENDERID       ", "SENDERID      ", 1);
    assert_eq!(
        Interchange::parse(&short).unwrap_err(),
        Error::IsaLength { found: 105 }
    );
    let long = X12_850.replacen("SENDERID       ", "SENDERID        ", 1);
    let err = Interchange::parse(&long).unwrap_err();
    assert_eq!(err, Error::IsaLength { found: 107 });
    assert!(err.to_string().contains("exactly 106 bytes"));
}

#[test]
fn x12_truncated_input_is_reported() {
    for cut in [3, 50, 104] {
        assert_eq!(
            Interchange::parse(&X12_850[..cut]).unwrap_err(),
            Error::Truncated {
                context: "ISA header"
            },
            "cut at {cut}"
        );
    }
    // Cut in the middle of a later segment: the last segment has no terminator.
    let cut = X12_850.find("CTT").unwrap() + 4;
    assert!(matches!(
        Interchange::parse(&X12_850[..cut]).unwrap_err(),
        Error::UnterminatedSegment { .. }
    ));
}

#[test]
fn x12_control_number_mismatch() {
    let text = X12_850.replace("IEA*1*000000101", "IEA*1*000000999");
    assert_eq!(
        Interchange::parse(&text).unwrap_err(),
        Error::ControlMismatch {
            header: "ISA13",
            trailer: "IEA02",
            header_value: "000000101".into(),
            trailer_value: "000000999".into(),
        }
    );
    let text = X12_850.replace("SE*8*0001", "SE*8*0002");
    assert!(matches!(
        Interchange::parse(&text).unwrap_err(),
        Error::ControlMismatch {
            trailer: "SE02",
            ..
        }
    ));
}

#[test]
fn x12_iea01_must_equal_group_count() {
    let text = X12_850.replace("IEA*1*", "IEA*2*");
    assert_eq!(
        Interchange::parse(&text).unwrap_err(),
        Error::CountMismatch {
            element: "IEA01",
            declared: "2".into(),
            actual: 1
        }
    );
    // Two groups and IEA01=2 is accepted.
    let group = "GS*PO*S*R*20261210*1200*9*X*005010~ST*850*1~SE*2*1~GE*1*9~";
    let two = X12_850.replace("IEA*1*", &format!("{group}IEA*2*"));
    assert!(Interchange::parse(&two).is_ok());
    // Wrong SE01 segment count.
    let text = X12_850.replace("SE*8*", "SE*7*");
    assert!(matches!(
        Interchange::parse(&text).unwrap_err(),
        Error::CountMismatch {
            element: "SE01",
            ..
        }
    ));
}

#[test]
fn x12_missing_trailers() {
    let no_iea = &X12_850[..X12_850.find("IEA").unwrap()];
    assert_eq!(
        Interchange::parse(no_iea).unwrap_err(),
        Error::MissingSegment { tag: "IEA" }
    );
    let no_ge = X12_850.replace("GE*1*101~\n", "");
    assert_eq!(
        Interchange::parse(&no_ge).unwrap_err(),
        Error::MissingSegment { tag: "GE" }
    );
    let after = format!("{X12_850}REF*ZZ*X~\n");
    assert!(matches!(
        Interchange::parse(&after).unwrap_err(),
        Error::UnexpectedSegment { ref tag, index: 12 } if tag == "REF"
    ));
}

#[test]
fn x12_duplicate_delimiters_rejected() {
    let text = x12_minimal('*', '^', '*', '~', "");
    // Component separator equal to element separator shifts the ISA16 scan,
    // so either a length or a delimiter error is acceptable; it must not parse.
    assert!(Interchange::parse(&text).is_err());
    let text = x12_minimal('*', '^', '~', '~', "");
    assert!(matches!(
        Interchange::parse(&text).unwrap_err(),
        Error::InvalidDelimiter(_)
    ));
}

#[test]
fn edifact_orders_with_una_and_release() {
    let ic = Interchange::parse(ORDERS).unwrap();
    assert_eq!(ic.format(), Format::Edifact);
    assert_eq!(ic.una(), Some("UNA:+.? '"));
    assert_eq!(ic.control_number(), "REF0001");
    let ftx = ic.segments().find(|s| s.tag() == "FTX").unwrap();
    let text = ftx.element(4).unwrap();
    assert_eq!(text.as_str(), "Rush order?: call ahead?+confirm");
    assert_eq!(text.components().count(), 1, "?: is not a component break");
    assert_eq!(text.unescape(), "Rush order: call ahead+confirm");
    assert!(matches!(text.unescape(), Cow::Owned(_)));
    let nad = ic.segments().find(|s| s.tag() == "NAD").unwrap();
    let party = nad.element(2).unwrap();
    let comps: Vec<&str> = party.components().map(|c| c.as_str()).collect();
    assert_eq!(comps, ["BUYER01", "", "92"]);
    assert!(matches!(party.unescape(), Cow::Borrowed(_)));
    assert_eq!(ic.segments().count(), 17);
}

#[test]
fn edifact_invoic_without_una_uses_defaults() {
    let ic = Interchange::parse(INVOIC).unwrap();
    assert_eq!(ic.una(), None);
    let d = ic.delimiters();
    assert_eq!(
        (d.component, d.element, d.decimal, d.release, d.segment),
        (b':', b'+', Some(b'.'), Some(b'?'), b'\'')
    );
    let moa: Vec<&str> = ic
        .segments()
        .filter(|s| s.tag() == "MOA")
        .map(|s| s.element(1).unwrap().component(1).unwrap().as_str())
        .collect();
    assert_eq!(moa, ["238.80", "255.00", "493.80"]);
}

#[test]
fn edifact_crlf_and_no_newline_variants() {
    for src in [ORDERS, INVOIC] {
        let want: Vec<String> = Interchange::parse(src)
            .unwrap()
            .segments()
            .map(|s| s.as_str().to_owned())
            .collect();
        for text in [src.replace('\n', "\r\n"), src.replace('\n', "")] {
            let got: Vec<String> = Interchange::parse(&text)
                .unwrap()
                .segments()
                .map(|s| s.as_str().to_owned())
                .collect();
            assert_eq!(got, want);
        }
    }
}

#[test]
fn edifact_custom_una_delimiters() {
    let text = "UNA=|,! #UNB|UNOC=3|S|R|261210=1200|X1#UNH|1|ORDERS=D=96A=UN#\
                FTX|AAI|||50!|50 split!#!!#UNT|3|1#UNZ|1|X1#";
    let ic = Interchange::parse(text).unwrap();
    let d = ic.delimiters();
    assert_eq!(
        (d.component, d.element, d.decimal, d.release, d.segment),
        (b'=', b'|', Some(b','), Some(b'!'), b'#')
    );
    let ftx = ic.segments().find(|s| s.tag() == "FTX").unwrap();
    assert_eq!(ftx.len(), 5);
    assert_eq!(ftx.element(4).unwrap().unescape(), "50|50 split#!");
}

#[test]
fn release_of_release_and_unescape_helper() {
    // `??+` is a literal `?` followed by a real element separator.
    let text = "UNB+UNOC:3+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'\
                FTX+AAI+++A??+B?'C'UNT+3+1'UNZ+1+R1'";
    let ic = Interchange::parse(text).unwrap();
    let ftx = ic.segments().find(|s| s.tag() == "FTX").unwrap();
    let els: Vec<Cow<str>> = ftx.elements().map(|e| e.unescape()).collect();
    assert_eq!(els, ["FTX", "AAI", "", "", "A?", "B'C"]);
    assert_eq!(unescape("plain", Some(b'?')), Cow::Borrowed("plain"));
    assert_eq!(unescape("a?:b", None), "a?:b");
    assert_eq!(unescape("dangling?", Some(b'?')), "dangling?");
}

#[test]
fn edifact_empty_elements_and_components() {
    let text = "UNB+UNOC:3+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'\
                NAD+BY+++::+'UNT+3+1'UNZ+1+R1'";
    let ic = Interchange::parse(text).unwrap();
    let nad = ic.segments().find(|s| s.tag() == "NAD").unwrap();
    let els: Vec<&str> = nad.elements().map(|e| e.as_str()).collect();
    assert_eq!(els, ["NAD", "BY", "", "", "::", ""]);
    assert_eq!(nad.element(4).unwrap().components().count(), 3);
    assert!(nad.element(9).is_none());
}

#[test]
fn edifact_missing_unz() {
    let cut = &ORDERS[..ORDERS.find("UNZ").unwrap()];
    assert_eq!(
        Interchange::parse(cut).unwrap_err(),
        Error::MissingSegment { tag: "UNZ" }
    );
    let no_unt = INVOIC.replace("UNT+15+INV1'\n", "");
    assert_eq!(
        Interchange::parse(&no_unt).unwrap_err(),
        Error::MissingSegment { tag: "UNT" }
    );
}

#[test]
fn edifact_reference_and_count_mismatch() {
    let text = ORDERS.replace("UNZ+1+REF0001", "UNZ+1+REF0009");
    assert!(matches!(
        Interchange::parse(&text).unwrap_err(),
        Error::ControlMismatch {
            header: "UNB05",
            trailer: "UNZ02",
            ..
        }
    ));
    let text = ORDERS.replace("UNZ+1+", "UNZ+2+");
    assert_eq!(
        Interchange::parse(&text).unwrap_err(),
        Error::CountMismatch {
            element: "UNZ01",
            declared: "2".into(),
            actual: 1
        }
    );
    let text = ORDERS.replace("UNT+15+", "UNT+14+");
    assert!(matches!(
        Interchange::parse(&text).unwrap_err(),
        Error::CountMismatch {
            element: "UNT01",
            ..
        }
    ));
}

#[test]
fn edifact_functional_groups_counted_by_unz() {
    let text = "UNB+UNOC:3+S+R+261210:1200+R1'UNG+ORDERS+S+R+261210:1200+G1+UN+D:96A'\
                UNH+1+ORDERS:D:96A:UN'UNT+2+1'UNH+2+ORDERS:D:96A:UN'UNT+2+2'\
                UNE+2+G1'UNZ+1+R1'";
    assert!(Interchange::parse(text).is_ok());
    let bad = text.replace("UNE+2+G1", "UNE+2+G2");
    assert!(matches!(
        Interchange::parse(&bad).unwrap_err(),
        Error::ControlMismatch {
            trailer: "UNE02",
            ..
        }
    ));
}

#[test]
fn edifact_truncated_inputs() {
    assert_eq!(
        Interchange::parse("UNA:+.").unwrap_err(),
        Error::Truncated {
            context: "UNA service string advice"
        }
    );
    let cut = &INVOIC[..INVOIC.find("BGM").unwrap() + 6];
    assert!(matches!(
        Interchange::parse(cut).unwrap_err(),
        Error::UnterminatedSegment { .. }
    ));
    // A trailing release character escapes the final terminator.
    let text = "UNB+UNOC:3+S+R+261210:1200+R1'UNZ+0+R1?'";
    assert!(matches!(
        Interchange::parse(text).unwrap_err(),
        Error::UnterminatedSegment { .. }
    ));
}

#[test]
fn non_ascii_text_is_sliced_on_char_boundaries() {
    let text = "UNB+UNOC:3+S+R+261210:1200+R1'UNH+1+INVOIC:D:96A:UN'\
                NAD+SU+++Müller Straße?+Söhne:Zürich'FTX+AAI+++日本語?:テスト'\
                UNT+4+1'UNZ+1+R1'";
    let ic = Interchange::parse(text).unwrap();
    let nad = ic.segments().find(|s| s.tag() == "NAD").unwrap();
    let name = nad.element(4).unwrap();
    assert_eq!(name.component(0).unwrap().unescape(), "Müller Straße+Söhne");
    assert_eq!(name.component(1).unwrap().as_str(), "Zürich");
    let ftx = ic.segments().find(|s| s.tag() == "FTX").unwrap();
    assert_eq!(ftx.element(4).unwrap().unescape(), "日本語:テスト");
    // Non-ASCII inside the fixed-width ISA changes its byte length.
    let x12 = X12_850.replacen("SENDERID       ", "SENDERÏD       ", 1);
    assert_eq!(
        Interchange::parse(&x12).unwrap_err(),
        Error::IsaLength { found: 107 }
    );
}

#[test]
fn unknown_empty_and_garbage_inputs() {
    assert_eq!(Interchange::parse("").unwrap_err(), Error::Empty);
    assert_eq!(Interchange::parse(" \r\n").unwrap_err(), Error::Empty);
    assert_eq!(
        Interchange::parse("<?xml version='1.0'?>").unwrap_err(),
        Error::UnknownFormat
    );
    // Empty segment (two terminators in a row) is an invalid tag.
    let text = "UNB+UNOC:3+S+R+261210:1200+R1''UNZ+0+R1'";
    assert!(matches!(
        Interchange::parse(text).unwrap_err(),
        Error::InvalidTag { .. }
    ));
    // Data segment outside any message.
    let text = "UNB+UNOC:3+S+R+261210:1200+R1'BGM+220'UNZ+0+R1'";
    assert!(matches!(
        Interchange::parse(text).unwrap_err(),
        Error::UnexpectedSegment { .. }
    ));
    // UTF-8 BOM is skipped.
    let bom = format!("\u{feff}{INVOIC}");
    assert!(Interchange::parse(&bom).is_ok());
}

#[test]
fn cli_dump_prints_one_segment_per_line() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_x12-edifact-parser"))
        .args(["dump", "tests/fixtures/edifact_orders.edi"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 17);
    assert!(lines[0].starts_with("UNB [1]=\"UNOC:3\""));

    let bad = std::process::Command::new(env!("CARGO_BIN_EXE_x12-edifact-parser"))
        .args(["dump", "Cargo.toml"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("unknown format"));

    let usage = std::process::Command::new(env!("CARGO_BIN_EXE_x12-edifact-parser"))
        .output()
        .unwrap();
    assert_eq!(usage.status.code(), Some(2));
}
