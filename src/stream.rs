//! Streaming segment reader over [`BufRead`].

use std::fmt;
use std::io::{self, BufRead};

use crate::{
    apply_syntax_version, check_tag, una_delimiters, x12_delimiters, Checker, Delimiters, Error,
    Format, LocatedError, ParseOptions, Segment, ISA_LEN,
};

/// Default for [`SegmentReader::max_segment_len`]: 1 MiB.
const DEFAULT_MAX_SEGMENT_LEN: usize = 1 << 20;

/// Largest piece copied out of the underlying reader at once.
const CHUNK: usize = 64 * 1024;

/// A segment read by [`SegmentReader`]: an owned copy of the segment text
/// (without its terminator) plus where it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedSegment {
    raw: String,
    delims: Delimiters,
    offset: u64,
    format: Format,
}

impl OwnedSegment {
    /// Borrow as a [`Segment`] to use `tag()`, `element(n)`, and so on.
    pub fn segment(&self) -> Segment<'_> {
        Segment {
            raw: &self.raw,
            delims: self.delims,
        }
    }

    /// The segment text without its terminator, still escaped.
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// Byte offset of the segment's first byte from the start of the input.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Format of the interchange this segment belongs to.
    pub fn format(&self) -> Format {
        self.format
    }

    /// Delimiters of the interchange this segment belongs to.
    pub fn delimiters(&self) -> Delimiters {
        self.delims
    }
}

/// Error from [`SegmentReader`]: either reading failed or the data is invalid.
#[derive(Debug)]
pub enum StreamError {
    /// The underlying reader failed.
    Io(io::Error),
    /// The data is invalid at the given byte offset.
    Parse(LocatedError),
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StreamError::Io(e) => write!(f, "read error: {e}"),
            StreamError::Parse(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for StreamError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StreamError::Io(e) => Some(e),
            StreamError::Parse(e) => Some(e),
        }
    }
}

impl From<io::Error> for StreamError {
    fn from(e: io::Error) -> Self {
        StreamError::Io(e)
    }
}

/// Reads segments one at a time from a [`BufRead`] without holding the whole
/// input in memory.
///
/// It keeps at most one partial segment plus one read chunk in memory. A
/// segment longer than [`SegmentReader::max_segment_len`] (default 1 MiB) is
/// an [`Error::SegmentTooLong`] error. Several interchanges may follow each
/// other (CR/LF between them is skipped); delimiters are detected again for
/// each one. By default the envelope of each interchange is checked as
/// segments arrive, with the same rules as [`Interchange::parse`]; turn that
/// off with [`SegmentReader::check_envelope`].
///
/// The iterator ends after the first error.
///
/// ```
/// use std::io::BufReader;
/// use x12_edifact_parser::SegmentReader;
///
/// let data = "UNB+UNOC:3+S+R+261210:1200+R1'\nUNH+1+ORDERS:D:96A:UN'\nUNT+2+1'\nUNZ+1+R1'\n";
/// // A 4-byte buffer: most segments cross a read boundary.
/// let reader = SegmentReader::new(BufReader::with_capacity(4, data.as_bytes()));
/// let mut tags = Vec::new();
/// for seg in reader {
///     let seg = seg.unwrap();
///     tags.push(seg.segment().tag().to_owned());
/// }
/// assert_eq!(tags, ["UNB", "UNH", "UNT", "UNZ"]);
/// ```
///
/// [`Interchange::parse`]: crate::Interchange::parse
pub struct SegmentReader<R> {
    reader: R,
    opts: ParseOptions,
    max_len: usize,
    check: bool,
    /// Unconsumed bytes start at `buf[pos]`; `buf[0]` is at input offset `base`.
    buf: Vec<u8>,
    pos: usize,
    base: u64,
    eof: bool,
    done: bool,
    started: bool,
    body: Option<Body>,
    segments: u64,
    interchanges: u64,
}

/// State inside one interchange.
struct Body {
    format: Format,
    delims: Delimiters,
    checker: Option<Checker>,
    /// EDIFACT: the repetition separator depends on UNB01, not yet read.
    version_pending: bool,
    /// The interchange started with UNA.
    has_una: bool,
}

impl<R> fmt::Debug for SegmentReader<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SegmentReader")
            .field("offset", &(self.base + self.pos as u64))
            .field("max_segment_len", &self.max_len)
            .field("check_envelope", &self.check)
            .field("segments", &self.segments)
            .field("interchanges", &self.interchanges)
            .finish_non_exhaustive()
    }
}

fn located(offset: u64, error: Error) -> StreamError {
    StreamError::Parse(LocatedError { offset, error })
}

fn usize_offset(offset: u64) -> usize {
    usize::try_from(offset).unwrap_or(usize::MAX)
}

impl<R: BufRead> SegmentReader<R> {
    /// Read from `reader` with default [`ParseOptions`].
    pub fn new(reader: R) -> Self {
        Self::with_options(reader, ParseOptions::default())
    }

    /// Read from `reader` with the given options.
    pub fn with_options(reader: R, opts: ParseOptions) -> Self {
        SegmentReader {
            reader,
            opts,
            max_len: DEFAULT_MAX_SEGMENT_LEN,
            check: true,
            buf: Vec::new(),
            pos: 0,
            base: 0,
            eof: false,
            done: false,
            started: false,
            body: None,
            segments: 0,
            interchanges: 0,
        }
    }

    /// Longest segment accepted, in bytes, terminator excluded (at least 1).
    /// The ISA header may always be [`ISA_LEN`] bytes.
    pub fn max_segment_len(mut self, limit: usize) -> Self {
        self.max_len = limit.max(1);
        self
    }

    /// Check the envelope (control references, counts, segment order) of
    /// each interchange as segments arrive. On by default. When off, the
    /// reader only tokenizes, and an `IEA` / `UNZ` segment ends an interchange.
    pub fn check_envelope(mut self, on: bool) -> Self {
        self.check = on;
        self
    }

    /// Segments returned so far.
    pub fn segment_count(&self) -> u64 {
        self.segments
    }

    /// Interchanges completed so far (trailer segment returned).
    pub fn interchange_count(&self) -> u64 {
        self.interchanges
    }

    fn offset(&self) -> u64 {
        self.base + self.pos as u64
    }

    fn avail(&self) -> usize {
        self.buf.len() - self.pos
    }

    /// Append the next chunk of input. Returns `false` at end of input.
    fn fill(&mut self) -> io::Result<bool> {
        if self.eof {
            return Ok(false);
        }
        if self.pos > 0 {
            self.buf.drain(..self.pos);
            self.base += self.pos as u64;
            self.pos = 0;
        }
        loop {
            let chunk = match self.reader.fill_buf() {
                Ok(c) => c,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if chunk.is_empty() {
                self.eof = true;
                return Ok(false);
            }
            let n = chunk.len().min(CHUNK);
            self.buf.extend_from_slice(&chunk[..n]);
            self.reader.consume(n);
            return Ok(true);
        }
    }

    fn ensure(&mut self, n: usize) -> io::Result<()> {
        while self.avail() < n && self.fill()? {}
        Ok(())
    }

    fn skip_newlines(&mut self) -> io::Result<()> {
        loop {
            while self.pos < self.buf.len() && matches!(self.buf[self.pos], b'\r' | b'\n') {
                self.pos += 1;
            }
            if self.avail() > 0 || !self.fill()? {
                return Ok(());
            }
        }
    }

    /// Detect the format and delimiters of the next interchange. Returns
    /// `false` at a clean end of input after at least one interchange.
    fn start_interchange(&mut self) -> Result<bool, StreamError> {
        if self.started {
            self.skip_newlines()?;
        } else {
            self.ensure(3)?;
            if self.buf[self.pos..].starts_with("\u{feff}".as_bytes()) {
                self.pos += 3;
            }
        }
        self.ensure(3)?;
        let start = self.offset();
        if self.avail() == 0 {
            if self.started {
                return Ok(false);
            }
            return Err(located(start, Error::Empty));
        }
        if !self.started && self.buf[self.pos].is_ascii_whitespace() {
            return Err(located(start, self.whitespace_only()?));
        }
        let rest = &self.buf[self.pos..];
        let (format, delims, version_pending, has_una) = if rest.starts_with(b"ISA") {
            let cap = self.max_len.max(ISA_LEN);
            let d = loop {
                match x12_delimiters(&self.buf[self.pos..]) {
                    Err(Error::Truncated { .. }) if !self.eof && self.avail() < cap => {
                        self.fill()?;
                    }
                    Err(Error::Truncated { .. }) if !self.eof => {
                        return Err(located(start, Error::SegmentTooLong { limit: cap }));
                    }
                    r => break r,
                }
            };
            let d = d.map_err(|e| located(start, e))?;
            (Format::X12, d, false, false)
        } else if rest.starts_with(b"UNA") {
            self.ensure(9)?;
            let d = una_delimiters(&self.buf[self.pos..]).map_err(|e| located(start, e))?;
            self.pos += 9;
            (Format::Edifact, d, true, true)
        } else if rest.starts_with(b"UNB") {
            (Format::Edifact, Delimiters::EDIFACT_DEFAULT, true, false)
        } else {
            return Err(located(start, Error::UnknownFormat));
        };
        self.body = Some(Body {
            format,
            delims,
            checker: self.check.then(|| Checker::new(format, self.opts)),
            version_pending,
            has_una,
        });
        self.started = true;
        Ok(true)
    }

    /// The input starts with whitespace: [`Error::Empty`] if nothing else
    /// follows (as [`crate::Interchange::parse`] reports), else unknown format.
    fn whitespace_only(&mut self) -> io::Result<Error> {
        let mut rel = 0;
        loop {
            let bytes = &self.buf[self.pos..];
            while rel < bytes.len() && bytes[rel].is_ascii_whitespace() {
                rel += 1;
            }
            if rel < bytes.len() || rel > self.max_len {
                return Ok(Error::UnknownFormat);
            }
            if !self.fill()? {
                return Ok(Error::Empty);
            }
        }
    }

    fn next_segment(&mut self) -> Result<Option<OwnedSegment>, StreamError> {
        if self.body.is_none() && !self.start_interchange()? {
            return Ok(None);
        }
        let mut body = self.body.take().expect("interchange started");
        self.skip_newlines()?;
        let offset = self.offset();
        if self.avail() == 0 {
            if let Some(checker) = &body.checker {
                checker.finish().map_err(|e| located(offset, e))?;
            }
            return Ok(None);
        }
        let (term, release) = (body.delims.segment, body.delims.release);
        let too_long = Error::SegmentTooLong {
            limit: self.max_len,
        };
        let mut scanned = 0;
        let mut escaped = false;
        let end = loop {
            let bytes = &self.buf[self.pos..];
            let mut found = None;
            while scanned < bytes.len() {
                let b = bytes[scanned];
                if escaped {
                    escaped = false;
                } else if Some(b) == release {
                    escaped = true;
                } else if b == term {
                    found = Some(scanned);
                    break;
                }
                scanned += 1;
            }
            if let Some(end) = found {
                break end;
            }
            if scanned > self.max_len {
                return Err(located(offset, too_long));
            }
            if !self.fill()? {
                let error = Error::UnterminatedSegment {
                    offset: usize_offset(offset),
                };
                return Err(located(offset, error));
            }
        };
        if end > self.max_len {
            return Err(located(offset, too_long));
        }
        let raw = String::from_utf8(self.buf[self.pos..self.pos + end].to_vec())
            .map_err(|_| located(offset, Error::InvalidUtf8))?;
        self.pos += end + 1;
        let mut seg = Segment {
            raw: &raw,
            delims: body.delims,
        };
        check_tag(&seg, usize_offset(offset)).map_err(|e| located(offset, e))?;
        if body.version_pending {
            body.version_pending = false;
            apply_syntax_version(&mut body.delims, &seg, body.has_una);
            seg.delims = body.delims;
        }
        if let Some(checker) = &mut body.checker {
            checker.feed(&seg).map_err(|e| located(offset, e))?;
        }
        let trailer = match body.format {
            Format::X12 => "IEA",
            Format::Edifact => "UNZ",
        };
        let closes = seg.tag() == trailer;
        let out = OwnedSegment {
            raw,
            delims: body.delims,
            offset,
            format: body.format,
        };
        if closes {
            self.interchanges += 1;
        } else {
            self.body = Some(body);
        }
        self.segments += 1;
        Ok(Some(out))
    }
}

impl<R: BufRead> Iterator for SegmentReader<R> {
    type Item = Result<OwnedSegment, StreamError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.next_segment() {
            Ok(Some(seg)) => Some(Ok(seg)),
            Ok(None) => {
                self.done = true;
                None
            }
            Err(e) => {
                self.done = true;
                Some(Err(e))
            }
        }
    }
}
