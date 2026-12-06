//! wallet-recovery — offline brute-force recovery of forgotten Bitcoin Core
//! wallet.dat passwords (1..12 chars, full printable charset incl. space).

mod notify;
mod run;
mod ui;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use wr_core::wallet::WalletTarget;

#[derive(Parser)]
#[command(
    name = "wallet-recovery",
    version,
    about = "Offline Bitcoin Core wallet.dat password recovery (brute force, resumable)",
    after_help = "Controls while running: [p] pause  [r] resume  [s]/[q] stop — or: wallet-recovery ctl pause|resume|stop --state-file <path>"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start (or resume) a brute-force search
    Run(RunArgs),
    /// Print the saved checkpoint state as JSON
    Status {
        /// Path of the state file written by `run`
        #[arg(long)]
        state_file: PathBuf,
    },
    /// Send pause/resume/stop to a running instance (via control files)
    Ctl {
        command: CtlCommand,
        /// State file of the running instance (its directory is watched)
        #[arg(long)]
        state_file: PathBuf,
    },
    /// Show master-key info of a wallet (salt, rounds, fingerprint)
    Info {
        #[arg(long, group = "source")]
        wallet: Option<PathBuf>,
        #[arg(long, group = "source")]
        mkey_hex: Option<String>,
    },
    /// [dev/test] Generate an encrypted fixture wallet and print its mkey
    MakeFixture {
        /// The password to embed
        #[arg(long)]
        password: String,
        /// KDF iteration count (low values make tests fast)
        #[arg(long, default_value_t = 500)]
        rounds: u32,
        /// Also write a BDB-format wallet.dat to this path
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(ValueEnum, Clone, Copy)]
enum CtlCommand {
    Pause,
    Resume,
    Stop,
}

#[derive(clap::Args)]
struct RunArgs {
    /// Path to a Bitcoin Core wallet.dat
    #[arg(long, group = "source")]
    wallet: Option<PathBuf>,
    /// Raw 64-byte mkey as hex (128 chars) instead of a wallet file
    #[arg(long, group = "source")]
    mkey_hex: Option<String>,
    /// Charset: full|lower|upper|digits|alnum|symbols or custom:CHARS
    #[arg(long, default_value = "full")]
    charset: String,
    #[arg(long, default_value_t = 1)]
    min_len: u8,
    #[arg(long, default_value_t = 12)]
    max_len: u8,
    /// Worker threads (0 = one per CPU core)
    #[arg(long, default_value_t = 0)]
    workers: usize,
    /// Candidates claimed per batch (0 = default 1024)
    #[arg(long, default_value_t = 0)]
    batch_size: u32,
    /// Checkpoint/state file path
    #[arg(long, default_value = "wallet-recovery-state.json")]
    state_file: PathBuf,
    /// Where to write the recovered password
    #[arg(long, default_value = "password.txt")]
    password_out: PathBuf,
    /// Seconds between crash-safety auto-saves while running (0 disables)
    #[arg(long, default_value_t = 5)]
    checkpoint_secs: u64,
    /// Disable desktop notifications
    #[arg(long)]
    no_notify: bool,
    /// Discard any existing checkpoint and start over
    #[arg(long)]
    reset: bool,
    /// Quiet mode: only essential log lines
    #[arg(long)]
    quiet: bool,
}

fn main() {
    let cli = Cli::parse();
    let code = match real_main(cli) {
        Ok(code) => code,
        Err(e) => {
            ui::error(&format!("{e:#}"));
            1
        }
    };
    // restore terminal state just in case
    let _ = crossterm::terminal::disable_raw_mode();
    std::process::exit(i32::from(code));
}

fn real_main(cli: Cli) -> Result<u8> {
    match cli.cmd {
        Cmd::Run(a) => run::run(
            a.wallet,
            a.mkey_hex,
            &a.charset,
            a.min_len,
            a.max_len,
            a.workers,
            a.batch_size,
            &a.state_file,
            &a.password_out,
            a.checkpoint_secs,
            !a.no_notify,
            a.reset,
            a.quiet,
        ),
        Cmd::Status { state_file } => {
            run::print_status(&state_file)?;
            Ok(0)
        }
        Cmd::Ctl {
            command,
            state_file,
        } => {
            let dir = state_file
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            std::fs::create_dir_all(&dir).context("cannot create state directory")?;
            let name = match command {
                CtlCommand::Pause => "wrctl-pause",
                CtlCommand::Resume => "wrctl-resume",
                CtlCommand::Stop => "wrctl-stop",
            };
            let path = dir.join(name);
            std::fs::write(&path, b"").context("cannot write control file")?;
            ui::info(&format!(
                "control '{}' sent (dir: {})",
                name.trim_start_matches("wrctl-"),
                dir.display()
            ));
            Ok(0)
        }
        Cmd::Info { wallet, mkey_hex } => {
            let target = run::load_target(wallet.as_deref(), mkey_hex.as_deref())?;
            let value: serde_json::Value = serde_json::from_str(&target.info_json())?;
            println!("{}", serde_json::to_string_pretty(&value)?);
            Ok(0)
        }
        Cmd::MakeFixture {
            password,
            rounds,
            out,
        } => {
            if rounds == 0 {
                bail!("--rounds must be >= 1");
            }
            make_fixture(&password, rounds, out.as_deref())?;
            Ok(0)
        }
    }
}

fn make_fixture(password: &str, rounds: u32, out: Option<&std::path::Path>) -> Result<()> {
    let salt: [u8; 8] = rand::random();
    let master_key: [u8; 32] = rand::random();
    let crypted_key =
        wr_core::crypto::encrypt_master_key(password.as_bytes(), &salt, rounds, &master_key);
    let target = WalletTarget {
        salt,
        rounds,
        method: 0,
        crypted_key,
    };
    if let Some(path) = out {
        wr_core::wallet::write_bdb_fixture(
            path,
            &target,
            &[(b"\x04name", b"wallet-recovery-fixture")],
        )
        .with_context(|| format!("cannot write fixture wallet to {}", path.display()))?;
        // logs go to stderr so stdout stays machine-readable (JSON only)
        eprintln!(
            "[{} INFO ] fixture wallet written to {}",
            wr_core::state::timestamp_now(),
            path.display()
        );
    }
    println!(
        "{}",
        serde_json::json!({
            "mkeyHex": hex::encode(target.to_raw_mkey()),
            "saltHex": hex::encode(salt),
            "rounds": rounds,
            "password": password,
        })
    );
    Ok(())
}
