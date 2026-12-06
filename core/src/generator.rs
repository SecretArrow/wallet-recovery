//! Search space: total ordering of candidate passwords, indexed by `u128`.
//!
//! Index space layout (deterministic, resume-friendly):
//!
//! ```text
//! [ len = min_len block ][ min_len+1 block ] ... [ max_len block ]
//! ```
//!
//! Within a length block, passwords are enumerated in big-endian character
//! order (first character is the most significant "digit"). A single `u128`
//! index fully identifies the position, which is all the checkpoint needs.

use crate::charset::Charset;
use crate::{WrError, WrResult};
use serde::{Deserialize, Serialize};

/// Hard cap on password length (bytes are generated per character; 64 chars
/// is far beyond any sane wallet passphrase).
pub const MAX_LEN: u8 = 64;

#[derive(Debug, Clone)]
pub struct SearchSpace {
    charset: Charset,
    min_len: u8,
    max_len: u8,
    /// total number of candidates (sum of `n^L` for `L` in `min_len..=max_len`)
    total: u128,
    /// `starts[i]` = index where the block for length `min_len + i` begins
    starts: Vec<u128>,
    /// `counts[i]` = number of candidates with length `min_len + i`
    counts: Vec<u128>,
    /// `powers[i][e]` = n^(e) for the same length (e in 0..=len)
    powers: Vec<Vec<u128>>,
    /// compact table for the hot path
    chars: Vec<char>,
    ascii: Option<Vec<u8>>,
}

#[derive(Serialize, Deserialize)]
struct SpaceDef {
    charset: Charset,
    min_len: u8,
    max_len: u8,
}

impl Serialize for SearchSpace {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        SpaceDef {
            charset: self.charset.clone(),
            min_len: self.min_len,
            max_len: self.max_len,
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for SearchSpace {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let def = SpaceDef::deserialize(d)?;
        SearchSpace::new(def.charset, def.min_len, def.max_len).map_err(serde::de::Error::custom)
    }
}

impl SearchSpace {
    pub fn new(charset: Charset, min_len: u8, max_len: u8) -> WrResult<Self> {
        if min_len == 0 || min_len > max_len {
            return Err(WrError::InvalidSearchSpace(format!(
                "invalid length range {min_len}..{max_len} (need 1 <= min <= max)"
            )));
        }
        if max_len > MAX_LEN {
            return Err(WrError::InvalidSearchSpace(format!(
                "max length {max_len} exceeds the supported maximum of {MAX_LEN}"
            )));
        }
        let n = charset.len() as u128;
        if n == 0 {
            return Err(WrError::InvalidSearchSpace("charset is empty".into()));
        }

        let mut starts = Vec::with_capacity(max_len as usize - min_len as usize + 1);
        let mut counts = Vec::new();
        let mut powers = Vec::new();
        let mut total: u128 = 0;
        for len in min_len..=max_len {
            let mut p = Vec::with_capacity(len as usize + 1);
            let mut v: u128 = 1;
            for _ in 0..=len {
                p.push(v);
                v = v.checked_mul(n).ok_or_else(|| {
                    WrError::InvalidSearchSpace(format!(
                        "search space exceeds u128 at length {len} (charset size {n})"
                    ))
                })?;
            }
            let count = p[len as usize];
            starts.push(total);
            counts.push(count);
            powers.push(p);
            total = total
                .checked_add(count)
                .ok_or_else(|| WrError::InvalidSearchSpace("search space exceeds u128".into()))?;
        }

        let chars: Vec<char> = charset.chars().collect();
        let ascii = if charset.is_ascii_only() {
            Some(chars.iter().map(|c| *c as u8).collect())
        } else {
            None
        };

        Ok(Self {
            charset,
            min_len,
            max_len,
            total,
            starts,
            counts,
            powers,
            chars,
            ascii,
        })
    }

    pub fn charset(&self) -> &Charset {
        &self.charset
    }
    pub fn min_len(&self) -> u8 {
        self.min_len
    }
    pub fn max_len(&self) -> u8 {
        self.max_len
    }
    pub fn total(&self) -> u128 {
        self.total
    }

    /// Number of candidates with exactly `len` characters.
    pub fn count_for_len(&self, len: u8) -> u128 {
        if len < self.min_len || len > self.max_len {
            0
        } else {
            self.counts[(len - self.min_len) as usize]
        }
    }

    /// Which length block does `index` fall into.
    fn block_of(&self, index: u128) -> usize {
        let mut lo = 0usize;
        let mut hi = self.starts.len() - 1;
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if self.starts[mid] <= index {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        lo
    }

    /// Map an absolute index to its password bytes (UTF-8).
    pub fn index_to_password(&self, index: u128, out: &mut Vec<u8>) {
        out.clear();
        if index >= self.total {
            return;
        }
        let block = self.block_of(index);
        let len = (self.min_len as usize) + block;
        let mut rem = index - self.starts[block];
        let pw = &self.powers[block];
        match &self.ascii {
            Some(table) => {
                for e in (0..len).rev() {
                    let d = rem / pw[e];
                    rem %= pw[e];
                    out.push(table[d as usize]);
                }
            }
            None => {
                let mut buf = [0u8; 4];
                for e in (0..len).rev() {
                    let d = (rem / pw[e]) as usize;
                    rem %= pw[e];
                    let c = self.chars[d.min(self.chars.len() - 1)];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
        debug_assert_eq!(rem, 0);
    }

    /// Bytes that feed the config fingerprint (charset + lengths).
    pub fn fingerprint_bytes(&self) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(self.charset.name.as_bytes());
        v.push(0);
        v.extend_from_slice(self.charset.chars.as_bytes());
        v.push(0);
        v.push(self.min_len);
        v.push(self.max_len);
        v
    }

    /// Human-friendly total, e.g. `"6.0e23"`.
    pub fn describe_total(&self) -> String {
        crate::stats::format_big(self.total as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(chars: &str, min: u8, max: u8) -> SearchSpace {
        SearchSpace::new(Charset::custom(chars).unwrap(), min, max).unwrap()
    }

    #[test]
    fn total_counts() {
        assert_eq!(space("ab", 1, 3).total(), 2 + 4 + 8);
        assert_eq!(space("abc", 3, 3).total(), 27);
        assert_eq!(space("abc", 2, 2).total(), 9);
        assert_eq!(space("a", 1, 5).total(), 5);
    }

    #[test]
    fn full_charset_totals() {
        let sp = SearchSpace::new(Charset::preset("full").unwrap(), 1, 12).unwrap();
        // 95^1 + 95^2 + ... + 95^12 (dominated by 95^12 = 5.40e23)
        let mut expected = 0u128;
        for l in 1..=12u32 {
            expected += 95u128.pow(l);
        }
        assert_eq!(sp.total(), expected);
        let described = sp.describe_total();
        assert!(
            described.ends_with("e23"),
            "unexpected magnitude: {described}"
        );
    }

    #[test]
    fn enumeration_order_single_len() {
        let sp = space("ab", 2, 2);
        let mut buf = Vec::new();
        let expect = ["aa", "ab", "ba", "bb"];
        for (i, e) in expect.iter().enumerate() {
            sp.index_to_password(i as u128, &mut buf);
            assert_eq!(std::str::from_utf8(&buf).unwrap(), *e, "index {i}");
        }
        // out of range -> empty
        sp.index_to_password(4, &mut buf);
        assert!(buf.is_empty());
    }

    #[test]
    fn enumeration_order_multi_len() {
        let sp = space("ab", 1, 2);
        let mut buf = Vec::new();
        let expect = ["a", "b", "aa", "ab", "ba", "bb"];
        for (i, e) in expect.iter().enumerate() {
            sp.index_to_password(i as u128, &mut buf);
            assert_eq!(std::str::from_utf8(&buf).unwrap(), *e, "index {i}");
        }
        assert_eq!(sp.total(), 6);
    }

    #[test]
    fn multibyte_charset_enumerates_per_character() {
        let sp = space("a€", 2, 2);
        let mut buf = Vec::new();
        sp.index_to_password(2, &mut buf);
        assert_eq!(buf, "€a".as_bytes());
        sp.index_to_password(3, &mut buf);
        assert_eq!(buf, "€€".as_bytes());
    }

    #[test]
    fn every_index_roundtrips_uniquely_small() {
        let sp = space("abc", 1, 3);
        let mut buf = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for i in 0..sp.total() {
            sp.index_to_password(i, &mut buf);
            assert!(!buf.is_empty());
            assert!(seen.insert(buf.clone()), "duplicate at index {i}");
        }
        assert_eq!(seen.len() as u128, sp.total());
    }

    #[test]
    fn rejects_bad_ranges_and_huge_spaces() {
        assert!(SearchSpace::new(Charset::custom("ab").unwrap(), 0, 3).is_err());
        assert!(SearchSpace::new(Charset::custom("ab").unwrap(), 3, 2).is_err());
        assert!(SearchSpace::new(Charset::custom("ab").unwrap(), 1, 99).is_err());
        // 95^39 overflows u128
        assert!(SearchSpace::new(Charset::preset("full").unwrap(), 39, 64).is_err());
    }

    #[test]
    fn serde_roundtrip() {
        let sp = space("s3cr", 1, 6);
        let json = serde_json::to_string(&sp).unwrap();
        let back: SearchSpace = serde_json::from_str(&json).unwrap();
        assert_eq!(back.total(), sp.total());
        assert_eq!(back.min_len(), 1);
        assert_eq!(back.max_len(), 6);
        assert_eq!(back.charset().chars, "s3cr");
    }
}
