//! Streaming reader over `BufRead`.

use std::cell::Cell;
use std::io::{self, BufRead, BufReader, Read};
use std::rc::Rc;

use x12_edifact_parser::{
    Error, Format, Interchange, OwnedSegment, ParseOptions, SegmentReader, StreamError,
};

const X12_850: &str = include_str!("fixtures/x12_850.edi");
const X12_810: &str = include_str!("fixtures/x12_810.edi");
const ORDERS: &str = include_str!("fixtures/edifact_orders.edi");
const INVOIC: &str = include_str!("fixtures/edifact_invoic.edi");

fn read_all(data: &[u8], cap: usize) -> Result<Vec<OwnedSegment>, StreamError> {
    SegmentReader::new(BufReader::with_capacity(cap, data)).collect()
}

fn parse_err(r: Result<Vec<OwnedSegment>, StreamError>) -> (u64, Error) {
    match r {
        Err(StreamError::Parse(e)) => (e.offset, e.error),
        other => panic!("expected a parse error, got {other:?}"),
    }
}

/// A `BufRead` that counts how many bytes the reader has taken from it.
struct Counting<R> {
    inner: R,
    taken: Rc<Cell<usize>>,
}

impl<R: Read> Read for Counting<BufReader<R>> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.taken.set(self.taken.get() + n);
        Ok(n)
    }
}

impl<R: Read> BufRead for Counting<BufReader<R>> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.inner.fill_buf()
    }
    fn consume(&mut self, n: usize) {
        self.taken.set(self.taken.get() + n);
        self.inner.consume(n);
    }
}

#[test]
fn stream_matches_parse_for_every_fixture_and_buffer_size() {
    for src in [X12_850, X12_810, ORDERS, INVOIC] {
        let want: Vec<&str> = Interchange::parse(src)
            .unwrap()
            .segments()
            .map(|s| s.as_str())
            .collect();
        for cap in 1..=9 {
            let got = read_all(src.as_bytes(), cap).unwrap();
            let got_str: Vec<&str> = got.iter().map(|s| s.as_str()).collect();
            assert_eq!(got_str, want, "capacity {cap}");
            for seg in &got {
                let off = seg.offset() as usize;
                assert_eq!(&src[off..off + seg.as_str().len()], seg.as_str());
            }
        }
    }
}

#[test]
fn segment_crossing_read_boundaries() {
    let long_text = "X".repeat(300);
    let text = format!(
        "UNB+UNOC:3+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'FTX+AAI+++{long_text}?'{long_text}'UNT+3+1'UNZ+1+R1'"
    );
    for cap in [1, 2, 3, 16, 17, 64] {
        let segs = read_all(text.as_bytes(), cap).unwrap();
        let ftx = segs.iter().find(|s| s.segment().tag() == "FTX").unwrap();
        let el = ftx.segment().element(4).unwrap();
        assert_eq!(el.unescape(), format!("{long_text}'{long_text}"));
        assert_eq!(ftx.offset(), 52);
    }
    // A release character as the last byte of a read chunk.
    let text = "UNB+UNOC:3+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'FTX+A?'B'UNT+3+1'UNZ+1+R1'";
    let at = text.find("?'").unwrap();
    let segs = read_all(text.as_bytes(), at + 1).unwrap();
    assert_eq!(segs[2].as_str(), "FTX+A?'B");
}

#[test]
fn file_larger_than_buffer_is_read_incrementally() {
    let n = 5_000;
    let mut text = String::from("UNB+UNOC:3+S+R+261210:1200+BIG'\n");
    for i in 1..=n {
        text.push_str(&format!(
            "UNH+{i}+ORDERS:D:96A:UN'\nBGM+220+PO{i}+9'\nUNT+3+{i}'\n"
        ));
    }
    text.push_str(&format!("UNZ+{n}+BIG'\n"));
    assert!(text.len() > 200_000);

    let taken = Rc::new(Cell::new(0));
    let src = Counting {
        inner: BufReader::with_capacity(64, text.as_bytes()),
        taken: Rc::clone(&taken),
    };
    let mut reader = SegmentReader::new(src).max_segment_len(128);
    let first = reader.next().unwrap().unwrap();
    assert_eq!(first.segment().tag(), "UNB");
    // Only a small prefix of the input has been read so far.
    assert!(taken.get() <= 128, "took {} bytes", taken.get());
    let mut count = 1u64;
    for seg in reader.by_ref() {
        seg.unwrap();
        count += 1;
    }
    assert_eq!(count, 2 + 3 * n as u64);
    assert_eq!(reader.segment_count(), count);
    assert_eq!(reader.interchange_count(), 1);
    assert_eq!(taken.get(), text.len());
}

#[test]
fn several_interchanges_with_different_delimiters() {
    let text = format!("{X12_850}{ORDERS}\r\n\r\n{INVOIC}{X12_810}");
    let mut reader = SegmentReader::new(BufReader::with_capacity(7, text.as_bytes()));
    let segs: Vec<OwnedSegment> = reader.by_ref().map(Result::unwrap).collect();
    assert_eq!(reader.interchange_count(), 4);
    let want: usize = Interchange::parse_all(&text)
        .unwrap()
        .iter()
        .map(|ic| ic.segments().count())
        .sum();
    assert_eq!(segs.len(), want);
    let formats: Vec<Format> = segs
        .iter()
        .filter(|s| matches!(s.segment().tag(), "ISA" | "UNB"))
        .map(|s| s.format())
        .collect();
    assert_eq!(
        formats,
        [Format::X12, Format::Edifact, Format::Edifact, Format::X12]
    );
    let unb2 = segs.iter().filter(|s| s.segment().tag() == "UNB").nth(1);
    assert_eq!(unb2.unwrap().delimiters().release, Some(b'?'));
    assert_eq!(segs[0].delimiters().element, b'*');
}

#[test]
fn stream_repetition_separator_for_syntax_version_4() {
    let v4 = "UNB+UNOC:4+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'FTX+AAI+++A*B'UNT+3+1'UNZ+1+R1'";
    let segs = read_all(v4.as_bytes(), 5).unwrap();
    assert_eq!(segs[0].delimiters().repetition, Some(b'*'));
    let ftx = segs[2].segment();
    let reps: Vec<&str> = ftx
        .element(4)
        .unwrap()
        .repetitions()
        .map(|e| e.as_str())
        .collect();
    assert_eq!(reps, ["A", "B"]);
    let una = "UNA:+.?*'UNB+UNOC:4+S+R+261210:1200+R1'UNZ+0+R1'";
    let segs = read_all(una.as_bytes(), 2).unwrap();
    assert_eq!(segs[0].delimiters().repetition, Some(b'*'));
    assert_eq!(segs[0].offset(), 9);
}

#[test]
fn segment_size_limit_gives_a_clear_error() {
    let text = format!(
        "UNB+UNOC:3+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'FTX+AAI+++{}'UNT+3+1'UNZ+1+R1'",
        "Y".repeat(200)
    );
    let r: Result<Vec<_>, _> = SegmentReader::new(BufReader::with_capacity(8, text.as_bytes()))
        .max_segment_len(100)
        .collect();
    let err = r.unwrap_err();
    assert_eq!(
        err.to_string(),
        "byte 52: segment longer than the 100-byte limit"
    );
    assert_eq!(
        parse_err(Err(err)),
        (52, Error::SegmentTooLong { limit: 100 })
    );
    // A large enough limit accepts it.
    let ok: Result<Vec<_>, _> = SegmentReader::new(text.as_bytes())
        .max_segment_len(300)
        .collect();
    assert_eq!(ok.unwrap().len(), 5);
    // Also when the whole segment arrives in one chunk.
    let r: Result<Vec<_>, _> = SegmentReader::new(text.as_bytes())
        .max_segment_len(100)
        .collect();
    assert_eq!(parse_err(r).1, Error::SegmentTooLong { limit: 100 });
}

#[test]
fn stream_reports_envelope_errors_with_offsets() {
    let text = ORDERS.replace("UNT+15+", "UNT+14+");
    let (off, err) = parse_err(read_all(text.as_bytes(), 3));
    assert_eq!(off as usize, text.find("UNT").unwrap());
    assert!(matches!(
        err,
        Error::CountMismatch {
            element: "UNT01",
            ..
        }
    ));
    // Missing trailer at end of input.
    let cut = &X12_850[..X12_850.find("IEA").unwrap()];
    assert_eq!(
        parse_err(read_all(cut.as_bytes(), 5)),
        (cut.len() as u64, Error::MissingSegment { tag: "IEA" })
    );
    // Numeric option applies to the stream too.
    let x12 = X12_850.replace("IEA*1*000000101", "IEA*1*101");
    assert!(read_all(x12.as_bytes(), 5).is_err());
    let opts = ParseOptions::default().numeric_control_numbers(true);
    let ok: Result<Vec<_>, _> = SegmentReader::with_options(x12.as_bytes(), opts).collect();
    assert_eq!(ok.unwrap().len(), 12);
}

#[test]
fn check_envelope_off_only_tokenizes() {
    let text = ORDERS.replace("UNT+15+", "UNT+99+");
    let segs: Vec<_> = SegmentReader::new(text.as_bytes())
        .check_envelope(false)
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(segs.len(), 17);
    // Without a trailer the stream just ends.
    let cut = &X12_850[..X12_850.find("IEA").unwrap()];
    let segs: Vec<_> = SegmentReader::new(cut.as_bytes())
        .check_envelope(false)
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(segs.len(), 11);
}

#[test]
fn stream_tokenizer_errors() {
    // Unterminated last segment.
    let text = "UNB+UNOC:3+S+R+261210:1200+R1'UNZ+0+R1";
    assert_eq!(
        parse_err(read_all(text.as_bytes(), 4)),
        (30, Error::UnterminatedSegment { offset: 30 })
    );
    // Invalid UTF-8 inside a segment.
    let mut bytes = b"UNB+UNOC:3+S+R+261210:1200+R1'UNH+1+X'FTX+".to_vec();
    bytes.extend_from_slice(&[0xC3, 0x28]);
    bytes.extend_from_slice(b"'UNT+3+1'UNZ+1+R1'");
    assert_eq!(parse_err(read_all(&bytes, 4)), (38, Error::InvalidUtf8));
    // Empty, whitespace-only and unknown input.
    assert_eq!(parse_err(read_all(b"", 4)), (0, Error::Empty));
    assert_eq!(parse_err(read_all(b" \r\n\t ", 2)), (0, Error::Empty));
    assert_eq!(parse_err(read_all(b"<xml/>", 2)), (0, Error::UnknownFormat));
    assert_eq!(parse_err(read_all(b"  x", 2)), (0, Error::UnknownFormat));
    // Truncated headers.
    assert_eq!(
        parse_err(read_all(b"UNA:+.", 2)).1,
        Error::Truncated {
            context: "UNA service string advice"
        }
    );
    assert_eq!(
        parse_err(read_all(&X12_850.as_bytes()[..60], 7)).1,
        Error::Truncated {
            context: "ISA header"
        }
    );
    // Empty segment tag.
    let text = "UNB+UNOC:3+S+R+261210:1200+R1''UNZ+0+R1'";
    assert_eq!(
        parse_err(read_all(text.as_bytes(), 3)),
        (30, Error::InvalidTag { offset: 30 })
    );
    // Junk after the last interchange.
    let text = format!("{INVOIC}junk");
    assert_eq!(
        parse_err(read_all(text.as_bytes(), 16)),
        (INVOIC.len() as u64, Error::UnknownFormat)
    );
    // BOM is skipped and counted in offsets.
    let bom = format!("\u{feff}{INVOIC}");
    let segs = read_all(bom.as_bytes(), 2).unwrap();
    assert_eq!(segs[0].offset(), 3);
}

#[test]
fn io_errors_are_reported_and_end_the_iterator() {
    struct Failing(usize);
    impl Read for Failing {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                return Err(io::Error::other("disk on fire"));
            }
            let n = self.0.min(buf.len());
            let src = &X12_850.as_bytes()[..n];
            buf[..n].copy_from_slice(src);
            self.0 = 0;
            Ok(n)
        }
    }
    let mut reader = SegmentReader::new(BufReader::new(Failing(200)));
    let mut results: Vec<_> = reader.by_ref().collect();
    assert_eq!(results[0].as_ref().unwrap().segment().tag(), "ISA");
    let err = results.pop().unwrap().unwrap_err();
    assert!(results.iter().all(|r| r.is_ok()));
    assert!(matches!(err, StreamError::Io(_)));
    assert!(err.to_string().contains("disk on fire"));
    assert!(reader.next().is_none());
}

#[test]
fn stream_una_position_5_is_ignored_for_syntax_version_3() {
    let v3 = "UNA:+.?*'\nUNB+UNOC:3+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'\
              FTX+AAI+++A*B'UNT+3+1'UNZ+1+R1'";
    let v4 = v3.replace("UNOC:3", "UNOC:4");
    let both = format!("{v3}\n{v4}");
    let segs = read_all(both.as_bytes(), 3).unwrap();
    assert_eq!(segs.len(), 10);
    assert_eq!(segs[2].delimiters().repetition, None);
    assert_eq!(segs[7].delimiters().repetition, Some(b'*'));
    let reps = segs[2].segment().element(4).unwrap().repetitions().count();
    assert_eq!(reps, 1);
}
