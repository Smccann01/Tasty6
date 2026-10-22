#!/usr/bin/env bash

set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
cd -- "${REPOSITORY_DIR}"
readonly REQUESTED_DURATION_SECONDS="${1:-28800}"
readonly PRIMARY_SYMBOL="${2:-SPY}"
readonly TRADING_DATE="$(TZ=America/Chicago date +%F)"
readonly SESSION_STOP_LOCAL="${TASTY6_SESSION_STOP_LOCAL-15:15:00}"
if [[ ! "${REQUESTED_DURATION_SECONDS}" =~ ^[0-9]+$ ]] \
  || ((REQUESTED_DURATION_SECONDS < 60 || REQUESTED_DURATION_SECONDS > 86400)); then
  printf 'duration must be between 60 and 86400 seconds\n' >&2
  exit 2
fi
duration_seconds="${REQUESTED_DURATION_SECONDS}"
if [[ -n "${SESSION_STOP_LOCAL}" ]]; then
  if [[ ! "${SESSION_STOP_LOCAL}" =~ ^([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]$ ]]; then
    printf 'TASTY6_SESSION_STOP_LOCAL must be empty or HH:MM:SS\n' >&2
    exit 2
  fi
  session_stop_epoch="$(TZ=America/Chicago date --date="${TRADING_DATE} ${SESSION_STOP_LOCAL}" +%s)"
  current_epoch="$(date +%s)"
  remaining_session_seconds="$((session_stop_epoch - current_epoch))"
  if ((remaining_session_seconds < 60)); then
    printf 'local session stop %s has already passed or is less than 60 seconds away\n' \
      "${SESSION_STOP_LOCAL}" >&2
    exit 2
  fi
  if ((duration_seconds > remaining_session_seconds)); then
    duration_seconds="${remaining_session_seconds}"
  fi
fi
readonly DURATION_SECONDS="${duration_seconds}"
readonly SAFE_SYMBOL="${PRIMARY_SYMBOL//\//_}"
readonly SESSION_NAME="read-only-$(date -u +%Y%m%dT%H%M%SZ)-${SAFE_SYMBOL}"
readonly RUNTIME_ROOT="${XDG_RUNTIME_DIR:-/run/user/${UID}}/tasty6"
readonly RUNTIME_SESSIONS_ROOT="${RUNTIME_ROOT}/sessions"
readonly SESSION_ROOT="${RUNTIME_SESSIONS_ROOT}/${SESSION_NAME}"
readonly ENGINE_STATE="${SESSION_ROOT}/engine"
readonly TASTYCAST_STATE="${SESSION_ROOT}/tastycast"
readonly TRADE_QUALIFICATION_STATE="${SESSION_ROOT}/trade-qualification"
readonly ONLINE_CALIBRATION_STATE="${SESSION_ROOT}/online-calibration"
readonly POSITION_PINS="${SESSION_ROOT}/position-pins.json"
readonly RESEARCH_PINS="${SESSION_ROOT}/counterfactual-research-pins.json"
readonly BIN_DIR="${REPOSITORY_DIR}/target/release"
readonly OPERATIONS_DIR="${REPOSITORY_DIR}/data/operations"
readonly RESEARCH_TRADE_LEDGER="${OPERATIONS_DIR}/research-trade-ledger.json"
readonly OPERATOR_INBOX="${OPERATIONS_DIR}/sim-command-inbox"
readonly LEARNING_ROOT="${REPOSITORY_DIR}/data/learning"
readonly SESSION_SUMMARY_ROOT="${REPOSITORY_DIR}/data/operations/session-summaries/${SESSION_NAME}"
readonly SAFETY_LEDGER_ROOT="${REPOSITORY_DIR}/data/operations/safety-ledger/${SESSION_NAME}"
readonly STRIKE_CAMPAIGN_MANIFEST="${REPOSITORY_DIR}/config/strike-campaign-v3.1.json"
readonly PROJECTION_ROOT="${RUNTIME_ROOT}/projections"
readonly PROJECTION_INGEST_SOCKET="${RUNTIME_ROOT}/projection-ingest.sock"
readonly PROJECTION_SUBSCRIBE_SOCKET="${RUNTIME_ROOT}/projection.sock"
readonly SESSION_STARTED_SECONDS="${SECONDS}"
readonly MAXIMUM_RAM_SESSION_BYTES="$((1024 * 1024 * 1024))"
readonly DISCOVERY_SYMBOL_LIMIT="${TASTY6_DISCOVERY_SYMBOL_LIMIT:-100}"
readonly FORECAST_SYMBOL_LIMIT="${TASTY6_FORECAST_SYMBOL_LIMIT:-24}"
readonly OPTION_ROOT_LIMIT="${TASTY6_OPTION_ROOT_LIMIT:-3}"
# Four OTM strikes per side retain a low-delta short plus its farther protective wing. The root
# ceiling remains three, so the default option stream stays bounded at 24 contracts.
readonly CONTRACTS_PER_ROOT="${TASTY6_CONTRACTS_PER_ROOT:-8}"

prior_day_artifact() {
  local path="$1"
  [[ -f "${path}" ]] && jq -e --arg today "${TRADING_DATE}" \
    '.trainingCutoffDate < $today' "${path}" >/dev/null 2>&1
}

if [[ ! "${DURATION_SECONDS}" =~ ^[0-9]+$ ]] || ((DURATION_SECONDS < 60 || DURATION_SECONDS > 86400)); then
  printf 'duration must be between 60 and 86400 seconds\n' >&2
  exit 2
fi
printf 'SESSION_DURATION_SECONDS=%s STOP_LOCAL=%s\n' \
  "${DURATION_SECONDS}" "${SESSION_STOP_LOCAL:-UNBOUNDED}"
if [[ ! "${PRIMARY_SYMBOL}" =~ ^[A-Za-z][A-Za-z0-9./-]{0,15}$ ]]; then
  printf 'primary symbol is invalid\n' >&2
  exit 2
fi
if [[ ! "${DISCOVERY_SYMBOL_LIMIT}" =~ ^[0-9]+$ ]] \
  || ((DISCOVERY_SYMBOL_LIMIT < 2 || DISCOVERY_SYMBOL_LIMIT > 100)) \
  || [[ ! "${FORECAST_SYMBOL_LIMIT}" =~ ^[0-9]+$ ]] \
  || ((FORECAST_SYMBOL_LIMIT < 2 || FORECAST_SYMBOL_LIMIT > DISCOVERY_SYMBOL_LIMIT)) \
  || [[ ! "${OPTION_ROOT_LIMIT}" =~ ^[0-9]+$ ]] \
  || ((OPTION_ROOT_LIMIT < 1 || OPTION_ROOT_LIMIT > 20)) \
  || [[ ! "${CONTRACTS_PER_ROOT}" =~ ^[0-9]+$ ]] \
  || ((CONTRACTS_PER_ROOT < 2 || CONTRACTS_PER_ROOT > 12)); then
  printf 'invalid bounded discovery/forecast/option subscription limits\n' >&2
  exit 2
fi
for executable in tasty6-recorder tasty6-forecast-sidecar tasty6-live-state tasty6-session-engine tasty6-trade-qualification-sidecar tasty6-journal; do
  if [[ ! -x "${BIN_DIR}/${executable}" ]]; then
    printf 'missing release executable: %s\n' "${BIN_DIR}/${executable}" >&2
    exit 1
  fi
done

mkdir -p -- "${OPERATIONS_DIR}" "${OPERATOR_INBOX}/processed" "${LEARNING_ROOT}/calibration" \
  "${RUNTIME_SESSIONS_ROOT}" "${SESSION_SUMMARY_ROOT}" "${SAFETY_LEDGER_ROOT}"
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

readonly RUNTIME_FILESYSTEM="$(findmnt -no FSTYPE --target "${RUNTIME_ROOT}" 2>/dev/null || true)"
if [[ "${RUNTIME_FILESYSTEM}" != "tmpfs" ]]; then
  printf 'refusing RAM-first session: %s is mounted as %s, not tmpfs\n' \
    "${RUNTIME_ROOT}" "${RUNTIME_FILESYSTEM:-unknown}" >&2
  exit 1
fi
readonly RUNTIME_AVAILABLE_BYTES="$(df --output=avail -B1 "${RUNTIME_ROOT}" | tail -n 1 | tr -d ' ')"
if [[ ! "${RUNTIME_AVAILABLE_BYTES}" =~ ^[0-9]+$ ]] \
  || ((RUNTIME_AVAILABLE_BYTES < MAXIMUM_RAM_SESSION_BYTES)); then
  printf 'refusing RAM-first session: runtime tmpfs has %s bytes available; %s required\n' \
    "${RUNTIME_AVAILABLE_BYTES:-unknown}" "${MAXIMUM_RAM_SESSION_BYTES}" >&2
  exit 1
fi

mkdir -p -- "${SESSION_ROOT}" "${ENGINE_STATE}" "${TASTYCAST_STATE}" \
  "${TRADE_QUALIFICATION_STATE}" "${ONLINE_CALIBRATION_STATE}" "${PROJECTION_ROOT}/views"
chmod 0700 -- "${RUNTIME_ROOT}" "${RUNTIME_SESSIONS_ROOT}" "${SESSION_ROOT}" \
  "${PROJECTION_ROOT}" "${PROJECTION_ROOT}/views"
printf '{"symbols":[],"authority":"SESSION_ENGINE_OPEN_MANAGED_POSITIONS"}\n' >"${POSITION_PINS}.partial"
mv -- "${POSITION_PINS}.partial" "${POSITION_PINS}"
printf '{"symbols":[],"authority":"COUNTERFACTUAL_RESEARCH_ONLY_NO_OPERATING_PRIORITY"}\n' >"${RESEARCH_PINS}.partial"
mv -- "${RESEARCH_PINS}.partial" "${RESEARCH_PINS}"

V31_CAMPAIGN_ELIGIBLE=true
set +e
"${REPOSITORY_DIR}/scripts/tasty6-v31-preflight.sh" \
  --manifest "${STRIKE_CAMPAIGN_MANIFEST}" \
  --learning-root "${LEARNING_ROOT}" \
  --operating-pins "${POSITION_PINS}" \
  --research-pins "${RESEARCH_PINS}" \
  --output "${SESSION_ROOT}/v31-preflight.json"
v31_preflight_status="$?"
set -e
if ((v31_preflight_status != 0)); then
  if [[ "${TASTY6_UNQUALIFIED_SIM_RESEARCH:-0}" != 1 ]] \
    || ! jq -e '
      .brokerWriteCapability == "NONE"
      and (.failures | length) > 0
      and ([.failures[] | startswith("release SHA mismatch: ")] | all)
    ' "${SESSION_ROOT}/v31-preflight.json" >/dev/null; then
    printf 'frozen V3.1 preflight failed; refusing the market session\n' >&2
    exit 1
  fi
  V31_CAMPAIGN_ELIGIBLE=false
  printf 'UNQUALIFIED_SIM_RESEARCH=ACTIVE; frozen V3.1 evidence is excluded from this session\n' >&2
fi

"${BIN_DIR}/tasty6-recorder" \
  --symbol "${PRIMARY_SYMBOL}" \
  --max-contracts "${CONTRACTS_PER_ROOT}" \
  --max-mover-symbols "${DISCOVERY_SYMBOL_LIMIT}" \
  --max-option-roots "${OPTION_ROOT_LIMIT}" \
  --feed-aggregation-seconds 1 \
  --discovery-sample-ms 5000 \
  --duration-seconds "${DURATION_SECONDS}" \
  --data-dir "${RUNTIME_SESSIONS_ROOT}" \
  --session-name "${SESSION_NAME}" \
  --persist-raw-captures=false \
  --dynamic-mover-options=true \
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
LIVE_STATE_PID=""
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
  stop_child_bounded "${LIVE_STATE_PID}" "live state" || true
  if [[ -d "${SESSION_ROOT}" ]]; then
    case "${SESSION_ROOT}" in
      "${RUNTIME_SESSIONS_ROOT}"/*) find "${SESSION_ROOT}" -depth -delete 2>/dev/null || true ;;
      *) printf 'refusing to purge unexpected runtime path: %s\n' "${SESSION_ROOT}" >&2 ;;
    esac
  fi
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

"${BIN_DIR}/tasty6-live-state" \
  --ingest-socket "${PROJECTION_INGEST_SOCKET}" \
  --subscribe-socket "${PROJECTION_SUBSCRIBE_SOCKET}" \
  --duration-seconds "$((DURATION_SECONDS + 180))" \
  >"${SESSION_ROOT}/live-state.log" 2>&1 &
LIVE_STATE_PID="$!"
for _ in $(seq 1 100); do
  if [[ -S "${PROJECTION_INGEST_SOCKET}" && -S "${PROJECTION_SUBSCRIBE_SOCKET}" ]]; then
    break
  fi
  if ! kill -0 "${LIVE_STATE_PID}" 2>/dev/null; then
    wait "${LIVE_STATE_PID}"
    exit 1
  fi
  sleep 0.1
done
if [[ ! -S "${PROJECTION_INGEST_SOCKET}" || ! -S "${PROJECTION_SUBSCRIBE_SOCKET}" ]]; then
  printf 'in-memory live-state service did not publish both sockets\n' >&2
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
for calibration_file in adaptive-conformal-state.json adaptive-direction-state.json \
  adaptive-model-skill.json factor-residual-v1.json; do
  if [[ -f "${LEARNING_ROOT}/calibration/${calibration_file}" ]]; then
    install -m 0600 "${LEARNING_ROOT}/calibration/${calibration_file}" \
      "${ONLINE_CALIBRATION_STATE}/${calibration_file}"
  fi
done
LEARNING_STATE_ARGS=(--learning-state-dir "${ONLINE_CALIBRATION_STATE}")

"${BIN_DIR}/tasty6-forecast-sidecar" \
  "${NORMALIZED_JOURNAL}" \
  --state-dir "${TASTYCAST_STATE}" \
  --symbols-file "${REPOSITORY_DIR}/config/mover-universe.txt" \
  --max-symbols "${FORECAST_SYMBOL_LIMIT}" \
  --context-symbols "${PRIMARY_SYMBOL}" \
  --focus-file "${TASTYCAST_STATE}/focus.json" \
  --persist-evidence=false \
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
if [[ "${V31_CAMPAIGN_ELIGIBLE}" == true ]] \
  && [[ -f "${LEARNING_ROOT}/strike-model-evidence.json" ]]; then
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

TRADE_LEARNER_SHADOW_ARGS=()
if [[ -f "${LEARNING_ROOT}/trade-multi-learner-shadow.json" ]] \
  && jq -e --arg today "${TRADING_DATE}" \
    '.trainedThrough < $today and .authority == "SHADOW_ONLY_NO_EXECUTION_AUTHORITY"' \
    "${LEARNING_ROOT}/trade-multi-learner-shadow.json" >/dev/null 2>&1; then
  TRADE_LEARNER_SHADOW_ARGS=(
    --trade-learner-shadow
    "${LEARNING_ROOT}/trade-multi-learner-shadow.json"
  )
fi

ONLINE_EXPLORATION_POLICY="${LEARNING_ROOT}/online-mirror-policy.json"

"${BIN_DIR}/tasty6-session-engine" \
  "${NORMALIZED_JOURNAL}" \
  --trading-date "${TRADING_DATE}" \
  --state-dir "${ENGINE_STATE}" \
  --projection-root "${PROJECTION_ROOT}" \
  --projection-socket "${PROJECTION_INGEST_SOCKET}" \
  --persist-projection-files=false \
  --primary-symbol "${PRIMARY_SYMBOL}" \
  --max-mover-symbols "${DISCOVERY_SYMBOL_LIMIT}" \
  --persist-research-evidence=false \
  --position-pins-file "${POSITION_PINS}" \
  --research-pins-file "${RESEARCH_PINS}" \
  --exploration-policy-file "${ONLINE_EXPLORATION_POLICY}" \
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
  "${TRADE_LEARNER_SHADOW_ARGS[@]}" \
  --duration-seconds "$((DURATION_SECONDS + 120))" \
  >"${SESSION_ROOT}/session-engine.log" 2>&1 &
ENGINE_PID="$!"

"${BIN_DIR}/tasty6-trade-qualification-sidecar" \
  --projection-root "${PROJECTION_ROOT}" \
  --state-dir "${TRADE_QUALIFICATION_STATE}" \
  --snapshot-connect "${PROJECTION_SUBSCRIBE_SOCKET}" \
  --persist-results=false \
  --duration-seconds "$((DURATION_SECONDS + 120))" \
  >"${SESSION_ROOT}/trade-qualification.log" 2>&1 &
TRADE_QUALIFICATION_PID="$!"

recorder_forced_stop=false
peak_session_bytes=0
next_ram_check_seconds="${SECONDS}"
readonly RECORDER_SHUTDOWN_DEADLINE="$((SESSION_STARTED_SECONDS + DURATION_SECONDS + 180))"
while kill -0 "${RECORDER_PID}" 2>/dev/null; do
  if ((SECONDS >= next_ram_check_seconds)); then
    session_bytes="$(du -s -B1 "${SESSION_ROOT}" 2>/dev/null | awk '{print $1}')"
    if [[ "${session_bytes}" =~ ^[0-9]+$ ]]; then
      if ((session_bytes > peak_session_bytes)); then
        peak_session_bytes="${session_bytes}"
      fi
      if ((session_bytes > MAXIMUM_RAM_SESSION_BYTES)); then
        printf 'RAM session exceeded its %s-byte hard limit (%s); failing closed\n' \
          "${MAXIMUM_RAM_SESSION_BYTES}" "${session_bytes}" >&2
        exit 1
      fi
    fi
    next_ram_check_seconds="$((SECONDS + 30))"
  fi
  if [[ -n "${ENGINE_PID}" ]] && ! kill -0 "${ENGINE_PID}" 2>/dev/null; then
    set +e
    wait "${ENGINE_PID}"
    child_status="$?"
    set -e
    ENGINE_PID=""
    printf 'session engine exited unexpectedly with status %s; failing the supervised market session\n' "${child_status}" >&2
    exit 1
  fi
  if [[ -n "${TASTYCAST_PID}" ]] && ! kill -0 "${TASTYCAST_PID}" 2>/dev/null; then
    set +e
    wait "${TASTYCAST_PID}"
    child_status="$?"
    set -e
    TASTYCAST_PID=""
    printf 'TastyCast exited unexpectedly with status %s; failing the supervised market session\n' "${child_status}" >&2
    exit 1
  fi
  if [[ -n "${TRADE_QUALIFICATION_PID}" ]] && ! kill -0 "${TRADE_QUALIFICATION_PID}" 2>/dev/null; then
    set +e
    wait "${TRADE_QUALIFICATION_PID}"
    child_status="$?"
    set -e
    TRADE_QUALIFICATION_PID=""
    printf 'trade qualification exited unexpectedly with status %s; failing the supervised market session\n' "${child_status}" >&2
    exit 1
  fi
  if [[ -n "${LIVE_STATE_PID}" ]] && ! kill -0 "${LIVE_STATE_PID}" 2>/dev/null; then
    set +e
    wait "${LIVE_STATE_PID}"
    child_status="$?"
    set -e
    LIVE_STATE_PID=""
    printf 'live state exited unexpectedly with status %s; failing the supervised market session\n' "${child_status}" >&2
    exit 1
  fi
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
stop_child_bounded "${LIVE_STATE_PID}" "live state"
LIVE_STATE_PID=""

"${BIN_DIR}/tasty6-journal" verify "${SESSION_ROOT}/normalized.t6j"

# Online learners have already consumed each completed horizon. Persist only their compact state;
# raw observations, forecasts, outcomes, and derived research journals remain in tmpfs and vanish.
for calibration_file in adaptive-conformal-state.json adaptive-direction-state.json \
  adaptive-model-skill.json factor-residual-v1.json; do
  if [[ -f "${ONLINE_CALIBRATION_STATE}/${calibration_file}" ]]; then
    if [[ ! -f "${LEARNING_ROOT}/calibration/${calibration_file}" ]] \
      || ! cmp -s "${ONLINE_CALIBRATION_STATE}/${calibration_file}" \
        "${LEARNING_ROOT}/calibration/${calibration_file}"; then
      install -m 0600 "${ONLINE_CALIBRATION_STATE}/${calibration_file}" \
        "${LEARNING_ROOT}/calibration/${calibration_file}.partial"
      mv -- "${LEARNING_ROOT}/calibration/${calibration_file}.partial" \
        "${LEARNING_ROOT}/calibration/${calibration_file}"
    fi
  fi
done

# Preserve only safety-critical SIM lineage. Empty header-only journals are intentionally skipped.
engine_run_dir="$(find "${ENGINE_STATE}/runs" -mindepth 1 -maxdepth 1 -type d -print \
  2>/dev/null | sort | tail -n 1)"
if [[ -n "${engine_run_dir}" ]]; then
  for safety_journal in simulation-execution.t6j position-updates.t6j \
    operator-commands.t6j fly-by-wire-control.t6j; do
    source_journal="${engine_run_dir}/${safety_journal}"
    if [[ -f "${source_journal}" ]] && (( $(stat -c %s "${source_journal}") > 16 )); then
      install -m 0600 "${source_journal}" "${SAFETY_LEDGER_ROOT}/${safety_journal}"
    fi
  done
fi

install -m 0600 "${ENGINE_STATE}/engine-status.json" \
  "${SESSION_SUMMARY_ROOT}/engine-status.json"
install -m 0600 "${ENGINE_STATE}/performance-session-report.json" \
  "${SESSION_SUMMARY_ROOT}/performance-session-report.json"
install -m 0600 "${TASTYCAST_STATE}/status.json" \
  "${SESSION_SUMMARY_ROOT}/tastycast-status.json"

recorder_ingress_frames="$(
  awk '$1 == "INGRESS_FRAMES" { value = $2 } END { if (value != "") print value }' \
    "${SESSION_ROOT}/recorder.log"
)"
recorder_ingress_bytes="$(
  awk '$1 == "INGRESS_BYTES" { value = $2 } END { if (value != "") print value }' \
    "${SESSION_ROOT}/recorder.log"
)"
recorder_ingress_frames_by_source="$(
  awk '$1 == "INGRESS_FRAMES_BY_SOURCE" { value = $2 } END { if (value != "") print value }' \
    "${SESSION_ROOT}/recorder.log"
)"
recorder_ingress_bytes_by_source="$(
  awk '$1 == "INGRESS_BYTES_BY_SOURCE" { value = $2 } END { if (value != "") print value }' \
    "${SESSION_ROOT}/recorder.log"
)"
if ! jq -e 'type == "object"' <<<"${recorder_ingress_frames_by_source}" >/dev/null 2>&1; then
  recorder_ingress_frames_by_source='{}'
fi
if ! jq -e 'type == "object"' <<<"${recorder_ingress_bytes_by_source}" >/dev/null 2>&1; then
  recorder_ingress_bytes_by_source='{}'
fi

jq -n \
  --arg session "${SESSION_NAME}" \
  --arg trading_date "${TRADING_DATE}" \
  --arg generated_at "$(date --iso-8601=seconds)" \
  --arg runtime_root "${SESSION_ROOT}" \
  --arg ingress_frames "${recorder_ingress_frames}" \
  --arg ingress_bytes "${recorder_ingress_bytes}" \
  --argjson ingress_frames_by_source "${recorder_ingress_frames_by_source}" \
  --argjson ingress_bytes_by_source "${recorder_ingress_bytes_by_source}" \
  --argjson peak_ram_bytes "${peak_session_bytes}" \
  --slurpfile engine "${ENGINE_STATE}/engine-status.json" \
  --slurpfile tastycast "${TASTYCAST_STATE}/status.json" \
  '{schemaVersion:1,status:"RAM_FIRST_SESSION_COMPLETE",session:$session,tradingDate:$trading_date,
    generatedAt:$generated_at,mode:"SIM",brokerWriteCapability:"NONE",
    rawRetention:"RAM_ONLY_DISCARD",forecastEvidence:"ONLINE_LEARN_THEN_DISCARD",
    transientRoot:$runtime_root,peakTransientBytes:$peak_ram_bytes,
    recorder:{applicationPayloadFrames:(if $ingress_frames == "" then null else ($ingress_frames | tonumber) end),
      applicationPayloadBytes:(if $ingress_bytes == "" then null else ($ingress_bytes | tonumber) end),
      applicationPayloadFramesBySource:$ingress_frames_by_source,
      applicationPayloadBytesBySource:$ingress_bytes_by_source,
      measurement:"APPLICATION_PAYLOAD_EXCLUDES_TLS_AND_TRANSPORT_FRAMING"},
    engine:$engine[0],tastycast:$tastycast[0]}' \
  >"${SESSION_SUMMARY_ROOT}/session-summary.json.partial"
mv -- "${SESSION_SUMMARY_ROOT}/session-summary.json.partial" \
  "${SESSION_SUMMARY_ROOT}/session-summary.json"

for calibration_file in adaptive-conformal-state.json adaptive-direction-state.json \
  adaptive-model-skill.json factor-residual-v1.json; do
  if [[ -f "${LEARNING_ROOT}/calibration/${calibration_file}" ]]; then
    sha256sum "${LEARNING_ROOT}/calibration/${calibration_file}"
  fi
done >"${SESSION_SUMMARY_ROOT}/online-learning.sha256.partial"
mv -- "${SESSION_SUMMARY_ROOT}/online-learning.sha256.partial" \
  "${SESSION_SUMMARY_ROOT}/online-learning.sha256"

case "${SESSION_ROOT}" in
  "${RUNTIME_SESSIONS_ROOT}"/*) find "${SESSION_ROOT}" -depth -delete ;;
  *) printf 'refusing to purge unexpected runtime path: %s\n' "${SESSION_ROOT}" >&2; exit 1 ;;
esac
trap - EXIT INT TERM

printf 'COMPATIBILITY_MODE=SHADOW_NO_AUTOMATIC_PROMOTION\n'
printf 'ONLINE_LEARNING=LEARN_THEN_DISCARD\n'

printf 'READ_ONLY_MARKET_SESSION=PASS\n'
printf 'SESSION=%s\n' "${SESSION_NAME}"
printf 'MARKET_SOURCE=REAL_TASTYTRADE\n'
printf 'EXECUTION_MODE=SIM\n'
printf 'BROKER_WRITE_CAPABILITY=NONE\n'
printf 'ENGINE_STATUS=%s\n' "${SESSION_SUMMARY_ROOT}/engine-status.json"
printf 'TASTYCAST_STATUS=%s\n' "${SESSION_SUMMARY_ROOT}/tastycast-status.json"
printf 'SESSION_SUMMARY=%s\n' "${SESSION_SUMMARY_ROOT}/session-summary.json"
printf 'SAFETY_LEDGER=%s\n' "${SAFETY_LEDGER_ROOT}"
printf 'UI_SOURCE=%s\n' "${PROJECTION_ROOT}/replay-view.json"
