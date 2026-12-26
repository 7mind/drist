//! A deterministic random generator and the reading of recorded corpora.

use std::io::Read;

/// splitmix64: small, fast and the same on every platform.
pub struct Rng {
    state: u64,
}

const GOLDEN_GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;
const MIX_1: u64 = 0xbf58_476d_1ce4_e5b9;
const MIX_2: u64 = 0x94d0_49bb_1331_11eb;
/// The bits of a uniform `f64` in `[0, 1)`.
const FLOAT_BITS: u32 = 53;

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GOLDEN_GAMMA);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(MIX_1);
        z = (z ^ (z >> 27)).wrapping_mul(MIX_2);
        z ^ (z >> 31)
    }

    /// A number in `0..n`; `n` is positive.
    pub fn intn(&mut self, n: usize) -> usize {
        assert!(n > 0, "intn needs a positive bound");
        (self.next_u64() % n as u64) as usize
    }

    /// A number in `[0, 1)`.
    pub fn float(&mut self) -> f64 {
        (self.next_u64() >> (64 - FLOAT_BITS)) as f64 / (1u64 << FLOAT_BITS) as f64
    }

    pub fn chance(&mut self, probability: f64) -> bool {
        self.float() < probability
    }
}

/// The text of a gzip-compressed file under `tests/corpus`.
pub fn corpus_text(name: &str) -> String {
    let path = format!("{}/tests/corpus/{name}", env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut text = String::new();
    flate2::read::GzDecoder::new(file)
        .read_to_string(&mut text)
        .unwrap_or_else(|e| panic!("{path}: {e}"));
    text
}

/// The text of an uncompressed file under `tests/corpus`.
pub fn corpus_plain(name: &str) -> String {
    let path = format!("{}/tests/corpus/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}
