#!/usr/bin/env bash

set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
readonly INPUT_PATH="${1:-${REPOSITORY_DIR}/simulation/tests/fixtures/real-feed-no-orders.json}"
readonly DURATION_SECONDS="${2:-120}"
readonly SYMBOL="${3:-SPY}"
readonly SAFE_SYMBOL="${SYMBOL//\//_}"
readonly SESSION_NAME="live-sim-$(date -u +%Y%m%dT%H%M%SZ)-${SAFE_SYMBOL}"
readonly SESSION_DIR="${REPOSITORY_DIR}/data/live-simulation/${SESSION_NAME}"
readonly SIM_OUTPUT="${SESSION_DIR}/sim-exchange"
readonly BINARY_DIR="${REPOSITORY_DIR}/target/release"

if [[ ! "${DURATION_SECONDS}" =~ ^[0-9]+$ ]] || ((DURATION_SECONDS < 30 || DURATION_SECONDS > 86400)); then
  printf 'duration must be between 30 and 86400 seconds\n' >&2
  exit 2
fi
if [[ ! -r "${INPUT_PATH}" ]]; then
  printf 'simulation input is not readable: %s\n' "${INPUT_PATH}" >&2
  exit 2
fi
for executable in tasty6-recorder tasty6-sim-exchange tasty6-journal; do
  if [[ ! -x "${BINARY_DIR}/${executable}" ]]; then
    printf 'missing release executable: %s\n' "${BINARY_DIR}/${executable}" >&2
    exit 1
  fi
done

mkdir -p "${SESSION_DIR}"

"${BINARY_DIR}/tasty6-recorder" \
  --symbol "${SYMBOL}" \
  --max-contracts 12 \
  --duration-seconds "${DURATION_SECONDS}" \
  --data-dir "${REPOSITORY_DIR}/data/live-simulation" \
  --session-name "${SESSION_NAME}" \
  >"${SESSION_DIR}/recorder.log" 2>&1 &
readonly RECORDER_PID="$!"

cleanup() {
  if kill -0 "${RECORDER_PID}" 2>/dev/null; then
    kill "${RECORDER_PID}" 2>/dev/null || true
  fi
}
trap cleanup EXIT INT TERM

for _ in $(seq 1 600); do
  if rg -q '^STREAM_LEVEL[[:space:]]' "${SESSION_DIR}/recorder.log" 2>/dev/null; then
    break
  fi
  if ! kill -0 "${RECORDER_PID}" 2>/dev/null; then
    wait "${RECORDER_PID}"
    exit 1
  fi
  sleep 0.1
done
if [[ ! -s "${SESSION_DIR}/normalized.t6j" ]]; then
  printf 'recorder did not create the normalized market journal\n' >&2
  exit 1
fi

"${BINARY_DIR}/tasty6-sim-exchange" \
  --market-journal "${SESSION_DIR}/normalized.t6j" \
  --input "${INPUT_PATH}" \
  --output-dir "${SIM_OUTPUT}" \
  --source-mode real \
  --follow-seconds "$((DURATION_SECONDS + 120))" \
  --poll-interval-ms 50 \
  --until-integrity-summary \
  | tee "${SESSION_DIR}/sim-exchange.log"

wait "${RECORDER_PID}"
trap - EXIT INT TERM

"${BINARY_DIR}/tasty6-journal" verify "${SESSION_DIR}/raw.t6j"
"${BINARY_DIR}/tasty6-journal" verify "${SESSION_DIR}/normalized.t6j"
"${BINARY_DIR}/tasty6-journal" verify "${SIM_OUTPUT}/execution.t6j"

printf 'LIVE_SIMULATION=PASS\n'
printf 'SESSION=%s\n' "${SESSION_NAME}"
printf 'MARKET_SOURCE=REAL_TASTYTRADE_READ_ONLY\n'
printf 'EXECUTION_VENUE=SIMULATION\n'
printf 'REPORT=%s\n' "${SIM_OUTPUT}/sim-exchange-report.json"
