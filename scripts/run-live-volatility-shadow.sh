#!/usr/bin/env bash

set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
readonly DURATION_SECONDS="${1:-25200}"
readonly UNDERLYING="${2:-SPY}"
readonly SAFE_SYMBOL="${UNDERLYING//\//_}"
readonly SESSION_NAME="volatility-shadow-$(date -u +%Y%m%dT%H%M%SZ)-${SAFE_SYMBOL}"
readonly RUNTIME_ROOT="${XDG_RUNTIME_DIR:-/run/user/${UID}}/tasty6"
readonly RUNTIME_SESSIONS_ROOT="${RUNTIME_ROOT}/volatility-sessions"
readonly SESSION_ROOT="${RUNTIME_SESSIONS_ROOT}/${SESSION_NAME}"
readonly BIN_DIR="${REPOSITORY_DIR}/target/release"
readonly OPERATIONS_DIR="${REPOSITORY_DIR}/data/operations"
readonly STATUS_PATH="${OPERATIONS_DIR}/volatility-shadow-status.json"
readonly LATEST_REPORT="${OPERATIONS_DIR}/volatility-report.json"
readonly SESSION_SUMMARY="${OPERATIONS_DIR}/volatility-last-session-summary.json"
readonly JOURNAL="${SESSION_ROOT}/normalized.t6j"
readonly MAXIMUM_RAM_SESSION_BYTES="$((1024 * 1024 * 1024))"

if [[ ! "${DURATION_SECONDS}" =~ ^[0-9]+$ ]] || ((DURATION_SECONDS < 180 || DURATION_SECONDS > 86400)); then
  printf 'duration must be between 180 and 86400 seconds\n' >&2
  exit 2
fi
if [[ ! "${UNDERLYING}" =~ ^[A-Za-z][A-Za-z0-9./-]{0,15}$ ]]; then
  printf 'underlying is invalid\n' >&2
  exit 2
fi
for executable in tasty6-recorder tasty6-volatility-journal tasty6-volatility; do
  if [[ ! -x "${BIN_DIR}/${executable}" ]]; then
    printf 'missing release executable: %s\n' "${BIN_DIR}/${executable}" >&2
    exit 1
  fi
done

mkdir -p -- "${RUNTIME_SESSIONS_ROOT}" "${SESSION_ROOT}/reports" "${OPERATIONS_DIR}"
if [[ "$(findmnt -no FSTYPE --target "${RUNTIME_ROOT}" 2>/dev/null || true)" != "tmpfs" ]]; then
  printf 'refusing volatility shadow: runtime root is not tmpfs\n' >&2
  exit 1
fi
chmod 0700 -- "${RUNTIME_ROOT}" "${RUNTIME_SESSIONS_ROOT}" "${SESSION_ROOT}"
exec 9>"${OPERATIONS_DIR}/volatility-shadow.lock"
if ! flock -n 9; then
  printf 'another live volatility shadow owns %s\n' "${OPERATIONS_DIR}/volatility-shadow.lock" >&2
  exit 1
fi

RECORDER_PID=''
SLEEP_PID=''
SESSION_DISCARDED=false
attempt=0
published=0
previous_frame_root=''
stop_sleep() {
  if [[ -n "${SLEEP_PID}" ]] && kill -0 "${SLEEP_PID}" 2>/dev/null; then
    kill -TERM "${SLEEP_PID}" 2>/dev/null || true
    wait "${SLEEP_PID}" 2>/dev/null || true
  fi
  SLEEP_PID=''
}
stop_recorder_bounded() {
  if [[ -n "${RECORDER_PID}" ]] && kill -0 "${RECORDER_PID}" 2>/dev/null; then
    kill -INT "${RECORDER_PID}" 2>/dev/null || true
    for _ in $(seq 1 50); do
      if ! kill -0 "${RECORDER_PID}" 2>/dev/null; then
        wait "${RECORDER_PID}" 2>/dev/null || true
        RECORDER_PID=''
        return 0
      fi
      sleep 0.2
    done
    kill -TERM "${RECORDER_PID}" 2>/dev/null || true
    for _ in $(seq 1 25); do
      if ! kill -0 "${RECORDER_PID}" 2>/dev/null; then
        wait "${RECORDER_PID}" 2>/dev/null || true
        RECORDER_PID=''
        return 0
      fi
      sleep 0.2
    done
    kill -KILL "${RECORDER_PID}" 2>/dev/null || true
    wait "${RECORDER_PID}" 2>/dev/null || true
    RECORDER_PID=''
  fi
}
cleanup() {
  stop_sleep
  stop_recorder_bounded
  if [[ "${SESSION_DISCARDED}" != true ]] && [[ -d "${SESSION_ROOT}" ]]; then
    jq -n \
      --arg session "${SESSION_NAME}" \
      --arg completed_at "$(date --iso-8601=seconds)" \
      --argjson attempts "${attempt}" \
      --argjson published "${published}" \
      '{schemaVersion:1,status:"RAM_FIRST_VOLATILITY_SESSION_DISCARDED",session:$session,
        completedAt:$completed_at,attempts:$attempts,publishedReports:$published,
        rawRetention:"RAM_ONLY_DISCARD",brokerWriteCapability:"NONE"}' \
      >"${SESSION_SUMMARY}.partial"
    mv -- "${SESSION_SUMMARY}.partial" "${SESSION_SUMMARY}"
    jq -n \
      --arg session "${SESSION_NAME}" \
      --arg checked_at "$(date --iso-8601=seconds)" \
      --argjson attempts "${attempt}" \
      --argjson published "${published}" \
      '{schemaVersion:1,status:"STOPPED_RAM_STATE_DISCARDED",
        detail:"transient volatility inputs were discarded after online processing",
        session:$session,checkedAt:$checked_at,attempts:$attempts,published:$published,
        authority:"REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY",
        brokerWriteCapability:"NONE"}' \
      >"${STATUS_PATH}.partial"
    mv -- "${STATUS_PATH}.partial" "${STATUS_PATH}"
    case "${SESSION_ROOT}" in
      "${RUNTIME_SESSIONS_ROOT}"/*) find "${SESSION_ROOT}" -depth -delete ;;
      *) printf 'refusing to purge unexpected runtime path: %s\n' "${SESSION_ROOT}" >&2; return 1 ;;
    esac
    SESSION_DISCARDED=true
  fi
}
trap cleanup EXIT INT TERM

"${BIN_DIR}/tasty6-recorder" \
  --symbol "${UNDERLYING}" \
  --max-contracts 12 \
  --max-mover-symbols 1 \
  --surface-research \
  --surface-max-expirations 4 \
  --surface-contracts-per-expiration 12 \
  --surface-minimum-dte 1 \
  --surface-maximum-dte 60 \
  --feed-aggregation-seconds 5 \
  --dynamic-mover-options=false \
  --persist-raw-captures=false \
  --duration-seconds "${DURATION_SECONDS}" \
  --data-dir "${RUNTIME_SESSIONS_ROOT}" \
  --session-name "${SESSION_NAME}" \
  >"${SESSION_ROOT}/recorder.log" 2>&1 &
RECORDER_PID="$!"
readonly RECORDER_SHUTDOWN_DEADLINE="$((SECONDS + DURATION_SECONDS + 180))"

for _ in $(seq 1 1200); do
  if [[ -s "${JOURNAL}" ]] && rg -q '^STREAM_LEVEL[[:space:]]' "${SESSION_ROOT}/recorder.log" 2>/dev/null; then
    break
  fi
  if ! kill -0 "${RECORDER_PID}" 2>/dev/null; then
    wait "${RECORDER_PID}"
    exit 1
  fi
  sleep 0.1
done
if [[ ! -s "${JOURNAL}" ]]; then
  printf 'surface recorder did not publish a normalized journal\n' >&2
  exit 1
fi

while kill -0 "${RECORDER_PID}" 2>/dev/null; do
  if ((SECONDS >= RECORDER_SHUTDOWN_DEADLINE)); then
    printf 'surface recorder exceeded its bounded shutdown deadline; stopping it\n' >&2
    stop_recorder_bounded
    break
  fi
  attempt="$((attempt + 1))"
  session_bytes="$(du -s -B1 "${SESSION_ROOT}" 2>/dev/null | awk '{print $1}')"
  if [[ ! "${session_bytes}" =~ ^[0-9]+$ ]] \
    || ((session_bytes > MAXIMUM_RAM_SESSION_BYTES)); then
    printf 'volatility RAM session exceeded its %s-byte hard limit (%s); failing closed\n' \
      "${MAXIMUM_RAM_SESSION_BYTES}" "${session_bytes:-unknown}" >&2
    exit 1
  fi
  frame="$(date -u +%Y%m%dT%H%M%SZ)"
  frame_root="${SESSION_ROOT}/reports/${frame}"
  input_path="${frame_root}/volatility-input.json"
  report_path="${frame_root}/volatility-report.json"
  projection_path="${frame_root}/forecast-projection.json"
  mkdir -p -- "${frame_root}"
  FORECAST_ARGS=()
  if curl --fail --silent --max-time 3 http://127.0.0.1:4175/projection-api/view \
    --output "${projection_path}.partial" \
    && jq -e --arg symbol "${UNDERLYING}" '
      .symbol == $symbol
      and (.predictionId | type == "string")
      and (.snapshotId | type == "string")
      and (.decisionTimestamp | type == "string")
      and (.forecast | type == "array" and length > 0)
      and .liveControl.brokerWriteCapability == "NONE"
    ' "${projection_path}.partial" >/dev/null; then
    mv -- "${projection_path}.partial" "${projection_path}"
    FORECAST_ARGS=(--forecast-projection "${projection_path}")
  else
    rm -f -- "${projection_path}.partial"
  fi
  status='WARMING'
  detail='insufficient causal surface history'
  if "${BIN_DIR}/tasty6-volatility-journal" "${JOURNAL}" \
    --underlying "${UNDERLYING}" \
    --return-interval-seconds 5 \
    --minimum-return-observations 20 \
    --minimum-vov-observations 10 \
    --maximum-quote-age-seconds 15 \
    "${FORECAST_ARGS[@]}" \
    --output "${input_path}" \
    >"${frame_root}/adapter.log" 2>&1 \
    && "${BIN_DIR}/tasty6-volatility" "${input_path}" --output "${report_path}" \
      >"${frame_root}/engine.log" 2>&1; then
    install -m 0600 "${report_path}" "${LATEST_REPORT}.partial"
    mv -- "${LATEST_REPORT}.partial" "${LATEST_REPORT}"
    published="$((published + 1))"
    status='PUBLISHED'
    detail='fresh read-only volatility evidence published atomically'
  else
    rm -f -- "${input_path}" "${report_path}"
  fi
  jq -n \
    --arg status "${status}" \
    --arg detail "${detail}" \
    --arg session "${SESSION_NAME}" \
    --arg journal "${JOURNAL}" \
    --arg checked_at "$(date --iso-8601=seconds)" \
    --argjson attempts "${attempt}" \
    --argjson published "${published}" \
    '{schemaVersion:1,status:$status,detail:$detail,session:$session,journal:$journal,checkedAt:$checked_at,attempts:$attempts,published:$published,authority:"REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY",brokerWriteCapability:"NONE"}' \
    >"${STATUS_PATH}.partial"
  mv -- "${STATUS_PATH}.partial" "${STATUS_PATH}"
  if [[ -n "${previous_frame_root}" ]] && [[ -d "${previous_frame_root}" ]]; then
    case "${previous_frame_root}" in
      "${SESSION_ROOT}/reports/"*) find "${previous_frame_root}" -depth -delete ;;
      *) printf 'refusing to purge unexpected volatility frame: %s\n' \
        "${previous_frame_root}" >&2; exit 1 ;;
    esac
  fi
  previous_frame_root="${frame_root}"
  sleep 60 &
  SLEEP_PID="$!"
  wait "${SLEEP_PID}" || true
  SLEEP_PID=''
done

if [[ -n "${RECORDER_PID}" ]]; then
  wait "${RECORDER_PID}"
  RECORDER_PID=''
fi
cleanup
