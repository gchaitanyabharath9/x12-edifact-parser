pub fn is_x12_envelope(s: &str) -> bool { s.starts_with("ISA*") }
#[cfg(test)] mod tests { use super::*; #[test] fn t() { assert!(is_x12_envelope("ISA*00*")); } }
