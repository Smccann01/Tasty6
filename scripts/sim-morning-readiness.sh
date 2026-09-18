#!/usr/bin/env bash

set -uo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
readonly RUNTIME_ROOT="${XDG_RUNTIME_DIR:-/run/user/${UID}}/tasty6"
readonly PROJECTION="${RUNTIME_ROOT}/projections/replay-view.json"
readonly MINIMUM_FREE_BYTES="${TASTY6_MINIMUM_FREE_BYTES:-21474836480}"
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

for executable in \
  tasty6-recorder \
  tasty6-session-engine \
  tasty6-projection-server \
  tasty6-option-model \
  tasty6-candidate-stream \
  tasty6-sim-exchange \
  tasty6-positions \
  tasty6-journal; do
  if [[ -x "${REPOSITORY_DIR}/target/release/${executable}" ]]; then
    pass "release executable exists: ${executable}"
  else
    fail "release executable is missing: ${executable}"
  fi
done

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

if curl --fail --silent --show-error --max-time 3 \
  http://127.0.0.1:4175/projection-api/health \
  | jq -e '.status == "HEALTHY" and .authority == "READ_ONLY_PROJECTION"' >/dev/null 2>&1; then
  pass "read-only projection server is healthy"
else
  fail "read-only projection server health check failed"
fi

if [[ -f "${PROJECTION}" ]] \
  && jq -e '
    .operatingContext.executionMode == "SIM"
    and .liveControl.brokerWriteCapability == "NONE"
    and .liveControl.gatewayState == "UNAVAILABLE"
    and .liveControl.armEndpoint == null
  ' "${PROJECTION}" >/dev/null 2>&1; then
  pass "published UI authority is SIM-only and broker-write locked"
else
  fail "published UI authority is not safely SIM-only"
fi

if ! pgrep -f '[/]tasty6-live-gateway' >/dev/null 2>&1; then
  pass "live broker gateway is not running"
else
  fail "live broker gateway is running"
fi

recorder_count="$(pgrep -fc "^${REPOSITORY_DIR}/target/release/tasty6-recorder( |$)" 2>/dev/null || true)"
if [[ "${recorder_count}" == "0" ]]; then
  pass "no competing recorder process is running"
else
  fail "a recorder process is already running (${recorder_count:-unknown})"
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
if [[ -n "${latest_log}" ]]; then
  pass "latest production read-only smoke authenticated from keyring and completed cleanly"
else
  warn "no recent clean production read-only smoke evidence was found"
fi

infrastructure_failures="${failures}"
simulation_state="UNSPECIFIED"
if [[ -f "${PROJECTION}" ]]; then
  simulation_state="$(jq -r '.availability.simulation // "UNSPECIFIED"' "${PROJECTION}" 2>/dev/null || printf 'INVALID')"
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
