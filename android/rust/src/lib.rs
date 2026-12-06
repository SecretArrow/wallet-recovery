//! JNI bridge between the Android app (Kotlin object
//! `io.github.secretarrow.walletrecovery.RecoveryJni`) and the wr-core engine.
//!
//! Design notes:
//! - All JNI entry points are non-blocking, return JSON strings, and never
//!   panic across the FFI boundary (`catch_unwind` everywhere).
//! - No JVM callbacks: the Kotlin side polls `engineStatus()`; worker threads
//!   are pure Rust and never need to attach to the JVM.
//! - Strings returned to Java go through `NewStringUTF` (modified UTF-8), so
//!   every non-ASCII character is escaped as `\uXXXX` in the JSON payload —
//!   JSON remains valid and `org.json` decodes it back to the real string.

use jni::objects::{JClass, JString};
use jni::sys::jstring;
use jni::JNIEnv;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use wr_core::charset::Charset;
use wr_core::engine::{Engine, EngineConfig};
use wr_core::generator::SearchSpace;
use wr_core::wallet::WalletTarget;

static ENGINE: OnceLock<Mutex<Option<Engine>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Engine>> {
    ENGINE.get_or_init(|| Mutex::new(None))
}

fn ok_json() -> String {
    r#"{"ok":true}"#.to_string()
}

fn err_json(e: &str) -> String {
    serde_json::json!({ "ok": false, "error": e }).to_string()
}

/// Escape non-ASCII characters as `\uXXXX` (with surrogate pairs) so the
/// payload is safe for `NewStringUTF`.
fn escape_non_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let cp = c as u32;
        if cp < 0x80 {
            out.push(c);
        } else if cp <= 0xFFFF {
            out.push_str(&format!("\\u{cp:04x}"));
        } else {
            let c2 = cp - 0x1_0000;
            let hi = 0xD800 + (c2 >> 10);
            let lo = 0xDC00 + (c2 & 0x3FF);
            out.push_str(&format!("\\u{hi:04x}\\u{lo:04x}"));
        }
    }
    out
}

fn to_jstring(env: &mut JNIEnv, s: &str) -> jstring {
    match env.new_string(s) {
        Ok(j) => j.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Run a closure, catching panics; always return a JSON string.
fn catch_json<F>(env: &mut JNIEnv, f: F) -> jstring
where
    F: FnOnce() -> Result<String, String>,
{
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err("native engine panicked".to_string()));
    let s = out.unwrap_or_else(|e| err_json(&e));
    to_jstring(env, &s)
}

fn get_arg(env: &mut JNIEnv, arg: JString) -> Result<String, String> {
    let java_str = env
        .get_string(&arg)
        .map_err(|e| format!("bad java string: {e}"))?;
    java_str
        .to_str()
        .map(|s| s.to_owned())
        .map_err(|e| format!("invalid utf-8 in java string: {e}"))
}

// ---------------------------------------------------------------------------
// config parsing (pure logic, unit-testable without a JVM)
// ---------------------------------------------------------------------------

fn build_config(json: &str) -> Result<EngineConfig, String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("bad config json: {e}"))?;

    let target = if let Some(hexs) = v.get("mkeyHex").and_then(|x| x.as_str()) {
        if hexs.trim().is_empty() {
            return Err("mkeyHex is empty".into());
        }
        let raw = hex::decode(hexs.trim()).map_err(|e| format!("bad mkeyHex: {e}"))?;
        WalletTarget::from_raw_mkey(&raw).map_err(|e| e.to_string())?
    } else if let Some(p) = v.get("walletPath").and_then(|x| x.as_str()) {
        if p.trim().is_empty() {
            return Err("walletPath is empty".into());
        }
        WalletTarget::from_wallet_dat(std::path::Path::new(p)).map_err(|e| e.to_string())?
    } else {
        return Err("config needs either walletPath or mkeyHex".into());
    };

    let preset = v
        .get("charsetPreset")
        .and_then(|x| x.as_str())
        .unwrap_or("full");
    let charset = if preset.eq_ignore_ascii_case("custom") {
        let chars = v
            .get("customCharset")
            .and_then(|x| x.as_str())
            .ok_or("customCharset is required when charsetPreset is 'custom'")?;
        Charset::custom(chars).map_err(|e| e.to_string())?
    } else {
        Charset::preset(preset).map_err(|e| e.to_string())?
    };

    let min_len = v
        .get("minLen")
        .and_then(|x| x.as_u64())
        .unwrap_or(1)
        .clamp(1, 64) as u8;
    let max_len = v
        .get("maxLen")
        .and_then(|x| x.as_u64())
        .unwrap_or(12)
        .clamp(min_len as u64, 64) as u8;
    let space = SearchSpace::new(charset, min_len, max_len).map_err(|e| e.to_string())?;

    let workers = v
        .get("workers")
        .and_then(|x| x.as_u64())
        .unwrap_or(0)
        .min(1024) as usize;
    let batch = v
        .get("batchSize")
        .and_then(|x| x.as_u64())
        .unwrap_or(0)
        .min(1_048_576) as u32;
    let state_file = v
        .get("stateFile")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);

    Ok(EngineConfig {
        workers,
        batch_size: batch,
        checkpoint_interval: Duration::from_secs(5),
        state_file,
        ..EngineConfig::new(target, space)
    })
}

fn status_json(engine: &Engine) -> String {
    let st = engine.status();
    let cfg = engine.config();
    let target = &cfg.target;
    let space = &cfg.space;
    serde_json::json!({
        "state": st.state.name(),
        "tried": st.tried,
        "ratePerSec": st.rate_per_sec,
        "elapsedMs": st.elapsed_ms,
        "nextIndex": st.next_index.to_string(),
        "progress": st.progress,
        "etaMs": st.eta_ms,
        "foundPassword": st.found_password.as_deref().map(escape_non_ascii),
        "lastError": st.last_error.as_deref().map(escape_non_ascii),
        "charsetSize": space.charset().len(),
        "minLen": space.min_len(),
        "maxLen": space.max_len(),
        "workers": engine.workers(),
        "rounds": target.rounds,
        "salt": hex::encode(target.salt),
        "fingerprint": target.fingerprint_hex(),
        "stateFile": cfg.state_file.as_ref().map(|p| escape_non_ascii(&p.display().to_string())),
    })
    .to_string()
}

fn status_json_no_engine() -> String {
    serde_json::json!({
        "state": "idle",
        "tried": 0,
        "ratePerSec": 0.0,
        "elapsedMs": 0,
        "nextIndex": "0",
        "progress": 0.0,
        "etaMs": null,
        "foundPassword": null,
        "lastError": "engine not created",
        "charsetSize": 0,
        "minLen": 0,
        "maxLen": 0,
        "workers": 0,
        "rounds": 0,
        "salt": "",
        "fingerprint": "",
        "stateFile": null,
    })
    .to_string()
}

// ---------------------------------------------------------------------------
// JNI exports
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "system" fn Java_io_github_secretarrow_walletrecovery_RecoveryJni_jniVersion(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    catch_json(&mut env, || {
        Ok(format!(
            r#"{{"ok":true,"version":"{}"}}"#,
            env!("CARGO_PKG_VERSION")
        ))
    })
}

#[no_mangle]
pub extern "system" fn Java_io_github_secretarrow_walletrecovery_RecoveryJni_parseWallet(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) -> jstring {
    let path = match get_arg(&mut env, path) {
        Ok(p) => p,
        Err(e) => return to_jstring(&mut env, &err_json(&e)),
    };
    catch_json(&mut env, || {
        let target = WalletTarget::from_wallet_dat(std::path::Path::new(&path))
            .map_err(|e| e.to_string())?;
        Ok(target.info_json())
    })
}

#[no_mangle]
pub extern "system" fn Java_io_github_secretarrow_walletrecovery_RecoveryJni_engineCreate(
    mut env: JNIEnv,
    _class: JClass,
    config_json: JString,
) -> jstring {
    let raw = match get_arg(&mut env, config_json) {
        Ok(s) => s,
        Err(e) => return to_jstring(&mut env, &err_json(&e)),
    };
    catch_json(&mut env, || {
        let cfg = build_config(&raw)?;
        let engine = Engine::new(cfg).map_err(|e| e.to_string())?;
        let mut guard = slot()
            .lock()
            .map_err(|_| "engine lock poisoned".to_string())?;
        // replace any previous engine cleanly (joins its threads)
        if let Some(old) = guard.take() {
            let _ = old.stop();
        }
        *guard = Some(engine);
        Ok(ok_json())
    })
}

#[no_mangle]
pub extern "system" fn Java_io_github_secretarrow_walletrecovery_RecoveryJni_engineStart(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    catch_json(&mut env, || {
        let guard = slot()
            .lock()
            .map_err(|_| "engine lock poisoned".to_string())?;
        let engine = guard.as_ref().ok_or("engine not created")?;
        engine.start().map_err(|e| e.to_string())?;
        Ok(ok_json())
    })
}

#[no_mangle]
pub extern "system" fn Java_io_github_secretarrow_walletrecovery_RecoveryJni_enginePause(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    catch_json(&mut env, || {
        let guard = slot()
            .lock()
            .map_err(|_| "engine lock poisoned".to_string())?;
        let engine = guard.as_ref().ok_or("engine not created")?;
        engine.pause().map_err(|e| e.to_string())?;
        Ok(ok_json())
    })
}

#[no_mangle]
pub extern "system" fn Java_io_github_secretarrow_walletrecovery_RecoveryJni_engineResume(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    catch_json(&mut env, || {
        let guard = slot()
            .lock()
            .map_err(|_| "engine lock poisoned".to_string())?;
        let engine = guard.as_ref().ok_or("engine not created")?;
        engine.resume().map_err(|e| e.to_string())?;
        Ok(ok_json())
    })
}

#[no_mangle]
pub extern "system" fn Java_io_github_secretarrow_walletrecovery_RecoveryJni_engineStop(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    catch_json(&mut env, || {
        let guard = slot()
            .lock()
            .map_err(|_| "engine lock poisoned".to_string())?;
        let engine = guard.as_ref().ok_or("engine not created")?;
        engine.stop().map_err(|e| e.to_string())?;
        Ok(ok_json())
    })
}

#[no_mangle]
pub extern "system" fn Java_io_github_secretarrow_walletrecovery_RecoveryJni_engineStatus(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    catch_json(&mut env, || {
        let guard = slot()
            .lock()
            .map_err(|_| "engine lock poisoned".to_string())?;
        match guard.as_ref() {
            Some(engine) => Ok(status_json(engine)),
            None => Ok(status_json_no_engine()),
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_io_github_secretarrow_walletrecovery_RecoveryJni_engineDestroy(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    catch_json(&mut env, || {
        let mut guard = slot()
            .lock()
            .map_err(|_| "engine lock poisoned".to_string())?;
        if let Some(old) = guard.take() {
            let _ = old.stop();
        }
        Ok(ok_json())
    })
}

// ---------------------------------------------------------------------------
// host-side unit tests (no JVM involved)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_target() -> WalletTarget {
        let salt = [9u8; 8];
        let master = [3u8; 32];
        let crypted = wr_core::crypto::encrypt_master_key(b"pw", &salt, 5, &master);
        WalletTarget {
            salt,
            rounds: 5,
            method: 0,
            crypted_key: crypted,
        }
    }

    #[test]
    fn build_config_from_mkey() {
        let t = fixture_target();
        let cfg_json = serde_json::json!({
            "walletPath": null,
            "mkeyHex": hex::encode(t.to_raw_mkey()),
            "charsetPreset": "custom",
            "customCharset": "wp",
            "minLen": 1,
            "maxLen": 3,
            "workers": 2,
            "batchSize": 8,
            "stateFile": "/data/local/tmp/state.json",
        })
        .to_string();
        let cfg = build_config(&cfg_json).unwrap();
        assert_eq!(cfg.workers, 2);
        assert_eq!(cfg.batch_size, 8);
        assert_eq!(cfg.space.min_len(), 1);
        assert_eq!(cfg.space.max_len(), 3);
        assert_eq!(cfg.space.charset().chars, "wp");
        assert_eq!(
            cfg.state_file.unwrap(),
            PathBuf::from("/data/local/tmp/state.json")
        );
        assert_eq!(cfg.target, t);
    }

    #[test]
    fn build_config_errors() {
        assert!(build_config("{}").is_err());
        assert!(build_config(r#"{"walletPath":"/nope"}"#).is_err()); // unopenable file
        assert!(build_config(r#"{"mkeyHex":"zz"}"#).is_err()); // bad hex
        assert!(
            build_config(r#"{"mkeyHex":"","charsetPreset":"full","minLen":1,"maxLen":2}"#).is_err()
        );
        assert!(build_config(r#"{"walletPath":null,"charsetPreset":"bogus"}"#).is_err());
    }

    #[test]
    fn build_config_defaults() {
        let t = fixture_target();
        let cfg_json = serde_json::json!({
            "mkeyHex": hex::encode(t.to_raw_mkey()),
            "charsetPreset": "full",
            "minLen": 1,
            "maxLen": 12,
        })
        .to_string();
        let cfg = build_config(&cfg_json).unwrap();
        assert_eq!(cfg.workers, 0); // auto
        assert_eq!(cfg.space.charset().len(), 95);
        assert!(cfg.state_file.is_none());
    }

    #[test]
    fn status_json_shape() {
        let t = fixture_target();
        let space = SearchSpace::new(Charset::custom("wp").unwrap(), 1, 2).unwrap();
        let engine = Engine::new(EngineConfig::new(t, space)).unwrap();
        let j: serde_json::Value = serde_json::from_str(&status_json(&engine)).unwrap();
        assert_eq!(j["state"], "idle");
        assert_eq!(j["nextIndex"], "0");
        assert_eq!(j["charsetSize"], 2);
        assert_eq!(j["rounds"], 5);
        assert_eq!(j["salt"], hex::encode([9u8; 8]));
        assert!(j["etaMs"].is_null());
        assert!(j["foundPassword"].is_null());
    }

    #[test]
    fn status_json_no_engine_shape() {
        let j: serde_json::Value = serde_json::from_str(&status_json_no_engine()).unwrap();
        assert_eq!(j["state"], "idle");
        assert_eq!(j["lastError"], "engine not created");
    }

    #[test]
    fn escaping() {
        assert_eq!(escape_non_ascii("abc"), "abc");
        assert_eq!(escape_non_ascii("aé"), "a\\u00e9");
        assert_eq!(escape_non_ascii("€"), "\\u20ac");
        assert_eq!(escape_non_ascii("\u{1F600}"), "\\ud83d\\ude00");
        // round-trips through JSON decoding
        let json = format!(r#""{}""#, escape_non_ascii("päss€\u{1F600}"));
        let back: String = serde_json::from_str(&json).unwrap();
        assert_eq!(back, "päss€\u{1F600}");
    }
}
