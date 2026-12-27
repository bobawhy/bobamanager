//! A quick hash for small keys. Nothing here comes from a stranger, so it
//! doesn't need the slower, attack-proof one from the standard library.

use std::hash::{BuildHasherDefault, Hasher};

#[derive(Default, Clone, Copy)]
pub struct Fast(u64);

pub const K: u64 = 0x517c_c1b7_2722_0a95;

impl Fast {
    #[inline]
    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(K);
    }
}

impl Hasher for Fast {
    fn write(&mut self, bytes: &[u8]) {
        let mut it = bytes.chunks_exact(8);
        for c in &mut it {
            self.add(u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]));
        }
        let mut last = [0u8; 8];
        let rest = it.remainder();
        last[..rest.len()].copy_from_slice(rest);
        self.add(u64::from_le_bytes(last) ^ (bytes.len() as u64) << 56);
    }
    fn write_u8(&mut self, v: u8) {
        self.add(v as u64);
    }
    fn write_u16(&mut self, v: u16) {
        self.add(v as u64);
    }
    fn write_u32(&mut self, v: u32) {
        self.add(v as u64);
    }
    fn write_u64(&mut self, v: u64) {
        self.add(v);
    }
    fn write_usize(&mut self, v: usize) {
        self.add(v as u64);
    }
    fn finish(&self) -> u64 {
        // Mix the high bits down, where the table looks.
        let x = self.0;
        (x ^ (x >> 32)).wrapping_mul(0x9e37_79b9_7f4a_7c15)
    }
}

pub type Build = BuildHasherDefault<Fast>;
pub type Map<K, V> = std::collections::HashMap<K, V, Build>;

pub fn text(s: &str) -> u64 {
    let mut h = Fast::default();
    h.write(s.as_bytes());
    h.finish()
}

/// Folds a few numbers into one.
pub fn of(v: &[u64]) -> u64 {
    let mut h = Fast::default();
    for &x in v {
        h.add(x);
    }
    h.finish()
}
