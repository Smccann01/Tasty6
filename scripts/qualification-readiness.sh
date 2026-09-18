#!/usr/bin/env bash

set -uo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
readonly TIMER_UNIT="${1:-tasty6-qualification-20260916.timer}"
readonly SERVICE_UNIT="${TIMER_UNIT%.timer}.service"
readonly MINIMUM_FREE_BYTES="${TASTY6_MINIMUM_FREE_BYTES:-21474836480}"
failures=0

pass() {
  printf 'PASS  %s\n' "$1"
}

fail() {
  printf 'FAIL  %s\n' "$1" >&2
  failures=$((failures + 1))
}

if [[ "$(systemctl --user is-enabled "${TIMER_UNIT}" 2>/dev/null)" == "enabled" ]]; then
  pass "persistent qualification timer is enabled"
else
  fail "persistent qualification timer is not enabled"
fi

if [[ "$(systemctl --user is-active "${TIMER_UNIT}" 2>/dev/null)" == "active" ]]; then
  pass "qualification timer is active"
else
  fail "qualification timer is not active"
fi

if [[ "$(systemctl --user show "${SERVICE_UNIT}" -p TimeoutStartUSec --value 2>/dev/null)" == "infinity" ]]; then
  pass "qualification service has no start-time limit"
else
  fail "qualification service may be killed by a start timeout"
fi

if [[ "$(loginctl show-user "${USER}" -p Linger --value 2>/dev/null)" == "yes" ]]; then
  pass "user service manager survives logout"
else
  fail "user lingering is disabled"
fi

if [[ "$(timedatectl show -p NTPSynchronized --value 2>/dev/null)" == "yes" ]]; then
  pass "system clock is NTP synchronized"
else
  fail "system clock is not NTP synchronized"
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
  tasty6-session-audit \
  tasty6-journal \
  tasty6-replay \
  tasty6-movers; do
  if [[ -x "${REPOSITORY_DIR}/target/release/${executable}" ]]; then
    pass "release executable exists: ${executable}"
  else
    fail "release executable is missing: ${executable}"
  fi
done

for script in \
  qualify-build1-session.sh \
  qualify-build2a-replay.sh \
  qualify-build2b-replay.sh \
  qualify-build3-movers.sh; do
  if [[ -x "${REPOSITORY_DIR}/scripts/${script}" ]] \
    && bash -n "${REPOSITORY_DIR}/scripts/${script}"; then
    pass "qualification script is executable and parses: ${script}"
  else
    fail "qualification script is missing, not executable, or invalid: ${script}"
  fi
done

recorder_count="$(pgrep -fc "^${REPOSITORY_DIR}/target/release/tasty6-recorder( |$)" 2>/dev/null || true)"
if [[ "${recorder_count}" =~ ^[0-9]+$ ]] && ((recorder_count <= 1)); then
  pass "recorder process count is safe (${recorder_count})"
else
  fail "multiple recorder processes are running (${recorder_count:-unknown})"
fi

if command -v gsettings >/dev/null 2>&1; then
  ac_sleep="$(gsettings get org.gnome.settings-daemon.plugins.power sleep-inactive-ac-type 2>/dev/null || true)"
  if [[ "${ac_sleep}" == "'nothing'" ]]; then
    pass "automatic AC suspend is disabled"
  else
    fail "automatic AC suspend setting is ${ac_sleep:-unknown}"
  fi
fi

printf '\nTimer schedule:\n'
systemctl --user list-timers "${TIMER_UNIT}" --all --no-pager || true

printf '\nRelease fingerprints:\n'
for executable in tasty6-recorder tasty6-replay tasty6-movers; do
  if [[ -f "${REPOSITORY_DIR}/target/release/${executable}" ]]; then
    sha256sum "${REPOSITORY_DIR}/target/release/${executable}"
  fi
done

if ((failures > 0)); then
  printf '\nREADINESS FAIL (%s checks failed)\n' "${failures}" >&2
  exit 1
fi
printf '\nREADINESS PASS\n'
