use std::error::Error;
use std::fmt;
use std::io::Write;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ByteSize(pub u64);

impl ByteSize {
    pub const B: Self = Self(1);
    pub const KB: Self = Self(1000);
    pub const MB: Self = Self(1000 * Self::KB.0);
    pub const GB: Self = Self(1000 * Self::MB.0);
    pub const TB: Self = Self(1000 * Self::GB.0);
    pub const PB: Self = Self(1000 * Self::TB.0);
    pub const EB: Self = Self(1000 * Self::PB.0);
    pub const KIB: Self = Self(1024);
    pub const MIB: Self = Self(1024 * Self::KIB.0);
    pub const GIB: Self = Self(1024 * Self::MIB.0);
    pub const TIB: Self = Self(1024 * Self::GIB.0);
    pub const PIB: Self = Self(1024 * Self::TIB.0);
    pub const EIB: Self = Self(1024 * Self::PIB.0);
}

const UNITS: [(&str, ByteSize); 13] = [
    ("B", ByteSize::B),
    ("KB", ByteSize::KB),
    ("KiB", ByteSize::KIB),
    ("MB", ByteSize::MB),
    ("MiB", ByteSize::MIB),
    ("GB", ByteSize::GB),
    ("GiB", ByteSize::GIB),
    ("TB", ByteSize::TB),
    ("TiB", ByteSize::TIB),
    ("PB", ByteSize::PB),
    ("PiB", ByteSize::PIB),
    ("EB", ByteSize::EB),
    ("EiB", ByteSize::EIB),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseByteSizeError {
    InvalidNumber,
    UnknownUnit,
    TooLarge,
}

impl fmt::Display for ParseByteSizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidNumber => "invalid number in byte size",
            Self::UnknownUnit => "unknown byte size unit",
            Self::TooLarge => "byte size is too large",
        })
    }
}

impl Error for ParseByteSizeError {}

impl FromStr for ByteSize {
    type Err = ParseByteSizeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        use ParseByteSizeError::{InvalidNumber, TooLarge, UnknownUnit};

        let s = s.trim();
        let end = s
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(s.len());
        let (number, unit) = s.split_at(end);
        let (whole, fraction) = match number.split_once('.') {
            Some((_, "")) => return Err(InvalidNumber),
            Some(parts) => parts,
            None => (number, ""),
        };
        if whole.is_empty() || fraction.contains('.') {
            return Err(InvalidNumber);
        }

        let unit = unit.trim_start();
        let size = if unit.is_empty() {
            1
        } else {
            UNITS
                .iter()
                .find(|(name, _)| unit.eq_ignore_ascii_case(name))
                .ok_or(UnknownUnit)?
                .1
                .0
        };

        // Right to left gives the exact rounded-down value for any number of digits.
        let part = fraction
            .bytes()
            .rev()
            .fold(0, |acc, digit| (u64::from(digit - b'0') * size + acc) / 10);

        whole
            .parse::<u64>()
            .ok()
            .and_then(|whole| whole.checked_mul(size))
            .and_then(|bytes| bytes.checked_add(part))
            .map(Self)
            .ok_or(TooLarge)
    }
}

impl fmt::Display for ByteSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut buffer = [0; 32];
        let Some(precision) = f.precision() else {
            let (name, size) = UNITS
                .iter()
                .rev()
                .find(|(_, size)| self.0 != 0 && self.0.is_multiple_of(size.0))
                .unwrap_or(&UNITS[0]);
            let text = render(&mut buffer, format_args!("{}{name}", self.0 / size.0))?;
            return f.pad_integral(true, "", text);
        };

        // An f64 carries no more digits than this, and it keeps the text within the buffer.
        let precision = precision.min(18);
        let decimal = f.alternate();
        let step = if decimal { 1000.0 } else { 1024.0 };
        let mut larger = UNITS[1..]
            .iter()
            .filter(|(name, _)| name.contains('i') != decimal)
            .peekable();
        let mut unit = &UNITS[0];
        while let Some(next) = larger.next_if(|(_, size)| size.0 <= self.0) {
            unit = next;
        }

        loop {
            let (name, size) = *unit;
            let digits = if size == Self::B { 0 } else { precision };
            let value = self.0 as f64 / size.0 as f64;
            let text = render(&mut buffer, format_args!("{value:.digits$}{name}"))?;
            let number = &text[..text.len() - name.len()];
            let rounds_up = number.parse::<f64>().is_ok_and(|n| n >= step);
            match larger.next() {
                Some(next) if rounds_up => unit = next,
                _ => return f.pad_integral(true, "", text),
            }
        }
    }
}

fn render<'a>(buffer: &'a mut [u8; 32], args: fmt::Arguments<'_>) -> Result<&'a str, fmt::Error> {
    let mut rest = &mut buffer[..];
    rest.write_fmt(args).map_err(|_| fmt::Error)?;
    let unused = rest.len();
    std::str::from_utf8(&buffer[..buffer.len() - unused]).map_err(|_| fmt::Error)
}

#[cfg(feature = "serde")]
impl serde::Serialize for ByteSize {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for ByteSize {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}
