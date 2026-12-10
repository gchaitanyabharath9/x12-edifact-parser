//! Deterministic hostile-input test: 10,000 mutated inputs through every
//! entry point. Asserts no panics and that the slice parser and the
//! streaming reader agree.

use std::io::BufReader;

use x12_edifact_parser::{unescape, Interchange, ParseOptions, SegmentReader, StreamError};

const X12_850: &str = include_str!("fixtures/x12_850.edi");
const X12_810: &str = include_str!("fixtures/x12_810.edi");
const ORDERS: &str = include_str!("fixtures/edifact_orders.edi");
const INVOIC: &str = include_str!("fixtures/edifact_invoic.edi");

/// xorshift64*: fixed seed, no dependencies.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const ALPHABET: &[char] = &[
    '*', '+', ':', '\'', '~', '^', '?', '!', '|', '>', '\n', '\r', ' ', '0', '1', '4', '9', 'A',
    'B', 'E', 'G', 'H', 'I', 'N', 'S', 'T', 'U', 'Z', 'é', '日', '\u{feff}',
];

fn seeds() -> Vec<String> {
    vec![
        X12_850.to_owned(),
        X12_810.to_owned(),
        ORDERS.to_owned(),
        INVOIC.to_owned(),
        format!("{X12_850}{ORDERS}{INVOIC}{X12_810}"),
        "UNA:+.?*'UNB+UNOC:4+S+R+261210:1200+R1'UNH+1+ORDERS:D:96A:UN'\
         FTX+AAI+++A*B?*C'UNT+3+1'UNZ+1+R1'"
            .to_owned(),
        "UNB+UNOC:4+S+R+261210:1200+0001'UNG+ORDERS+S+R+261210:1200+G1+UN+D:96A'\
         UNH+1+ORDERS:D:96A:UN'UNT+2+1'UNE+1+G1'UNZ+1+1'"
            .to_owned(),
    ]
}

fn mutate(rng: &mut Rng, src: &str) -> String {
    let mut chars: Vec<char> = src.chars().collect();
    for _ in 0..=rng.below(4) {
        let len = chars.len();
        match rng.below(7) {
            0 if len > 0 => {
                let i = rng.below(len);
                chars[i] = ALPHABET[rng.below(ALPHABET.len())];
            }
            1 => {
                let i = rng.below(len + 1);
                chars.insert(i, ALPHABET[rng.below(ALPHABET.len())]);
            }
            2 if len > 0 => {
                chars.remove(rng.below(len));
            }
            3 => chars.truncate(rng.below(len + 1)),
            4 if len > 0 => {
                let a = rng.below(len);
                let b = (a + rng.below(40)).min(len);
                let piece: Vec<char> = chars[a..b].to_vec();
                let at = rng.below(len + 1);
                chars.splice(at..at, piece);
            }
            5 if len > 0 => {
                // Swap two digits to break control numbers and counts.
                let i = rng.below(len);
                if chars[i].is_ascii_digit() {
                    chars[i] = char::from(b'0' + rng.below(10) as u8);
                }
            }
            _ => {}
        }
    }
    chars.into_iter().collect()
}

/// Walk every accessor of every segment; return the raw segment texts.
fn exercise(ic: &Interchange<'_>, input: &str) -> Vec<String> {
    let range = input.as_bytes().as_ptr_range();
    let mut out = Vec::new();
    for seg in ic.segments() {
        let raw = seg.as_str();
        assert!(range.contains(&raw.as_ptr()) || raw.is_empty());
        assert!(!seg.tag().is_empty());
        assert!(!seg.is_empty() && seg.len() == seg.elements().count());
        for el in seg.elements() {
            let _ = el.unescape();
            for rep in el.repetitions() {
                for c in rep.components() {
                    let u = c.unescape();
                    assert!(u.len() <= c.as_str().len());
                }
            }
        }
        out.push(raw.to_owned());
    }
    let _ = ic.control_number();
    assert!(input[ic.offset()..].starts_with(ic.as_str()));
    out
}

fn stream(data: &[u8], cap: usize, check: bool) -> Result<Vec<(u64, String)>, StreamError> {
    SegmentReader::new(BufReader::with_capacity(cap, data))
        .check_envelope(check)
        .max_segment_len(4096)
        .map(|r| r.map(|s| (s.offset(), s.as_str().to_owned())))
        .collect()
}

#[test]
fn ten_thousand_mutated_inputs() {
    let seeds = seeds();
    let numeric = ParseOptions::default().numeric_control_numbers(true);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut ok_single, mut ok_multi, mut ok_stream) = (0, 0, 0);
    for round in 0..10_000 {
        let pick = rng.below(seeds.len());
        let input = mutate(&mut rng, &seeds[pick]);
        let s = input.as_str();

        let single = Interchange::parse(s);
        if let Err(e) = Interchange::parse_with(s, ParseOptions::default()) {
            assert!(e.offset as usize <= s.len(), "round {round}");
            assert_eq!(
                Err(e.error),
                single.as_ref().map(|_| ()).map_err(Clone::clone)
            );
        }
        let all = Interchange::parse_all(s);
        if let Err(e) = Interchange::parse_all_with(s, numeric) {
            assert!(e.offset as usize <= s.len(), "round {round}");
        }

        if let Ok(ic) = &single {
            ok_single += 1;
            let segs = exercise(ic, s);
            let all = all.as_ref().expect("parse ok implies parse_all ok");
            assert_eq!(all.len(), 1);
            assert_eq!(exercise(&all[0], s), segs);
            assert!(Interchange::parse_with(s, numeric).is_ok());
        }

        let cap = 1 + rng.below(32);
        let streamed = stream(s.as_bytes(), cap, true);
        match (&all, &streamed) {
            (Ok(all), Ok(streamed)) => {
                ok_multi += 1;
                let mut want = Vec::new();
                for ic in all {
                    want.extend(exercise(ic, s));
                }
                let got: Vec<String> = streamed.iter().map(|(_, r)| r.clone()).collect();
                assert_eq!(got, want, "round {round}");
                for (off, raw) in streamed {
                    let off = *off as usize;
                    assert_eq!(&s[off..off + raw.len()], raw);
                }
                assert!(Interchange::parse_all_with(s, numeric).is_ok());
                // Tokenizing alone gives the same segments.
                let plain = stream(s.as_bytes(), cap, false).expect("tokenize");
                assert_eq!(&plain, streamed);
            }
            (Err(_), Err(StreamError::Parse(e))) => {
                assert!(e.offset as usize <= s.len(), "round {round}");
            }
            (a, b) => panic!("round {round}: parse_all {a:?} but stream {b:?} on {s:?}"),
        }
        if streamed.is_ok() {
            ok_stream += 1;
        }

        // Raw bytes, possibly invalid UTF-8: the reader must not panic.
        let mut bytes = s.as_bytes().to_vec();
        if !bytes.is_empty() {
            let i = rng.below(bytes.len());
            bytes[i] = rng.next() as u8;
        }
        for check in [true, false] {
            if let Err(StreamError::Parse(e)) = stream(&bytes, 1 + rng.below(8), check) {
                assert!(e.offset as usize <= bytes.len());
            }
        }

        let _ = unescape(s, Some(b'?'));
    }
    // The mutations must leave enough valid inputs for the agreement checks
    // to mean something.
    assert!(ok_single > 500, "only {ok_single} single parses succeeded");
    assert!(ok_multi > 500, "only {ok_multi} multi parses succeeded");
    assert_eq!(ok_multi, ok_stream);
}
