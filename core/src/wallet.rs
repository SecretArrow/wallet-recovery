//! Bitcoin Core `wallet.dat` (Berkeley DB, btree v9) handling.
//!
//! Bitcoin Core stores the encrypted master key in a BDB btree record with
//! key `\x04mkey\x01\x00\x00\x00` (varint-prefixed "mkey" + master key id 1).
//! The record value is the serialized `CMasterKey`:
//!
//! ```text
//! [len=48][48-byte crypted key][len=8][8-byte salt][method u32 LE][rounds u32 LE]
//! ```
//!
//! The parser is a faithful port of btcrecover's pure-Python `WalletBitcoinCore`
//! page scanner: it checks the BDB btree v9 magic, reads the page size from the
//! metadata page, then walks every btree leaf page (type 5, level 1) looking
//! for the mkey key/value pair in physical on-page order.
//!
//! A fixture writer is included (`write_bdb_fixture`) so tests, the CLI
//! `make-fixture` command and CI can generate wallet-shaped files without a
//! real Berkeley DB installation.

use crate::crypto::{self, CRYPTED_KEY_SIZE, SALT_SIZE};
use crate::{WrError, WrResult};
use sha2::{Digest, Sha512_256};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// BDB btree magic (0x053162) + format version 9, as expected by btcrecover.
pub const BDB_MAGIC_AND_VERSION: [u8; 8] = [0x62, 0x31, 0x05, 0x00, 0x09, 0x00, 0x00, 0x00];

/// BDB page type: btree leaf (P_LBTREE).
const PAGE_TYPE_LBTREE: u8 = 5;
/// BDB item type: variable-length key/data (B_KEYDATA), possibly with the
/// 0x80 "deleted" flag.
const B_KEYDATA: u8 = 1;
const B_KEYDATA_MASK: u8 = 0x7f;

/// The BDB record key holding master key #1.
pub const MKEY_KEY: &[u8] = b"\x04mkey\x01\x00\x00\x00";

/// The wallet target: everything needed to verify a candidate password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletTarget {
    pub salt: [u8; SALT_SIZE],
    pub rounds: u32,
    pub method: u32,
    pub crypted_key: [u8; CRYPTED_KEY_SIZE],
}

impl WalletTarget {
    /// Parse the raw 64-byte mkey form used by `--mkey-hex`:
    /// `crypted_key(48) || salt(8) || method(4 LE) || rounds(4 LE)`.
    pub fn from_raw_mkey(raw: &[u8]) -> WrResult<Self> {
        if raw.len() != CRYPTED_KEY_SIZE + SALT_SIZE + 4 + 4 {
            return Err(WrError::Wallet(format!(
                "raw mkey must be exactly 64 bytes, got {}",
                raw.len()
            )));
        }
        let mut t = Self {
            salt: [0u8; SALT_SIZE],
            rounds: 0,
            method: 0,
            crypted_key: [0u8; CRYPTED_KEY_SIZE],
        };
        t.crypted_key.copy_from_slice(&raw[..CRYPTED_KEY_SIZE]);
        t.salt
            .copy_from_slice(&raw[CRYPTED_KEY_SIZE..CRYPTED_KEY_SIZE + SALT_SIZE]);
        t.method = u32::from_le_bytes(raw[56..60].try_into().unwrap());
        t.rounds = u32::from_le_bytes(raw[60..64].try_into().unwrap());
        crypto::validate_kdf_params(t.rounds, t.method)?;
        Ok(t)
    }

    /// Encode back to the raw 64-byte mkey form.
    pub fn to_raw_mkey(&self) -> [u8; 64] {
        let mut out = [0u8; 64];
        out[..48].copy_from_slice(&self.crypted_key);
        out[48..56].copy_from_slice(&self.salt);
        out[56..60].copy_from_slice(&self.method.to_le_bytes());
        out[60..64].copy_from_slice(&self.rounds.to_le_bytes());
        out
    }

    /// Parse the serialized CMasterKey record value stored in wallet.dat
    /// (pascal-prefixed vectors + two LE u32s, trailing bytes ignored).
    pub fn from_bdb_value(value: &[u8]) -> WrResult<Self> {
        let fail = |msg: &str| WrError::Wallet(format!("malformed mkey record: {msg}"));
        if value.len() < 66 {
            return Err(fail("too short"));
        }
        if value[0] as usize != CRYPTED_KEY_SIZE {
            return Err(fail(&format!("unexpected crypted key length {}", value[0])));
        }
        if value[49] as usize != SALT_SIZE {
            return Err(fail(&format!("unexpected salt length {}", value[49])));
        }
        let mut t = Self {
            salt: [0u8; SALT_SIZE],
            rounds: 0,
            method: 0,
            crypted_key: [0u8; CRYPTED_KEY_SIZE],
        };
        t.crypted_key.copy_from_slice(&value[1..49]);
        t.salt.copy_from_slice(&value[50..58]);
        t.method = u32::from_le_bytes(value[58..62].try_into().unwrap());
        t.rounds = u32::from_le_bytes(value[62..66].try_into().unwrap());
        crypto::validate_kdf_params(t.rounds, t.method)?;
        Ok(t)
    }

    /// Serialize to the CMasterKey record value (66 bytes).
    pub fn to_bdb_value(&self) -> [u8; 66] {
        let mut out = [0u8; 66];
        out[0] = CRYPTED_KEY_SIZE as u8;
        out[1..49].copy_from_slice(&self.crypted_key);
        out[49] = SALT_SIZE as u8;
        out[50..58].copy_from_slice(&self.salt);
        out[58..62].copy_from_slice(&self.method.to_le_bytes());
        out[62..66].copy_from_slice(&self.rounds.to_le_bytes());
        out
    }

    /// Load a Bitcoin Core wallet.dat and extract master key #1.
    pub fn from_wallet_dat(path: &Path) -> WrResult<Self> {
        let mut file = std::fs::File::open(path)
            .map_err(|e| WrError::Wallet(format!("cannot open {}: {e}", path.display())))?;
        let file_len = file.metadata()?.len();

        // Header page: magic + version at offset 12, page size at offset 20.
        let mut head = [0u8; 24];
        file.read_exact(&mut head)
            .map_err(|_| WrError::Wallet("file too short to be a wallet.dat".into()))?;
        if head[12..20] != BDB_MAGIC_AND_VERSION {
            return Err(WrError::Wallet(
                "not a Bitcoin Core wallet: expected Berkeley DB btree v9 magic \
                 (is this a standard, unencrypted-format Bitcoin Core wallet.dat?)"
                    .into(),
            ));
        }
        let page_size = u32::from_le_bytes(head[20..24].try_into().unwrap()) as u64;
        if !(512..=65_536).contains(&page_size) || !page_size.is_power_of_two() {
            return Err(WrError::Wallet(format!(
                "invalid BDB page size {page_size}"
            )));
        }

        let mut page = vec![0u8; page_size as usize];
        let mut page_base = page_size;
        while page_base < file_len {
            file.seek(SeekFrom::Start(page_base))?;
            if file.read_exact(&mut page).is_err() {
                break; // truncated trailing page: nothing more to scan
            }
            if let Some(value) = scan_btree_leaf_page(&page, page_base) {
                return Self::from_bdb_value(&value);
            }
            page_base += page_size;
        }
        Err(WrError::Wallet(
            "encrypted master key #1 (mkey) not found in wallet.dat — \
             is this wallet encrypted? is it a standard Bitcoin Core (BDB) wallet?"
                .into(),
        ))
    }

    /// Verify a candidate password.
    pub fn verify(&self, password: &[u8]) -> bool {
        crypto::verify_password(password, &self.salt, self.rounds, &self.crypted_key)
    }

    /// Stable fingerprint of the wallet target (hex).
    pub fn fingerprint_hex(&self) -> String {
        let mut h = Sha512_256::new();
        h.update(self.salt);
        h.update(self.crypted_key);
        h.update(self.method.to_le_bytes());
        h.update(self.rounds.to_le_bytes());
        hex::encode(h.finalize())
    }

    /// JSON description (used by `wallet-recovery info` and the JNI bridge).
    pub fn info_json(&self) -> String {
        serde_json::json!({
            "ok": true,
            "salt": hex::encode(self.salt),
            "rounds": self.rounds,
            "method": self.method,
            "cryptedKey": hex::encode(self.crypted_key),
            "fingerprint": self.fingerprint_hex(),
        })
        .to_string()
    }
}

/// Scan one page (btcrecover's physical walk). Returns the mkey record value
/// if the page contains it.
fn scan_btree_leaf_page(page: &[u8], page_base: u64) -> Option<Vec<u8>> {
    // Page header @20: entries u16, hf_offset u16, level u8, type u8
    let entries = u16::from_le_bytes([page[20], page[21]]) as usize;
    let hf_offset = u16::from_le_bytes([page[22], page[23]]) as usize;
    let level = page[24];
    let page_type = page[25];
    if page_type != PAGE_TYPE_LBTREE || level != 1 {
        return None; // not a btree leaf page
    }

    let align4 = |v: usize| (v + 3) & !3;
    let page_end = page.len();
    let mut pos = align4(page_base as usize + hf_offset) - page_base as usize;
    let mut value: Option<(usize, usize)> = None; // (pos, len) of the last even item

    for i in 0..entries {
        if pos + 3 > page_end {
            break; // corrupt page: give up on it, try the next one
        }
        let item_len = u16::from_le_bytes([page[pos], page[pos + 1]]) as usize;
        let item_type = page[pos + 2];
        if item_type & B_KEYDATA_MASK == B_KEYDATA {
            let data_pos = pos + 3;
            if data_pos + item_len > page_end {
                break;
            }
            if item_type == B_KEYDATA {
                if i % 2 == 0 {
                    // physical order in a P_LBTREE leaf is [value][key] pairs
                    value = Some((data_pos, item_len));
                } else if item_len == 9 && &page[data_pos..data_pos + 9] == MKEY_KEY {
                    let (vpos, vlen) = value?;
                    return Some(page[vpos..vpos + vlen].to_vec());
                }
            }
            pos = align4(pos + 3 + item_len);
        } else {
            pos += 12; // B_DUPLICATE / B_OVERFLOW fixed-size item headers
        }
        if pos > page_end {
            break;
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Fixture writer
// ---------------------------------------------------------------------------

const FIXTURE_PAGE_SIZE: usize = 4096;

/// Write a minimal but structurally valid Bitcoin Core-shaped wallet.dat:
///
/// - page 0: master BDB btree metadata page (magic/version/page size)
/// - page 1: master-database leaf page mapping subdatabase "main" -> page 2
/// - page 2: "main" btree metadata page
/// - page 3: "main" btree leaf page holding `extra_records` plus the mkey
///   record for `target`
///
/// The file parses with btcrecover's pure-Python scanner and with
/// [`WalletTarget::from_wallet_dat`].
pub fn write_bdb_fixture(
    path: &Path,
    target: &WalletTarget,
    extra_records: &[(&[u8], &[u8])],
) -> WrResult<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    // --- page 3: "main" leaf records (mkey + extras) ------------------------
    let mut records: Vec<(Vec<u8>, Vec<u8>)> = extra_records
        .iter()
        .map(|(k, v)| (k.to_vec(), v.to_vec()))
        .collect();
    records.push((MKEY_KEY.to_vec(), target.to_bdb_value().to_vec()));

    let mut page3 = vec![0u8; FIXTURE_PAGE_SIZE];
    write_leaf_page(&mut page3, 3, &records);

    // --- page 1: master database leaf ("main" -> pgno 2) ---------------------
    let mut page1 = vec![0u8; FIXTURE_PAGE_SIZE];
    write_leaf_page(
        &mut page1,
        1,
        &[(b"main".to_vec(), 2u32.to_le_bytes().to_vec())],
    );

    // --- metadata pages -------------------------------------------------------
    let mut page0 = vec![0u8; FIXTURE_PAGE_SIZE];
    write_btree_meta(&mut page0, 0);
    let mut page2 = vec![0u8; FIXTURE_PAGE_SIZE];
    write_btree_meta(&mut page2, 2);

    let out = [page0, page1, page2, page3].concat();
    std::fs::write(path, &out)?;
    Ok(())
}

/// Fill a btree metadata page (magic, version, page size, root pointer).
fn write_btree_meta(page: &mut [u8], pgno: u32) {
    page[8..12].copy_from_slice(&pgno.to_le_bytes());
    page[12..16].copy_from_slice(&0x0005_3162u32.to_le_bytes()); // BTREE magic
    page[16..20].copy_from_slice(&9u32.to_le_bytes()); // version 9
    page[20..24].copy_from_slice(&(FIXTURE_PAGE_SIZE as u32).to_le_bytes());
    page[28..32].copy_from_slice(&0u32.to_le_bytes()); // free list
    page[32..36].copy_from_slice(&3u32.to_le_bytes()); // last page
    page[52..56].copy_from_slice(&3u32.to_le_bytes()); // root page
}

/// Lay out `(key, value)` record pairs on a P_LBTREE leaf page the same way
/// Berkeley DB does: items packed 4-byte aligned, physical order [value][key]
/// per record, with the item-offset (inp) array in logical key/data order at
/// byte 26. Returns the high-free offset (start of the first item).
fn write_leaf_page(page: &mut [u8], pgno: u32, records: &[(Vec<u8>, Vec<u8>)]) -> usize {
    let page_size = page.len();
    let align4 = |v: usize| (v + 3) & !3;

    // Total footprint: one contiguous [value][key] pair per record.
    let total: usize = records
        .iter()
        .map(|(k, v)| align4(3 + v.len()) + align4(3 + k.len()))
        .sum();
    let hf_offset = page_size - total;
    debug_assert!(hf_offset >= 26 + records.len() * 4);

    // Page header.
    page[8..12].copy_from_slice(&pgno.to_le_bytes());
    page[12..16].copy_from_slice(&0u32.to_le_bytes()); // prev pgno
    page[16..20].copy_from_slice(&0u32.to_le_bytes()); // next pgno
    page[20..22].copy_from_slice(&((records.len() * 2) as u16).to_le_bytes()); // entries
    page[22..24].copy_from_slice(&(hf_offset as u16).to_le_bytes()); // hf_offset
    page[24] = 1; // level: leaf
    page[25] = PAGE_TYPE_LBTREE;

    // Item positions, ascending; each key sits at a HIGHER address than its
    // value (mirroring real BDB top-down allocation order).
    let mut pos = hf_offset;
    let mut layout = Vec::with_capacity(records.len());
    for (k, v) in records {
        let v_off = pos;
        pos += align4(3 + v.len());
        let k_off = pos;
        pos += align4(3 + k.len());
        layout.push((k_off, v_off));
    }
    debug_assert_eq!(pos, page_size);

    // Item-offset array in logical (key, data) order.
    for (i, (k_off, v_off)) in layout.iter().enumerate() {
        let at = 26 + i * 4;
        page[at..at + 2].copy_from_slice(&(*k_off as u16).to_le_bytes());
        page[at + 2..at + 4].copy_from_slice(&(*v_off as u16).to_le_bytes());
    }

    // Items in physical ascending order: [value][key] per record.
    for ((k, v), (k_off, v_off)) in records.iter().zip(layout.iter()) {
        let vp = *v_off;
        page[vp..vp + 2].copy_from_slice(&(v.len() as u16).to_le_bytes());
        page[vp + 2] = B_KEYDATA;
        page[vp + 3..vp + 3 + v.len()].copy_from_slice(v);
        let kp = *k_off;
        page[kp..kp + 2].copy_from_slice(&(k.len() as u16).to_le_bytes());
        page[kp + 2] = B_KEYDATA;
        page[kp + 3..kp + 3 + k.len()].copy_from_slice(k);
    }
    hf_offset
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn sample_target() -> WalletTarget {
        WalletTarget {
            salt: [1, 2, 3, 4, 5, 6, 7, 8],
            rounds: 250,
            method: 0,
            crypted_key: crypto::encrypt_master_key(
                b"pw",
                &[1, 2, 3, 4, 5, 6, 7, 8],
                250,
                &[0xab; 32],
            ),
        }
    }

    #[test]
    fn raw_mkey_roundtrip() {
        let t = sample_target();
        let raw = t.to_raw_mkey();
        assert_eq!(raw.len(), 64);
        let back = WalletTarget::from_raw_mkey(&raw).unwrap();
        assert_eq!(back, t);
        assert!(WalletTarget::from_raw_mkey(&raw[..63]).is_err());
    }

    #[test]
    fn bdb_value_roundtrip() {
        let t = sample_target();
        let v = t.to_bdb_value();
        assert_eq!(v.len(), 66);
        assert_eq!(v[0], 48);
        assert_eq!(v[49], 8);
        let back = WalletTarget::from_bdb_value(&v).unwrap();
        assert_eq!(back, t);
    }

    #[test]
    fn fixture_writer_then_parse() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wallet.dat");
        let target = sample_target();
        write_bdb_fixture(
            &path,
            &target,
            &[(
                b"\x04name".to_vec().as_slice(),
                b"fixture-wallet".to_vec().as_slice(),
            )],
        )
        .unwrap();

        let data = std::fs::read(&path).unwrap();
        assert_eq!(data.len(), 4 * 4096);
        assert_eq!(&data[12..20], &BDB_MAGIC_AND_VERSION);

        let parsed = WalletTarget::from_wallet_dat(&path).unwrap();
        assert_eq!(parsed, target);
    }

    #[test]
    fn fixture_without_extra_records_parses() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wallet.dat");
        let target = sample_target();
        write_bdb_fixture(&path, &target, &[]).unwrap();
        let parsed = WalletTarget::from_wallet_dat(&path).unwrap();
        assert_eq!(parsed, target);
    }

    #[test]
    fn rejects_non_bdb_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("junk.dat");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&[0u8; 4096]).unwrap();
        let err = WalletTarget::from_wallet_dat(&path).unwrap_err();
        assert!(err.to_string().contains("not a Bitcoin Core wallet"));
    }

    #[test]
    fn rejects_bdb_without_mkey() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nomkey.dat");
        // valid magic pages but no mkey record
        write_bdb_fixture(&path, &sample_target(), &[]).unwrap();
        let data = std::fs::read(&path).unwrap();
        // corrupt the mkey key on page 3 so the record is not found: easiest is
        // to truncate page 3's entries count to 2 (only the extra record)
        let mut page3 = data[3 * 4096..].to_vec();
        let entries = u16::from_le_bytes([page3[20], page3[21]]);
        assert_eq!(entries, 2); // one record = 2 items (only mkey in this fixture)
        page3[20..22].copy_from_slice(&0u16.to_le_bytes()); // zero entries
        let mut new = data[..3 * 4096].to_vec();
        new.extend_from_slice(&page3);
        let path2 = dir.path().join("nomkey2.dat");
        std::fs::write(&path2, &new).unwrap();
        let err = WalletTarget::from_wallet_dat(&path2).unwrap_err();
        assert!(err.to_string().contains("not found"));
    }

    #[test]
    fn verify_uses_crypto() {
        let t = sample_target();
        assert!(t.verify(b"pw"));
        assert!(!t.verify(b"other"));
    }

    #[test]
    fn info_json_shape() {
        let j: serde_json::Value = serde_json::from_str(&sample_target().info_json()).unwrap();
        assert_eq!(j["ok"], true);
        assert_eq!(j["rounds"], 250);
        assert_eq!(j["method"], 0);
        assert_eq!(j["salt"].as_str().unwrap().len(), 16);
        assert_eq!(j["cryptedKey"].as_str().unwrap().len(), 96);
    }
}
