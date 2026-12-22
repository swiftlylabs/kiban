#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CBitVector {
    words: Vec<u64>,
    size: usize,
}

impl CBitVector {
    pub fn new(size: usize) -> Self {
        Self {
            words: vec![0; size.div_ceil(64)],
            size,
        }
    }

    pub fn len(&self) -> usize {
        self.size
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    pub fn set(&mut self, bit: usize) {
        let (word, mask) = self.locate(bit);
        self.words[word] |= mask;
    }

    pub fn clear(&mut self, bit: usize) {
        let (word, mask) = self.locate(bit);
        self.words[word] &= !mask;
    }

    pub fn get(&self, bit: usize) -> bool {
        let (word, mask) = self.locate(bit);
        self.words[word] & mask != 0
    }

    pub fn set_all(&mut self) {
        self.words.fill(u64::MAX);
        self.trim();
    }

    pub fn clear_all(&mut self) {
        self.words.fill(0);
    }

    pub fn count(&self) -> usize {
        self.words
            .iter()
            .map(|word| word.count_ones() as usize)
            .sum()
    }

    pub fn is_all_clear(&self) -> bool {
        self.words.iter().all(|&word| word == 0)
    }

    pub fn find_next_set_bit(&self, from: usize) -> Option<usize> {
        let index = from >> 6;
        self.words
            .get(index..)?
            .iter()
            .enumerate()
            .find_map(|(i, &word)| {
                let word = if i == 0 {
                    word & (u64::MAX << (from & 63))
                } else {
                    word
                };
                (word != 0).then(|| ((index + i) << 6) + word.trailing_zeros() as usize)
            })
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(i, &word)| {
            let mut rest = word;
            std::iter::from_fn(move || {
                (rest != 0).then(|| {
                    let bit = rest.trailing_zeros() as usize;
                    rest &= rest - 1;
                    (i << 6) + bit
                })
            })
        })
    }

    pub fn and(&mut self, other: &Self) {
        self.combine(other, |word, other| *word &= other);
    }

    pub fn or(&mut self, other: &Self) {
        self.combine(other, |word, other| *word |= other);
    }

    pub fn xor(&mut self, other: &Self) {
        self.combine(other, |word, other| *word ^= other);
    }

    pub fn not(&mut self) {
        for word in &mut self.words {
            *word = !*word;
        }
        self.trim();
    }

    fn combine(&mut self, other: &Self, op: impl Fn(&mut u64, u64)) {
        assert_eq!(self.size, other.size, "kiban: bit vector sizes differ");
        for (word, &other) in self.words.iter_mut().zip(&other.words) {
            op(word, other);
        }
    }

    fn locate(&self, bit: usize) -> (usize, u64) {
        assert!(
            bit < self.size,
            "kiban: bit {bit} out of range [0, {})",
            self.size
        );
        (bit >> 6, 1 << (bit & 63))
    }

    fn trim(&mut self) {
        let used = self.size & 63;
        if used != 0 {
            *self.words.last_mut().unwrap() &= (1 << used) - 1;
        }
    }
}
