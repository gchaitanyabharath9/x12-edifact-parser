//! Borrowing tokenizer for ANSI X12 and UN/EDIFACT interchanges.
//!
//! [`Interchange::parse`] detects the format, reads the delimiters from the
//! ISA header (X12) or the optional UNA service string advice (EDIFACT),
//! checks that every segment is terminated, and checks the envelope control
//! segments (ISA/IEA, GS/GE, ST/SE for X12; UNB/UNZ, UNG/UNE, UNH/UNT for
//! EDIFACT). After a successful parse, [`Interchange::segments`] iterates
//! segments, elements and components as `&str` slices of the input. Text that
//! contains EDIFACT release characters can be decoded with
//! [`Element::unescape`], [`Component::unescape`] or the free function
//! [`unescape`], which return [`Cow<str>`] and only allocate when a release
//! character is actually present.
//!
//! ```
//! use x12_edifact_zero::{Format, Interchange};
//!
//! let edi = "UNB+UNOC:3+SENDER+RECEIVER+261210:1200+REF1'\
//!            UNH+1+ORDERS:D:96A:UN'FTX+AAI+++Call ahead?+confirm'UNT+3+1'\
//!            UNZ+1+REF1'";
//! let ic = Interchange::parse(edi).unwrap();
//! assert_eq!(ic.format(), Format::Edifact);
//! let ftx = ic.segments().find(|s| s.tag() == "FTX").unwrap();
//! assert_eq!(ftx.element(4).unwrap().as_str(), "Call ahead?+confirm");
//! assert_eq!(ftx.element(4).unwrap().unescape(), "Call ahead+confirm");
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::borrow::Cow;
use std::fmt;

/// Length in bytes of an X12 ISA segment, terminator included.
pub const ISA_LEN: usize = 106;

/// The interchange syntax detected by [`Interchange::parse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// ANSI ASC X12 (starts with `ISA`).
    X12,
    /// UN/EDIFACT (starts with `UNA` or `UNB`).
    Edifact,
}

/// Delimiter set in effect for an interchange. All delimiters are ASCII bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delimiters {
    /// Separates elements within a segment (`*` / `+` by convention).
    pub element: u8,
    /// Separates components within a composite element (`:` by convention).
    pub component: u8,
    /// X12 repetition separator from ISA11, if ISA11 holds a separator.
    pub repetition: Option<u8>,
    /// Ends a segment (`~` / `'` by convention).
    pub segment: u8,
    /// EDIFACT release (escape) character; `None` for X12.
    pub release: Option<u8>,
    /// EDIFACT decimal mark from UNA; `None` for X12.
    pub decimal: Option<u8>,
}

impl Delimiters {
    /// EDIFACT defaults used when no UNA segment is present: `:+.? '`.
    pub const EDIFACT_DEFAULT: Delimiters = Delimiters {
        element: b'+',
        component: b':',
        repetition: None,
        segment: b'\'',
        release: Some(b'?'),
        decimal: Some(b'.'),
    };

    fn validate(&self) -> Result<(), Error> {
        let mut set: Vec<(&'static str, u8)> = vec![
            ("element separator", self.element),
            ("component separator", self.component),
            ("segment terminator", self.segment),
        ];
        if let Some(r) = self.repetition {
            set.push(("repetition separator", r));
        }
        if let Some(r) = self.release {
            set.push(("release character", r));
        }
        for &(name, b) in &set {
            if !b.is_ascii() || b.is_ascii_alphanumeric() || b == b' ' {
                return Err(Error::InvalidDelimiter(format!(
                    "{name} must be an ASCII non-alphanumeric, non-space character (found byte 0x{b:02X})"
                )));
            }
        }
        for (i, &(a_name, a)) in set.iter().enumerate() {
            for &(b_name, b) in &set[i + 1..] {
                if a == b {
                    return Err(Error::InvalidDelimiter(format!(
                        "{a_name} and {b_name} are both {:?}",
                        a as char
                    )));
                }
            }
        }
        Ok(())
    }
}

/// Everything that can go wrong in [`Interchange::parse`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The input is empty (or only whitespace).
    Empty,
    /// The input starts with neither `ISA`, `UNA` nor `UNB`.
    UnknownFormat,
    /// The input ends inside a fixed-layout header.
    Truncated {
        /// What was being read.
        context: &'static str,
    },
    /// The ISA segment is not exactly [`ISA_LEN`] bytes long.
    IsaLength {
        /// Length found, terminator included.
        found: usize,
    },
    /// A delimiter is unusable (non-ASCII, alphanumeric, duplicated, ...).
    InvalidDelimiter(String),
    /// Trailing data after the last segment terminator.
    UnterminatedSegment {
        /// Byte offset where the unterminated data starts.
        offset: usize,
    },
    /// A segment with an empty or non-alphanumeric tag.
    InvalidTag {
        /// Byte offset of the segment.
        offset: usize,
    },
    /// A required envelope segment is missing.
    MissingSegment {
        /// Tag of the missing segment.
        tag: &'static str,
    },
    /// An envelope segment (or data segment) appears where it is not allowed.
    UnexpectedSegment {
        /// Tag of the offending segment.
        tag: String,
        /// Zero-based segment index in the interchange.
        index: usize,
    },
    /// A header/trailer control reference pair does not match.
    ControlMismatch {
        /// Header element, e.g. `ISA13`.
        header: &'static str,
        /// Trailer element, e.g. `IEA02`.
        trailer: &'static str,
        /// Value found in the header.
        header_value: String,
        /// Value found in the trailer.
        trailer_value: String,
    },
    /// A trailer count element does not match what was counted.
    CountMismatch {
        /// Trailer element holding the count, e.g. `IEA01`.
        element: &'static str,
        /// Declared value as written.
        declared: String,
        /// Number actually counted.
        actual: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Empty => write!(f, "input is empty"),
            Error::UnknownFormat => {
                write!(f, "unknown format: input must start with ISA, UNA or UNB")
            }
            Error::Truncated { context } => write!(f, "input truncated inside {context}"),
            Error::IsaLength { found } => write!(
                f,
                "ISA segment must be exactly {ISA_LEN} bytes including its terminator \
                 (trailing newline excluded); found {found}"
            ),
            Error::InvalidDelimiter(why) => write!(f, "invalid delimiter: {why}"),
            Error::UnterminatedSegment { offset } => {
                write!(f, "unterminated segment at byte {offset}")
            }
            Error::InvalidTag { offset } => {
                write!(f, "segment at byte {offset} has an empty or invalid tag")
            }
            Error::MissingSegment { tag } => write!(f, "missing {tag} segment"),
            Error::UnexpectedSegment { tag, index } => {
                write!(f, "unexpected {tag} segment at segment index {index}")
            }
            Error::ControlMismatch {
                header,
                trailer,
                header_value,
                trailer_value,
            } => write!(
                f,
                "control reference mismatch: {header}={header_value:?} but {trailer}={trailer_value:?}"
            ),
            Error::CountMismatch {
                element,
                declared,
                actual,
            } => write!(f, "{element} declares {declared:?} but {actual} were counted"),
        }
    }
}

impl std::error::Error for Error {}

/// Remove release characters: `?+` becomes `+`, `??` becomes `?`.
///
/// Returns [`Cow::Borrowed`] when `release` is `None` or does not occur.
/// A lone release character at the very end is kept as-is.
pub fn unescape(s: &str, release: Option<u8>) -> Cow<'_, str> {
    let Some(rel) = release else {
        return Cow::Borrowed(s);
    };
    if !s.as_bytes().contains(&rel) {
        return Cow::Borrowed(s);
    }
    let rel = rel as char;
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == rel {
            match chars.next() {
                Some(next) => out.push(next),
                None => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// Iterator splitting a `&str` on an ASCII separator, honouring a release byte.
/// An empty input yields one empty piece.
#[derive(Debug, Clone)]
struct Split<'a> {
    rest: Option<&'a str>,
    sep: Option<u8>,
    release: Option<u8>,
}

impl<'a> Split<'a> {
    fn new(s: &'a str, sep: impl Into<Option<u8>>, release: Option<u8>) -> Self {
        Split {
            rest: Some(s),
            sep: sep.into(),
            release,
        }
    }
}

impl<'a> Iterator for Split<'a> {
    type Item = &'a str;
    fn next(&mut self) -> Option<&'a str> {
        let s = self.rest?;
        let hit = self
            .sep
            .and_then(|sep| find_unreleased(s.as_bytes(), 0, sep, self.release));
        match hit {
            Some(i) => {
                // `sep` is ASCII, so `i` and `i + 1` are char boundaries.
                self.rest = Some(&s[i + 1..]);
                Some(&s[..i])
            }
            None => {
                self.rest = None;
                Some(s)
            }
        }
    }
}

/// Index of the first `target` byte at or after `start` that is not preceded
/// by an active release byte.
fn find_unreleased(bytes: &[u8], start: usize, target: u8, release: Option<u8>) -> Option<usize> {
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if Some(b) == release {
            i += 2;
            continue;
        }
        if b == target {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn skip_newlines(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && (bytes[i] == b'\r' || bytes[i] == b'\n') {
        i += 1;
    }
    i
}

/// One segment, without its terminator.
#[derive(Debug, Clone, Copy)]
pub struct Segment<'a> {
    raw: &'a str,
    delims: Delimiters,
}

impl<'a> Segment<'a> {
    /// The segment text without its terminator, still escaped.
    pub fn as_str(&self) -> &'a str {
        self.raw
    }

    /// The segment tag (element 0), e.g. `ISA`, `BEG`, `UNH`.
    pub fn tag(&self) -> &'a str {
        self.elements().next().map_or("", |e| e.raw)
    }

    /// All elements, starting with the tag at index 0, so `element(n)` lines up
    /// with standard numbering (`ISA13` is `element(13)`).
    pub fn elements(&self) -> impl Iterator<Item = Element<'a>> + Clone {
        let delims = self.delims;
        Split::new(self.raw, delims.element, delims.release).map(move |raw| Element { raw, delims })
    }

    /// Element `n` (0 = tag), or `None` if the segment has fewer elements.
    pub fn element(&self, n: usize) -> Option<Element<'a>> {
        self.elements().nth(n)
    }

    /// Number of elements including the tag.
    pub fn len(&self) -> usize {
        self.elements().count()
    }

    /// Always `false`: a segment has at least its tag.
    pub fn is_empty(&self) -> bool {
        false
    }
}

/// One element of a segment. May be composite (see [`Element::components`]).
#[derive(Debug, Clone, Copy)]
pub struct Element<'a> {
    raw: &'a str,
    delims: Delimiters,
}

impl<'a> Element<'a> {
    /// The element text as it appears in the input (release characters kept).
    pub fn as_str(&self) -> &'a str {
        self.raw
    }

    /// `true` if the element is empty (e.g. `**` in X12, `++` in EDIFACT).
    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    /// Element text with release characters removed. Borrows when possible.
    pub fn unescape(&self) -> Cow<'a, str> {
        unescape(self.raw, self.delims.release)
    }

    /// Components split on the component separator. A simple element yields
    /// exactly one component equal to the whole element.
    pub fn components(&self) -> impl Iterator<Item = Component<'a>> + Clone {
        let release = self.delims.release;
        Split::new(self.raw, self.delims.component, release)
            .map(move |raw| Component { raw, release })
    }

    /// Component `n` (0-based).
    pub fn component(&self, n: usize) -> Option<Component<'a>> {
        self.components().nth(n)
    }

    /// X12 repetitions split on the ISA11 repetition separator. Without a
    /// repetition separator this yields the element itself once.
    pub fn repetitions(&self) -> impl Iterator<Item = Element<'a>> + Clone {
        let delims = self.delims;
        Split::new(self.raw, delims.repetition, delims.release)
            .map(move |raw| Element { raw, delims })
    }
}

/// One component of a composite element.
#[derive(Debug, Clone, Copy)]
pub struct Component<'a> {
    raw: &'a str,
    release: Option<u8>,
}

impl<'a> Component<'a> {
    /// The component text as it appears in the input.
    pub fn as_str(&self) -> &'a str {
        self.raw
    }

    /// `true` if the component is empty.
    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    /// Component text with release characters removed. Borrows when possible.
    pub fn unescape(&self) -> Cow<'a, str> {
        unescape(self.raw, self.release)
    }
}

/// Iterator over the segments of a parsed [`Interchange`].
#[derive(Debug, Clone)]
pub struct Segments<'a> {
    input: &'a str,
    pos: usize,
    delims: Delimiters,
}

impl<'a> Segments<'a> {
    /// Fallible step used during validation; the public iterator only runs on
    /// input that already passed it.
    fn try_next(&mut self) -> Result<Option<(usize, Segment<'a>)>, Error> {
        let bytes = self.input.as_bytes();
        let start = skip_newlines(bytes, self.pos);
        if start >= bytes.len() {
            self.pos = start;
            return Ok(None);
        }
        let end = find_unreleased(bytes, start, self.delims.segment, self.delims.release)
            .ok_or(Error::UnterminatedSegment { offset: start })?;
        self.pos = end + 1;
        let seg = Segment {
            raw: &self.input[start..end],
            delims: self.delims,
        };
        let tag = seg.tag();
        if tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(Error::InvalidTag { offset: start });
        }
        Ok(Some((start, seg)))
    }
}

impl<'a> Iterator for Segments<'a> {
    type Item = Segment<'a>;
    fn next(&mut self) -> Option<Segment<'a>> {
        self.try_next().ok().flatten().map(|(_, s)| s)
    }
}

/// A parsed, envelope-checked interchange borrowing from the input text.
#[derive(Debug, Clone)]
pub struct Interchange<'a> {
    input: &'a str,
    body_start: usize,
    format: Format,
    delims: Delimiters,
    una: Option<&'a str>,
}

impl<'a> Interchange<'a> {
    /// Detect the format, read delimiters, tokenize and check the envelope.
    pub fn parse(input: &'a str) -> Result<Self, Error> {
        let input = input.strip_prefix('\u{feff}').unwrap_or(input);
        if input.trim().is_empty() {
            return Err(Error::Empty);
        }
        if input.starts_with("ISA") {
            parse_x12(input)
        } else if input.starts_with("UNA") || input.starts_with("UNB") {
            parse_edifact(input)
        } else {
            Err(Error::UnknownFormat)
        }
    }

    /// The detected format.
    pub fn format(&self) -> Format {
        self.format
    }

    /// Delimiters in effect.
    pub fn delimiters(&self) -> Delimiters {
        self.delims
    }

    /// The raw UNA service string advice (9 bytes), if present.
    pub fn una(&self) -> Option<&'a str> {
        self.una
    }

    /// Interchange control reference: ISA13 (X12) or UNB05 (EDIFACT), as written.
    pub fn control_number(&self) -> &'a str {
        let idx = match self.format {
            Format::X12 => 13,
            Format::Edifact => 5,
        };
        self.segments()
            .next()
            .and_then(|s| s.element(idx))
            .map_or("", |e| e.as_str())
    }

    /// Iterate segments (UNA excluded; ISA and UNB included).
    pub fn segments(&self) -> Segments<'a> {
        Segments {
            input: self.input,
            pos: self.body_start,
            delims: self.delims,
        }
    }
}

fn val<'a>(seg: &Segment<'a>, n: usize) -> Cow<'a, str> {
    match seg.element(n) {
        Some(e) => match e.unescape() {
            Cow::Borrowed(s) => Cow::Borrowed(s.trim()),
            Cow::Owned(s) => Cow::Owned(s.trim().to_owned()),
        },
        None => Cow::Borrowed(""),
    }
}

fn check_control(
    header: &'static str,
    trailer: &'static str,
    header_value: &str,
    trailer_value: &str,
) -> Result<(), Error> {
    if header_value == trailer_value {
        Ok(())
    } else {
        Err(Error::ControlMismatch {
            header,
            trailer,
            header_value: header_value.to_owned(),
            trailer_value: trailer_value.to_owned(),
        })
    }
}

fn check_count(element: &'static str, declared: &str, actual: usize) -> Result<(), Error> {
    if declared.parse::<usize>().ok() == Some(actual) {
        Ok(())
    } else {
        Err(Error::CountMismatch {
            element,
            declared: declared.to_owned(),
            actual,
        })
    }
}

fn unexpected(seg: &Segment<'_>, index: usize) -> Error {
    Error::UnexpectedSegment {
        tag: seg.tag().to_owned(),
        index,
    }
}

fn parse_x12(input: &str) -> Result<Interchange<'_>, Error> {
    let bytes = input.as_bytes();
    const CTX: &str = "ISA header";
    if bytes.len() < 4 {
        return Err(Error::Truncated { context: CTX });
    }
    let element = bytes[3];
    // Find the 16th element separator; ISA16 follows it, then the terminator.
    let mut seps = 1;
    let mut i = 4;
    while seps < 16 {
        if i >= bytes.len() {
            return Err(Error::Truncated { context: CTX });
        }
        if bytes[i] == element {
            seps += 1;
        }
        i += 1;
    }
    // `i` is now just past the 16th separator: ISA16 at i, terminator at i+1.
    if i + 1 >= bytes.len() {
        return Err(Error::Truncated { context: CTX });
    }
    let component = bytes[i];
    let segment = bytes[i + 1];
    let found = i + 2;
    if found != ISA_LEN {
        return Err(Error::IsaLength { found });
    }
    if bytes[..i + 1].contains(&segment) {
        return Err(Error::InvalidDelimiter(
            "segment terminator also appears inside the ISA segment".into(),
        ));
    }
    if !bytes[..ISA_LEN].is_ascii() {
        return Err(Error::InvalidDelimiter(
            "ISA segment contains non-ASCII bytes".into(),
        ));
    }
    // ISA is ASCII, so slicing at byte offsets is safe.
    let isa11 = input[..ISA_LEN - 1]
        .split(element as char)
        .nth(11)
        .unwrap_or("");
    let repetition = match isa11.as_bytes() {
        [b] if !b.is_ascii_alphanumeric() && *b != b' ' => Some(*b),
        _ => None,
    };
    let delims = Delimiters {
        element,
        component,
        repetition,
        segment,
        release: None,
        decimal: None,
    };
    delims.validate()?;
    let ic = Interchange {
        input,
        body_start: 0,
        format: Format::X12,
        delims,
        una: None,
    };
    check_x12_envelope(&ic)?;
    Ok(ic)
}

fn check_x12_envelope(ic: &Interchange<'_>) -> Result<(), Error> {
    let mut it = ic.segments();
    let (_, isa) = it.try_next()?.ok_or(Error::MissingSegment { tag: "ISA" })?;
    let isa13 = val(&isa, 13);
    let mut gs_count = 0usize;
    let mut group: Option<(Cow<'_, str>, usize)> = None; // (GS06, ST count)
    let mut tx: Option<(Cow<'_, str>, usize)> = None; // (ST02, segment count)
    let mut closed = false;
    let mut index = 0;
    while let Some((_, seg)) = it.try_next()? {
        index += 1;
        if closed {
            return Err(unexpected(&seg, index));
        }
        match seg.tag() {
            "GS" => {
                if group.is_some() {
                    return Err(unexpected(&seg, index));
                }
                gs_count += 1;
                group = Some((val(&seg, 6), 0));
            }
            "ST" => match (&mut group, &tx) {
                (Some((_, st_count)), None) => {
                    *st_count += 1;
                    tx = Some((val(&seg, 2), 1));
                }
                _ => return Err(unexpected(&seg, index)),
            },
            "SE" => {
                let Some((st02, count)) = tx.take() else {
                    return Err(unexpected(&seg, index));
                };
                check_control("ST02", "SE02", &st02, &val(&seg, 2))?;
                check_count("SE01", &val(&seg, 1), count + 1)?;
            }
            "GE" => {
                if tx.is_some() {
                    return Err(Error::MissingSegment { tag: "SE" });
                }
                let Some((gs06, st_count)) = group.take() else {
                    return Err(unexpected(&seg, index));
                };
                check_control("GS06", "GE02", &gs06, &val(&seg, 2))?;
                check_count("GE01", &val(&seg, 1), st_count)?;
            }
            "IEA" => {
                if tx.is_some() {
                    return Err(Error::MissingSegment { tag: "SE" });
                }
                if group.is_some() {
                    return Err(Error::MissingSegment { tag: "GE" });
                }
                check_control("ISA13", "IEA02", &isa13, &val(&seg, 2))?;
                check_count("IEA01", &val(&seg, 1), gs_count)?;
                closed = true;
            }
            "ISA" => return Err(unexpected(&seg, index)),
            "TA1" if tx.is_none() => {}
            _ => match &mut tx {
                Some((_, count)) => *count += 1,
                None => return Err(unexpected(&seg, index)),
            },
        }
    }
    if tx.is_some() {
        return Err(Error::MissingSegment { tag: "SE" });
    }
    if group.is_some() {
        return Err(Error::MissingSegment { tag: "GE" });
    }
    if !closed {
        return Err(Error::MissingSegment { tag: "IEA" });
    }
    Ok(())
}

fn parse_edifact(input: &str) -> Result<Interchange<'_>, Error> {
    let bytes = input.as_bytes();
    let (delims, body_start, una) = if input.starts_with("UNA") {
        if bytes.len() < 9 {
            return Err(Error::Truncated {
                context: "UNA service string advice",
            });
        }
        let s = &bytes[3..9];
        if !s.is_ascii() {
            return Err(Error::InvalidDelimiter(
                "UNA service string advice contains non-ASCII bytes".into(),
            ));
        }
        let delims = Delimiters {
            component: s[0],
            element: s[1],
            decimal: Some(s[2]),
            release: (s[3] != b' ').then_some(s[3]),
            repetition: None,
            segment: s[5],
        };
        (delims, skip_newlines(bytes, 9), Some(&input[..9]))
    } else {
        (Delimiters::EDIFACT_DEFAULT, 0, None)
    };
    delims.validate()?;
    let ic = Interchange {
        input,
        body_start,
        format: Format::Edifact,
        delims,
        una,
    };
    check_edifact_envelope(&ic)?;
    Ok(ic)
}

fn check_edifact_envelope(ic: &Interchange<'_>) -> Result<(), Error> {
    let mut it = ic.segments();
    let (_, unb) = it.try_next()?.ok_or(Error::MissingSegment { tag: "UNB" })?;
    if unb.tag() != "UNB" {
        return Err(Error::MissingSegment { tag: "UNB" });
    }
    let unb05 = val(&unb, 5);
    let mut groups = 0usize;
    let mut messages = 0usize;
    let mut group: Option<(Cow<'_, str>, usize)> = None; // (UNG05, UNH count)
    let mut msg: Option<(Cow<'_, str>, usize)> = None; // (UNH01, segment count)
    let mut closed = false;
    let mut index = 0;
    while let Some((_, seg)) = it.try_next()? {
        index += 1;
        if closed {
            return Err(unexpected(&seg, index));
        }
        match seg.tag() {
            "UNG" => {
                if group.is_some() || msg.is_some() || (messages > 0 && groups == 0) {
                    return Err(unexpected(&seg, index));
                }
                groups += 1;
                group = Some((val(&seg, 5), 0));
            }
            "UNH" => {
                if msg.is_some() || (groups > 0 && group.is_none()) {
                    return Err(unexpected(&seg, index));
                }
                messages += 1;
                if let Some((_, n)) = &mut group {
                    *n += 1;
                }
                msg = Some((val(&seg, 1), 1));
            }
            "UNT" => {
                let Some((unh01, count)) = msg.take() else {
                    return Err(unexpected(&seg, index));
                };
                check_control("UNH01", "UNT02", &unh01, &val(&seg, 2))?;
                check_count("UNT01", &val(&seg, 1), count + 1)?;
            }
            "UNE" => {
                if msg.is_some() {
                    return Err(Error::MissingSegment { tag: "UNT" });
                }
                let Some((ung05, n)) = group.take() else {
                    return Err(unexpected(&seg, index));
                };
                check_control("UNG05", "UNE02", &ung05, &val(&seg, 2))?;
                check_count("UNE01", &val(&seg, 1), n)?;
            }
            "UNZ" => {
                if msg.is_some() {
                    return Err(Error::MissingSegment { tag: "UNT" });
                }
                if group.is_some() {
                    return Err(Error::MissingSegment { tag: "UNE" });
                }
                check_control("UNB05", "UNZ02", &unb05, &val(&seg, 2))?;
                let counted = if groups > 0 { groups } else { messages };
                check_count("UNZ01", &val(&seg, 1), counted)?;
                closed = true;
            }
            "UNA" | "UNB" => return Err(unexpected(&seg, index)),
            _ => match &mut msg {
                Some((_, count)) => *count += 1,
                None => return Err(unexpected(&seg, index)),
            },
        }
    }
    if msg.is_some() {
        return Err(Error::MissingSegment { tag: "UNT" });
    }
    if group.is_some() {
        return Err(Error::MissingSegment { tag: "UNE" });
    }
    if !closed {
        return Err(Error::MissingSegment { tag: "UNZ" });
    }
    Ok(())
}
