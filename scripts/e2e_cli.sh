#!/usr/bin/env bash
#
# scripts/e2e_cli.sh — end-to-end smoke test for the `wallet-recovery` desktop CLI.
#
# Usage (from the repository root):
#   WR_BIN=target/release/wallet-recovery bash scripts/e2e_cli.sh
#
# Requires: bash, jq, python3, mktemp, head — all present on GitHub Actions
# ubuntu runners. Exercises:
#   a. make-fixture        (wallet.dat generation + mkey/salt JSON output)
#   b. run --wallet        (crack from a wallet file, custom charset)
#   c. run --mkey-hex      (crack from the raw mkey)
#   d. run + ctl           (background run, pause/resume/stop lifecycle, exit 2)
#   e. resume              (re-run the same command, checkpoint advances)
#   f. status              (JSON state summary)
#
# `wallet-recovery run` exit codes relied upon:
#   0 = password found or search space exhausted
#   2 = stopped by the user (checkpoint saved)
#   1 = error

set -euo pipefail

WR_BIN="${WR_BIN:-target/release/wallet-recovery}"

fail() {
  echo "E2E CLI: FAILED - $*" >&2
  exit 1
}

fail_log() {
  echo "E2E CLI: FAILED - $1" >&2
  echo "--- tail of $2 ---" >&2
  tail -n 40 "$2" >&2 || true
  exit 1
}

pass() {
  echo "E2E CLI: ok   - $*"
}

# --- preflight ---------------------------------------------------------------
command -v jq >/dev/null 2>&1 || fail "jq is required but not installed"
command -v python3 >/dev/null 2>&1 || fail "python3 is required for big-integer comparison"
[ -n "$WR_BIN" ] || fail "WR_BIN is empty"
[ -x "$WR_BIN" ] || fail "binary '$WR_BIN' not found or not executable (build it with: cargo build --release -p wr-cli)"

T="$(mktemp -d)"
PID=""
cleanup() {
  if [ -n "$PID" ] && kill -0 "$PID" 2>/dev/null; then
    kill "$PID" 2>/dev/null || true
    wait "$PID" 2>/dev/null || true
  fi
  rm -rf "$T"
}
trap cleanup EXIT

wait_for_state_file() {
  local f="$1" i
  for i in $(seq 1 100); do
    [ -f "$f" ] && return 0
    sleep 0.1
  done
  return 1
}

echo "E2E CLI: binary '$WR_BIN'"
echo "E2E CLI: tempdir '$T'"

# --- a. make-fixture ----------------------------------------------------------
FIX="$("$WR_BIN" make-fixture --password s3cr3t --rounds 500 --out "$T/fixture/wallet.dat")"
[ -n "$FIX" ] || fail "make-fixture printed nothing"
[ -f "$T/fixture/wallet.dat" ] || fail "make-fixture did not write wallet.dat"
jq -e '(.mkeyHex|type)=="string" and (.saltHex|type)=="string" and .rounds==500 and .password=="s3cr3t"' \
  <<<"$FIX" >/dev/null || fail "make-fixture output is not the expected JSON object: $FIX"
MKEY="$(jq -r .mkeyHex <<<"$FIX")"
SALT="$(jq -r .saltHex <<<"$FIX")"
[[ "$MKEY" =~ ^[0-9a-fA-F]{128}$ ]] || fail "mkeyHex is not 128 hex characters: $MKEY"
[[ "$SALT" =~ ^[0-9a-fA-F]{16}$ ]] || fail "saltHex is not 16 hex characters: $SALT"
pass "make-fixture wrote wallet.dat and printed mkey/salt (rounds=500)"

# --- b. crack from the wallet file (custom charset) ---------------------------
if ! "$WR_BIN" run --wallet "$T/fixture/wallet.dat" \
      --charset custom:s3crt --min-len 1 --max-len 6 --workers 2 \
      --state-file "$T/s1.json" --password-out "$T/password.txt" \
      --no-notify --quiet >"$T/out-b.log" 2>&1; then
  fail_log "wallet-file run exited non-zero" "$T/out-b.log"
fi
[ -f "$T/password.txt" ] || fail "wallet-file run did not write password.txt"
PW_B="$(head -n1 "$T/password.txt")"
[ "$PW_B" = "s3cr3t" ] || fail "wallet-file run recovered '$PW_B', expected 's3cr3t'"
pass "wallet-file crack recovered 's3cr3t'"

# --- c. crack from mkey-hex directly ------------------------------------------
if ! "$WR_BIN" run --mkey-hex "$MKEY" \
      --charset custom:s3crt --min-len 1 --max-len 6 --workers 2 \
      --state-file "$T/s2.json" --password-out "$T/password2.txt" \
      --no-notify --quiet >"$T/out-c.log" 2>&1; then
  fail_log "mkey-hex run exited non-zero" "$T/out-c.log"
fi
[ -f "$T/password2.txt" ] || fail "mkey-hex run did not write password2.txt"
PW_C="$(head -n1 "$T/password2.txt")"
[ "$PW_C" = "s3cr3t" ] || fail "mkey-hex run recovered '$PW_C', expected 's3cr3t'"
pass "mkey-hex crack recovered 's3cr3t'"

# --- d. lifecycle: background run + pause/resume/stop -------------------------
"$WR_BIN" run --mkey-hex "$MKEY" --charset full --min-len 1 --max-len 12 \
  --workers 2 --state-file "$T/s3.json" --password-out "$T/pw3.txt" \
  --no-notify --quiet >"$T/out-d.log" 2>&1 &
PID=$!
wait_for_state_file "$T/s3.json" || fail_log "background run never created the state file" "$T/out-d.log"
sleep 2
"$WR_BIN" ctl pause --state-file "$T/s3.json" || fail "ctl pause exited non-zero"
sleep 1
jq -e '.state=="paused"' "$T/s3.json" >/dev/null \
  || fail "state is not 'paused' after ctl pause (got: $(jq -r .state "$T/s3.json"))"
"$WR_BIN" ctl resume --state-file "$T/s3.json" || fail "ctl resume exited non-zero"
sleep 1
"$WR_BIN" ctl stop --state-file "$T/s3.json" || fail "ctl stop exited non-zero"
RC=""
wait "$PID" || RC=$?
PID=""
[ "${RC:-0}" -eq 2 ] || fail "background run should exit 2 after ctl stop (got ${RC:-0})"
jq -e '.state=="stopped"' "$T/s3.json" >/dev/null \
  || fail "state is not 'stopped' after ctl stop (got: $(jq -r .state "$T/s3.json"))"
IDX1="$(jq -r .nextIndex "$T/s3.json")"
[[ "$IDX1" =~ ^[0-9]+$ ]] || fail "nextIndex '$IDX1' is not a non-negative integer"
(( IDX1 > 0 )) || fail "nextIndex must be > 0 after the run did some work (got $IDX1)"
pass "lifecycle: pause->paused, resume, stop->exit 2, state 'stopped', nextIndex=$IDX1"

# --- e. resume from checkpoint -------------------------------------------------
"$WR_BIN" run --mkey-hex "$MKEY" --charset full --min-len 1 --max-len 12 \
  --workers 2 --state-file "$T/s3.json" --password-out "$T/pw3.txt" \
  --no-notify --quiet >"$T/out-e.log" 2>&1 &
PID=$!
sleep 2
"$WR_BIN" ctl stop --state-file "$T/s3.json" || fail "ctl stop (resume leg) exited non-zero"
wait "$PID" || true
PID=""
IDX2="$(jq -r .nextIndex "$T/s3.json")"
[[ "$IDX2" =~ ^[0-9]+$ ]] || fail "nextIndex '$IDX2' is not a non-negative integer"
python3 -c 'import sys; sys.exit(0 if int(sys.argv[1]) > int(sys.argv[2]) else 1)' "$IDX2" "$IDX1" \
  || fail "resume did not advance the checkpoint (before=$IDX1, after=$IDX2)"
pass "resume from checkpoint advanced nextIndex $IDX1 -> $IDX2"

# --- f. status ------------------------------------------------------------------
"$WR_BIN" status --state-file "$T/s3.json" | jq -e '.state=="stopped"' >/dev/null \
  || fail "status did not report state 'stopped'"
pass "status reports the stopped state as JSON"

# --- g. done ---------------------------------------------------------------------
echo "E2E CLI: ALL CHECKS PASSED"
