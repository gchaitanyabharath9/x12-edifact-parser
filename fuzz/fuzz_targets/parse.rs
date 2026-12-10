#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = x12_edifact_parser::Interchange::parse_all(s);
        let _ = x12_edifact_parser::Interchange::parse_all_with(
            s,
            x12_edifact_parser::ParseOptions::default().numeric_control_numbers(true),
        );
        let _ = x12_edifact_parser::unescape(s, Some(b'?'));
    }
});
