use kiban_types::CBitVector;

struct Rng(u64);

impl Rng {
    fn random(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.random() % n as u64) as usize
    }
}

fn combine(a: &[bool], b: &[bool], op: impl Fn(bool, bool) -> bool) -> Vec<bool> {
    a.iter().zip(b).map(|(&x, &y)| op(x, y)).collect()
}

fn check(v: &CBitVector, model: &[bool]) {
    let want: Vec<usize> = model
        .iter()
        .enumerate()
        .filter(|&(_, &set)| set)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(v.len(), model.len());
    assert_eq!(v.is_empty(), model.is_empty());
    assert_eq!(v.iter().collect::<Vec<_>>(), want);
    assert_eq!(v.count(), want.len());
    assert_eq!(v.is_all_clear(), want.is_empty());
    for (i, &set) in model.iter().enumerate() {
        assert_eq!(v.get(i), set, "bit {i}");
    }
    for from in 0..=model.len() + 1 {
        let next = (from..model.len()).find(|&i| model[i]);
        assert_eq!(v.find_next_set_bit(from), next, "from {from}");
    }
}

#[test]
fn matches_a_model() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for size in [0, 1, 63, 64, 65, 127, 128, 200] {
        let mut v = CBitVector::new(size);
        let mut model = vec![false; size];
        let mut other = CBitVector::new(size);
        let mut other_model = vec![false; size];
        for (i, slot) in other_model.iter_mut().enumerate() {
            if rng.below(2) == 0 {
                other.set(i);
                *slot = true;
            }
        }
        check(&v, &model);

        for _ in 0..size {
            let i = rng.below(size);
            let set = rng.below(3) != 0;
            if set {
                v.set(i);
            } else {
                v.clear(i);
            }
            model[i] = set;
            check(&v, &model);
        }

        v.or(&other);
        model = combine(&model, &other_model, |a, b| a || b);
        check(&v, &model);

        v.xor(&other);
        model = combine(&model, &other_model, |a, b| a != b);
        check(&v, &model);

        v.not();
        model = model.iter().map(|&set| !set).collect();
        check(&v, &model);

        v.and(&other);
        model = combine(&model, &other_model, |a, b| a && b);
        check(&v, &model);

        v.set_all();
        model = vec![true; size];
        check(&v, &model);

        v.clear_all();
        model = vec![false; size];
        check(&v, &model);

        check(&other, &other_model);
    }
}

#[test]
fn find_next_set_bit_past_the_end() {
    let mut v = CBitVector::new(200);
    v.set(3);
    v.set(130);
    assert_eq!(v.find_next_set_bit(0), Some(3));
    assert_eq!(v.find_next_set_bit(4), Some(130));
    assert_eq!(v.find_next_set_bit(131), None);
    assert_eq!(v.find_next_set_bit(199), None);
    assert_eq!(v.find_next_set_bit(1000), None);
}

#[test]
#[should_panic(expected = "kiban: bit 10 out of range [0, 10)")]
fn get_past_the_end_panics() {
    CBitVector::new(10).get(10);
}

#[test]
#[should_panic(expected = "sizes differ")]
fn combining_different_sizes_panics() {
    CBitVector::new(10).and(&CBitVector::new(11));
}
