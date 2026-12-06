//! `run` subcommand: the interactive / background search loop.
//!
//! Control paths (all cross-platform where possible):
//! - keyboard: `p` pause, `r` resume, `s`/`q` stop (TTY only)
//! - Unix signals: SIGUSR1 pause, SIGUSR2 resume, SIGINT/SIGTERM/SIGHUP safe
//!   stop (second interrupt exits immediately)
//! - control files: `wallet-recovery ctl pause|resume|stop --state-file ...`
//! - crash safety: the ENGINE auto-saves the state file every
//!   `--checkpoint-secs` while running (kill -9 / crash / force-stop costs
//!   at most one interval); this loop only renders progress and warnings

use crate::ui;
use anyhow::{bail, Context, Result};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wr_core::charset::Charset;
use wr_core::engine::{Engine, EngineConfig, EngineState};
use wr_core::generator::SearchSpace;
use wr_core::state::StateFile;
use wr_core::wallet::WalletTarget;

const CTL_PAUSE: u8 = 1;
const CTL_RESUME: u8 = 2;
const CTL_STOP: u8 = 4;

/// Shared control state written by the keyboard thread, signal handlers and
/// the control-file watcher; read by the main loop.
pub struct Control {
    cmd: AtomicU8,
    interrupts: AtomicU8,
    done: AtomicBool,
}

impl Control {
    fn new() -> Self {
        Self {
            cmd: AtomicU8::new(0),
            interrupts: AtomicU8::new(0),
            done: AtomicBool::new(false),
        }
    }
    fn take(&self) -> u8 {
        self.cmd.swap(0, Ordering::SeqCst)
    }
    fn set(&self, bit: u8) {
        self.cmd.fetch_or(bit, Ordering::SeqCst);
    }
    pub fn request_pause(&self) {
        self.set(CTL_PAUSE);
    }
    pub fn request_resume(&self) {
        self.set(CTL_RESUME);
    }
    pub fn request_stop(&self) {
        self.set(CTL_STOP);
    }
    fn interrupt_count(&self) -> u8 {
        self.interrupts.load(Ordering::SeqCst)
    }
    pub fn bump_interrupt(&self) {
        self.interrupts.fetch_add(1, Ordering::SeqCst);
    }
}

/// Parse `--charset`: `full|lower|upper|digits|alnum|symbols` or `custom:CHARS`.
pub fn parse_charset_spec(spec: &str) -> Result<(String, Option<String>, Charset)> {
    if let Some(chars) = spec.strip_prefix("custom:") {
        let cs = Charset::custom(chars)?;
        Ok(("custom".to_string(), Some(chars.to_string()), cs))
    } else {
        let cs = Charset::preset(spec)?;
        Ok((spec.to_string(), None, cs))
    }
}

pub fn load_target(wallet: Option<&Path>, mkey_hex: Option<&str>) -> Result<WalletTarget> {
    if let Some(hexstr) = mkey_hex {
        let raw =
            hex::decode(hexstr.trim()).context("invalid --mkey-hex (expected 128 hex chars)")?;
        let t = WalletTarget::from_raw_mkey(&raw)?;
        Ok(t)
    } else if let Some(path) = wallet {
        let t = WalletTarget::from_wallet_dat(path)?;
        Ok(t)
    } else {
        bail!("no wallet source: pass --wallet <wallet.dat> or --mkey-hex <hex>")
    }
}

/// Write the recovered password (first line) + metadata.
pub fn write_password_file(
    path: &Path,
    password: &str,
    status: &wr_core::engine::EngineStatus,
    fingerprint: &str,
) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    use std::io::Write;
    let content = format!(
        "{password}\n\nwallet fingerprint: {fingerprint}\nfound at: {}\ntried: {} candidates\nelapsed: {}\n",
        wr_core::state::timestamp_now(),
        status.tried,
        wr_core::stats::format_duration(status.elapsed_ms),
    );
    let mut f =
        std::fs::File::create(path).with_context(|| format!("cannot write {}", path.display()))?;
    f.write_all(content.as_bytes())?;
    f.sync_all()?;
    Ok(())
}

/// Execute the `run` subcommand. Returns the process exit code:
/// 0 = found / exhausted, 2 = stopped by user.
#[allow(clippy::too_many_arguments)]
pub fn run(
    wallet: Option<PathBuf>,
    mkey_hex: Option<String>,
    charset_spec: &str,
    min_len: u8,
    max_len: u8,
    workers: usize,
    batch_size: u32,
    state_file: &Path,
    password_out: &Path,
    checkpoint_secs: u64,
    notify: bool,
    reset: bool,
    quiet: bool,
) -> Result<u8> {
    // ---- resolve target + space ------------------------------------------
    let target = load_target(wallet.as_deref(), mkey_hex.as_deref())?;
    let (preset_name, custom_chars, charset) = parse_charset_spec(charset_spec)?;
    let space = SearchSpace::new(charset, min_len, max_len)?;

    if reset && state_file.exists() {
        std::fs::remove_file(state_file).context("cannot remove old state file (--reset)")?;
        ui::info(&format!(
            "removed previous state file {}",
            state_file.display()
        ));
    }

    let cfg = EngineConfig {
        workers,
        batch_size,
        // 0 = disable the engine's autosave thread (explicit control paths
        // still checkpoint); the slow-log cadence clamps to >= 1s below.
        checkpoint_interval: Duration::from_secs(checkpoint_secs),
        state_file: Some(state_file.to_path_buf()),
        ..EngineConfig::new(target.clone(), space.clone())
    };
    let engine = Engine::new(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;

    // ---- header -----------------------------------------------------------
    ui::info(&format!(
        "wallet: rounds={} method={} salt={} fingerprint={}",
        target.rounds,
        target.method,
        hex::encode(target.salt),
        &target.fingerprint_hex()[..16]
    ));
    ui::info(&format!(
        "charset: {} ({} chars), lengths {}..{}, total \u{2248} {} passwords",
        ui::describe_charset(&preset_name, custom_chars.as_deref()),
        space.charset().len(),
        space.min_len(),
        space.max_len(),
        space.describe_total(),
    ));
    ui::info(&format!(
        "engine: {} workers, batch size {}",
        engine.workers(),
        if batch_size == 0 {
            wr_core::engine::DEFAULT_BATCH_SIZE
        } else {
            batch_size
        }
    ));
    ui::info(&format!(
        "state file: {} | password file: {}",
        state_file.display(),
        password_out.display()
    ));
    if checkpoint_secs > 0 {
        ui::info(&format!(
            "autosave: every {checkpoint_secs}s — a crash or kill -9 loses at most one interval; rerun this command to resume"
        ));
    }

    // ---- restored state short-circuits ------------------------------------
    let initial = engine.status();
    match initial.state {
        EngineState::Found => {
            let pw = engine.found_password().unwrap_or_default();
            ui::success(&format!("password already found (from checkpoint): {pw}"));
            write_password_file(password_out, &pw, &initial, &target.fingerprint_hex())?;
            ui::info(&format!("password saved to {}", password_out.display()));
            return Ok(0);
        }
        EngineState::Exhausted => {
            ui::info("search space already exhausted (from checkpoint) — widen the charset or length range");
            return Ok(0);
        }
        _ => {}
    }
    if initial.next_index > 0 {
        ui::info(&format!(
            "resuming from checkpoint: index {} (tried {}, elapsed {})",
            initial.next_index,
            initial.tried,
            wr_core::stats::format_duration(initial.elapsed_ms)
        ));
    }

    // ---- control plane ----------------------------------------------------
    let control = Arc::new(Control::new());
    install_signal_handlers(Arc::clone(&control))?;
    #[cfg(unix)]
    spawn_usr_signal_thread(Arc::clone(&control));
    spawn_control_watcher(Arc::clone(&control), state_file.to_path_buf());
    let interactive = !quiet && ui::stdout_is_tty() && std::io::stdin().is_terminal();
    if interactive {
        ui::info("controls: [p] pause   [r] resume   [s]/[q] stop   |  signals: USR1/USR2, INT=safe-stop  |  ctl: wallet-recovery ctl pause|resume|stop");
        spawn_key_thread(Arc::clone(&control));
    }

    // ---- main loop --------------------------------------------------------
    engine.start().map_err(|e| anyhow::anyhow!("{e}"))?;
    if !quiet {
        ui::info("search started");
    }

    // The engine owns checkpointing (autosave thread); this loop only uses
    // the interval as the non-TTY slow-log cadence.
    let slow_log_interval = Duration::from_secs(checkpoint_secs.max(1));
    let mut last_slow_log = Instant::now();
    let mut reported_error: Option<String> = None;

    loop {
        std::thread::sleep(Duration::from_millis(120));

        // hard exit on a second interrupt
        if control.interrupt_count() >= 2 {
            ui::warn("forced exit (second interrupt) — checkpoint may be slightly stale");
            let _ = engine.save_state();
            std::process::exit(130);
        }
        // apply pending control commands
        let cmds = control.take();
        if cmds & CTL_STOP != 0 {
            engine.stop().map_err(|e| anyhow::anyhow!("{e}"))?;
            break;
        }
        if cmds & CTL_PAUSE != 0 && engine.state() == EngineState::Running {
            engine.pause().map_err(|e| anyhow::anyhow!("{e}"))?;
            ui::info(&format!(
                "paused — checkpoint at index {} (tried {})",
                engine.status().next_index,
                engine.status().tried
            ));
        }
        if cmds & CTL_RESUME != 0 && engine.state() == EngineState::Paused {
            engine.start().map_err(|e| anyhow::anyhow!("{e}"))?;
            ui::info("resumed");
        }

        // signal-based stop
        if control.interrupt_count() == 1
            && matches!(engine.state(), EngineState::Running | EngineState::Paused)
        {
            engine.stop().map_err(|e| anyhow::anyhow!("{e}"))?;
            break;
        }

        // progress output
        let status = engine.status();

        // surface engine-side errors (e.g. a failing autosave) as warnings
        if status.last_error.as_deref() != reported_error.as_deref() {
            if let Some(err) = &status.last_error {
                ui::warn(&format!("engine: {err}"));
            }
            reported_error = status.last_error.clone();
        }

        if interactive {
            ui::render_progress(&status, &space);
        } else if !quiet && last_slow_log.elapsed() >= slow_log_interval {
            ui::info(&ui::progress_line(&status, &space));
            last_slow_log = Instant::now();
        }

        // terminal states end the loop
        if matches!(
            status.state,
            EngineState::Stopped | EngineState::Found | EngineState::Exhausted
        ) {
            break;
        }
    }

    // ---- finish -----------------------------------------------------------
    control.done.store(true, Ordering::SeqCst);
    let _ = crossterm::terminal::disable_raw_mode();
    ui::clear_progress();

    let status = engine.status();
    let exit_code: u8 = match status.state {
        EngineState::Found => {
            let pw = engine.found_password().unwrap_or_default();
            ui::success(&format!("password found: {pw}"));
            write_password_file(password_out, &pw, &status, &target.fingerprint_hex())
                .context("failed to write the password file")?;
            ui::info(&format!("password saved to {}", password_out.display()));
            let _ = engine.save_state();
            if notify {
                crate::notify::notify_found(&pw, password_out);
            }
            0
        }
        EngineState::Exhausted => {
            ui::info(&format!(
                "search space exhausted — password not found (tried {} candidates in {})",
                status.tried,
                wr_core::stats::format_duration(status.elapsed_ms)
            ));
            let _ = engine.save_state();
            if notify {
                crate::notify::notify_exhausted();
            }
            0
        }
        EngineState::Stopped => {
            ui::info(&format!(
                "stopped — checkpoint at index {} (tried {}); rerun the same command to resume",
                status.next_index, status.tried
            ));
            2
        }
        other => {
            ui::error(&format!("unexpected final state: {}", other.name()));
            1
        }
    };
    Ok(exit_code)
}

fn install_signal_handlers(control: Arc<Control>) -> Result<()> {
    // ctrlc with the `termination` feature covers SIGINT, SIGTERM and SIGHUP
    // (so an SSH disconnect also triggers the graceful, checkpointed stop).
    ctrlc::set_handler(move || control.bump_interrupt())
        .context("failed to install interrupt handler")?;
    Ok(())
}

/// Unix extra signals: SIGUSR1 = pause, SIGUSR2 = resume.
#[cfg(unix)]
fn spawn_usr_signal_thread(control: Arc<Control>) {
    use signal_hook::consts::signal::{SIGUSR1, SIGUSR2};
    use signal_hook::iterator::Signals;

    let Ok(mut signals) = Signals::new([SIGUSR1, SIGUSR2]) else {
        return; // best effort — the other control paths still work
    };
    std::thread::Builder::new()
        .name("wr-signals".into())
        .spawn(move || {
            for sig in signals.forever() {
                match sig {
                    SIGUSR1 => control.request_pause(),
                    SIGUSR2 => control.request_resume(),
                    _ => {}
                }
            }
        })
        .ok();
}

fn spawn_control_watcher(control: Arc<Control>, state_file: PathBuf) {
    std::thread::Builder::new()
        .name("wr-control".into())
        .spawn(move || {
            let dir = state_file
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            let _ = std::fs::create_dir_all(&dir);
            let pause = dir.join("wrctl-pause");
            let resume = dir.join("wrctl-resume");
            let stop = dir.join("wrctl-stop");
            loop {
                for (path, bit) in [
                    (&pause, CTL_PAUSE),
                    (&resume, CTL_RESUME),
                    (&stop, CTL_STOP),
                ] {
                    if path.exists() {
                        let _ = std::fs::remove_file(path);
                        control.set(bit);
                    }
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        })
        .ok();
}

fn spawn_key_thread(control: Arc<Control>) {
    std::thread::Builder::new()
        .name("wr-keys".into())
        .spawn(move || {
            if crossterm::terminal::enable_raw_mode().is_err() {
                return;
            }
            use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
            loop {
                if crossterm::event::poll(Duration::from_millis(150)).unwrap_or(false) {
                    if let Ok(Event::Key(k)) = crossterm::event::read() {
                        if k.kind != KeyEventKind::Press {
                            continue;
                        }
                        match (k.modifiers.contains(KeyModifiers::CONTROL), k.code) {
                            (true, KeyCode::Char('c'))
                            | (_, KeyCode::Char('s'))
                            | (_, KeyCode::Char('q')) => {
                                control.request_stop();
                                control.bump_interrupt(); // parity with Ctrl+C as a signal
                                break;
                            }
                            (_, KeyCode::Char('p')) => control.request_pause(),
                            (_, KeyCode::Char('r')) => control.request_resume(),
                            _ => {}
                        }
                    }
                }
                if control.done.load(Ordering::SeqCst) {
                    break;
                }
            }
            let _ = crossterm::terminal::disable_raw_mode();
        })
        .ok();
}

/// Read a state file and print its JSON (used by `status`).
pub fn print_status(state_file: &Path) -> Result<()> {
    let sf = StateFile::load(state_file)?;
    println!("{}", serde_json::to_string_pretty(&sf)?);
    Ok(())
}
