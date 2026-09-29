#!/usr/bin/env bash

set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
cd -- "${REPOSITORY_DIR}"
readonly DURATION_SECONDS="${1:-28800}"
readonly PRIMARY_SYMBOL="${2:-SPY}"
readonly TRADING_DATE="$(TZ=America/Chicago date +%F)"
readonly SAFE_SYMBOL="${PRIMARY_SYMBOL//\//_}"
readonly SESSION_NAME="read-only-$(date -u +%Y%m%dT%H%M%SZ)-${SAFE_SYMBOL}"
readonly SESSION_ROOT="${REPOSITORY_DIR}/data/live-read-only/${SESSION_NAME}"
readonly ENGINE_STATE="${SESSION_ROOT}/engine"
readonly TASTYCAST_STATE="${SESSION_ROOT}/tastycast"
readonly TRADE_QUALIFICATION_STATE="${SESSION_ROOT}/trade-qualification"
readonly POSITION_PINS="${SESSION_ROOT}/position-pins.json"
readonly RESEARCH_PINS="${SESSION_ROOT}/counterfactual-research-pins.json"
readonly BIN_DIR="${REPOSITORY_DIR}/target/release"
readonly OPERATIONS_DIR="${REPOSITORY_DIR}/data/operations"
readonly RESEARCH_TRADE_LEDGER="${OPERATIONS_DIR}/research-trade-ledger.json"
readonly OPERATOR_INBOX="${OPERATIONS_DIR}/sim-command-inbox"
readonly LEARNING_ROOT="${REPOSITORY_DIR}/data/learning"
readonly STRIKE_CAMPAIGN_MANIFEST="${REPOSITORY_DIR}/config/strike-campaign-v3.1.json"
readonly RUNTIME_ROOT="${XDG_RUNTIME_DIR:-/run/user/${UID}}/tasty6"
readonly PROJECTION_ROOT="${RUNTIME_ROOT}/projections"
readonly PROJECTION_SOCKET="${RUNTIME_ROOT}/projection.sock"
readonly SESSION_STARTED_SECONDS="${SECONDS}"

prior_day_artifact() {
  local path="$1"
  [[ -f "${path}" ]] && jq -e --arg today "${TRADING_DATE}" \
    '.trainingCutoffDate < $today' "${path}" >/dev/null 2>&1
}

if [[ ! "${DURATION_SECONDS}" =~ ^[0-9]+$ ]] || ((DURATION_SECONDS < 60 || DURATION_SECONDS > 86400)); then
  printf 'duration must be between 60 and 86400 seconds\n' >&2
  exit 2
fi
if [[ ! "${PRIMARY_SYMBOL}" =~ ^[A-Za-z][A-Za-z0-9./-]{0,15}$ ]]; then
  printf 'primary symbol is invalid\n' >&2
  exit 2
fi
for executable in tasty6-recorder tasty6-forecast-sidecar tasty6-session-engine tasty6-trade-qualification-sidecar tasty6-journal tasty6-learning-compiler tasty6-compatibility-qualify tasty6-storage-controller; do
  if [[ ! -x "${BIN_DIR}/${executable}" ]]; then
    printf 'missing release executable: %s\n' "${BIN_DIR}/${executable}" >&2
    exit 1
  fi
done

mkdir -p -- "${OPERATIONS_DIR}" "${OPERATOR_INBOX}/processed" "${LEARNING_ROOT}/calibration" "${LEARNING_ROOT}/daily"
chmod 0700 -- "${OPERATOR_INBOX}" "${OPERATOR_INBOX}/processed"
readonly AVAILABLE_BYTES="$(df --output=avail -B1 "${REPOSITORY_DIR}" | tail -n 1 | tr -d ' ')"
readonly MINIMUM_FREE_BYTES="$((20 * 1024 * 1024 * 1024))"
if [[ ! "${AVAILABLE_BYTES}" =~ ^[0-9]+$ ]] || ((AVAILABLE_BYTES < MINIMUM_FREE_BYTES)); then
  printf 'refusing market session: available bytes %s are below the %s-byte safety floor\n' \
    "${AVAILABLE_BYTES}" "${MINIMUM_FREE_BYTES}" >&2
  exit 1
fi
exec 9>"${OPERATIONS_DIR}/market-session.lock"
if ! flock -n 9; then
  printf 'another Tasty 6 market session owns %s\n' "${OPERATIONS_DIR}/market-session.lock" >&2
  exit 1
fi

mkdir -p -- "${SESSION_ROOT}" "${ENGINE_STATE}" "${TASTYCAST_STATE}" "${TRADE_QUALIFICATION_STATE}" "${PROJECTION_ROOT}/views"
chmod 0700 -- "${RUNTIME_ROOT}" "${PROJECTION_ROOT}" "${PROJECTION_ROOT}/views"
printf '{"symbols":[],"authority":"SESSION_ENGINE_OPEN_MANAGED_POSITIONS"}\n' >"${POSITION_PINS}.partial"
mv -- "${POSITION_PINS}.partial" "${POSITION_PINS}"
printf '{"symbols":[],"authority":"COUNTERFACTUAL_RESEARCH_ONLY_NO_OPERATING_PRIORITY"}\n' >"${RESEARCH_PINS}.partial"
mv -- "${RESEARCH_PINS}.partial" "${RESEARCH_PINS}"

"${REPOSITORY_DIR}/scripts/tasty6-v31-preflight.sh" \
  --manifest "${STRIKE_CAMPAIGN_MANIFEST}" \
  --learning-root "${LEARNING_ROOT}" \
  --operating-pins "${POSITION_PINS}" \
  --research-pins "${RESEARCH_PINS}" \
  --output "${SESSION_ROOT}/v31-preflight.json"

"${BIN_DIR}/tasty6-recorder" \
  --symbol "${PRIMARY_SYMBOL}" \
  --max-contracts 12 \
  --duration-seconds "${DURATION_SECONDS}" \
  --data-dir "${REPOSITORY_DIR}/data/live-read-only" \
  --session-name "${SESSION_NAME}" \
  --dynamic-mover-options true \
  --chain-refresh-seconds 900 \
  --position-pins-file "${POSITION_PINS}" \
  --research-pins-file "${RESEARCH_PINS}" \
  --sensor-cache-file "${OPERATIONS_DIR}/sensor-cache.json" \
  --daily-bars-file "${OPERATIONS_DIR}/daily-bars.json" \
  >"${SESSION_ROOT}/recorder.log" 2>&1 &
readonly RECORDER_PID="$!"

ENGINE_PID=""
TASTYCAST_PID=""
TRADE_QUALIFICATION_PID=""
stop_child_bounded() {
  local pid="$1"
  local label="$2"
  if [[ -z "${pid}" ]] || ! kill -0 "${pid}" 2>/dev/null; then
    return 0
  fi
  kill -INT "${pid}" 2>/dev/null || true
  for _ in $(seq 1 75); do
    if ! kill -0 "${pid}" 2>/dev/null; then
      wait "${pid}" 2>/dev/null || true
      return 0
    fi
    sleep 0.2
  done
  printf '%s ignored SIGINT; escalating to SIGTERM\n' "${label}" >&2
  kill -TERM "${pid}" 2>/dev/null || true
  for _ in $(seq 1 25); do
    if ! kill -0 "${pid}" 2>/dev/null; then
      wait "${pid}" 2>/dev/null || true
      return 0
    fi
    sleep 0.2
  done
  printf '%s ignored SIGTERM; forcing bounded shutdown\n' "${label}" >&2
  kill -KILL "${pid}" 2>/dev/null || true
  wait "${pid}" 2>/dev/null || true
}
cleanup() {
  stop_child_bounded "${TRADE_QUALIFICATION_PID}" "trade qualification" || true
  stop_child_bounded "${ENGINE_PID}" "session engine" || true
  stop_child_bounded "${TASTYCAST_PID}" "TastyCast" || true
  stop_child_bounded "${RECORDER_PID}" "recorder" || true
}
trap cleanup EXIT INT TERM

readonly NORMALIZED_JOURNAL="${SESSION_ROOT}/normalized.t6j"
for _ in $(seq 1 1200); do
  if [[ -s "${NORMALIZED_JOURNAL}" ]] && rg -q '^STREAM_LEVEL[[:space:]]' "${SESSION_ROOT}/recorder.log" 2>/dev/null; then
    break
  fi
  if ! kill -0 "${RECORDER_PID}" 2>/dev/null; then
    wait "${RECORDER_PID}"
    exit 1
  fi
  sleep 0.1
done
if [[ ! -s "${NORMALIZED_JOURNAL}" ]]; then
  printf 'recorder did not publish a normalized journal\n' >&2
  exit 1
fi

BARRIER_HAZARD_ARGS=()
if prior_day_artifact "${LEARNING_ROOT}/barrier-hazard-shadow.json"; then
  BARRIER_HAZARD_ARGS=(
    --barrier-hazard-model
    "${LEARNING_ROOT}/barrier-hazard-shadow.json"
  )
fi

CONDITIONAL_HAZARD_ARGS=()
if prior_day_artifact "${LEARNING_ROOT}/conditional-hazard-shadow.json"; then
  CONDITIONAL_HAZARD_ARGS=(
    --conditional-hazard-model
    "${LEARNING_ROOT}/conditional-hazard-shadow.json"
  )
fi

COMPETING_RISK_ARGS=()
if prior_day_artifact "${LEARNING_ROOT}/competing-risk-shadow.json"; then
  COMPETING_RISK_ARGS=(
    --competing-risk-model
    "${LEARNING_ROOT}/competing-risk-shadow.json"
  )
fi

BARRIER_ROUTER_ARGS=()
if prior_day_artifact "${LEARNING_ROOT}/barrier-router-shadow.json"; then
  BARRIER_ROUTER_ARGS=(
    --barrier-router
    "${LEARNING_ROOT}/barrier-router-shadow.json"
  )
fi

JOINT_PRICE_IV_ARGS=()
if prior_day_artifact "${LEARNING_ROOT}/joint-price-iv-shadow.json"; then
  JOINT_PRICE_IV_ARGS=(
    --joint-price-iv-model
    "${LEARNING_ROOT}/joint-price-iv-shadow.json"
  )
fi

PATH_CHALLENGER_ARGS=()
if [[ -d "${LEARNING_ROOT}/path-challengers" ]]; then
  PATH_CHALLENGER_ARGS=(
    --path-challenger-dir
    "${LEARNING_ROOT}/path-challengers"
  )
fi

SKILL_MATRIX_ARGS=()
if prior_day_artifact "${LEARNING_ROOT}/skill-matrix-v4.json"; then
  SKILL_MATRIX_ARGS=(
    --skill-matrix
    "${LEARNING_ROOT}/skill-matrix-v4.json"
  )
fi

LEARNING_STATE_ARGS=()
learning_cutoff=''
if command -v sqlite3 >/dev/null 2>&1 && [[ -f "${LEARNING_ROOT}/learning.sqlite" ]]; then
  learning_cutoff="$(sqlite3 -readonly "${LEARNING_ROOT}/learning.sqlite" \
    'SELECT COALESCE(MAX(trading_date), "") FROM forecast_examples;' 2>/dev/null || true)"
fi
if [[ -n "${learning_cutoff}" && "${learning_cutoff}" < "${TRADING_DATE}" ]]; then
  LEARNING_STATE_ARGS=(--learning-state-dir "${LEARNING_ROOT}/calibration")
else
  printf 'same-day or unverified calibration state ignored for causal restart (cutoff=%s today=%s)\n' \
    "${learning_cutoff:-unknown}" "${TRADING_DATE}"
fi

"${BIN_DIR}/tasty6-forecast-sidecar" \
  "${NORMALIZED_JOURNAL}" \
  --state-dir "${TASTYCAST_STATE}" \
  --symbols-file "${REPOSITORY_DIR}/config/mover-universe.txt" \
  --focus-file "${TASTYCAST_STATE}/focus.json" \
  "${LEARNING_STATE_ARGS[@]}" \
  "${BARRIER_HAZARD_ARGS[@]}" \
  "${CONDITIONAL_HAZARD_ARGS[@]}" \
  "${COMPETING_RISK_ARGS[@]}" \
  "${BARRIER_ROUTER_ARGS[@]}" \
  "${JOINT_PRICE_IV_ARGS[@]}" \
  "${PATH_CHALLENGER_ARGS[@]}" \
  "${SKILL_MATRIX_ARGS[@]}" \
  --primary-symbol "${PRIMARY_SYMBOL}" \
  --decision-interval-seconds 15 \
  --duration-seconds "$((DURATION_SECONDS + 120))" \
  >"${SESSION_ROOT}/tastycast.log" 2>&1 &
TASTYCAST_PID="$!"

if [[ -f "${LEARNING_ROOT}/forecast-compatibility-activation.json" ]]; then
  printf 'refusing V3.1 SHADOW campaign: compatibility activation exists\n' >&2
  exit 1
fi

STRIKE_EVIDENCE_ARGS=()
if [[ -f "${LEARNING_ROOT}/strike-model-evidence.json" ]]; then
  STRIKE_EVIDENCE_ARGS=(
    --strike-model-evidence-file
    "${LEARNING_ROOT}/strike-model-evidence.json"
  )
fi

V4_RESEARCH_ARGS=()
if prior_day_artifact "${LEARNING_ROOT}/skill-matrix-v4.json"; then
  V4_RESEARCH_ARGS+=(
    --skill-matrix-file
    "${LEARNING_ROOT}/skill-matrix-v4.json"
  )
fi
if [[ -f "${LEARNING_ROOT}/campaign-state-v4.json" ]]; then
  V4_RESEARCH_ARGS+=(
    --v4-campaign-state-file
    "${LEARNING_ROOT}/campaign-state-v4.json"
  )
fi

FAST_WAVE_ARGS=()
if [[ -f "${LEARNING_ROOT}/fast-wave-activation.json" ]]; then
  FAST_WAVE_ARGS=(
    --fast-wave-activation
    "${LEARNING_ROOT}/fast-wave-activation.json"
  )
fi

TRADE_LEARNER_ARGS=()
if [[ -f "${LEARNING_ROOT}/trade-learner-activation.json" ]]; then
  TRADE_LEARNER_ARGS=(
    --trade-learner-activation
    "${LEARNING_ROOT}/trade-learner-activation.json"
  )
fi

"${BIN_DIR}/tasty6-session-engine" \
  "${NORMALIZED_JOURNAL}" \
  --trading-date "${TRADING_DATE}" \
  --state-dir "${ENGINE_STATE}" \
  --projection-root "${PROJECTION_ROOT}" \
  --projection-socket "${PROJECTION_SOCKET}" \
  --primary-symbol "${PRIMARY_SYMBOL}" \
  --position-pins-file "${POSITION_PINS}" \
  --research-pins-file "${RESEARCH_PINS}" \
  --tastycast-state-dir "${TASTYCAST_STATE}" \
  --research-trade-ledger-file "${RESEARCH_TRADE_LEDGER}" \
  --operator-inbox "${OPERATOR_INBOX}" \
  --sensor-cache-file "${OPERATIONS_DIR}/sensor-cache.json" \
  --daily-bars-file "${OPERATIONS_DIR}/daily-bars.json" \
  --economic-calendar-file "${REPOSITORY_DIR}/config/economic-calendar.json" \
  "${STRIKE_EVIDENCE_ARGS[@]}" \
  "${V4_RESEARCH_ARGS[@]}" \
  "${FAST_WAVE_ARGS[@]}" \
  "${TRADE_LEARNER_ARGS[@]}" \
  --duration-seconds "$((DURATION_SECONDS + 120))" \
  >"${SESSION_ROOT}/session-engine.log" 2>&1 &
ENGINE_PID="$!"

"${BIN_DIR}/tasty6-trade-qualification-sidecar" \
  --projection-root "${PROJECTION_ROOT}" \
  --state-dir "${TRADE_QUALIFICATION_STATE}" \
  --duration-seconds "$((DURATION_SECONDS + 120))" \
  >"${SESSION_ROOT}/trade-qualification.log" 2>&1 &
TRADE_QUALIFICATION_PID="$!"

recorder_forced_stop=false
readonly RECORDER_SHUTDOWN_DEADLINE="$((SESSION_STARTED_SECONDS + DURATION_SECONDS + 180))"
while kill -0 "${RECORDER_PID}" 2>/dev/null; do
  if ((SECONDS >= RECORDER_SHUTDOWN_DEADLINE)); then
    printf 'recorder exceeded its bounded shutdown window; requesting a graceful stop\n' >&2
    recorder_forced_stop=true
    kill -INT "${RECORDER_PID}" 2>/dev/null || true
    for _ in $(seq 1 30); do
      if ! kill -0 "${RECORDER_PID}" 2>/dev/null; then
        break
      fi
      sleep 1
    done
    if kill -0 "${RECORDER_PID}" 2>/dev/null; then
      kill -TERM "${RECORDER_PID}" 2>/dev/null || true
    fi
    break
  fi
  sleep 2
done
if ! wait "${RECORDER_PID}" && [[ "${recorder_forced_stop}" != true ]]; then
  printf 'recorder exited unsuccessfully before the scheduled session close\n' >&2
  exit 1
fi
sleep 2
stop_child_bounded "${ENGINE_PID}" "session engine"
ENGINE_PID=""
stop_child_bounded "${TRADE_QUALIFICATION_PID}" "trade qualification"
TRADE_QUALIFICATION_PID=""
stop_child_bounded "${TASTYCAST_PID}" "TastyCast"
TASTYCAST_PID=""
trap - EXIT INT TERM

readonly SESSION_UI="${SESSION_ROOT}/ui"
mkdir -p -- "${SESSION_UI}/views"
install -m 0444 "${PROJECTION_ROOT}/replay-view.json" "${SESSION_UI}/replay-view.json"
while read -r published_symbol; do
  if [[ "${published_symbol}" =~ ^[A-Z][A-Z0-9./-]{0,15}$ ]] \
    && [[ -f "${PROJECTION_ROOT}/views/${published_symbol}.json" ]]; then
    install -m 0444 \
      "${PROJECTION_ROOT}/views/${published_symbol}.json" \
      "${SESSION_UI}/views/${published_symbol}.json"
  fi
done < <(jq -r '.published_symbols[]' "${ENGINE_STATE}/engine-status.json")

"${BIN_DIR}/tasty6-journal" verify "${SESSION_ROOT}/raw.t6j"
"${BIN_DIR}/tasty6-journal" verify "${SESSION_ROOT}/normalized.t6j"
"${BIN_DIR}/tasty6-journal" session-report "${SESSION_ROOT}" \
  --output "${SESSION_ROOT}/session-storage-report.json" \
  --event-count "$(jq -r '.source_records' "${ENGINE_STATE}/engine-status.json")" \
  --symbol-count "$(jq -r '.focused_symbols | length' "${ENGINE_STATE}/engine-status.json")" \
  --option-contract-count "$(jq -r '.optionChain | length' "${PROJECTION_ROOT}/replay-view.json")"

"${BIN_DIR}/tasty6-learning-compiler" "${SESSION_ROOT}" \
  --learning-root "${LEARNING_ROOT}" \
  --trading-date "${TRADING_DATE}" \
  --trade-ledger-file "${RESEARCH_TRADE_LEDGER}" \
  --strike-campaign-manifest "${STRIKE_CAMPAIGN_MANIFEST}"

# V3.1 is a frozen SHADOW campaign. Daily compilation may publish descriptive evidence, but it
# must never create SOFT/HARD activation artifacts outside the predeclared primary review.
printf 'COMPATIBILITY_MODE=SHADOW_NO_AUTOMATIC_PROMOTION\n'

"${BIN_DIR}/tasty6-storage-controller" \
  --sessions-root "${REPOSITORY_DIR}/data/live-read-only" \
  --current-session "${SESSION_NAME}" \
  --keep-recent 2 \
  --max-root-bytes "$((12 * 1024 * 1024 * 1024))" \
  --minimum-free-bytes "${MINIMUM_FREE_BYTES}" \
  --compact-current-after-learning \
  --apply \
  >"${LEARNING_ROOT}/latest-retention-report.json"

printf 'READ_ONLY_MARKET_SESSION=PASS\n'
printf 'SESSION=%s\n' "${SESSION_NAME}"
printf 'MARKET_SOURCE=REAL_TASTYTRADE\n'
printf 'EXECUTION_MODE=SIM\n'
printf 'BROKER_WRITE_CAPABILITY=NONE\n'
printf 'ENGINE_STATUS=%s\n' "${ENGINE_STATE}/engine-status.json"
printf 'TASTYCAST_STATUS=%s\n' "${TASTYCAST_STATE}/status.json"
printf 'STORAGE_REPORT=%s\n' "${SESSION_ROOT}/session-storage-report.json"
printf 'LEARNING_BUNDLE=%s\n' "${SESSION_ROOT}/learning-bundle-verified.json"
printf 'UI_SOURCE=%s\n' "${PROJECTION_ROOT}/replay-view.json"
printf 'SESSION_UI=%s\n' "${SESSION_UI}/replay-view.json"
