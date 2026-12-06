# wallet-recovery

[![CI](https://github.com/SecretArrow/wallet-recovery/actions/workflows/ci.yml/badge.svg)](https://github.com/SecretArrow/wallet-recovery/actions/workflows/ci.yml)
[![Release](https://github.com/SecretArrow/wallet-recovery/actions/workflows/release.yml/badge.svg)](https://github.com/SecretArrow/wallet-recovery/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**Offline brute-force recovery of forgotten Bitcoin Core `wallet.dat` passwords** — 1–12 characters over the full printable ASCII charset (including the space character), running entirely on your own hardware.

- **Desktop CLI** for Linux, Windows and macOS (`wallet-recovery`), with a live `trying=` readout
  of the passwords being tested right now.
- **Native Android app** (Kotlin + Jetpack Compose) that cracks in the background via a foreground service, with live progress notifications, a "Trying now" candidate readout and Pause / Resume / Stop actions.

> [!WARNING]
> **This tool is for recovering access to a wallet you own.** Do not use it on wallet files you have no right to access.
> Operation is strictly offline and single-wallet: no network calls are made and **no data ever leaves your device**.

## Contents

- [How it works](#how-it-works)
- [Reality check](#reality-check)
- [Architecture](#architecture)
- [Downloads](#downloads)
- [CLI quick start](#cli-quick-start)
- [Android quick start](#android-quick-start)
- [Building from source](#building-from-source)
- [CI/CD](#cicd)
- [Security notes](#security-notes)
- [FAQ](#faq)
- [License](#license)

## How it works

Bitcoin Core (BDB) `wallet.dat` files encrypt the master private key with your password:

1. The `mkey` record in `wallet.dat` stores an 8-byte salt, the KDF iteration count and the
   AES-256-CBC-encrypted master key.
2. For every candidate password, the engine runs Bitcoin Core's key derivation — SHA-512
   chained `rounds` times over `(password, salt)` — bit-identical to Bitcoin Core's
   `CCrypter` and to btcrecover.
3. The derived key is used to decrypt the stored mkey block with AES-256-CBC. If the first
   decrypted block has the expected structure, the password is correct.

`wallet-recovery` enumerates candidates (charset × lengths 1–12), verifies each through that
pipeline across all CPU cores, and checkpoints progress continuously (auto-saved every few
seconds while running) so any search can be paused, resumed or moved between runs — and a
crash, `kill -9` or force-stop loses at most one checkpoint interval. Because the check is
bit-compatible with btcrecover/Bitcoin Core, a password btcrecover could find will be found
here too.

## Reality check

Brute force is a numbers game — read this before you start. Search space size is `charset_size ^ password_length`
(slightly more when several lengths are searched cumulatively):

| Charset | Symbols | Combos @ len 6 | @ len 8 | @ len 12 |
|---|---:|---:|---:|---:|
| `digits` (0-9) | 10 | 1.0e6 | 1.0e8 | 1.0e12 |
| `lower` (a-z) | 26 | 3.1e8 | 2.1e11 | 9.5e16 |
| `lower` + `digits` | 36 | 2.2e9 | 2.8e12 | 4.7e18 |
| `alnum` (a-z A-Z 0-9) | 62 | 5.7e10 | 2.2e14 | 3.2e21 |
| `full` printable (incl. space) | 95 | 7.4e11 | 6.6e15 | 5.4e23 |

Expected duration at a typical **2,000–5,000 passwords/s** on a modern multi-core CPU
(actual speed depends on your CPU, `--workers`, and the wallet's KDF iteration count;
Android devices are usually slower):

| Combinations to try | @ 2,000 pw/s | @ 5,000 pw/s |
|---|---:|---:|
| 1.0e6 (digits, max len 6) | ~8 min | ~3 min |
| 1.0e8 (digits, max len 8) | ~14 h | ~5.5 h |
| 3.1e8 (lower, max len 6) | ~43 h | ~17 h |
| 2.2e9 (lower+digits, max len 6) | ~13 days | ~5 days |
| 2.1e11 (lower, max len 8) | ~3.3 years | ~1.3 years |
| 1.0e12 (digits, max len 12) | ~16 years | ~6.3 years |
| 2.2e14 (alnum, max len 8) | ~3,500 years | ~1,400 years |
| 6.6e15 (full printable, max len 8) | ~105,000 years | ~42,000 years |
| 5.4e23 (full printable, max len 12) | ~10^13 years — not feasible | — |

**Practical advice:** most forgotten passwords are short and simple. Try `--charset lower --min-len 1
--max-len 6` first, then `lower`+`digits` up to 8, and only widen the charset/length if needed.
The search is fully checkpointed, so you can stop, inspect, and resume at any time.

## Architecture

A Rust workspace with one shared engine and two front-ends:

```
wallet-recovery/
├── core/         # wr-core  — shared recovery engine (Rust library)
│                   • BDB wallet.dat "mkey" record parser (salt + derived key + rounds)
│                   • SHA-512 chained KDF + AES-256-CBC verification,
│                     bit-compatible with Bitcoin Core's CCrypter / btcrecover
├── desktop/
│   └── cli/      # wr-cli   — the `wallet-recovery` binary (Linux / Windows / macOS)
└── android/
    ├── rust/     # wr-jni   — cdylib (libwr_jni.so) exposing wr-core over JNI
    └── app/      # :app     — Kotlin + Jetpack Compose app, foreground service + notifications
```

> [!IMPORTANT]
> **Feature parity rule: every new feature MUST be implemented in BOTH `desktop/` and `android/`**
> (each according to its engine capabilities). A feature that exists on only one platform is a bug.

## Downloads

Grab the latest artifacts from [GitHub Releases](https://github.com/SecretArrow/wallet-recovery/releases/latest)
(current version: [VERSION](VERSION)):

| Artifact | Platform | Contents |
|---|---|---|
| `wallet-recovery-v<version>-linux-x86_64.tar.gz` | Linux x86_64 | `wallet-recovery` binary + README |
| `wallet-recovery-v<version>-windows-x86_64.zip` | Windows x86_64 | `wallet-recovery.exe` + README |
| `wallet-recovery-v<version>-macos-aarch64.tar.gz` | macOS (Apple Silicon) | `wallet-recovery` binary + README |
| `wallet-recovery-v<version>-macos-x86_64.tar.gz` | macOS (Intel) | `wallet-recovery` binary + README |
| `wallet-recovery-v<version>-android.apk` | Android 8.0+ (API 26) | universal APK: arm64-v8a + x86_64 |
| `SHA256SUMS.txt` | all | checksums for every artifact |

Verify after downloading:

```bash
sha256sum --ignore-missing -c SHA256SUMS.txt   # or compare with the *.sha256 sidecar files
```

## CLI quick start

Full reference: [desktop/README.md](desktop/README.md).

```bash
# Maximal search: full printable charset (incl. space), lengths 1-12.
./wallet-recovery run --wallet /path/to/wallet.dat \
  --charset full --min-len 1 --max-len 12 \
  --workers 0 --state-file wr-state.json --password-out password.txt

# Custom charset that includes a space (quote it so the space survives):
./wallet-recovery run --wallet /path/to/wallet.dat \
  --charset 'custom:abc123 ' --min-len 1 --max-len 8 \
  --state-file wr-state.json --password-out password.txt
```

**Run it in the background (Linux/macOS):**

```bash
nohup ./wallet-recovery run --wallet wallet.dat --charset full \
  --min-len 1 --max-len 12 --workers 0 \
  --state-file wr-state.json --password-out password.txt > wr.log 2>&1 &

./wallet-recovery ctl pause  --state-file wr-state.json
./wallet-recovery ctl resume --state-file wr-state.json
./wallet-recovery ctl stop   --state-file wr-state.json
./wallet-recovery status     --state-file wr-state.json
```

**Controlling a run:**

- **Ctrl+C is always safe**: the process saves its checkpoint and exits (code `2`). Same for `SIGTERM`.
- **Crashes and force-kills are survivable**: while running, the engine auto-saves the state file every `--checkpoint-secs` (default 5 s, `0` disables). After a crash, `kill -9`, reboot or Android force-stop, rerun the same command and it resumes from the last auto-save — you lose at most one interval of work, never the whole run.
- **Resume** = simply run the same command again; it auto-resumes from the checkpoint. Use `--reset` to start over.
- **Interactive keys** while running in the foreground: `p` pause, `r` resume, `s` stop, `q` quit.
- On Unix you can also send `SIGUSR1` (pause) / `SIGUSR2` (resume).

Every progress line ends with a `trying=` segment — a live sample of the passwords currently
being tested (e.g. `trying="ab3" "cd4!" (+14)`), so you can watch the search sweeping through
the space.

## Android quick start

1. Install `wallet-recovery-v<version>-android.apk` (contains native libraries for **arm64-v8a** and **x86_64**).
2. Copy your `wallet.dat` onto the device and pick it in the app.
3. Configure charset and length range, then tap **Start**.
4. The search runs as a **foreground service**: a persistent progress notification shows speed,
   progress and ETA, with **Pause / Resume / Stop** action buttons. The Status card also shows
   a live **"Trying now"** sample of the candidates being tested.
5. On success you get a high-priority **"Password Found"** notification; the password is also
   written to `password.txt` under
   `Android/data/io.github.secretarrow.walletrecovery/files/Documents/` (app external files).

More details: [android/README.md](android/README.md).

## Building from source

Prerequisites: Rust stable (rustup), plus JDK 17 and the Android SDK for the Android parts.

```bash
# Desktop CLI -> target/release/wallet-recovery
cargo build --release -p wr-cli

# Android JNI libraries (arm64-v8a + x86_64)
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk
cargo ndk -t arm64-v8a -t x86_64 -o android/app/src/main/jniLibs build --release -p wr-jni

# Android APK
cd android && ./gradlew :app:assembleDebug
```

Developer smoke test for the CLI (requires `jq` and `python3`):

```bash
cargo build --release -p wr-cli
WR_BIN=target/release/wallet-recovery bash scripts/e2e_cli.sh
```

## CI/CD

All automation lives in [`.github/workflows/`](.github/workflows/). Design goals: **fast, cheap,
aggressively cached** ([`Swatinem/rust-cache@v2`](https://github.com/Swatinem/rust-cache),
[`gradle/actions/setup-gradle@v4`](https://github.com/gradle/actions) — both cache automatically)
and lean job graphs. CI runs are cancelled automatically when a newer commit is pushed to the same ref.

| Workflow | File | Trigger | What it does |
|---|---|---|---|
| CI | [`ci.yml`](.github/workflows/ci.yml) | push / PR to `main` | `cargo fmt --check`, `clippy -D warnings`, `cargo test` on Linux/Windows/macOS, CLI e2e smoke test (`scripts/e2e_cli.sh`), Android unit tests + lint + debug APK build (artifact kept 7 days). On green main pushes: **autorelease** tags `v<VERSION>`. |
| Auto Fix | [`fix.yml`](.github/workflows/fix.yml) | after a failed CI run on `main` | applies `cargo fmt` + `clippy --fix` to the failed commit and pushes one commit `ci: auto-fix rustfmt/clippy [skip ci]` (loop-safe). |
| Release | [`release.yml`](.github/workflows/release.yml) | tag push `v*.*.*` (or manual dispatch) | parallel desktop matrix (Linux, Windows, macOS aarch64, macOS x86_64) + **signed** Android APK; publishes a GitHub Release with per-file `*.sha256` sidecars and `SHA256SUMS.txt`. |
| Android E2E | [`e2e-android.yml`](.github/workflows/e2e-android.yml) | manual only | instrumented tests (`:app:connectedDebugAndroidTest`) on an API 30 x86_64 emulator with KVM acceleration. |

**Release flow:**

1. Bump the [`VERSION`](VERSION) file (single line, e.g. `0.2.0`) and push to `main`.
   The crates carry the workspace version; `wallet-recovery --version` prints it.
2. CI runs; when everything is green, the `autorelease` job creates and pushes the annotated
   tag `v0.2.0` (no-op if the tag already exists).
3. The tag push triggers `release.yml`: desktop matrix + signed APK build in parallel, each
   uploading artifacts and SHA256 sidecars.
4. The `github-release` job merges all artifacts, generates `SHA256SUMS.txt`, and publishes the
   GitHub Release with auto-generated notes.

### Release signing (Android)

The Android release APK is signed in CI:

- `key-sign-apk.zip` at the repository root is a **password-protected zip** containing
  `wallet-recovery.keystore` (the release signing key). It is never unpacked in the repo.
- CI unzips it using the `KEYSTORE_ZIP_PASSWORD` secret, then passes the keystore to Gradle via:
  `ANDROID_KEYSTORE_FILE`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`.
- All four keystore credentials plus the zip password live exclusively in
  **GitHub Secrets** — never in code, never in logs.

## Security notes

- The tool is **offline**: it makes no network connections and processes a **single wallet** at a time.
- The **state file** stores search progress — and, **after a successful search, the recovered
  password in plaintext**. Treat it like the password itself.
- `password.txt` (CLI) and the Android `password.txt` are **plaintext** files. Delete them once
  you have recovered access.
- Keep downloaded release archives, state files and password files private; anyone who obtains
  them obtains your password. Verify release downloads against `SHA256SUMS.txt`.

## FAQ

**Which charset should I try first?**
Most human passwords are short and lowercase-ish. Try `lower` up to length 6, then
`lower`+`digits` up to 8, then widen (see [Reality check](#reality-check) for why full-charset
long searches are hopeless).

**Can I split the work across several machines?**
Yes. The candidate enumeration is deterministic, so run separate instances with different
length ranges (`--min-len`/`--max-len`) or charset subsets, each with its own `--state-file`.

**Where is my recovered password stored?**
As the first line of `--password-out` (CLI) or `password.txt` in the app's external files
directory (Android), in the state file after success, and in the "Password Found" notification.
All of these are plaintext — see [Security notes](#security-notes).

**Is my `wallet.dat` modified?**
No. The wallet file is opened read-only; only the parser reads the `mkey` record.

**Why is my speed lower than the numbers above?**
Throughput scales with CPU cores and inversely with the wallet's KDF iteration count — older
wallets often store tens of thousands of rounds. On Android expect less than on a desktop CPU.

## License

[MIT](LICENSE) — Copyright (c) 2026 SecretArrow. Use at your own risk; no warranty is provided.
