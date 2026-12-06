//! Atomic JSON checkpoint files.
//!
//! The state file is the single source of truth for resume: it stores the
//! config fingerprint (wallet + charset + lengths), the enumeration cursor
//! (`nextIndex`, a u128 as a decimal string — the space can exceed u64), the
//! counters, and — after success — the recovered password.
//!
//! Writes are atomic: serialize to `<path>.tmp`, fsync, rename over the
//! destination, fsync the directory.

use crate::engine::EngineState;
use crate::generator::SearchSpace;
use crate::wallet::WalletTarget;
use crate::{WrError, WrResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512_256};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const STATE_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletState {
    pub salt_hex: String,
    pub rounds: u32,
    pub method: u32,
    pub crypted_key_hex: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateFile {
    pub version: u32,
    pub fingerprint: String,
    pub state: String,
    pub next_index: String,
    pub tried: u64,
    pub elapsed_ms: u64,
    pub found_password: Option<String>,
    pub wallet: WalletState,
    pub space: SearchSpace,
    pub updated_at: String,
}

impl WalletState {
    pub fn from_target(target: &WalletTarget) -> Self {
        Self {
            salt_hex: hex::encode(target.salt),
            rounds: target.rounds,
            method: target.method,
            crypted_key_hex: hex::encode(target.crypted_key),
            fingerprint: target.fingerprint_hex(),
        }
    }

    pub fn to_target(&self) -> WrResult<WalletTarget> {
        let salt = hex::decode(&self.salt_hex)
            .map_err(|e| WrError::State(format!("bad salt hex: {e}")))?;
        let crypted = hex::decode(&self.crypted_key_hex)
            .map_err(|e| WrError::State(format!("bad crypted key hex: {e}")))?;
        if salt.len() != 8 || crypted.len() != 48 {
            return Err(WrError::State("corrupt wallet fields in state file".into()));
        }
        let mut t = WalletTarget {
            salt: [0u8; 8],
            rounds: self.rounds,
            method: self.method,
            crypted_key: [0u8; 48],
        };
        t.salt.copy_from_slice(&salt);
        t.crypted_key.copy_from_slice(&crypted);
        Ok(t)
    }
}

/// Combined fingerprint of wallet target + search space. Changing either
/// invalidates a checkpoint.
pub fn compute_fingerprint(target: &WalletTarget, space: &SearchSpace) -> String {
    let mut h = Sha512_256::new();
    h.update(b"wr-state-v1");
    h.update(target.salt);
    h.update(target.crypted_key);
    h.update(target.rounds.to_le_bytes());
    h.update(space.fingerprint_bytes());
    hex::encode(h.finalize())
}

impl StateFile {
    pub fn load(path: &Path) -> WrResult<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| WrError::State(format!("cannot read {}: {e}", path.display())))?;
        let sf: StateFile = serde_json::from_str(&text)
            .map_err(|e| WrError::State(format!("corrupt state file {}: {e}", path.display())))?;
        if sf.version != STATE_VERSION {
            return Err(WrError::State(format!(
                "unsupported state file version {} (expected {STATE_VERSION}); \
                 remove the file or pass --reset",
                sf.version
            )));
        }
        Ok(sf)
    }

    /// Atomic write: tmp + fsync + rename.
    pub fn save(&self, path: &Path) -> WrResult<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let tmp: PathBuf = path.with_extension("tmp");
        let text = serde_json::to_string_pretty(self)?;
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        if let Some(parent) = path.parent() {
            if let Ok(dir) = std::fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    }

    pub fn parse_next_index(&self) -> WrResult<u128> {
        self.next_index
            .parse::<u128>()
            .map_err(|e| WrError::State(format!("bad nextIndex '{}': {e}", self.next_index)))
    }

    pub fn engine_state(&self) -> EngineState {
        EngineState::from_name(&self.state)
    }
}

/// RFC3339-ish UTC timestamp (no external chrono dependency).
pub fn timestamp_now() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // civil-from-days (Howard Hinnant's algorithm)
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mth = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mth <= 2 { y + 1 } else { y };
    format!("{y:04}-{mth:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::charset::Charset;

    fn fixture_state() -> StateFile {
        let mut raw = [0u8; 64];
        raw[60..64].copy_from_slice(&500u32.to_le_bytes()); // rounds = 500, method = 0
        let target = WalletTarget::from_raw_mkey(&raw).unwrap();
        let space = SearchSpace::new(Charset::preset("full").unwrap(), 1, 4).unwrap();
        StateFile {
            version: STATE_VERSION,
            fingerprint: compute_fingerprint(&target, &space),
            state: "paused".into(),
            next_index: "18446744073709551616".into(), // 2^64: exceeds u64
            tried: 12345,
            elapsed_ms: 6789,
            found_password: None,
            wallet: WalletState::from_target(&target),
            space,
            updated_at: timestamp_now(),
        }
    }

    #[test]
    fn roundtrip_preserves_u128_index() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let sf = fixture_state();
        sf.save(&path).unwrap();
        let back = StateFile::load(&path).unwrap();
        assert_eq!(back.next_index, "18446744073709551616");
        assert_eq!(back.parse_next_index().unwrap(), 1u128 << 64);
        assert_eq!(back.state, "paused");
        assert_eq!(back.tried, 12345);
        assert_eq!(back.wallet.rounds, 500);
    }

    #[test]
    fn fingerprint_changes_with_space() {
        let mut raw = [1u8; 64];
        raw[56..60].copy_from_slice(&0u32.to_le_bytes()); // method = 0
        raw[60..64].copy_from_slice(&5u32.to_le_bytes()); // rounds = 5
        let target = WalletTarget::from_raw_mkey(&raw).unwrap();
        let s1 = SearchSpace::new(Charset::preset("full").unwrap(), 1, 4).unwrap();
        let s2 = SearchSpace::new(Charset::preset("full").unwrap(), 1, 5).unwrap();
        assert_ne!(
            compute_fingerprint(&target, &s1),
            compute_fingerprint(&target, &s2)
        );
    }

    #[test]
    fn wallet_state_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.json");
        let sf = fixture_state();
        sf.save(&path).unwrap();
        let back = StateFile::load(&path).unwrap();
        let target = back.wallet.to_target().unwrap();
        let mut raw = [0u8; 64];
        raw[60..64].copy_from_slice(&500u32.to_le_bytes());
        assert_eq!(target, WalletTarget::from_raw_mkey(&raw).unwrap());
    }

    #[test]
    fn timestamp_looks_sane() {
        let t = timestamp_now();
        assert_eq!(t.len(), 20);
        assert!(t.ends_with('Z'));
        assert!(t.starts_with("20"));
    }
}
