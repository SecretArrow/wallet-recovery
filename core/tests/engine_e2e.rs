//! End-to-end engine tests: fixture wallets are encrypted with a known
//! password (using the crate's own encryptor, which mirrors Bitcoin Core),
//! then brute-forced with a small charset.

use std::time::Duration;
use wr_core::charset::Charset;
use wr_core::crypto::encrypt_master_key;
use wr_core::engine::{Engine, EngineConfig, EngineState};
use wr_core::generator::SearchSpace;
use wr_core::wallet::{write_bdb_fixture, WalletTarget};

fn target_for_password(password: &str, rounds: u32) -> WalletTarget {
    let salt = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
    let master_key: [u8; 32] = core::array::from_fn(|i| (i * 7 + 3) as u8);
    let crypted_key = encrypt_master_key(password.as_bytes(), &salt, rounds, &master_key);
    WalletTarget {
        salt,
        rounds,
        method: 0,
        crypted_key,
    }
}

fn space(chars: &str, min: u8, max: u8) -> SearchSpace {
    SearchSpace::new(Charset::custom(chars).unwrap(), min, max).unwrap()
}

/// A space so large it never finishes during a test (full printable ASCII 1..12).
fn huge_space() -> SearchSpace {
    SearchSpace::new(Charset::preset("full").unwrap(), 1, 12).unwrap()
}

#[test]
fn finds_password_and_persists_state() {
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("state.json");

    // wallet file path is irrelevant here; use mkey directly
    let target = target_for_password("ab1", 3);
    let sp = space("ab1", 1, 3);
    let cfg = EngineConfig {
        state_file: Some(state_file.clone()),
        workers: 2,
        batch_size: 4,
        ..EngineConfig::new(target, sp)
    };
    let engine = Engine::new(cfg).unwrap();
    engine.start().unwrap();
    let done = engine.wait_timeout(Duration::from_secs(30));
    assert!(done, "engine did not finish in time");

    let st = engine.status();
    assert_eq!(st.state, EngineState::Found);
    assert_eq!(st.found_password.as_deref(), Some("ab1"));
    assert!(st.progress > 0.0);

    // state file persisted with the password
    let text = std::fs::read_to_string(&state_file).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["state"], "found");
    assert_eq!(json["foundPassword"], "ab1");
    assert!(json["nextIndex"].as_str().is_some());

    // restarting reports "already found"
    assert!(engine.start().is_err());
}

#[test]
fn exhaustive_search_without_match_ends_exhausted() {
    // password uses a character outside the charset -> never found
    let target = target_for_password("zz", 2);
    let sp = space("ab", 1, 3); // 14 candidates
    let cfg = EngineConfig {
        workers: 2,
        batch_size: 3,
        ..EngineConfig::new(target, sp.clone())
    };
    let engine = Engine::new(cfg).unwrap();
    engine.start().unwrap();
    assert!(engine.wait_timeout(Duration::from_secs(30)));
    let st = engine.status();
    assert_eq!(st.state, EngineState::Exhausted);
    assert_eq!(st.tried, sp.total() as u64);
    assert!((st.progress - 1.0).abs() < 1e-12);
    assert_eq!(st.found_password, None);
}

#[test]
fn pause_resume_stop_lifecycle() {
    let target = target_for_password("impossible-password-not-in-charset", 1);
    let sp = huge_space(); // must still be running when we pause
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("s.json");
    let cfg = EngineConfig {
        state_file: Some(state_file.clone()),
        workers: 2,
        batch_size: 32,
        ..EngineConfig::new(target.clone(), sp.clone())
    };
    let engine = Engine::new(cfg).unwrap();
    engine.start().unwrap();

    // let it run a little
    std::thread::sleep(Duration::from_millis(150));
    engine.pause().unwrap();
    assert_eq!(engine.status().state, EngineState::Paused);
    let idx1 = engine.status().next_index;
    assert!(idx1 > 0, "some progress expected, got {idx1}");

    engine.resume().unwrap();
    assert_eq!(engine.status().state, EngineState::Running);
    std::thread::sleep(Duration::from_millis(150));

    engine.stop().unwrap();
    assert_eq!(engine.status().state, EngineState::Stopped);
    let idx2 = engine.status().next_index;
    assert!(idx2 >= idx1);

    // state file written
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file).unwrap()).unwrap();
    assert_eq!(json["state"], "stopped");
}

#[test]
fn resume_from_state_file_continues() {
    let target = target_for_password("impossible-password-not-in-charset", 1);
    let sp = huge_space(); // must still be running when we stop
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("s.json");

    // first engine: run, stop
    let cfg = EngineConfig {
        state_file: Some(state_file.clone()),
        workers: 2,
        batch_size: 16,
        ..EngineConfig::new(target.clone(), sp.clone())
    };
    let e1 = Engine::new(cfg).unwrap();
    e1.start().unwrap();
    std::thread::sleep(Duration::from_millis(120));
    e1.stop().unwrap();
    let idx1 = e1.status().next_index;
    assert!(idx1 > 0);
    drop(e1);

    // second engine: same config -> restores checkpoint and advances further
    let cfg2 = EngineConfig {
        state_file: Some(state_file.clone()),
        workers: 2,
        batch_size: 16,
        ..EngineConfig::new(target, sp)
    };
    let e2 = Engine::new(cfg2).unwrap();
    assert_eq!(e2.status().state, EngineState::Stopped);
    assert!(e2.status().next_index >= idx1);
    e2.start().unwrap();
    std::thread::sleep(Duration::from_millis(120));
    e2.stop().unwrap();
    let idx2 = e2.status().next_index;
    assert!(
        idx2 > idx1,
        "resume must advance the cursor ({idx1} -> {idx2})"
    );
}

#[test]
fn state_file_fingerprint_mismatch_rejected() {
    let target = target_for_password("zz", 2);
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("s.json");
    let cfg = EngineConfig {
        state_file: Some(state_file.clone()),
        workers: 1,
        ..EngineConfig::new(target.clone(), space("ab", 1, 4))
    };
    let e = Engine::new(cfg).unwrap();
    e.start().unwrap();
    e.stop().unwrap();
    drop(e);

    // different charset -> fingerprint mismatch
    let cfg2 = EngineConfig {
        state_file: Some(state_file.clone()),
        workers: 1,
        ..EngineConfig::new(target, space("abc", 1, 4))
    };
    let err = Engine::new(cfg2).unwrap_err();
    assert!(err.to_string().contains("fingerprint mismatch"), "{err}");
}

#[test]
fn wallet_dat_fixture_end_to_end() {
    // write a real BDB-shaped wallet, load it, crack it
    let dir = tempfile::tempdir().unwrap();
    let wallet = dir.path().join("wallet.dat");
    let target = target_for_password("ca7", 5);
    write_bdb_fixture(&wallet, &target, &[]).unwrap();

    let loaded = WalletTarget::from_wallet_dat(&wallet).unwrap();
    assert_eq!(loaded, target);

    let sp = space("ca7", 1, 3);
    let cfg = EngineConfig {
        workers: 2,
        batch_size: 8,
        ..EngineConfig::new(loaded, sp)
    };
    let engine = Engine::new(cfg).unwrap();
    engine.start().unwrap();
    assert!(engine.wait_timeout(Duration::from_secs(30)));
    assert_eq!(engine.status().state, EngineState::Found);
    assert_eq!(engine.found_password().as_deref(), Some("ca7"));
}

#[test]
fn status_polling_while_running_is_stable() {
    let target = target_for_password("impossible-password-not-in-charset", 1);
    let sp = huge_space(); // must still be running while polling
    let cfg = EngineConfig {
        workers: 2,
        batch_size: 16,
        ..EngineConfig::new(target, sp)
    };
    let engine = Engine::new(cfg).unwrap();
    engine.start().unwrap();
    for _ in 0..20 {
        let _ = engine.status(); // must not deadlock
        std::thread::sleep(Duration::from_millis(5));
    }
    engine.stop().unwrap();
    assert_eq!(engine.status().state, EngineState::Stopped);
}

#[test]
fn current_candidates_are_reported_while_running() {
    let target = target_for_password("impossible-password-not-in-charset", 1);
    let sp = huge_space(); // must still be running while polling
    let cfg = EngineConfig {
        workers: 2,
        batch_size: 16,
        ..EngineConfig::new(target, sp)
    };
    let engine = Engine::new(cfg).unwrap();
    engine.start().unwrap();

    // one slot per worker, at least one non-empty very quickly
    let mut sampled = engine.status();
    for _ in 0..200 {
        sampled = engine.status();
        if sampled.current_candidates.iter().any(|c| !c.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        sampled.current_candidates.len(),
        2,
        "one display slot per worker"
    );
    assert!(
        sampled.current_candidates.iter().any(|c| !c.is_empty()),
        "workers must publish the candidate being tried: {:?}",
        sampled.current_candidates
    );
    // every published candidate must be inside the configured search space
    for c in sampled.current_candidates.iter().filter(|c| !c.is_empty()) {
        assert!((1..=12).contains(&c.len()), "unexpected candidate {c:?}");
        assert!(
            c.chars().all(|ch| ch.is_ascii_graphic() || ch == ' '),
            "full-charset candidates must be printable: {c:?}"
        );
    }

    // paused engines keep showing the last candidate
    engine.pause().unwrap();
    let paused = engine.status();
    assert_eq!(paused.state, EngineState::Paused);
    assert_eq!(paused.current_candidates.len(), 2);
    engine.stop().unwrap();
}

#[test]
fn current_candidates_end_on_the_found_password() {
    let target = target_for_password("ab1", 3);
    let sp = space("ab1", 1, 3);
    let cfg = EngineConfig {
        workers: 2,
        batch_size: 4,
        ..EngineConfig::new(target, sp)
    };
    let engine = Engine::new(cfg).unwrap();
    engine.start().unwrap();
    assert!(engine.wait_timeout(Duration::from_secs(30)));
    let st = engine.status();
    assert_eq!(st.state, EngineState::Found);
    // the discovering worker publishes the winning candidate before stopping
    assert!(
        st.current_candidates.iter().any(|c| c == "ab1"),
        "expected the found password among current candidates: {:?}",
        st.current_candidates
    );
}

// ---------------------------------------------------------------------------
// crash safety: autosave while running, hard-crash resume, drop persist
// ---------------------------------------------------------------------------

/// Poll a state file until it parses, has the wanted `state` and an index
/// passing `ok`; returns the raw file bytes that satisfied the condition.
fn poll_state_file(
    path: &std::path::Path,
    want_state: &str,
    min_index: u128,
    timeout: Duration,
) -> Option<String> {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                if json["state"] == want_state {
                    let idx: u128 = json["nextIndex"].as_str()?.parse().ok()?;
                    if idx >= min_index {
                        return Some(text);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

#[test]
fn autosave_writes_running_checkpoints_while_running() {
    let target = target_for_password("impossible-password-not-in-charset", 1);
    let sp = huge_space(); // must still be running for the whole test
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("s.json");
    let cfg = EngineConfig {
        state_file: Some(state_file.clone()),
        workers: 2,
        batch_size: 32,
        checkpoint_interval: Duration::from_millis(50),
        ..EngineConfig::new(target, sp)
    };
    let engine = Engine::new(cfg).unwrap();
    engine.start().unwrap();

    // within a few intervals the autosave thread must have written a
    // `running` checkpoint that carries progress
    let snapshot = poll_state_file(&state_file, "running", 1, Duration::from_secs(10))
        .expect("autosave never wrote a running checkpoint with progress");
    let json: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
    let idx: u128 = json["nextIndex"].as_str().unwrap().parse().unwrap();
    assert!(idx > 0);

    // a normal stop overwrites it with the final `stopped` checkpoint
    engine.stop().unwrap();
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file).unwrap()).unwrap();
    assert_eq!(json["state"], "stopped");
    let final_idx: u128 = json["nextIndex"].as_str().unwrap().parse().unwrap();
    assert!(final_idx >= idx);
}

#[test]
fn zero_checkpoint_interval_disables_autosave() {
    let target = target_for_password("impossible-password-not-in-charset", 1);
    let sp = huge_space();
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("s.json");
    let cfg = EngineConfig {
        state_file: Some(state_file.clone()),
        workers: 1,
        batch_size: 32,
        checkpoint_interval: Duration::ZERO,
        ..EngineConfig::new(target, sp)
    };
    let engine = Engine::new(cfg).unwrap();
    engine.start().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !state_file.exists(),
        "interval zero must disable the autosave thread"
    );
    // explicit control paths still persist
    engine.stop().unwrap();
    assert!(state_file.exists(), "stop() must still checkpoint");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file).unwrap()).unwrap();
    assert_eq!(json["state"], "stopped");
}

#[test]
fn drop_persists_a_final_paused_checkpoint() {
    // A host that drops a running engine without stop() (JNI destroy, a
    // panicking caller) must not lose the tail: Drop persists `paused`.
    let target = target_for_password("impossible-password-not-in-charset", 1);
    let sp = huge_space();
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("s.json");
    let cfg = EngineConfig {
        state_file: Some(state_file.clone()),
        workers: 2,
        batch_size: 32,
        checkpoint_interval: Duration::from_millis(50),
        ..EngineConfig::new(target.clone(), sp.clone())
    };
    let engine = Engine::new(cfg).unwrap();
    engine.start().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    drop(engine); // no stop()

    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file).unwrap()).unwrap();
    assert_eq!(json["state"], "paused");
    let idx: u128 = json["nextIndex"].as_str().unwrap().parse().unwrap();
    assert!(idx > 0, "the drop checkpoint should carry progress");

    // a new engine restores it as paused and resumes past the checkpoint
    let cfg2 = EngineConfig {
        state_file: Some(state_file.clone()),
        workers: 2,
        batch_size: 32,
        checkpoint_interval: Duration::from_millis(50),
        ..EngineConfig::new(target, sp)
    };
    let e2 = Engine::new(cfg2).unwrap();
    assert_eq!(e2.status().state, EngineState::Paused);
    assert_eq!(e2.status().next_index, idx);
    e2.start().unwrap();
    std::thread::sleep(Duration::from_millis(150));
    e2.stop().unwrap();
    assert!(
        e2.status().next_index > idx,
        "resume must advance past the drop checkpoint"
    );
}

#[test]
fn crash_checkpoint_is_resumable_and_finds_the_password() {
    // Simulates a hard crash (kill -9 / Android force-stop): the engine is
    // leaked without running Drop, so the last thing on disk is whatever the
    // autosave thread managed to write. A slow target (20_000 rounds) over a
    // 30-candidate space keeps the run alive long enough to observe a
    // running checkpoint, then lets the leaked worker self-terminate quickly
    // (the password sits at the very end of the space).
    let target = target_for_password("bbbb", 20_000);
    let sp = space("ab", 1, 4); // 30 candidates
    let dir = tempfile::tempdir().unwrap();
    let live = dir.path().join("live.json");
    let cfg = EngineConfig {
        state_file: Some(live.clone()),
        workers: 1,
        batch_size: 16,
        checkpoint_interval: Duration::from_millis(50),
        ..EngineConfig::new(target.clone(), sp.clone())
    };
    let engine = Engine::new(cfg).unwrap();
    engine.start().unwrap();

    let snapshot = poll_state_file(&live, "running", 1, Duration::from_secs(20))
        .expect("no running checkpoint appeared before the crash");

    // Hard crash: no Drop, no stop. The leaked worker + autosave thread keep
    // running on their own paths (bounded: the space is tiny), exactly like a
    // process that died mid-run.
    std::mem::forget(engine);
    std::mem::forget(dir); // keep the leaked engine's paths valid

    let json: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
    assert_eq!(json["state"], "running");
    let idx: u128 = json["nextIndex"].as_str().unwrap().parse().unwrap();
    assert!(idx > 0);
    assert!(idx < sp.total(), "the crash must happen mid-run");

    // a fresh engine maps the crashed `running` state to paused and resumes
    // from the crashed position without skipping the password
    let copy_dir = tempfile::tempdir().unwrap();
    let copy = copy_dir.path().join("crashed.json");
    std::fs::write(&copy, &snapshot).unwrap();
    let cfg2 = EngineConfig {
        state_file: Some(copy),
        workers: 1,
        batch_size: 16,
        checkpoint_interval: Duration::from_millis(50),
        ..EngineConfig::new(target, sp)
    };
    let e2 = Engine::new(cfg2).unwrap();
    assert_eq!(
        e2.status().state,
        EngineState::Paused,
        "a crashed running checkpoint must restore as paused"
    );
    assert_eq!(e2.status().next_index, idx);
    e2.start().unwrap();
    assert!(
        e2.wait_timeout(Duration::from_secs(90)),
        "resumed run did not reach a terminal state in time"
    );
    let st = e2.status();
    assert!(
        st.next_index > idx,
        "resume must advance past the crash point"
    );
    assert_eq!(st.state, EngineState::Found);
    assert_eq!(st.found_password.as_deref(), Some("bbbb"));
}
