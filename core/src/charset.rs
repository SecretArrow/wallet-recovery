//! Character sets for password enumeration.
//!
//! The `full` preset is every printable ASCII character plus the space
//! character (0x20..=0x7E, 95 characters) — letters (both cases), digits,
//! symbols and space, exactly as required for an exhaustive search.
//!
//! Custom sets accept arbitrary UTF-8 (emoji and multi-byte characters are
//! supported; enumeration happens per *character*, not per byte).

use crate::{WrError, WrResult};
use serde::{Deserialize, Serialize};

pub const PRESET_FULL: &str = "full";
pub const PRESET_LOWER: &str = "lower";
pub const PRESET_UPPER: &str = "upper";
pub const PRESET_DIGITS: &str = "digits";
pub const PRESET_ALNUM: &str = "alnum";
pub const PRESET_SYMBOLS: &str = "symbols";
pub const PRESET_CUSTOM: &str = "custom";

/// All accepted preset names (in UI order).
pub const PRESETS: &[&str] = &[
    PRESET_FULL,
    PRESET_LOWER,
    PRESET_UPPER,
    PRESET_DIGITS,
    PRESET_ALNUM,
    PRESET_SYMBOLS,
    PRESET_CUSTOM,
];

/// Maximum number of unique characters in a set.
const MAX_CHARS: usize = 512;

/// An ordered, de-duplicated character set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Charset {
    /// Preset name (`"custom"` for user-defined sets).
    pub name: String,
    /// Unique characters in enumeration order (as a UTF-8 string).
    pub chars: String,
}

impl Charset {
    /// Build one of the standard presets.
    pub fn preset(name: &str) -> WrResult<Self> {
        let chars: String = match name {
            PRESET_FULL => (0x20u8..=0x7e).map(|b| b as char).collect(),
            PRESET_LOWER => ('a'..='z').collect(),
            PRESET_UPPER => ('A'..='Z').collect(),
            PRESET_DIGITS => ('0'..='9').collect(),
            PRESET_ALNUM => {
                let mut s = String::with_capacity(62);
                s.extend('a'..='z');
                s.extend('A'..='Z');
                s.extend('0'..='9');
                s
            }
            PRESET_SYMBOLS => (0x20u8..=0x7e)
                .map(|b| b as char)
                .filter(|c| !c.is_ascii_alphanumeric())
                .collect(),
            other => {
                return Err(WrError::InvalidCharset(format!(
                    "unknown preset '{other}' (expected one of: {})",
                    PRESETS.join(", ")
                )));
            }
        };
        let mut set = Self {
            name: name.to_string(),
            chars,
        };
        set.dedup()?;
        Ok(set)
    }

    /// Build a custom set from any non-empty UTF-8 string. Order is kept,
    /// duplicates removed. May contain spaces and multi-byte characters.
    pub fn custom(s: &str) -> WrResult<Self> {
        let mut set = Self {
            name: PRESET_CUSTOM.to_string(),
            chars: s.to_string(),
        };
        set.dedup()?;
        if set.chars.is_empty() {
            return Err(WrError::InvalidCharset(
                "custom charset must contain at least one character".into(),
            ));
        }
        Ok(set)
    }

    fn dedup(&mut self) -> WrResult<()> {
        let mut seen = std::collections::HashSet::new();
        let mut out = String::with_capacity(self.chars.len());
        for c in self.chars.chars() {
            if seen.insert(c) {
                out.push(c);
            }
        }
        if out.chars().count() > MAX_CHARS {
            return Err(WrError::InvalidCharset(format!(
                "charset too large: {n} unique characters (max {MAX_CHARS})",
                n = out.chars().count()
            )));
        }
        self.chars = out;
        Ok(())
    }

    /// Unique character count.
    pub fn len(&self) -> usize {
        self.chars.chars().count()
    }

    /// Always false: an empty charset is rejected on construction.
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// The characters, in enumeration order.
    pub fn chars(&self) -> std::str::Chars<'_> {
        self.chars.chars()
    }

    /// True when every character is a single ASCII byte (fast path).
    pub fn is_ascii_only(&self) -> bool {
        self.chars.is_ascii() && !self.chars.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_preset_is_95_printable_ascii_including_space() {
        let cs = Charset::preset(PRESET_FULL).unwrap();
        assert_eq!(cs.len(), 95);
        assert!(cs.chars.starts_with(' '));
        assert!(cs.chars.ends_with('~'));
        assert!(cs.is_ascii_only());
    }

    #[test]
    fn presets_have_expected_sizes() {
        assert_eq!(Charset::preset(PRESET_LOWER).unwrap().len(), 26);
        assert_eq!(Charset::preset(PRESET_UPPER).unwrap().len(), 26);
        assert_eq!(Charset::preset(PRESET_DIGITS).unwrap().len(), 10);
        assert_eq!(Charset::preset(PRESET_ALNUM).unwrap().len(), 62);
        assert_eq!(Charset::preset(PRESET_SYMBOLS).unwrap().len(), 33);
    }

    #[test]
    fn custom_dedups_and_keeps_space() {
        let cs = Charset::custom("aab  c").unwrap();
        assert_eq!(cs.chars, "ab c");
        assert_eq!(cs.name, "custom");
        assert!(cs.is_ascii_only()); // space is ASCII
    }

    #[test]
    fn custom_rejects_empty_and_unknown_preset_rejected() {
        assert!(Charset::custom("").is_err());
        // whitespace-only input is a valid charset (space is a real character)
        let cs = Charset::custom("   ").unwrap();
        assert_eq!(cs.chars, " ");
        assert_eq!(cs.len(), 1);
        assert!(Charset::preset("nope").is_err());
    }

    #[test]
    fn custom_supports_multibyte() {
        let cs = Charset::custom("aä€").unwrap();
        assert_eq!(cs.len(), 3);
        assert!(!cs.is_ascii_only());
    }
}
