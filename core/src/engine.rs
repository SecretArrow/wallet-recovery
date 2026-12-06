//! Multi-threaded brute-force engine with a start / pause / resume / stop
//! state machine and checkpointing.
//!
//! ## Concurrency model
//! - `N` worker threads pull contiguous index ranges ("batches") from a shared
//!   cursor; each candidate is generated from its index and verified against
//!   the wallet target (SHA-512 chain + AES-256-CBC check).
//! - Pause: workers publish their exact current index and park on a condvar;
//!   the checkpoint equals the *minimum* published position, so resuming never
//!   skips a candidate (a few may be redone — always safe).
//! - Stop: workers exit, the final checkpoint is saved, state becomes
//!   `stopped`; a later `Engine::new` with the same state file resumes.
//! - Found: the discovering worker records the password, flips the state to
//!   `found`, stops the others and persists the state file immediately.
//! - Crash safety: while running, an autosave thread rewrites the state file
//!   every `EngineConfig::checkpoint_interval` (default 5 s, zero disables),
//!   so a crash, `kill -9` or force-stop costs at most one interval of work.
//!   Autosave persists the literal state `running`, which `Engine::new` maps
//!   back to `paused` ("process died mid-run" = resumable). Checkpoint
//!   indices are clamped to the spawn floor (the cursor position when the
//!   workers were spawned) so a mid-run snapshot can never point past
//!   unverified work.

use std::path::{Path, PathBuf};

use crate::generator::SearchSpace;
use crate::state::{compute_fingerprint, timestamp_now, StateFile, WalletState, STATE_VERSION};
use crate::wallet::WalletTarget;
use crate::{WrError, WrResult};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const DEFAULT_BATCH_SIZE: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineState {
    Idle,
    Running,
    Paused,
    Stopped,
    Found,
    Exhausted,
}

impl EngineState {
    pub fn name(&self) -> &'static str {
        match self {
            EngineState::Idle => "idle",
            EngineState::Running => "running",
            EngineState::Paused => "paused",
            EngineState::Stopped => "stopped",
            EngineState::Found => "found",
            EngineState::Exhausted => "exhausted",
        }
    }

    pub fn from_name(s: &str) -> EngineState {
        match s {
            "running" => EngineState::Running,
            "paused" => EngineState::Paused,
            "stopped" => EngineState::Stopped,
            "found" => EngineState::Found,
            "exhausted" => EngineState::Exhausted,
            _ => EngineState::Idle,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, EngineState::Found | EngineState::Exhausted)
    }
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub target: WalletTarget,
    pub space: SearchSpace,
    /// 0 = auto (available parallelism).
    pub workers: usize,
    /// 0 = [`DEFAULT_BATCH_SIZE`].
    pub batch_size: u32,
    /// Autosave cadence while running: a background thread rewrites the
    /// state file every `interval`, so a crash, kill or force-stop costs at
    /// most one interval of work. `Duration::ZERO` disables autosave.
    pub checkpoint_interval: Duration,
    /// When set, checkpoints are written here.
    pub state_file: Option<PathBuf>,
}

impl EngineConfig {
    pub fn new(target: WalletTarget, space: SearchSpace) -> Self {
        Self {
            target,
            space,
            workers: 0,
            batch_size: 0,
            checkpoint_interval: Duration::from_secs(5),
            state_file: None,
        }
    }
}

/// Point-in-time snapshot for UIs.
#[derive(Debug, Clone)]
pub struct EngineStatus {
    pub state: EngineState,
    pub tried: u64,
    pub rate_per_sec: f64,
    pub elapsed_ms: u64,
    pub next_index: u128,
    pub progress: f64,
    pub eta_ms: Option<u64>,
    pub found_password: Option<String>,
    pub last_error: Option<String>,
    /// Latest candidate each worker is testing, one entry per worker slot
    /// (display only, best-effort: entries are sampled from the hot loop and
    /// may lag a few candidates; empty until the worker's first publish).
    pub current_candidates: Vec<String>,
}

struct RateStats {
    last_t: Instant,
    last_tried: u64,
    ewma: f64,
}

struct Inner {
    // control
    pause: AtomicBool,
    stop: AtomicBool,
    parked: AtomicUsize,
    alive: AtomicUsize,
    park_mutex: Mutex<()>,
    park_cv: Condvar,

    // work distribution
    cursor: Mutex<u128>,
    worker_pos: Mutex<Vec<u128>>,
    /// Crash-safe floor for checkpoints: the cursor position when the current
    /// worker generation was spawned. Until every worker has published a
    /// position, a persist must fall back to this floor — never to `cursor`,
    /// which jumps ahead by whole claimed-but-unverified batches.
    spawn_floor: Mutex<u128>,
    /// Latest candidate each worker is testing (display only). One mutex per
    /// worker: writers never contend with each other, only with the status
    /// reader (which locks each slot for a microsecond).
    current: Vec<Mutex<Vec<u8>>>,

    // state & stats
    state: Mutex<EngineState>,
    state_cv: Condvar,
    started_at: Mutex<Option<Instant>>,
    accumulated_ms: AtomicU64,
    tried: AtomicU64,
    rate: Mutex<RateStats>,
    found: Mutex<Option<String>>,
    error: Mutex<Option<String>>,
    handles: Mutex<Vec<JoinHandle<()>>>,
    fingerprint: String,
    /// Serializes state-file writes (worker `found` persist can race with
    /// checkpoint/stop persists from other threads).
    persist_lock: Mutex<()>,
    /// The autosave (crash-protection) thread and its cancel flag, if armed.
    autosave: Mutex<Option<(JoinHandle<()>, Arc<AtomicBool>)>>,
}

pub struct Engine {
    cfg: Arc<EngineConfig>,
    inner: Arc<Inner>,
    workers: usize,
    batch: u64,
}

impl Engine {
    /// Create an engine. If `cfg.state_file` exists and its fingerprint
    /// matches (same wallet + charset + lengths), the checkpoint is restored
    /// and the engine can `start()` to resume. Otherwise an error is returned
    /// unless the caller deletes/resets the file first.
    pub fn new(cfg: EngineConfig) -> WrResult<Self> {
        let workers = if cfg.workers == 0 {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
        } else {
            cfg.workers
        }
        .clamp(1, 1024);
        let batch = if cfg.batch_size == 0 {
            DEFAULT_BATCH_SIZE
        } else {
            cfg.batch_size
        }
        .clamp(16, 1_048_576) as u64;

        let fingerprint = compute_fingerprint(&cfg.target, &cfg.space);

        let mut restored: Option<StateFile> = None;
        if let Some(path) = &cfg.state_file {
            if path.exists() {
                let sf = StateFile::load(path)?;
                if sf.fingerprint != fingerprint {
                    return Err(WrError::State(format!(
                        "state file {} was written for a different wallet or charset \
                         (fingerprint mismatch) — delete it or pass --reset",
                        path.display()
                    )));
                }
                restored = Some(sf);
            }
        }

        let (state, next_index, tried, elapsed_ms, found) = match &restored {
            Some(sf) => {
                let mut idx = sf.parse_next_index()?;
                if idx > cfg.space.total() {
                    idx = cfg.space.total();
                }
                let st = match sf.engine_state() {
                    EngineState::Running => EngineState::Paused, // process died mid-run
                    other => other,
                };
                (st, idx, sf.tried, sf.elapsed_ms, sf.found_password.clone())
            }
            None => (EngineState::Idle, 0u128, 0u64, 0u64, None),
        };

        let inner = Arc::new(Inner {
            pause: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            parked: AtomicUsize::new(0),
            alive: AtomicUsize::new(0),
            park_mutex: Mutex::new(()),
            park_cv: Condvar::new(),
            cursor: Mutex::new(next_index),
            spawn_floor: Mutex::new(next_index),
            worker_pos: Mutex::new(vec![u128::MAX; workers]),
            current: (0..workers).map(|_| Mutex::new(Vec::new())).collect(),
            state: Mutex::new(state),
            state_cv: Condvar::new(),
            started_at: Mutex::new(None),
            accumulated_ms: AtomicU64::new(elapsed_ms),
            tried: AtomicU64::new(tried),
            rate: Mutex::new(RateStats {
                last_t: Instant::now(),
                last_tried: tried,
                ewma: 0.0,
            }),
            found: Mutex::new(found),
            error: Mutex::new(None),
            handles: Mutex::new(Vec::new()),
            fingerprint,
            persist_lock: Mutex::new(()),
            autosave: Mutex::new(None),
        });

        Ok(Self {
            cfg: Arc::new(cfg),
            inner,
            workers,
            batch,
        })
    }

    pub fn state(&self) -> EngineState {
        *self.inner.state.lock().unwrap()
    }

    pub fn found_password(&self) -> Option<String> {
        self.inner.found.lock().unwrap().clone()
    }

    pub fn workers(&self) -> usize {
        self.workers
    }

    /// Access the effective configuration.
    pub fn config(&self) -> &EngineConfig {
        &self.cfg
    }

    /// Start (or resume) the search. Valid from `idle`, `paused` or `stopped`.
    pub fn start(&self) -> WrResult<()> {
        {
            let mut st = self.inner.state.lock().unwrap();
            match *st {
                EngineState::Idle | EngineState::Paused | EngineState::Stopped => {}
                EngineState::Running => return Err(WrError::Engine("already running".into())),
                EngineState::Found => {
                    return Err(WrError::Engine(format!(
                        "password already found: {}",
                        self.inner.found.lock().unwrap().clone().unwrap_or_default()
                    )))
                }
                EngineState::Exhausted => {
                    return Err(WrError::Engine(
                        "search space exhausted — widen the charset or length range".into(),
                    ))
                }
            }
            *st = EngineState::Running;
        }

        let alive = self.inner.alive.load(Ordering::SeqCst);
        if alive == 0 {
            // Fresh spawn: check whether anything is left to search.
            if *self.inner.cursor.lock().unwrap() >= self.cfg.space.total() {
                let mut st = self.inner.state.lock().unwrap();
                if *st != EngineState::Found {
                    *st = EngineState::Exhausted;
                }
                drop(st);
                self.accumulate_elapsed();
                let _ = self.save_state();
                return Err(WrError::Engine(
                    "search space exhausted — widen the charset or length range".into(),
                ));
            }
            self.spawn_workers()?;
        }
        // Crash protection: (re)arm the periodic checkpoint thread. Cheap no-op
        // when there is no state file or autosave is disabled.
        self.start_autosave();
        // Wake parked workers (resume from pause).
        self.inner.pause.store(false, Ordering::SeqCst);
        self.inner.stop.store(false, Ordering::SeqCst);
        {
            let mut started = self.inner.started_at.lock().unwrap();
            if started.is_none() {
                *started = Some(Instant::now());
            }
        }
        {
            let mut rate = self.inner.rate.lock().unwrap();
            rate.last_t = Instant::now();
            rate.last_tried = self.inner.tried.load(Ordering::Relaxed);
        }
        self.inner.park_cv.notify_all();
        self.inner.state_cv.notify_all();
        Ok(())
    }

    fn spawn_workers(&self) -> WrResult<()> {
        // Reset per-run worker positions (fresh workers re-claim from cursor).
        {
            let mut slots = self.inner.worker_pos.lock().unwrap();
            *slots = vec![u128::MAX; self.workers];
        }
        // Crash-safe checkpoint floor: whatever the cursor says now — the
        // resume point of this run. Checkpoints taken before the workers
        // publish their first positions fall back to this floor, never to the
        // cursor (already advanced past claimed-but-unverified batches).
        {
            let floor = *self.inner.cursor.lock().unwrap();
            *self.inner.spawn_floor.lock().unwrap() = floor;
        }
        // Reset the display slots so stale candidates from a previous run
        // are not shown before the new workers publish their first sample.
        for slot in &self.inner.current {
            slot.lock().unwrap().clear();
        }
        let mut handles = self.inner.handles.lock().unwrap();
        handles.retain(|h| !h.is_finished());
        for id in 0..self.workers {
            let inner = Arc::clone(&self.inner);
            let cfg = Arc::clone(&self.cfg);
            let batch = self.batch;
            let handle = std::thread::Builder::new()
                .name(format!("wr-worker-{id}"))
                .spawn(move || worker_loop(inner, cfg, batch, id))
                .map_err(|e| WrError::Engine(format!("failed to spawn worker: {e}")))?;
            handles.push(handle);
            self.inner.alive.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Ensure exactly one autosave thread is running (a previous generation
    /// from before a pause is joined first). No-op without a state file or
    /// when `checkpoint_interval` is zero.
    fn start_autosave(&self) {
        let mut slot = self.inner.autosave.lock().unwrap();
        if let Some((handle, cancel)) = slot.take() {
            cancel.store(true, Ordering::SeqCst);
            let _ = handle.join();
        }
        if self.cfg.state_file.is_none() || self.cfg.checkpoint_interval.is_zero() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let thread_cancel = Arc::clone(&cancel);
        let inner = Arc::clone(&self.inner);
        let cfg = Arc::clone(&self.cfg);
        let interval = self.cfg.checkpoint_interval;
        match std::thread::Builder::new()
            .name("wr-autosave".into())
            .spawn(move || autosave_loop(inner, cfg, interval, thread_cancel))
        {
            Ok(handle) => *slot = Some((handle, cancel)),
            Err(_) => {
                let mut err = self.inner.error.lock().unwrap();
                *err = Some("failed to spawn the autosave thread".into());
            }
        }
    }

    /// Alias of [`Engine::start`] (identical semantics).
    pub fn resume(&self) -> WrResult<()> {
        self.start()
    }

    /// Pause the search. Blocks until all live workers have parked (bounded
    /// wait), then checkpoints. No-op when not running.
    pub fn pause(&self) -> WrResult<()> {
        if self.state() != EngineState::Running {
            return Ok(());
        }
        self.inner.pause.store(true, Ordering::SeqCst);
        self.inner.park_cv.notify_all(); // wake workers so they notice the flag
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.inner.parked.load(Ordering::SeqCst) < self.inner.alive.load(Ordering::SeqCst)
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        {
            let mut st = self.inner.state.lock().unwrap();
            if *st == EngineState::Running {
                *st = EngineState::Paused;
            }
        }
        self.accumulate_elapsed();
        self.inner.state_cv.notify_all();
        self.save_state()
    }

    /// Stop the search and save the final checkpoint. If the password was
    /// found in the meantime, the `found` state wins.
    pub fn stop(&self) -> WrResult<()> {
        self.inner.stop.store(true, Ordering::SeqCst);
        self.inner.pause.store(false, Ordering::SeqCst);
        self.inner.park_cv.notify_all();
        self.inner.state_cv.notify_all();

        let handles: Vec<JoinHandle<()>> = {
            let mut hs = self.inner.handles.lock().unwrap();
            std::mem::take(&mut *hs)
        };
        for h in handles {
            let _ = h.join();
        }
        self.inner.alive.store(0, Ordering::SeqCst);

        // Position the cursor at the safe checkpoint.
        let checkpoint = self.checkpoint();
        *self.inner.cursor.lock().unwrap() = checkpoint;

        {
            let mut st = self.inner.state.lock().unwrap();
            if !matches!(*st, EngineState::Found | EngineState::Exhausted) {
                *st = EngineState::Stopped;
            }
        }
        self.accumulate_elapsed();
        self.inner.state_cv.notify_all();
        self.save_state()
    }

    /// Snapshot for UIs (also refreshes the rate estimator).
    pub fn status(&self) -> EngineStatus {
        let st = self.state();
        let tried = self.inner.tried.load(Ordering::Relaxed);
        let rate = {
            let mut r = self.inner.rate.lock().unwrap();
            let now = Instant::now();
            let dt = now.duration_since(r.last_t).as_secs_f64();
            if st == EngineState::Running && dt > 0.05 {
                let inst = (tried.saturating_sub(r.last_tried)) as f64 / dt;
                r.ewma = if r.ewma <= 0.0 {
                    inst
                } else {
                    0.7 * r.ewma + 0.3 * inst
                };
                r.last_t = now;
                r.last_tried = tried;
            }
            r.ewma
        };
        let next_index = self.checkpoint();
        let total = self.cfg.space.total();
        let progress = if total == 0 {
            0.0
        } else {
            next_index as f64 / total as f64
        };
        let eta_ms = if rate > 0.0 && next_index < total {
            Some((((total - next_index) as f64 / rate) * 1000.0) as u64)
        } else {
            None
        };
        let current_candidates = self
            .inner
            .current
            .iter()
            .map(|slot| display_candidate(&slot.lock().unwrap()))
            .collect();
        EngineStatus {
            state: st,
            tried,
            rate_per_sec: rate,
            elapsed_ms: self.elapsed_ms(),
            next_index,
            progress,
            eta_ms,
            found_password: self.found_password(),
            last_error: self.inner.error.lock().unwrap().clone(),
            current_candidates,
        }
    }

    /// Block until a terminal/stopped state (or timeout). Returns `true` when
    /// a terminal/stopped state was reached.
    pub fn wait_timeout(&self, mut timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if matches!(
                self.state(),
                EngineState::Stopped | EngineState::Found | EngineState::Exhausted
            ) {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            timeout = remaining.min(Duration::from_millis(250));
            let st = self.inner.state.lock().unwrap();
            let (guard, _) = self.inner.state_cv.wait_timeout(st, timeout).unwrap();
            drop(guard);
        }
    }

    /// Persist the current state file (no-op when unconfigured).
    pub fn save_state(&self) -> WrResult<()> {
        persist_state(&self.inner, &self.cfg, None)
    }

    // -- internals ----------------------------------------------------------

    fn accumulate_elapsed(&self) {
        let mut started = self.inner.started_at.lock().unwrap();
        if let Some(t) = started.take() {
            let ms = t.elapsed().as_millis() as u64;
            self.inner.accumulated_ms.fetch_add(ms, Ordering::Relaxed);
        }
    }

    fn elapsed_ms(&self) -> u64 {
        let acc = self.inner.accumulated_ms.load(Ordering::Relaxed);
        let active = {
            let started = self.inner.started_at.lock().unwrap();
            started.map(|t| t.elapsed().as_millis() as u64).unwrap_or(0)
        };
        acc.saturating_add(active)
    }

    /// Safe resume position: the minimum published worker position, falling
    /// back to the unclaimed cursor. Never ahead of verified work.
    fn checkpoint(&self) -> u128 {
        checkpoint(&self.inner)
    }
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("state", &self.state().name())
            .field("workers", &self.workers)
            .finish_non_exhaustive()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Stop the autosave thread first so no `running` snapshot can land
        // after the final checkpoint written below.
        if let Some((handle, cancel)) = self.inner.autosave.lock().unwrap().take() {
            cancel.store(true, Ordering::SeqCst);
            let _ = handle.join();
        }
        self.inner.stop.store(true, Ordering::SeqCst);
        self.inner.pause.store(false, Ordering::SeqCst);
        self.inner.park_cv.notify_all();
        self.inner.state_cv.notify_all();
        let handles: Vec<JoinHandle<()>> = {
            let mut hs = self.inner.handles.lock().unwrap();
            std::mem::take(&mut *hs)
        };
        for h in handles {
            let _ = h.join();
        }
        // The caller dropped a running engine without stopping it (JNI
        // destroy, a panicking host, ...): persist one final resumable
        // checkpoint. Terminal and stopped states already persisted theirs.
        if self.state() == EngineState::Running {
            self.accumulate_elapsed();
            {
                let mut st = self.inner.state.lock().unwrap();
                *st = EngineState::Paused;
            }
            let _ = persist_state(&self.inner, &self.cfg, None);
            self.inner.state_cv.notify_all();
        }
    }
}

// ---------------------------------------------------------------------------
// worker loop
// ---------------------------------------------------------------------------

fn worker_loop(inner: Arc<Inner>, cfg: Arc<EngineConfig>, batch: u64, id: usize) {
    let total = cfg.space.total();
    let mut buf: Vec<u8> = Vec::with_capacity(64);
    let mut current: Option<(u128, u128)> = None; // (index, end)

    'outer: loop {
        if inner.pause.load(Ordering::Relaxed) {
            publish_pos(&inner, id, current.map(|(i, _)| i));
            park(&inner);
            if inner.stop.load(Ordering::Relaxed) {
                break 'outer;
            }
        }
        if inner.stop.load(Ordering::Relaxed) {
            break 'outer;
        }

        if current.is_none() {
            let claimed = {
                let mut cursor = inner.cursor.lock().unwrap();
                let s = *cursor;
                if s >= total {
                    None
                } else {
                    let e = s.saturating_add(u128::from(batch)).min(total);
                    *cursor = e;
                    Some((s, e))
                }
            };
            match claimed {
                Some(r) => current = Some(r),
                None => break 'outer, // no more work for anyone
            }
        }

        let (mut i, end) = current.expect("range");
        while i < end {
            if inner.pause.load(Ordering::Relaxed) {
                publish_pos(&inner, id, Some(i));
                park(&inner);
                if inner.stop.load(Ordering::Relaxed) {
                    break 'outer;
                }
            }
            if inner.stop.load(Ordering::Relaxed) {
                publish_pos(&inner, id, Some(i));
                break 'outer;
            }

            cfg.space.index_to_password(i, &mut buf);
            if i & 0xF == 0 {
                publish_current(&inner, id, &buf);
            }
            if cfg.target.verify(&buf) {
                publish_current(&inner, id, &buf);
                // Publish the finder's position BEFORE report_found: the
                // found-persist inside report_found (and any status poll that
                // observes the `found` state) must already see it, otherwise
                // the checkpoint falls back to the spawn floor.
                publish_pos(&inner, id, Some(i + 1));
                report_found(&inner, &cfg, &buf);
                break 'outer;
            }
            i += 1;
            inner.tried.fetch_add(1, Ordering::Relaxed);
            if i & 0x3F == 0 {
                publish_pos(&inner, id, Some(i));
            }
        }
        publish_pos(&inner, id, Some(end));
        current = None;
    }

    // Worker exit bookkeeping.
    inner.alive.fetch_sub(1, Ordering::SeqCst);
    maybe_exhausted(&inner, &cfg);
}

fn publish_pos(inner: &Inner, id: usize, pos: Option<u128>) {
    if let Some(p) = pos {
        let mut slots = inner.worker_pos.lock().unwrap();
        // `u128::MAX` is the "nothing published yet" sentinel: the plain
        // monotonic-max check (`p > slots[id]`) can never fire against it, so
        // positions were silently dropped and checkpoints fell back to the
        // cursor (ahead of verified work — a resume could skip candidates).
        if slots[id] == u128::MAX || p > slots[id] {
            slots[id] = p;
        }
    }
}

/// Store the candidate a worker is about to verify into its display slot.
fn publish_current(inner: &Inner, id: usize, candidate: &[u8]) {
    let mut slot = inner.current[id].lock().unwrap();
    slot.clear();
    slot.extend_from_slice(candidate);
}

/// Convert raw candidate bytes into a display-safe string: lossy UTF-8 with
/// control characters (possible in custom charsets) replaced by `?`, so a
/// console or JSON consumer never receives escape sequences or newlines.
fn display_candidate(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

fn park(inner: &Inner) {
    let mut guard = inner.park_mutex.lock().unwrap();
    inner.parked.fetch_add(1, Ordering::SeqCst);
    loop {
        if !inner.pause.load(Ordering::SeqCst) || inner.stop.load(Ordering::SeqCst) {
            break;
        }
        let (g, _) = inner
            .park_cv
            .wait_timeout(guard, Duration::from_millis(100))
            .unwrap();
        guard = g;
    }
    inner.parked.fetch_sub(1, Ordering::SeqCst);
}

fn report_found(inner: &Inner, cfg: &EngineConfig, password: &[u8]) {
    let pw = String::from_utf8_lossy(password).into_owned();
    {
        let mut found = inner.found.lock().unwrap();
        if found.is_some() {
            return; // another worker found it first
        }
        *found = Some(pw);
    }
    if matches!(
        *inner.state.lock().unwrap(),
        EngineState::Found | EngineState::Exhausted | EngineState::Stopped
    ) {
        return;
    }

    // Persist BEFORE flipping the shared state: anyone who observes the
    // `found` state must be able to read the password from the state file.
    if let Err(e) = persist_state(inner, cfg, Some(EngineState::Found)) {
        let mut err = inner.error.lock().unwrap();
        *err = Some(format!("checkpoint save failed: {e}"));
    }

    {
        let mut st = inner.state.lock().unwrap();
        *st = EngineState::Found;
    }

    // Stop the other workers.
    inner.stop.store(true, Ordering::SeqCst);
    inner.pause.store(false, Ordering::SeqCst);
    inner.park_cv.notify_all();
    inner.state_cv.notify_all();
    {
        let mut started = inner.started_at.lock().unwrap();
        if let Some(t) = started.take() {
            let ms = t.elapsed().as_millis() as u64;
            inner.accumulated_ms.fetch_add(ms, Ordering::Relaxed);
        }
    }
}

fn maybe_exhausted(inner: &Inner, cfg: &EngineConfig) {
    let alive = inner.alive.load(Ordering::SeqCst);
    if alive != 0 || inner.stop.load(Ordering::SeqCst) {
        return; // workers remain, or a stop/found already owns the transition
    }
    if !matches!(*inner.state.lock().unwrap(), EngineState::Running) {
        return;
    }
    // Persist BEFORE flipping the shared state (same reasoning as
    // `report_found`). The state lock is NOT held across the persist: it
    // would invert the lock order against `persist_state`
    // (persist_lock -> state) and could deadlock with a concurrent
    // `report_found` checkpoint.
    let _ = persist_state(inner, cfg, Some(EngineState::Exhausted));
    let mut st = inner.state.lock().unwrap();
    if *st != EngineState::Running {
        return; // pause() won the race; the exhaustion is already on disk
    }
    *st = EngineState::Exhausted;
    drop(st);
    {
        let mut started = inner.started_at.lock().unwrap();
        if let Some(t) = started.take() {
            let ms = t.elapsed().as_millis() as u64;
            inner.accumulated_ms.fetch_add(ms, Ordering::Relaxed);
        }
    }
    inner.state_cv.notify_all();
}

fn checkpoint(inner: &Inner) -> u128 {
    let m = {
        let slots = inner.worker_pos.lock().unwrap();
        slots.iter().copied().min().unwrap_or(u128::MAX)
    };
    // Crash-safe: while no worker has published a position yet, fall back to
    // the spawn floor (where this run started) — never to `cursor`, which is
    // already ahead by claimed-but-unverified batches. Once a worker has
    // published, the minimum published position is itself a safe resume
    // point (unpublished workers hold batches that start above it), so it is
    // used as-is.
    let floor = *inner.spawn_floor.lock().unwrap();
    if m == u128::MAX {
        floor
    } else {
        m
    }
}

fn persist_state(
    inner: &Inner,
    cfg: &EngineConfig,
    forced_state: Option<EngineState>,
) -> WrResult<()> {
    let Some(path) = &cfg.state_file else {
        return Ok(());
    };
    // Resolve the state name BEFORE taking the persist lock: the lock order
    // is persist_lock -> state (the autosave tick checks the state while
    // holding the persist lock), so nesting the state lock inside the
    // persist lock here could deadlock.
    let state_name = match forced_state {
        Some(s) => s.name(),
        None => (*inner.state.lock().unwrap()).name(),
    };
    // Serialize writers: tmp+rename is atomic only against a single writer.
    let _guard = inner.persist_lock.lock().unwrap();
    persist_locked(inner, cfg, state_name, path)
}

/// Build and atomically write the state file. The caller holds
/// `persist_lock` (or is the only live thread).
fn persist_locked(
    inner: &Inner,
    cfg: &EngineConfig,
    state_name: &str,
    path: &Path,
) -> WrResult<()> {
    let sf = StateFile {
        version: STATE_VERSION,
        fingerprint: inner.fingerprint.clone(),
        state: state_name.to_string(),
        next_index: checkpoint(inner).to_string(),
        tried: inner.tried.load(Ordering::Relaxed),
        elapsed_ms: elapsed_ms(inner),
        found_password: inner.found.lock().unwrap().clone(),
        wallet: WalletState::from_target(&cfg.target),
        space: cfg.space.clone(),
        updated_at: timestamp_now(),
    };
    sf.save(path)
}

/// Crash-protection loop: rewrite the state file every `interval` while the
/// search is running, so a crash, `kill -9` or force-stop costs at most one
/// interval of work. Exits on its own once the state stops being `running`
/// (those transitions persist their own final checkpoint) or when the cancel
/// flag is set (next generation / `Drop`).
fn autosave_loop(
    inner: Arc<Inner>,
    cfg: Arc<EngineConfig>,
    interval: Duration,
    cancel: Arc<AtomicBool>,
) {
    let tick = Duration::from_millis(50);
    let mut next_save = Instant::now() + interval;
    loop {
        while Instant::now() < next_save {
            if cancel.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(tick.min(next_save.saturating_duration_since(Instant::now())));
        }
        if cancel.load(Ordering::SeqCst) || !autosave_tick(&inner, &cfg) {
            return;
        }
        next_save = Instant::now() + interval;
    }
}

/// One autosave attempt. Returns `false` when the loop should stop (the
/// engine is no longer running — that transition wrote its own final
/// checkpoint). The state is re-checked *under* the persist lock so a stale
/// `running` snapshot can never overwrite a newer `stopped`/`found` write.
fn autosave_tick(inner: &Inner, cfg: &EngineConfig) -> bool {
    let Some(path) = cfg.state_file.clone() else {
        return false;
    };
    let _guard = inner.persist_lock.lock().unwrap();
    if !matches!(*inner.state.lock().unwrap(), EngineState::Running) {
        return false;
    }
    if let Err(e) = persist_locked(inner, cfg, EngineState::Running.name(), &path) {
        let mut err = inner.error.lock().unwrap();
        *err = Some(format!("autosave checkpoint failed: {e}"));
    }
    true
}

fn elapsed_ms(inner: &Inner) -> u64 {
    let acc = inner.accumulated_ms.load(Ordering::Relaxed);
    let active = {
        let started = inner.started_at.lock().unwrap();
        started.map(|t| t.elapsed().as_millis() as u64).unwrap_or(0)
    };
    acc.saturating_add(active)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build an `Inner` directly for lock-free checkpoint logic tests.
    fn inner_with(spawn_floor: u128, cursor: u128, worker_pos: &[u128]) -> Inner {
        Inner {
            pause: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            parked: AtomicUsize::new(0),
            alive: AtomicUsize::new(0),
            park_mutex: Mutex::new(()),
            park_cv: Condvar::new(),
            cursor: Mutex::new(cursor),
            spawn_floor: Mutex::new(spawn_floor),
            worker_pos: Mutex::new(worker_pos.to_vec()),
            current: worker_pos.iter().map(|_| Mutex::new(Vec::new())).collect(),
            state: Mutex::new(EngineState::Running),
            state_cv: Condvar::new(),
            started_at: Mutex::new(None),
            accumulated_ms: AtomicU64::new(0),
            tried: AtomicU64::new(0),
            rate: Mutex::new(RateStats {
                last_t: Instant::now(),
                last_tried: 0,
                ewma: 0.0,
            }),
            found: Mutex::new(None),
            error: Mutex::new(None),
            handles: Mutex::new(Vec::new()),
            fingerprint: String::new(),
            persist_lock: Mutex::new(()),
            autosave: Mutex::new(None),
        }
    }

    #[test]
    fn checkpoint_falls_back_to_the_spawn_floor_not_the_cursor() {
        // Fresh spawn: no worker has published a position yet (all u128::MAX)
        // but the cursor already advanced past claimed-but-unverified batches.
        // A checkpoint taken now must resume from the spawn floor, never from
        // the cursor — otherwise a crash right here would skip candidates.
        let inner = inner_with(1000, 5000, &[u128::MAX, u128::MAX]);
        assert_eq!(checkpoint(&inner), 1000);
        // No workers at all: same fallback.
        let inner = inner_with(1000, 5000, &[]);
        assert_eq!(checkpoint(&inner), 1000);
    }

    #[test]
    fn checkpoint_is_the_minimum_published_position() {
        // Once workers publish, the checkpoint is their minimum — even while
        // other workers have not published yet (unpublished workers hold
        // batches that start above every published position).
        let inner = inner_with(1000, 5000, &[2400, u128::MAX, 1800]);
        assert_eq!(checkpoint(&inner), 1800);
        // A published position below the floor cannot happen in practice
        // (workers start at the floor); if it ever did, resuming from it
        // would only redo work, never skip it.
        let inner = inner_with(1000, 5000, &[400]);
        assert_eq!(checkpoint(&inner), 400);
    }

    #[test]
    fn display_candidate_passes_printable_chars_through() {
        assert_eq!(display_candidate(b"ab1 ~\"\\\""), "ab1 ~\"\\\"");
        let euro = "päss€".as_bytes();
        assert_eq!(display_candidate(euro), "päss€");
    }

    #[test]
    fn display_candidate_replaces_control_chars() {
        // control characters can appear in custom charsets — never let them
        // reach a terminal (escape sequences) or a JSON payload (newlines)
        assert_eq!(display_candidate(b"a\tb\x1b[2Jc\nd"), "a?b?[2Jc?d");
        assert_eq!(display_candidate(&[0x00, 0x7f, b'x']), "??x");
    }

    #[test]
    fn display_candidate_is_lossy_for_invalid_utf8() {
        assert_eq!(display_candidate(&[b'a', 0xff, b'b']), "a\u{fffd}b");
    }
}
