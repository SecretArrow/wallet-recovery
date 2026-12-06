# wallet-recovery — Desktop CLI reference

`wallet-recovery` is the Linux / Windows / macOS front-end to the shared recovery engine
(`wr-core`). It cracks Bitcoin Core `wallet.dat` master-key passwords offline, with full
checkpointing so long runs survive reboots, SSH disconnects, Ctrl+C and hard crashes.

```bash
cargo build --release -p wr-cli      # binary: target/release/wallet-recovery
./wallet-recovery --version          # wallet-recovery 0.1.2
```

## Contents

- [Synopsis](#synopsis)
- [`run`](#run--search-for-the-wallet-password)
- [`ctl`](#ctl--control-a-running-instance)
- [`status`](#status--inspect-a-checkpoint)
- [`make-fixture`](#make-fixture--create-a-test-wallet)
- [Controlling a run](#controlling-a-run)
- [Console output](#console-output)
- [Desktop notifications](#desktop-notifications)
- [State file format](#state-file-format)
- [Examples](#examples)

## Synopsis

```
wallet-recovery <COMMAND> [OPTIONS]
wallet-recovery --version
wallet-recovery --help
```

| Command | Description |
|---|---|
| [`run`](#run--search-for-the-wallet-password) | Search for the wallet password (the main command). |
| [`ctl`](#ctl--control-a-running-instance) | Pause / resume / stop a running instance. |
| [`status`](#status--inspect-a-checkpoint) | Print a JSON summary of a checkpoint (state file). |
| [`make-fixture`](#make-fixture--create-a-test-wallet) | Create a synthetic `wallet.dat` for testing. |

## Exit codes

| Code | Meaning |
|---:|---|
| `0` | Success: password **found**, or the search space was **exhausted** (not found). |
| `2` | Stopped by the user (Ctrl+C, interactive `s`/`q`, `ctl stop`, SIGINT/SIGTERM). A checkpoint was saved — re-run the same command to resume. |
| `1` | Error: invalid arguments, unreadable/corrupt wallet, incompatible state file, I/O failure, … |

`ctl` and `status` exit `0` on success and `1` on error.

## `run` — search for the wallet password

```bash
wallet-recovery run [--wallet PATH | --mkey-hex HEX] [OPTIONS]
```

Exactly **one** of `--wallet` / `--mkey-hex` is required.

| Flag | Description |
|---|---|
| `--wallet PATH` | Path to a Bitcoin Core `wallet.dat` (BDB). Its `mkey` record is parsed for salt, derived key and KDF rounds. |
| `--mkey-hex HEX` | Master key record as hex (128 hex chars) — e.g. extracted previously or taken from `make-fixture` output. Alternative to `--wallet`. |
| `--charset C` | Charset to search: `full` \| `lower` \| `upper` \| `digits` \| `alnum` \| `symbols` \| `custom:CHARS` (e.g. `custom:abc123 ` — a trailing space is a valid character). Default: `full`. |
| `--min-len N` | Minimum password length to try (supported range: 1–12). |
| `--max-len N` | Maximum password length to try. |
| `--workers N` | Parallel worker threads. `0` = auto (one per logical CPU core). |
| `--batch-size N` | Candidates processed per internal work batch (tuning knob for throughput vs. checkpoint latency). |
| `--state-file PATH` | Checkpoint file. Enables pause/resume/stop, crash-safe recovery and auto-resume. |
| `--password-out PATH` | File the recovered password is written to (first line). |
| `--checkpoint-secs N` | Crash-safety auto-save cadence while running (default 5, `0` disables). A crash or `kill -9` costs at most one interval of work. |
| `--no-notify` | Disable the desktop notification on success. |
| `--reset` | Ignore any existing checkpoint for this state file and start from scratch. |
| `--quiet` | Minimal logging: progress lines and the result only. |

On success, stdout contains a line with `password found:` followed by the password, and the
same password is written as the **first line** of `--password-out`.

## `ctl` — control a running instance

```bash
wallet-recovery ctl pause  --state-file PATH
wallet-recovery ctl resume --state-file PATH
wallet-recovery ctl stop   --state-file PATH
```

Works from another terminal, over SSH, or after the instance was started with `nohup`.
The running process picks up the intent through the state file. `ctl stop` asks the run to
save its checkpoint and exit with code `2`. All three exit `0` when the intent was recorded.

## `status` — inspect a checkpoint

```bash
wallet-recovery status --state-file PATH
```

Prints a one-line JSON summary of the state file (same shape as the file itself, see
[State file format](#state-file-format)) and exits `0`. Useful for progress dashboards,
cron-based monitoring or a quick check before resuming.

## `make-fixture` — create a test wallet

```bash
wallet-recovery make-fixture --password PW --rounds N --out PATH
```

Generates a valid BDB `wallet.dat` whose master key was derived from `PW` with `N` KDF rounds
(the parent directory of `PATH` is created if needed). Prints exactly one line of JSON:

```json
{"mkeyHex":"<128 hex chars>","saltHex":"<16 hex chars>","rounds":N,"password":"PW"}
```

Used by [`scripts/e2e_cli.sh`](../scripts/e2e_cli.sh). Never contains real funds.

## Controlling a run

### Interactive keys (foreground)

| Key | Action |
|---|---|
| `p` | Pause |
| `r` | Resume |
| `s` | Stop (save checkpoint, exit code `2`) |
| `q` | Quit (same as stop) |

### Unix signals

| Signal | Action |
|---|---|
| `SIGUSR1` | Pause |
| `SIGUSR2` | Resume |
| `SIGINT` / `SIGTERM` / `SIGHUP` | Safe stop: checkpoint saved, exit code `2`. Ctrl+C is always safe; an SSH disconnect (`SIGHUP`) stops gracefully too. |

Even a signal you cannot catch (`SIGKILL` / `kill -9`) is survivable: the engine auto-saves
the state file every `--checkpoint-secs` while running, so rerunning the same command resumes
from the last auto-save and you lose at most one interval of work.

### From another shell / after logging out

Use [`ctl`](#ctl--control-a-running-instance) with the same `--state-file`, or
[`status`](#status--inspect-a-checkpoint) to inspect progress. To resume — from this machine
or after a reboot — run the exact same `run` command again (auto-resume from the checkpoint);
add `--reset` to start over.

## Console output

A run prints (illustrative, abridged):

```
wallet-recovery 0.1.2
wallet: wallet.dat | charset: full | lengths 1-12 | workers: 16
state file: wr-state.json | checkpoint every 30s
[12:03:04] running  tried 1,204,832  speed 3,912 pw/s  len 4  eta 41d 03:11:07  trying "a#x2" "Kd0 " (+14)
[12:03:34] running  tried 1,321,456  speed 3,884 pw/s  len 4  eta 41d 00:58:44  trying "zq!7" "p&y3" (+14)
[12:03:34] checkpoint saved
...
password found: hunter2
password written to password.txt
```

- Startup banner: version, wallet/charset/length range, worker count, state-file path.
- Periodic progress lines with tried count, speed (passwords/s), current length, ETA — and
  `checkpoint saved` notices.
- `trying=` shows a live sample of the passwords being tested right now: up to three
  quoted candidates (spaces inside quotes are real), a `(+N)` marker for the remaining
  workers, `-` before the first sample. Purely informational — the engine never skips or
  reorders candidates because of it.
- Final line: `password found: <pw>` or an exhaustion notice when the whole space was covered.
- `--quiet` trims this down to progress lines and the result; errors always go to stderr.

## Desktop notifications

When the password is found (and `--no-notify` was not given), a desktop notification is sent:

| OS | Mechanism |
|---|---|
| Linux | D-Bus (`org.freedesktop.Notifications`) |
| Windows | Windows toast notification |
| macOS | Notification Center |

## State file format

The state file is a JSON document, checkpointed regularly and on every safe stop. Core fields:

```jsonc
{
  "state": "running",        // "running" | "paused" | "stopped" | "found" | "exhausted"
  "charset": "full",
  "minLen": 1,
  "maxLen": 12,
  "nextIndex": 9823748123,   // resume point: candidates already processed (64-bit)
  "attempts": 9823748123,    // passwords tried so far
  "password": null           // set to the recovered password (PLAINTEXT) after success
}
```

Additional bookkeeping fields (timestamps, speed, wallet fingerprint) may be present.
`nextIndex` can exceed 2^32 — treat it as a 64-bit integer.

> [!WARNING]
> After a successful search the state file contains the **recovered password in plaintext**.
> Delete the state file and the password file once you have regained access.

## Examples

Foreground, full power:

```bash
./wallet-recovery run --wallet wallet.dat --charset full --min-len 1 --max-len 12 \
  --workers 0 --state-file wr-state.json --password-out password.txt
```

Background on Linux/macOS (survives logout), then control it:

```bash
nohup ./wallet-recovery run --wallet wallet.dat --charset full --min-len 1 --max-len 12 \
  --state-file wr-state.json --password-out password.txt > wr.log 2>&1 &

tail -f wr.log
./wallet-recovery ctl pause  --state-file wr-state.json
./wallet-recovery ctl resume --state-file wr-state.json
./wallet-recovery ctl stop   --state-file wr-state.json
```

Resume after a reboot (same command = auto-resume from checkpoint):

```bash
./wallet-recovery status --state-file wr-state.json
./wallet-recovery run --wallet wallet.dat --charset full --min-len 1 --max-len 12 \
  --state-file wr-state.json --password-out password.txt
```

Custom charset including a space, raw mkey, quiet mode:

```bash
./wallet-recovery run --mkey-hex <128-hex-chars> --charset 'custom:abc123 ' \
  --min-len 1 --max-len 8 --workers 4 --state-file wr-state.json --quiet
```
