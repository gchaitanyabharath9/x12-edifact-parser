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
//! Other entry points:
//!
//! - [`Interchange::parse_all`] reads several interchanges from one input.
//! - [`Interchange::parse_with`] takes [`ParseOptions`] (for example numeric
//!   control-number comparison) and returns a [`LocatedError`] with the byte
//!   offset of the problem.
//! - [`SegmentReader`] reads segments from any [`std::io::BufRead`] without
//!   holding the whole input in memory, checking envelopes as it goes.
//!
//! ```
//! use x12_edifact_parser::{Format, Interchange};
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

mod stream;
pub use stream::{OwnedSegment, SegmentReader, StreamError};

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
    /// Repetition separator: X12 ISA11 if it holds a separator; EDIFACT UNA
    /// position 5 if not a space and UNB declares syntax version 4, or `*`
    /// for syntax version 4 without UNA.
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

/// Everything that can go wrong in [`Interchange::parse`] and [`SegmentReader`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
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
    /// [`SegmentReader`]: a segment (or header) is longer than the limit
    /// set with [`SegmentReader::max_segment_len`].
    SegmentTooLong {
        /// The limit in bytes.
        limit: usize,
    },
    /// [`SegmentReader`]: a segment is not valid UTF-8.
    InvalidUtf8,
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
            Error::SegmentTooLong { limit } => {
                write!(f, "segment longer than the {limit}-byte limit")
            }
            Error::InvalidUtf8 => write!(f, "segment is not valid UTF-8"),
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

    /// Repetitions split on the repetition separator (X12 ISA11, EDIFACT
    /// syntax version 4). Release characters are honoured. Without a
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
        check_tag(&seg, start)?;
        Ok(Some((start, seg)))
    }
}

impl<'a> Iterator for Segments<'a> {
    type Item = Segment<'a>;
    fn next(&mut self) -> Option<Segment<'a>> {
        self.try_next().ok().flatten().map(|(_, s)| s)
    }
}

fn check_tag(seg: &Segment<'_>, offset: usize) -> Result<(), Error> {
    let tag = seg.tag();
    if tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(Error::InvalidTag { offset });
    }
    Ok(())
}

/// Options for [`Interchange::parse_with`], [`Interchange::parse_all_with`]
/// and [`SegmentReader::with_options`].
///
/// ```
/// use x12_edifact_parser::{Interchange, ParseOptions};
///
/// // UNB05 is "0001" but UNZ02 is "1": a text mismatch, a numeric match.
/// let edi = "UNB+UNOC:3+S+R+261210:1200+0001'UNZ+0+1'";
/// assert!(Interchange::parse(edi).is_err());
/// let opts = ParseOptions::default().numeric_control_numbers(true);
/// assert!(Interchange::parse_with(edi, opts).is_ok());
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParseOptions {
    numeric: bool,
}

impl ParseOptions {
    /// Compare header/trailer control references numerically when both are
    /// all ASCII digits, so `0001` equals `1`. Off by default: values are
    /// compared as trimmed text. Values that are not all digits are always
    /// compared as text.
    pub fn numeric_control_numbers(mut self, on: bool) -> Self {
        self.numeric = on;
        self
    }

    /// Whether numeric control-number comparison is on.
    pub fn is_numeric_control_numbers(&self) -> bool {
        self.numeric
    }
}

/// An [`Error`] together with the byte offset in the input where it was found.
///
/// For errors at a segment, the offset is the first byte of that segment.
/// For a missing trailer it is the end of the data that was read. For header
/// problems (delimiters, ISA length) it is the start of the interchange.
/// Offsets count from the start of the input, including any UTF-8 BOM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocatedError {
    /// Byte offset from the start of the input.
    pub offset: u64,
    /// What went wrong.
    pub error: Error,
}

impl LocatedError {
    fn at(offset: usize, error: Error) -> Self {
        // An error that carries its own offset wins over the caller's guess.
        let offset = match &error {
            Error::UnterminatedSegment { offset } | Error::InvalidTag { offset } => *offset,
            _ => offset,
        };
        LocatedError {
            offset: offset as u64,
            error,
        }
    }
}

impl fmt::Display for LocatedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "byte {}: {}", self.offset, self.error)
    }
}

impl std::error::Error for LocatedError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// A parsed, envelope-checked interchange borrowing from the input text.
#[derive(Debug, Clone)]
pub struct Interchange<'a> {
    /// Input up to the end of this interchange (earlier interchanges included).
    input: &'a str,
    start: usize,
    body_start: usize,
    format: Format,
    delims: Delimiters,
    una: Option<&'a str>,
}

impl<'a> Interchange<'a> {
    /// Detect the format, read delimiters, tokenize and check the envelope.
    ///
    /// The input must hold exactly one interchange (trailing CR/LF allowed).
    /// Use [`Interchange::parse_all`] for several interchanges in one input,
    /// and [`Interchange::parse_with`] for options and byte offsets in errors.
    ///
    /// ```
    /// use x12_edifact_parser::{Error, Interchange};
    ///
    /// let ok = "UNB+UNOC:3+S+R+261210:1200+R1'UNZ+0+R1'";
    /// assert_eq!(Interchange::parse(ok).unwrap().control_number(), "R1");
    /// let bad = "UNB+UNOC:3+S+R+261210:1200+R1'UNZ+0+R2'";
    /// assert!(matches!(Interchange::parse(bad), Err(Error::ControlMismatch { .. })));
    /// ```
    pub fn parse(input: &'a str) -> Result<Self, Error> {
        Self::parse_with(input, ParseOptions::default()).map_err(|e| e.error)
    }

    /// Like [`Interchange::parse`], with options, and errors that carry the
    /// byte offset where the problem was found.
    ///
    /// ```
    /// use x12_edifact_parser::{Interchange, ParseOptions};
    ///
    /// let bad = "UNB+UNOC:3+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'UNT+9+1'UNZ+1+R1'";
    /// let err = Interchange::parse_with(bad, ParseOptions::default()).unwrap_err();
    /// assert_eq!(err.offset, 52); // the UNT segment
    /// assert_eq!(err.to_string(), "byte 52: UNT01 declares \"9\" but 2 were counted");
    /// ```
    pub fn parse_with(input: &'a str, opts: ParseOptions) -> Result<Self, LocatedError> {
        let start = first_start(input)?;
        parse_one(input, start, opts, false).map(|(ic, _)| ic)
    }

    /// Parse every interchange in `input`, one after another. CR and LF
    /// between interchanges are skipped; formats and delimiters may differ
    /// from one interchange to the next.
    ///
    /// ```
    /// use x12_edifact_parser::{Format, Interchange};
    ///
    /// let two = "UNB+UNOC:3+S+R+261210:1200+R1'UNZ+0+R1'\n\
    ///            UNA:+.? 'UNB+UNOC:3+S+R+261210:1200+R2'UNZ+0+R2'\n";
    /// let all = Interchange::parse_all(two).unwrap();
    /// assert_eq!(all.len(), 2);
    /// assert_eq!(all[1].control_number(), "R2");
    /// assert_eq!(all[1].offset(), 40);
    /// assert!(all.iter().all(|ic| ic.format() == Format::Edifact));
    /// ```
    pub fn parse_all(input: &'a str) -> Result<Vec<Self>, Error> {
        Self::parse_all_with(input, ParseOptions::default()).map_err(|e| e.error)
    }

    /// Like [`Interchange::parse_all`], with options and located errors.
    pub fn parse_all_with(input: &'a str, opts: ParseOptions) -> Result<Vec<Self>, LocatedError> {
        let mut pos = first_start(input)?;
        let mut out = Vec::new();
        loop {
            let (ic, end) = parse_one(input, pos, opts, true)?;
            out.push(ic);
            pos = skip_newlines(input.as_bytes(), end);
            if pos >= input.len() {
                return Ok(out);
            }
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

    /// Byte offset in the input where this interchange starts (its `ISA`,
    /// `UNA` or `UNB`).
    pub fn offset(&self) -> usize {
        self.start
    }

    /// The text of this interchange, from its first byte to the end of its
    /// trailer segment (for the last or only interchange: to the end of input).
    pub fn as_str(&self) -> &'a str {
        &self.input[self.start..]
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

/// Offset of the first interchange: after a UTF-8 BOM, if any.
fn first_start(input: &str) -> Result<usize, LocatedError> {
    let start = if input.starts_with('\u{feff}') { 3 } else { 0 };
    if input[start..].trim().is_empty() {
        return Err(LocatedError::at(start, Error::Empty));
    }
    Ok(start)
}

/// Parse one interchange starting at byte `start`. With `multi`, stop after
/// its trailer and return the offset just past it; otherwise any further
/// segment is an error.
fn parse_one(
    input: &str,
    start: usize,
    opts: ParseOptions,
    multi: bool,
) -> Result<(Interchange<'_>, usize), LocatedError> {
    let at = |error| LocatedError::at(start, error);
    let rest = &input.as_bytes()[start..];
    let (format, delims, body_start, una) = if rest.starts_with(b"ISA") {
        (Format::X12, x12_delimiters(rest).map_err(at)?, start, None)
    } else if rest.starts_with(b"UNA") {
        let mut d = una_delimiters(rest).map_err(at)?;
        let body = skip_newlines(input.as_bytes(), start + 9);
        if let Some(end) = find_unreleased(&input.as_bytes()[body..], 0, d.segment, d.release) {
            let unb = Segment {
                raw: &input[body..body + end],
                delims: d,
            };
            apply_syntax_version(&mut d, &unb, true);
        }
        (Format::Edifact, d, body, Some(&input[start..start + 9]))
    } else if rest.starts_with(b"UNB") {
        let mut d = Delimiters::EDIFACT_DEFAULT;
        if let Some(end) = find_unreleased(rest, 0, d.segment, d.release) {
            let unb = Segment {
                raw: &input[start..start + end],
                delims: d,
            };
            apply_syntax_version(&mut d, &unb, false);
        }
        (Format::Edifact, d, start, None)
    } else {
        return Err(at(Error::UnknownFormat));
    };
    delims.validate().map_err(at)?;
    let mut segs = Segments {
        input,
        pos: body_start,
        delims,
    };
    let mut checker = Checker::new(format, opts);
    loop {
        let here = segs.pos;
        match segs.try_next() {
            Err(e) => return Err(LocatedError::at(here, e)),
            Ok(None) => break,
            Ok(Some((off, seg))) => {
                checker.feed(&seg).map_err(|e| LocatedError::at(off, e))?;
                if multi && checker.is_closed() {
                    break;
                }
            }
        }
    }
    let end = segs.pos;
    checker.finish().map_err(|e| LocatedError::at(end, e))?;
    let ic = Interchange {
        input: &input[..end],
        start,
        body_start,
        format,
        delims,
        una,
    };
    Ok((ic, end))
}

/// Read X12 delimiters from bytes starting with `ISA`. Returns
/// [`Error::Truncated`] when the bytes end before ISA16 and its terminator.
fn x12_delimiters(bytes: &[u8]) -> Result<Delimiters, Error> {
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
    let isa11 = bytes[..ISA_LEN - 1].split(|&b| b == element).nth(11);
    let repetition = match isa11 {
        Some([b]) if !b.is_ascii_alphanumeric() && *b != b' ' => Some(*b),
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
    Ok(delims)
}

/// Read EDIFACT delimiters from a UNA service string advice (`bytes` starts
/// with `UNA`). Position 5 is the repetition separator; a space there means
/// none, as does a space in the release position. [`apply_syntax_version`]
/// drops it again unless UNB declares syntax version 4.
fn una_delimiters(bytes: &[u8]) -> Result<Delimiters, Error> {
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
        repetition: (s[4] != b' ').then_some(s[4]),
        segment: s[5],
    };
    delims.validate()?;
    Ok(delims)
}

/// Only syntax version 4 (UNB01 component 2 = `4`) has a repetition
/// separator: the one from UNA position 5, or `*` without UNA. For other
/// versions that position is reserved and is ignored.
fn apply_syntax_version(delims: &mut Delimiters, unb: &Segment<'_>, has_una: bool) {
    if unb.tag() != "UNB" {
        return;
    }
    let version = unb
        .element(1)
        .and_then(|e| e.component(1))
        .map(|c| c.as_str().trim());
    if version != Some("4") {
        delims.repetition = None;
    } else if !has_una {
        delims.repetition = Some(b'*');
    }
}

fn val<'a>(seg: &Segment<'a>, n: usize) -> String {
    match seg.element(n) {
        Some(e) => e.unescape().trim().to_owned(),
        None => String::new(),
    }
}

/// Do two control references match? Text equality, or with `numeric`, equal
/// values when both are non-empty runs of ASCII digits.
fn same_control(a: &str, b: &str, numeric: bool) -> bool {
    if a == b {
        return true;
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    if !(numeric && digits(a) && digits(b)) {
        return false;
    }
    let strip = |s: &'_ str| -> String { s.trim_start_matches('0').to_owned() };
    strip(a) == strip(b)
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

/// Envelope state machine for one interchange, fed one segment at a time.
/// Shared by [`Interchange::parse`] and [`SegmentReader`].
#[derive(Debug, Clone)]
struct Checker {
    format: Format,
    numeric: bool,
    /// Segments fed so far (the next segment's index).
    index: usize,
    /// ISA13 / UNB05.
    header: String,
    /// X12: GS groups. EDIFACT: UNG groups.
    groups: usize,
    /// EDIFACT: UNH messages in the interchange.
    messages: usize,
    /// (GS06 / UNG05, ST / UNH count).
    group: Option<(String, usize)>,
    /// (ST02 / UNH01, segment count so far).
    tx: Option<(String, usize)>,
    closed: bool,
}

impl Checker {
    fn new(format: Format, opts: ParseOptions) -> Self {
        Checker {
            format,
            numeric: opts.numeric,
            index: 0,
            header: String::new(),
            groups: 0,
            messages: 0,
            group: None,
            tx: None,
            closed: false,
        }
    }

    fn is_closed(&self) -> bool {
        self.closed
    }

    fn control(
        &self,
        header: &'static str,
        trailer: &'static str,
        header_value: &str,
        trailer_value: &str,
    ) -> Result<(), Error> {
        if same_control(header_value, trailer_value, self.numeric) {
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

    fn feed(&mut self, seg: &Segment<'_>) -> Result<(), Error> {
        let index = self.index;
        self.index += 1;
        if index == 0 {
            let (tag, n) = match self.format {
                Format::X12 => ("ISA", 13),
                Format::Edifact => ("UNB", 5),
            };
            if seg.tag() != tag {
                return Err(Error::MissingSegment { tag });
            }
            self.header = val(seg, n);
            return Ok(());
        }
        if self.closed {
            return Err(unexpected(seg, index));
        }
        match self.format {
            Format::X12 => self.feed_x12(seg, index),
            Format::Edifact => self.feed_edifact(seg, index),
        }
    }

    fn feed_x12(&mut self, seg: &Segment<'_>, index: usize) -> Result<(), Error> {
        match seg.tag() {
            "GS" => {
                if self.group.is_some() {
                    return Err(unexpected(seg, index));
                }
                self.groups += 1;
                self.group = Some((val(seg, 6), 0));
            }
            "ST" => match (&mut self.group, &self.tx) {
                (Some((_, st_count)), None) => {
                    *st_count += 1;
                    self.tx = Some((val(seg, 2), 1));
                }
                _ => return Err(unexpected(seg, index)),
            },
            "SE" => {
                let Some((st02, count)) = self.tx.take() else {
                    return Err(unexpected(seg, index));
                };
                self.control("ST02", "SE02", &st02, &val(seg, 2))?;
                check_count("SE01", &val(seg, 1), count + 1)?;
            }
            "GE" => {
                if self.tx.is_some() {
                    return Err(Error::MissingSegment { tag: "SE" });
                }
                let Some((gs06, st_count)) = self.group.take() else {
                    return Err(unexpected(seg, index));
                };
                self.control("GS06", "GE02", &gs06, &val(seg, 2))?;
                check_count("GE01", &val(seg, 1), st_count)?;
            }
            "IEA" => {
                if self.tx.is_some() {
                    return Err(Error::MissingSegment { tag: "SE" });
                }
                if self.group.is_some() {
                    return Err(Error::MissingSegment { tag: "GE" });
                }
                self.control("ISA13", "IEA02", &self.header, &val(seg, 2))?;
                check_count("IEA01", &val(seg, 1), self.groups)?;
                self.closed = true;
            }
            "ISA" => return Err(unexpected(seg, index)),
            "TA1" if self.tx.is_none() => {}
            _ => match &mut self.tx {
                Some((_, count)) => *count += 1,
                None => return Err(unexpected(seg, index)),
            },
        }
        Ok(())
    }

    fn feed_edifact(&mut self, seg: &Segment<'_>, index: usize) -> Result<(), Error> {
        match seg.tag() {
            "UNG" => {
                if self.group.is_some()
                    || self.tx.is_some()
                    || (self.messages > 0 && self.groups == 0)
                {
                    return Err(unexpected(seg, index));
                }
                self.groups += 1;
                self.group = Some((val(seg, 5), 0));
            }
            "UNH" => {
                if self.tx.is_some() || (self.groups > 0 && self.group.is_none()) {
                    return Err(unexpected(seg, index));
                }
                self.messages += 1;
                if let Some((_, n)) = &mut self.group {
                    *n += 1;
                }
                self.tx = Some((val(seg, 1), 1));
            }
            "UNT" => {
                let Some((unh01, count)) = self.tx.take() else {
                    return Err(unexpected(seg, index));
                };
                self.control("UNH01", "UNT02", &unh01, &val(seg, 2))?;
                check_count("UNT01", &val(seg, 1), count + 1)?;
            }
            "UNE" => {
                if self.tx.is_some() {
                    return Err(Error::MissingSegment { tag: "UNT" });
                }
                let Some((ung05, n)) = self.group.take() else {
                    return Err(unexpected(seg, index));
                };
                self.control("UNG05", "UNE02", &ung05, &val(seg, 2))?;
                check_count("UNE01", &val(seg, 1), n)?;
            }
            "UNZ" => {
                if self.tx.is_some() {
                    return Err(Error::MissingSegment { tag: "UNT" });
                }
                if self.group.is_some() {
                    return Err(Error::MissingSegment { tag: "UNE" });
                }
                self.control("UNB05", "UNZ02", &self.header, &val(seg, 2))?;
                let counted = if self.groups > 0 {
                    self.groups
                } else {
                    self.messages
                };
                check_count("UNZ01", &val(seg, 1), counted)?;
                self.closed = true;
            }
            "UNA" | "UNB" => return Err(unexpected(seg, index)),
            _ => match &mut self.tx {
                Some((_, count)) => *count += 1,
                None => return Err(unexpected(seg, index)),
            },
        }
        Ok(())
    }

    /// Called at the end of the input: report anything left open.
    fn finish(&self) -> Result<(), Error> {
        let (first, tx, group, trailer) = match self.format {
            Format::X12 => ("ISA", "SE", "GE", "IEA"),
            Format::Edifact => ("UNB", "UNT", "UNE", "UNZ"),
        };
        if self.index == 0 {
            return Err(Error::MissingSegment { tag: first });
        }
        if self.tx.is_some() {
            return Err(Error::MissingSegment { tag: tx });
        }
        if self.group.is_some() {
            return Err(Error::MissingSegment { tag: group });
        }
        if !self.closed {
            return Err(Error::MissingSegment { tag: trailer });
        }
        Ok(())
    }
}
