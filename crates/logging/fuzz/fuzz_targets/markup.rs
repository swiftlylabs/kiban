#![no_main]

use kiban_logging::{escape, strip};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    for rendered in [strip(text), strip(&escape(text))] {
        assert!(
            !rendered
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\t'),
            "{rendered:?}"
        );
    }
    if !text.chars().any(char::is_control) {
        assert_eq!(strip(&escape(text)), text);
    }
});
