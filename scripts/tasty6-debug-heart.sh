#!/usr/bin/env bash
# Replay a recorded regular-session journal through the two-clock heart with the
# event clock, so magazine/hot/SIM are visible without wall-clock staleness.
# Observation only. Never starts the live gateway.

set -Eeuo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
readonly JOURNAL="${1:-${REPOSITORY_DIR}/data/live-read-only/read-only-20260925T170548Z-SPY/normalized.t6j}"
readonly TRADING_DATE="${2:-2026-09-25}"
readonly DURATION_SECONDS="${3:-90}"
readonly SESSION_DIR="$(dirname -- "${JOURNAL}")"
readonly OUT="${TASTY6_HEART_OUT:-/tmp/tasty6-heart}"
readonly BIN="${REPOSITORY_DIR}/target/release/tasty6-session-engine"

if [[ ! -x "${BIN}" ]]; then
  printf 'missing release session-engine: %s\n' "${BIN}" >&2
  exit 1
fi
if [[ ! -s "${JOURNAL}" ]]; then
  printf 'normalized journal is missing: %s\n' "${JOURNAL}" >&2
  exit 1
fi

mkdir -p -- "${OUT}/engine" "${OUT}/projections/views"
: >"${OUT}/heart.jsonl"

TASTYCAST_ARGS=()
if [[ -d "${SESSION_DIR}/tastycast" ]]; then
  TASTYCAST_ARGS=(--tastycast-state-dir "${SESSION_DIR}/tastycast")
fi

printf 'HEART_REPLAY     %s\n' "${JOURNAL}"
printf 'TRADING_DATE     %s\n' "${TRADING_DATE}"
printf 'CLOCK            EVENT\n'
printf 'HEART            %s/heart.jsonl\n' "${OUT}"
printf 'BROKER_WRITE     NONE\n'

exec "${BIN}" "${JOURNAL}" \
  --trading-date "${TRADING_DATE}" \
  --state-dir "${OUT}/engine" \
  --projection-root "${OUT}/projections" \
  --primary-symbol SPY \
  --debug-event-clock \
  --debug-heart "${OUT}/heart.jsonl" \
  --duration-seconds "${DURATION_SECONDS}" \
  "${TASTYCAST_ARGS[@]}"
