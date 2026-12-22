use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use kiban_types::CBitVector;

const SIZE: usize = 16_384;

fn every(step: usize) -> CBitVector {
    let mut vector = CBitVector::new(SIZE);
    for bit in (0..SIZE).step_by(step) {
        vector.set(bit);
    }
    vector
}

fn cbit_vector(c: &mut Criterion) {
    let mut vector = every(3);
    let other = every(5);
    let sparse = every(1000);

    c.bench_function("cbit_vector/set_clear", |b| {
        b.iter(|| {
            vector.set(black_box(500));
            vector.clear(black_box(500));
        })
    });
    c.bench_function("cbit_vector/get", |b| b.iter(|| vector.get(black_box(500))));
    c.bench_function("cbit_vector/count", |b| {
        b.iter(|| black_box(&vector).count())
    });
    c.bench_function("cbit_vector/find_next_set_bit_sparse", |b| {
        b.iter(|| sparse.find_next_set_bit(black_box(1)))
    });
    c.bench_function("cbit_vector/iter_dense", |b| {
        b.iter(|| black_box(&vector).iter().sum::<usize>())
    });
    c.bench_function("cbit_vector/iter_sparse", |b| {
        b.iter(|| black_box(&sparse).iter().sum::<usize>())
    });
    c.bench_function("cbit_vector/or", |b| {
        b.iter(|| vector.or(black_box(&other)))
    });
}

criterion_group!(benches, cbit_vector);
criterion_main!(benches);
