use kiban_types::{ByteSize, ParseByteSizeError};

#[test]
fn parses() {
    for (input, want) in [
        ("0", 0),
        ("1024", 1024),
        ("10MB", 10_000_000),
        ("10mb", 10_000_000),
        (" 512 KiB ", 512 * 1024),
        ("2TiB", 2 << 40),
        ("3PB", 3_000_000_000_000_000),
        ("3PiB", 3 << 50),
        ("18EB", 18_000_000_000_000_000_000),
        ("15EiB", 15 << 60),
        ("1.5GiB", 3 << 29),
        ("1.1KiB", 1126),
        ("0.5B", 0),
        ("0.999999999999999999999999999999EiB", (1 << 60) - 1),
        ("18446744073709551615", u64::MAX),
    ] {
        assert_eq!(input.parse(), Ok(ByteSize(want)), "{input}");
    }
}

#[test]
fn rejects() {
    use ParseByteSizeError::{InvalidNumber, TooLarge, UnknownUnit};

    for (input, want) in [
        ("", InvalidNumber),
        ("MB", InvalidNumber),
        ("-5MB", InvalidNumber),
        ("+5MB", InvalidNumber),
        (".5MB", InvalidNumber),
        ("5.MB", InvalidNumber),
        ("1.2.3MB", InvalidNumber),
        ("10XB", UnknownUnit),
        ("10M", UnknownUnit),
        ("1 0MB", UnknownUnit),
        ("1e3", UnknownUnit),
        ("18446744073709551616", TooLarge),
        ("16EiB", TooLarge),
        ("19EB", TooLarge),
    ] {
        assert_eq!(input.parse::<ByteSize>(), Err(want), "{input}");
    }
}

#[test]
fn writes_the_exact_size() {
    for (size, want) in [
        (0, "0B"),
        (1, "1B"),
        (1000, "1KB"),
        (1024, "1KiB"),
        (1536, "1536B"),
        (10_000_000, "10MB"),
        (3 << 30, "3GiB"),
        (1 << 60, "1EiB"),
        (u64::MAX, "18446744073709551615B"),
    ] {
        assert_eq!(ByteSize(size).to_string(), want);
        assert_eq!(want.parse(), Ok(ByteSize(size)));
    }
}

#[test]
fn writes_a_rounded_size() {
    assert_eq!(format!("{:.2}", ByteSize(1_500_000)), "1.43MiB");
    assert_eq!(format!("{:#.2}", ByteSize(1_500_000)), "1.50MB");
    assert_eq!(format!("{:.2}", ByteSize(512)), "512B");
    assert_eq!(format!("{:.2}", ByteSize((1 << 20) - 1)), "1.00MiB");
    assert_eq!(format!("{:#.0}", ByteSize(999_999)), "1MB");
    assert_eq!(format!("{:.1}", ByteSize(u64::MAX)), "16.0EiB");
    let third = ByteSize(1365);
    assert_eq!(format!("{third:.100}"), format!("{third:.18}"));
    assert_eq!(format!("[{:>7}]", ByteSize::KIB), "[   1KiB]");
    assert_eq!(format!("[{:<9.1}]", ByteSize::KIB), "[1.0KiB   ]");
}

#[cfg(feature = "serde")]
#[test]
fn serde_uses_text() {
    let size: ByteSize = serde_json::from_str(r#""10MB""#).unwrap();
    assert_eq!(size, ByteSize(10_000_000));
    assert_eq!(serde_json::to_string(&size).unwrap(), r#""10MB""#);
    assert!(serde_json::from_str::<ByteSize>(r#""lots""#).is_err());
    assert!(serde_json::from_str::<ByteSize>("10").is_err());
}
