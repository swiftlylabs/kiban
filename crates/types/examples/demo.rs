use std::error::Error;

use kiban_types::{ByteSize, CBitVector, ParseByteSizeError};

fn main() -> Result<(), Box<dyn Error>> {
    byte_sizes()?;
    seat_booking();
    Ok(())
}

fn byte_sizes() -> Result<(), Box<dyn Error>> {
    println!("== ByteSize");
    for (name, unit) in [
        ("B", ByteSize::B),
        ("KB", ByteSize::KB),
        ("MB", ByteSize::MB),
        ("GB", ByteSize::GB),
        ("TB", ByteSize::TB),
        ("PB", ByteSize::PB),
        ("EB", ByteSize::EB),
        ("KiB", ByteSize::KIB),
        ("MiB", ByteSize::MIB),
        ("GiB", ByteSize::GIB),
        ("TiB", ByteSize::TIB),
        ("PiB", ByteSize::PIB),
        ("EiB", ByteSize::EIB),
    ] {
        println!("1 {name:<3} = {:>19} bytes", unit.0);
    }

    let upload: ByteSize = "1.5 GiB".parse()?;
    let limit = ByteSize(2 * ByteSize::GB.0);
    println!("upload: exact {upload}, binary {upload:.2}, decimal {upload:#.2}");
    println!("fits in {limit}: {}", upload <= limit);

    for input in ["ten MB", "10 parsecs", "17 EiB"] {
        if let Err(error) = input.parse::<ByteSize>() {
            let hint = match error {
                ParseByteSizeError::InvalidNumber => "start with a number",
                ParseByteSizeError::UnknownUnit => "use a unit such as MB or MiB",
                ParseByteSizeError::TooLarge => "stay below 16 EiB",
            };
            println!("{input:?}: {error}, {hint}");
        }
    }

    let json = serde_json::to_string(&[upload, limit])?;
    let back: Vec<ByteSize> = serde_json::from_str(&json)?;
    println!("as JSON: {json}, read back: {back:?}");
    Ok(())
}

fn seat_booking() {
    println!("\n== CBitVector");
    let mut booked = CBitVector::new(96);
    for seat in [0, 1, 6, 70] {
        booked.set(seat);
    }
    booked.clear(1);
    println!(
        "{} of {} seats booked, seat 6 taken: {}",
        booked.count(),
        booked.len(),
        booked.get(6)
    );
    println!("booked: {:?}", booked.iter().collect::<Vec<_>>());
    println!(
        "first booking from seat 7: {:?}",
        booked.find_next_set_bit(7)
    );

    let mut window = CBitVector::new(booked.len());
    for seat in (0..window.len()).step_by(6) {
        window.set(seat);
    }

    let mut booked_window = booked.clone();
    booked_window.and(&window);
    let mut booked_or_window = booked.clone();
    booked_or_window.or(&window);
    let mut only_one = booked.clone();
    only_one.xor(&window);
    let mut free = booked.clone();
    free.not();
    println!(
        "booked window seats: {}, booked or window: {}, only one of the two: {}, free: {}",
        booked_window.count(),
        booked_or_window.count(),
        only_one.count(),
        free.count()
    );

    free.set_all();
    println!("closed for an event: {} seats unavailable", free.count());
    free.clear_all();
    println!(
        "reopened: all clear {}, has no seats {}, same as booked {}",
        free.is_all_clear(),
        free.is_empty(),
        free == booked
    );
}
