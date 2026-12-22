#![no_main]

use kiban_types::CBitVector;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (u16, &[u8])| {
    let (size, ops) = input;
    let size = usize::from(size);
    let mut vector = CBitVector::new(size);
    let mut model = vec![false; size];
    for op in ops.chunks_exact(3) {
        let bit = usize::from(u16::from_le_bytes([op[1], op[2]]));
        let in_range = bit < size;
        match op[0] % 7 {
            0 | 1 | 2 if !in_range => {}
            0 => {
                vector.set(bit);
                model[bit] = true;
            }
            1 => {
                vector.clear(bit);
                model[bit] = false;
            }
            2 => assert_eq!(vector.get(bit), model[bit]),
            3 => {
                vector.not();
                model.iter_mut().for_each(|set| *set = !*set);
            }
            4 => {
                let want = model
                    .iter()
                    .enumerate()
                    .skip(bit)
                    .find(|&(_, &set)| set)
                    .map(|(i, _)| i);
                assert_eq!(vector.find_next_set_bit(bit), want);
            }
            5 => {
                vector.set_all();
                model.fill(true);
            }
            _ => {
                vector.clear_all();
                model.fill(false);
            }
        }
    }
    let want: Vec<usize> = model
        .iter()
        .enumerate()
        .filter(|&(_, &set)| set)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(vector.iter().collect::<Vec<_>>(), want);
    assert_eq!(vector.count(), want.len());
});
