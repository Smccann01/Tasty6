#!/usr/bin/env bash

set -uo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
readonly RUNTIME_ROOT="${XDG_RUNTIME_DIR:-/run/user/${UID}}/tasty6"
readonly PROJECTION_HEALTH_ENDPOINT="http://127.0.0.1:4175/projection-api/health"
readonly PROJECTION_VIEW_ENDPOINT="http://127.0.0.1:4175/projection-api/view"
readonly MINIMUM_FREE_BYTES="${TASTY6_MINIMUM_FREE_BYTES:-21474836480}"
readonly MINIMUM_RUNTIME_BYTES="${TASTY6_MINIMUM_RUNTIME_BYTES:-2147483648}"
readonly MODE="${1:---strict}"
failures=0
warnings=0

if [[ "${MODE}" != "--strict" && "${MODE}" != "--infrastructure-only" ]]; then
  printf 'usage: %s [--strict|--infrastructure-only]\n' "$0" >&2
  exit 2
fi

pass() {
  printf 'PASS  %s\n' "$1"
}

fail() {
  printf 'FAIL  %s\n' "$1" >&2
  failures=$((failures + 1))
}

warn() {
  printf 'WARN  %s\n' "$1" >&2
  warnings=$((warnings + 1))
}

printf 'TASTY 6 SIM MORNING READINESS\n'
printf 'checked_at  %s\n' "$(date --iso-8601=seconds)"
printf 'mode        %s\n\n' "${MODE#--}"

if [[ "$(timedatectl show -p NTPSynchronized --value 2>/dev/null)" == "yes" ]]; then
  pass "system clock is NTP synchronized"
else
  fail "system clock is not NTP synchronized"
fi

if [[ "$(loginctl show-user "${USER}" -p Linger --value 2>/dev/null)" == "yes" ]]; then
  pass "user services survive logout"
else
  fail "user lingering is disabled"
fi

if busctl --user call \
  org.freedesktop.secrets \
  /org/freedesktop/secrets \
  org.freedesktop.DBus.Peer Ping >/dev/null 2>&1; then
  pass "GNOME Secret Service is reachable"
else
  fail "GNOME Secret Service is unavailable"
fi

available_bytes="$(df -B1 --output=avail "${REPOSITORY_DIR}" 2>/dev/null | tail -n 1 | tr -d ' ')"
if [[ "${available_bytes}" =~ ^[0-9]+$ ]] && ((available_bytes >= MINIMUM_FREE_BYTES)); then
  pass "free space is at least ${MINIMUM_FREE_BYTES} bytes (${available_bytes} available)"
else
  fail "free space is below ${MINIMUM_FREE_BYTES} bytes (${available_bytes:-unknown} available)"
fi

runtime_filesystem="$(findmnt -no FSTYPE --target "${RUNTIME_ROOT}" 2>/dev/null || true)"
runtime_available="$(df -B1 --output=avail "${RUNTIME_ROOT}" 2>/dev/null | tail -n 1 | tr -d ' ')"
if [[ "${runtime_filesystem}" == "tmpfs" ]] \
  && [[ "${runtime_available}" =~ ^[0-9]+$ ]] \
  && ((runtime_available >= MINIMUM_RUNTIME_BYTES)); then
  pass "RAM-first runtime is tmpfs with at least ${MINIMUM_RUNTIME_BYTES} bytes available"
else
  fail "RAM-first runtime is unavailable (fs=${runtime_filesystem:-unknown} bytes=${runtime_available:-unknown})"
fi

for executable in \
  tasty6-recorder \
  tasty6-forecast-sidecar \
  tasty6-live-state \
  tasty6-session-engine \
  tasty6-trade-qualification-sidecar \
  tasty6-projection-server \
  tasty6-learning-compiler \
  tasty6-compatibility-qualify \
  tasty6-storage-controller \
  tasty6-option-model \
  tasty6-candidate-stream \
  tasty6-sim-exchange \
  tasty6-positions \
  tasty6-journal \
  tasty6-volatility-journal \
  tasty6-volatility; do
  if [[ -x "${REPOSITORY_DIR}/target/release/${executable}" ]]; then
    pass "release executable exists: ${executable}"
  else
    fail "release executable is missing: ${executable}"
  fi
done

if grep -aFq 'FAST_WAVE_MAGAZINE_ZSTD_V1' \
  "${REPOSITORY_DIR}/target/release/tasty6-session-engine" 2>/dev/null; then
  pass "release engine contains compressed fast-magazine evidence"
else
  fail "release engine does not contain compressed fast-magazine evidence"
fi

if grep -aFq 'TASTYCAST_SIM_LEARNING_V1' \
  "${REPOSITORY_DIR}/target/release/tasty6-forecast-sidecar" 2>/dev/null \
  && grep -aFq 'SIM_ONLY_VETO_OR_REWEIGHT_NO_RISK_INCREASE' \
    "${REPOSITORY_DIR}/target/release/tasty6-forecast-sidecar" 2>/dev/null \
  && "${REPOSITORY_DIR}/target/release/tasty6-session-engine" --help 2>/dev/null \
    | rg -q -- '--trade-learner-shadow'; then
  pass "release binaries contain the bounded replay-learner SIM lane"
else
  fail "release binaries do not contain the bounded replay-learner SIM lane"
fi

if grep -aFq 'TASTY6_FAST_HIERARCHICAL_MIRROR_EXPLORATION_V2_RAM_ONLY' \
  "${REPOSITORY_DIR}/target/release/tasty6-session-engine" 2>/dev/null \
  && grep -aFq 'TASTY6_EVIDENCE_WEIGHTED_MULTI_HORIZON_V2' \
    "${REPOSITORY_DIR}/target/release/tasty6-session-engine" 2>/dev/null \
  && rg -q 'CONTRACTS_PER_ROOT:-8' \
    "${REPOSITORY_DIR}/scripts/run-read-only-market-session.sh"; then
  pass "release engine contains RAM-only fast hierarchical mirror exploration"
else
  fail "release engine is missing RAM-only fast hierarchical mirror exploration"
fi

trade_shadow="${REPOSITORY_DIR}/data/learning/trade-multi-learner-shadow.json"
today="$(TZ=America/Chicago date +%F)"
if [[ -f "${trade_shadow}" ]] \
  && jq -e --arg today "${today}" '
    .schemaVersion == 2
    and .trainedThrough < $today
    and .authority == "SHADOW_ONLY_NO_EXECUTION_AUTHORITY"
  ' "${trade_shadow}" >/dev/null 2>&1 \
  && rg -q -- '--trade-learner-shadow' \
    "${REPOSITORY_DIR}/scripts/run-read-only-market-session.sh"; then
  pass "prior-day structure recommendations are wired to the counterfactual SIM lane"
else
  fail "prior-day structure recommendations are missing, stale, or not wired"
fi

if rg -q -- '--persist-raw-captures=false' \
  "${REPOSITORY_DIR}/scripts/run-read-only-market-session.sh" \
  && rg -q -- '--persist-evidence=false' \
    "${REPOSITORY_DIR}/scripts/run-read-only-market-session.sh" \
  && rg -q -- '--persist-research-evidence=false' \
    "${REPOSITORY_DIR}/scripts/run-read-only-market-session.sh" \
  && rg -q -- '--exploration-policy-file' \
    "${REPOSITORY_DIR}/scripts/run-read-only-market-session.sh"; then
  pass "market session is configured for online learn, compact policy, then discard"
else
  fail "market session is not configured for RAM-first evidence suppression"
fi

if rg -q -- '--dynamic-mover-options=true' \
  "${REPOSITORY_DIR}/scripts/run-read-only-market-session.sh" \
  && rg -q -- '--max-option-roots.*OPTION_ROOT_LIMIT' \
    "${REPOSITORY_DIR}/scripts/run-read-only-market-session.sh" \
  && rg -q -- '--max-mover-symbols.*DISCOVERY_SYMBOL_LIMIT' \
    "${REPOSITORY_DIR}/scripts/run-read-only-market-session.sh" \
  && rg -q -- '--feed-aggregation-seconds 1' \
    "${REPOSITORY_DIR}/scripts/run-read-only-market-session.sh" \
  && rg -q -- '--discovery-sample-ms 5000' \
    "${REPOSITORY_DIR}/scripts/run-read-only-market-session.sh" \
  && "${REPOSITORY_DIR}/target/release/tasty6-recorder" --help 2>/dev/null \
    | rg -q -- '--max-option-roots'; then
  pass "mover discovery is broad while option data remains dynamically bounded"
else
  fail "bounded multi-symbol mover and option discovery is not wired"
fi

if [[ -d "${REPOSITORY_DIR}/ui/node_modules" ]] \
  && [[ -f "${REPOSITORY_DIR}/ui/package-lock.json" ]]; then
  pass "locked UI dependencies are installed"
else
  fail "UI dependencies are missing"
fi

for service in tasty6-ui.service tasty6-projection.service; do
  if systemctl --user is-enabled --quiet "${service}" \
    && systemctl --user is-active --quiet "${service}"; then
    pass "${service} is enabled and active"
  else
    fail "${service} is not enabled and active"
  fi
done

if systemctl --user is-enabled --quiet tasty6-volatility-shadow.service; then
  pass "tasty6-volatility-shadow.service is enabled for ordered session startup"
else
  fail "tasty6-volatility-shadow.service is not enabled"
fi

for service in tasty6-market-session.service tasty6-volatility-shadow.service; do
  accounting="$(systemctl --user show "${service}" \
    -p IPAccounting -p IOAccounting -p MemorySwapMax --value 2>/dev/null | tr '\n' ' ')"
  if [[ "${accounting}" == *"yes"* ]] && [[ "${accounting}" == *"0"* ]]; then
    pass "${service} has network/I/O accounting and swap disabled"
  else
    fail "${service} RAM/network accounting policy is not installed (${accounting:-unknown})"
  fi
done

projection_health="$(curl --fail --silent --show-error --max-time 3 \
  "${PROJECTION_HEALTH_ENDPOINT}" 2>/dev/null || true)"
projection_transport="$(jq -r '.transport // "UNAVAILABLE"' \
  <<<"${projection_health}" 2>/dev/null || printf 'UNAVAILABLE')"
if jq -e '
  .status == "HEALTHY"
  and .authority == "READ_ONLY_PROJECTION"
  and (.transport == "UNIX_SOCKET_MEMORY" or .transport == "MEMORY_UNAVAILABLE_FAIL_CLOSED")
' <<<"${projection_health}" >/dev/null 2>&1; then
  pass "read-only projection server is healthy"
else
  fail "read-only projection server health check failed"
fi

projection_json="$(curl --fail --silent --show-error --max-time 3 \
  "${PROJECTION_VIEW_ENDPOINT}" 2>/dev/null || true)"
if jq -e '
    .operatingContext.executionMode == "SIM"
    and .liveControl.brokerWriteCapability == "NONE"
    and .liveControl.gatewayState == "UNAVAILABLE"
    and .liveControl.armEndpoint == null
  ' <<<"${projection_json}" >/dev/null 2>&1; then
  pass "published UI authority is SIM-only and broker-write locked"
elif [[ "${MODE}" == "--infrastructure-only" ]] \
  && [[ "${projection_transport}" == "MEMORY_UNAVAILABLE_FAIL_CLOSED" ]]; then
  pass "projection authority is fail-closed while awaiting the session RAM owner"
else
  fail "published UI authority is not safely SIM-only"
fi

if ! pgrep -f '[/]tasty6-live-gateway' >/dev/null 2>&1; then
  pass "live broker gateway is not running"
else
  fail "live broker gateway is running"
fi

recorder_count=0
surface_recorder_count=0
while read -r recorder_pid; do
  [[ -n "${recorder_pid}" ]] || continue
  if tr '\0' '\n' < "/proc/${recorder_pid}/cmdline" 2>/dev/null \
    | grep -Fxq -- '--surface-research'; then
    surface_recorder_count=$((surface_recorder_count + 1))
  else
    recorder_count=$((recorder_count + 1))
  fi
done < <(pgrep -f "^${REPOSITORY_DIR}/target/release/tasty6-recorder( |$)" 2>/dev/null || true)

if [[ "${recorder_count}" == "0" ]]; then
  if ((surface_recorder_count > 0)); then
    pass "no competing market recorder is running (${surface_recorder_count} isolated surface recorder active)"
  else
    pass "no competing recorder process is running"
  fi
elif [[ "${recorder_count}" == "1" ]] \
  && systemctl --user is-active --quiet tasty6-market-session.service; then
  pass "one recorder belongs to the managed market session"
else
  fail "a competing market recorder process is already running (${recorder_count})"
fi

if command -v gsettings >/dev/null 2>&1; then
  ac_sleep="$(gsettings get org.gnome.settings-daemon.plugins.power sleep-inactive-ac-type 2>/dev/null || true)"
  if [[ "${ac_sleep}" == "'nothing'" ]]; then
    pass "automatic AC suspend is disabled"
  else
    fail "automatic AC suspend setting is ${ac_sleep:-unknown}"
  fi
fi

if systemctl --user is-enabled --quiet tasty6-market-session.timer; then
  pass "weekday market-session timer is enabled"
else
  fail "weekday market-session timer is not enabled"
fi

latest_ram_summary="$(
  find "${REPOSITORY_DIR}/data/operations/session-summaries" -mindepth 2 -maxdepth 2 \
    -name session-summary.json -type f -printf '%T@ %p\n' 2>/dev/null \
    | sort -nr | head -n 1 | cut -d' ' -f2-
)"
latest_log="$(
  find "${REPOSITORY_DIR}/data/live-read-only" -mindepth 2 -maxdepth 2 \
    -name recorder.log -type f -printf '%T@ %p\n' 2>/dev/null \
    | sort -nr \
    | cut -d' ' -f2- \
    | while read -r candidate; do
        if rg -q '^AUTH[[:space:]]+KEYRING$' "${candidate}" \
          && rg -q '^STREAM_LEVEL[[:space:]]+api$' "${candidate}" \
          && rg -q '^JOURNAL[[:space:]]+HEALTHY$' "${candidate}"; then
          printf '%s\n' "${candidate}"
          break
        fi
      done
)"
if [[ -n "${latest_ram_summary}" ]] \
  && jq -e '.status == "RAM_FIRST_SESSION_COMPLETE" and .brokerWriteCapability == "NONE"' \
    "${latest_ram_summary}" >/dev/null 2>&1; then
  pass "latest RAM-first session completed with broker writes disabled"
elif [[ -n "${latest_log}" ]]; then
  pass "latest production read-only smoke authenticated from keyring and completed cleanly"
else
  warn "no recent clean production read-only smoke evidence was found"
fi

infrastructure_failures="${failures}"
simulation_state="UNSPECIFIED"
if [[ -n "${projection_json}" ]]; then
  simulation_state="$(jq -r '.availability.simulation // "UNSPECIFIED"' \
    <<<"${projection_json}" 2>/dev/null || printf 'INVALID')"
fi
if [[ "${simulation_state}" == "ACTIVE_SIMULATION_EXECUTION" ]]; then
  pass "prediction-driven simulated order/fill/position loop is active"
  strict_result="PASS"
else
  strict_result="BLOCKED"
  if [[ "${MODE}" == "--strict" ]]; then
    fail "prediction-driven simulated execution is not connected (${simulation_state})"
  else
    warn "market session will run in forecast-observation mode; simulated execution is not connected (${simulation_state})"
  fi
fi

printf '\nScheduled session:\n'
systemctl --user list-timers tasty6-market-session.timer --all --no-pager 2>/dev/null || true

printf '\nSIM_MORNING_INFRASTRUCTURE=%s\n' "$([[ ${infrastructure_failures} -eq 0 ]] && printf PASS || printf FAIL)"
printf 'PREDICTION_DRIVEN_SIM_EXECUTION=%s\n' "${strict_result}"
printf 'BROKER_WRITE_CAPABILITY=NONE\n'
printf 'WARNINGS=%s\n' "${warnings}"

if ((failures > 0)); then
  exit 1
fi
