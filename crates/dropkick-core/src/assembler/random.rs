//! One stream for random() and List.shuffle(). Unseeded builds retain
//! Dropkick's original sequence, including its shuffle order.
#[derive(Default)]
pub(super) struct Random {
    state: u64,
    java: bool,
}

const MULTIPLIER: u64 = 0x5deece66d;
const MASK: u64 = (1 << 48) - 1;

impl Random {
    pub(super) fn new(seed: Option<i64>) -> Self {
        match seed {
            Some(seed) => Self {
                state: (seed as u64 ^ MULTIPLIER) & MASK,
                java: true,
            },
            None => Self::default(),
        }
    }

    fn legacy(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.state
    }

    fn bits(&mut self, count: u32) -> u64 {
        self.state = self.state.wrapping_mul(MULTIPLIER).wrapping_add(11) & MASK;
        self.state >> (48 - count)
    }

    pub(super) fn fraction(&mut self) -> f64 {
        let n = if self.java {
            (self.bits(26) << 27) | self.bits(27)
        } else {
            self.legacy() >> 11
        };
        n as f64 / (1u64 << 53) as f64
    }

    // Java nextInt(bound) uses high bits for powers of two and rejects
    // incomplete buckets for other bounds. Lists are capped below 2^31.
    pub(super) fn index(&mut self, bound: usize) -> usize {
        if !self.java {
            return (self.legacy() >> 32) as usize % bound;
        }
        let n = bound as u64;
        if bound.is_power_of_two() {
            return ((self.bits(31) * n) >> 31) as usize;
        }
        let limit = (1u64 << 31) / n * n;
        loop {
            let draw = self.bits(31);
            if draw < limit {
                return (draw % n) as usize;
            }
        }
    }
}
