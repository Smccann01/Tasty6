#!/usr/bin/env bash

set -uo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
readonly SESSIONS_ROOT="${REPOSITORY_DIR}/data/live-read-only"
readonly BIN_DIR="${REPOSITORY_DIR}/target/release"
readonly LEARNING_ROOT="${REPOSITORY_DIR}/data/learning"
readonly TRADE_LEDGER="${REPOSITORY_DIR}/data/operations/research-trade-ledger.json"

if [[ "${1:-}" != "--apply" ]] || [[ -n "${2:-}" ]]; then
  printf 'usage: %s --apply\n' "$0" >&2
  exit 2
fi
if pgrep -f "^${BIN_DIR}/tasty6-recorder( |$)" >/dev/null 2>&1; then
  printf 'refusing backlog learning while a market recorder is active\n' >&2
  exit 1
fi
for executable in tasty6-journal tasty6-learning-compiler tasty6-storage-controller; do
  if [[ ! -x "${BIN_DIR}/${executable}" ]]; then
    printf 'missing release executable: %s\n' "${BIN_DIR}/${executable}" >&2
    exit 1
  fi
done

current_session=''
while read -r candidate; do
  if jq -e --arg session "${candidate}" \
    '.status == "LEARNING_BUNDLE_VERIFIED" and .session == $session' \
    "${SESSIONS_ROOT}/${candidate}/learning-bundle-verified.json" >/dev/null 2>&1; then
    current_session="${candidate}"
    break
  fi
done < <(find "${SESSIONS_ROOT}" -mindepth 1 -maxdepth 1 -type d \
  -name 'read-only-*' -printf '%f\n' | sort -r)
if [[ -z "${current_session}" ]]; then
  printf 'no verified current market session found\n' >&2
  exit 1
fi

processed=0
failed=0
while read -r session_path; do
  session_name="$(basename -- "${session_path}")"
  [[ "${session_name}" != "${current_session}" ]] || continue
  [[ ! -f "${session_path}/golden-session.json" ]] || continue
  if jq -e --arg session "${session_name}" \
    '.status == "LEARNING_BUNDLE_VERIFIED" and .session == $session' \
    "${session_path}/learning-bundle-verified.json" >/dev/null 2>&1; then
    continue
  fi
  required=(
    raw.t6j
    normalized.t6j
    tastycast/forecasts.t6j
    tastycast/forecast-outcomes.t6j
  )
  complete=true
  for relative in "${required[@]}"; do
    if [[ ! -s "${session_path}/${relative}" ]]; then
      complete=false
      break
    fi
  done
  if [[ "${complete}" != true ]]; then
    continue
  fi

  printf 'BACKLOG_LEARNING_START session=%s\n' "${session_name}"
  if ! "${BIN_DIR}/tasty6-journal" verify "${session_path}/raw.t6j" \
    || ! "${BIN_DIR}/tasty6-journal" verify "${session_path}/normalized.t6j"; then
    printf 'BACKLOG_LEARNING_FAILED session=%s stage=journal_verify\n' "${session_name}" >&2
    failed="$((failed + 1))"
    continue
  fi
  source_records=0
  symbol_count=0
  if [[ -s "${session_path}/engine/engine-status.json" ]]; then
    source_records="$(jq -r '.source_records // 0' "${session_path}/engine/engine-status.json")"
    symbol_count="$(jq -r '(.focused_symbols // []) | length' "${session_path}/engine/engine-status.json")"
  fi
  option_contract_count=0
  if [[ -s "${session_path}/ui/replay-view.json" ]]; then
    option_contract_count="$(jq -r '(.optionChain // []) | length' "${session_path}/ui/replay-view.json")"
  fi
  if ! "${BIN_DIR}/tasty6-journal" session-report "${session_path}" \
    --output "${session_path}/session-storage-report.json" \
    --event-count "${source_records}" \
    --symbol-count "${symbol_count}" \
    --option-contract-count "${option_contract_count}"; then
    printf 'BACKLOG_LEARNING_FAILED session=%s stage=storage_report\n' "${session_name}" >&2
    failed="$((failed + 1))"
    continue
  fi
  timestamp="${session_name#read-only-}"
  timestamp="${timestamp%%-*}"
  trading_date="$(TZ=America/Chicago date -d \
    "${timestamp:0:8} ${timestamp:9:2}:${timestamp:11:2}:${timestamp:13:2} UTC" +%F)"
  if ! "${BIN_DIR}/tasty6-learning-compiler" "${session_path}" \
    --learning-root "${LEARNING_ROOT}" \
    --trading-date "${trading_date}" \
    --trade-ledger-file "${TRADE_LEDGER}"; then
    printf 'BACKLOG_LEARNING_FAILED session=%s stage=learning_compile\n' "${session_name}" >&2
    failed="$((failed + 1))"
    continue
  fi
  processed="$((processed + 1))"
  printf 'BACKLOG_LEARNING_VERIFIED session=%s\n' "${session_name}"

  "${BIN_DIR}/tasty6-storage-controller" \
    --sessions-root "${SESSIONS_ROOT}" \
    --current-session "${current_session}" \
    --keep-recent 1 \
    --max-root-bytes "$((4 * 1024 * 1024 * 1024))" \
    --minimum-free-bytes "$((20 * 1024 * 1024 * 1024))" \
    --compact-current-after-learning \
    --apply \
    >"${LEARNING_ROOT}/latest-retention-report.json" || true
done < <(find "${SESSIONS_ROOT}" -mindepth 1 -maxdepth 1 -type d \
  -name 'read-only-*' -print | sort)

printf 'BACKLOG_LEARNING_COMPLETE processed=%s failed=%s current_session=%s\n' \
  "${processed}" "${failed}" "${current_session}"
if ((failed > 0)); then
  exit 1
fi
