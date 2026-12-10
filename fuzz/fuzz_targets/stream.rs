#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let reader = x12_edifact_parser::SegmentReader::new(data).max_segment_len(1 << 16);
    for item in reader.take(10_000) {
        if item.is_err() {
            break;
        }
    }
});
