#![no_main]

use kiban_types::{ByteSize, ParseByteSizeError};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (u64, u8)| {
    let (bytes, precision) = input;
    let size = ByteSize(bytes);
    assert_eq!(size.to_string().parse(), Ok(size));

    let precision = usize::from(precision);
    for text in [
        format!("{size:.precision$}"),
        format!("{size:#.precision$}"),
    ] {
        // Rounding up near u64::MAX can give a size that no longer fits.
        match text.parse::<ByteSize>() {
            Ok(_) | Err(ParseByteSizeError::TooLarge) => {}
            Err(error) => panic!("{text}: {error}"),
        }
    }
});
