//! The noise a sentence's sound is made from: `numpy.random.default_rng(seed).standard_normal(n)` as float32
//! (PCG64 seeded through `SeedSequence`, then the ziggurat), number for number, so a sentence said here is the
//! one the site says: the voices were made, and the model was listened to, with this noise.

use super::ziggurat::{FI, KI, WI};

const INIT_A: u32 = 0x43b0_d7e5;
const MULT_A: u32 = 0x931e_8875;
const INIT_B: u32 = 0x8b51_f9dd;
const MULT_B: u32 = 0x58f3_8ded;
const MIX_MULT_L: u32 = 0xca01_f9dd;
const MIX_MULT_R: u32 = 0x4973_f715;
const POOL: usize = 4;
// (numpy writes them so.)
#[allow(clippy::decimal_bitwise_operands)]
const PCG_MULT: u128 = (2_549_297_995_355_413_924 << 64) | 4_865_540_595_714_422_341;
#[allow(clippy::excessive_precision)]
const ZIGGURAT_R: f64 = 3.654_152_885_361_008_8;
const ZIGGURAT_INV_R: f64 = 0.273_661_237_329_758_3;

/// `SeedSequence(seed).generate_state(4, uint64)`.
fn seed_state(seed: u64) -> [u64; 4] {
    #[allow(clippy::cast_possible_truncation)]
    let mut entropy = vec![seed as u32];
    if seed >> 32 != 0 {
        entropy.push((seed >> 32) as u32);
    }
    let mut hash_const = INIT_A;
    let mut hashmix = |mut value: u32| {
        value ^= hash_const;
        hash_const = hash_const.wrapping_mul(MULT_A);
        value = value.wrapping_mul(hash_const);
        value ^ (value >> 16)
    };
    let mix = |x: u32, y: u32| {
        let r = MIX_MULT_L.wrapping_mul(x).wrapping_sub(MIX_MULT_R.wrapping_mul(y));
        r ^ (r >> 16)
    };
    let mut pool = [0u32; POOL];
    for (i, slot) in pool.iter_mut().enumerate() {
        *slot = hashmix(entropy.get(i).copied().unwrap_or(0));
    }
    for src in 0..POOL {
        for dst in 0..POOL {
            if src != dst {
                let mixed = hashmix(pool[src]);
                pool[dst] = mix(pool[dst], mixed);
            }
        }
    }
    let mut hash_const = INIT_B;
    let mut words = [0u32; 8];
    for (i, word) in words.iter_mut().enumerate() {
        let mut v = pool[i % POOL] ^ hash_const;
        hash_const = hash_const.wrapping_mul(MULT_B);
        v = v.wrapping_mul(hash_const);
        *word = v ^ (v >> 16);
    }
    std::array::from_fn(|i| (u64::from(words[2 * i + 1]) << 32) | u64::from(words[2 * i]))
}

struct Pcg64 {
    state: u128,
    inc: u128,
}

impl Pcg64 {
    /// `numpy`'s PCG64 as `SeedSequence` seeds it with `seed`.
    fn new(seed: u64) -> Self {
        let [s0, s1, i0, i1] = seed_state(seed);
        let inc = (((u128::from(i0) << 64) | u128::from(i1)) << 1) | 1;
        let mut g = Self { state: 0, inc };
        g.step();
        g.state = g.state.wrapping_add((u128::from(s0) << 64) | u128::from(s1));
        g.step();
        g
    }

    /// One step of the 128-bit state.
    fn step(&mut self) {
        self.state = self.state.wrapping_mul(PCG_MULT).wrapping_add(self.inc);
    }

    /// The next 64 bits (XSL-RR of the state).
    #[allow(clippy::cast_possible_truncation)]
    fn next(&mut self) -> u64 {
        self.step();
        let hi = (self.state >> 64) as u64;
        (hi ^ self.state as u64).rotate_right((hi >> 58) as u32)
    }

    /// A number in [0, 1) of 53 random bits.
    #[allow(clippy::cast_precision_loss)]
    fn double(&mut self) -> f64 {
        (self.next() >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }
}

/// A standard normal number by the ziggurat, as `numpy` draws it.
#[allow(clippy::cast_precision_loss)]
fn normal(g: &mut Pcg64) -> f64 {
    loop {
        let r64 = g.next();
        let idx = (r64 & 0xff) as usize;
        let r = r64 >> 8;
        let rabs = (r >> 1) & 0x000f_ffff_ffff_ffff;
        let mut x = rabs as f64 * WI[idx];
        if r & 1 != 0 {
            x = -x;
        }
        if rabs < KI[idx] {
            return x;
        }
        if idx == 0 {
            loop {
                let xx = -ZIGGURAT_INV_R * (-g.double()).ln_1p();
                let yy = -(-g.double()).ln_1p();
                if yy + yy > xx * xx {
                    return if (rabs >> 8) & 1 != 0 { -(ZIGGURAT_R + xx) } else { ZIGGURAT_R + xx };
                }
            }
        } else if (FI[idx - 1] - FI[idx]) * g.double() + FI[idx] < (-0.5 * x * x).exp() {
            return x;
        }
    }
}

/// `n` numbers of the standard normal from `seed`, as numpy gives them.
#[allow(clippy::cast_possible_truncation)]
pub fn standard_normal(seed: u64, n: usize) -> Vec<f32> {
    let mut g = Pcg64::new(seed);
    (0..n).map(|_| normal(&mut g) as f32).collect()
}
