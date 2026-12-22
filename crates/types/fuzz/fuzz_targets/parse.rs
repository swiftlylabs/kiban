#![no_main]

use kiban_types::ByteSize;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &str| {
    if let Ok(size) = input.parse::<ByteSize>() {
        assert_eq!(size.to_string().parse(), Ok(size));
    }
});
