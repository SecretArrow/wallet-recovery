//! # wr-core
//!
//! Shared engine for the Wallet Recovery project. Used by both frontends:
//! - `desktop/cli` (cross-platform terminal tool, crate `wr-cli`)
//! - `android/rust` (JNI bridge for the Android app, crate `wr-jni`)
//!
//! The crate is pure Rust with no system dependencies so it cross-compiles to
//! every target (Linux, Windows, macOS, Android).
//!
//! ## Modules
//! - [`charset`]: character-set presets (`full` = printable ASCII 0x20..=0x7E, includes space)
//! - [`generator`]: search-space index <-> password mapping (u128 indexing, resume-friendly)
//! - [`crypto`]: Bitcoin Core key derivation (SHA-512 chain) + AES-256-CBC master-key check
//! - [`wallet`]: Berkeley DB (btree v9) `wallet.dat` parser extracting the `mkey` record
//! - [`engine`]: multi-threaded brute-force engine with start/pause/resume/stop state machine
//! - [`state`]: atomic JSON checkpoint files
//! - [`stats`]: rate / ETA / human formatting helpers

pub mod charset;
pub mod crypto;
pub mod engine;
pub mod error;
pub mod generator;
pub mod state;
pub mod stats;
pub mod wallet;

pub use charset::Charset;
pub use engine::{Engine, EngineConfig, EngineState, EngineStatus};
pub use error::{WrError, WrResult};
pub use generator::SearchSpace;
pub use wallet::WalletTarget;
