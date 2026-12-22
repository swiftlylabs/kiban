use std::fmt::Write;
use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use kiban_types::ByteSize;

fn parse(c: &mut Criterion) {
    for input in ["512KiB", "1.5GiB", "18446744073709551615", "10XB"] {
        c.bench_function(&format!("parse/{input}"), |b| {
            b.iter(|| black_box(input).parse::<ByteSize>())
        });
    }
}

fn format(c: &mut Criterion) {
    for bytes in [512 << 10, 1536, u64::MAX] {
        let size = ByteSize(bytes);
        c.bench_function(&format!("to_string/{bytes}"), |b| {
            b.iter(|| black_box(size).to_string())
        });
        c.bench_function(&format!("rounded/{bytes}"), |b| {
            let mut out = String::with_capacity(32);
            b.iter(|| {
                out.clear();
                write!(out, "{:.2}", black_box(size))
            })
        });
    }
}

criterion_group!(benches, parse, format);
criterion_main!(benches);
