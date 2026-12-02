// SPDX-License-Identifier: Apache-2.0
//
// Ids of what is the same in the whole build (a function, a file, a pass of
// GCC's pipeline...): a 64-bit hash of what tells it apart. Each record's rows
// get them on their own, with no numbering over all records; the same key
// gives the same id in every session and version of gnumonic that hashes it
// the same way (FNV-1a, then mixed). Different keys share an id with a chance
// of about n²/2⁶⁵: for millions, one in ten million.

#[derive(Clone, Copy)]
pub struct Key(u64);

impl Default for Key {
    fn default() -> Self {
        Self::new()
    }
}

impl Key {
    pub const fn new() -> Self {
        Key(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(mut self, bytes: &[u8]) -> Self {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self
    }

    /// A string; strings of different lengths are told apart.
    pub fn str(self, s: &str) -> Self {
        self.bytes(&(s.len() as u64).to_le_bytes())
            .bytes(s.as_bytes())
    }

    pub fn int(self, i: i64) -> Self {
        self.bytes(&i.to_le_bytes())
    }

    pub fn opt(self, i: Option<i64>) -> Self {
        match i {
            Some(i) => self.bytes(&[1]).int(i),
            None => self.bytes(&[0]),
        }
    }

    pub fn id(self) -> i64 {
        // splitmix64's finalizer, so that close keys are far apart.
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_stable_and_tell_apart() {
        assert_eq!(Key::new().str("a").id(), Key::new().str("a").id());
        assert_ne!(
            Key::new().str("ab").str("c").id(),
            Key::new().str("a").str("bc").id()
        );
        assert_ne!(Key::new().opt(None).id(), Key::new().opt(Some(0)).id());
        // The same in every version: ids are kept in sessions.
        assert_eq!(
            Key::new().str("file").str("/a.h").id(),
            -7_783_204_023_093_938_361
        );
    }
}
