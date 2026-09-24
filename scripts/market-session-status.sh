#!/usr/bin/env bash

set -uo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
readonly RUNTIME_PROJECTION="${XDG_RUNTIME_DIR:-/run/user/${UID}}/tasty6/projections/replay-view.json"
readonly STATIC_PROJECTION="${REPOSITORY_DIR}/ui/public/replay-view.json"
PROJECTION="${STATIC_PROJECTION}"
if [[ -f "${RUNTIME_PROJECTION}" ]]; then
  PROJECTION="${RUNTIME_PROJECTION}"
fi
readonly PROJECTION

printf 'TASTY 6 MARKET SESSION STATUS\n'
printf 'checked_at        %s\n' "$(date --iso-8601=seconds)"
printf 'timer             %s\n' "$(systemctl --user is-active tasty6-market-session.timer 2>/dev/null || true)"
printf 'session_service   %s\n' "$(systemctl --user is-active tasty6-market-session.service 2>/dev/null || true)"
printf 'ui_service        %s\n' "$(systemctl --user is-active tasty6-ui.service 2>/dev/null || true)"
printf 'projection        %s\n' "$(systemctl --user is-active tasty6-projection.service 2>/dev/null || true)"
printf 'recorder_count    %s\n' "$(pgrep -fc "^${REPOSITORY_DIR}/target/release/tasty6-recorder( |$)" 2>/dev/null || true)"
printf 'session_engines   %s\n' "$(pgrep -fc "^${REPOSITORY_DIR}/target/release/tasty6-session-engine( |$)" 2>/dev/null || true)"
printf 'live_gateways     %s\n' "$(pgrep -fc "^${REPOSITORY_DIR}/target/release/tasty6-live-gateway( |$)" 2>/dev/null || true)"
printf 'projection_source %s\n' "${PROJECTION}"

if [[ -f "${PROJECTION}" ]]; then
  jq -r '
    "data_state        \(.provenance.dataState)",
    "connection        \(.operatingContext.connectionState)",
    "execution_mode    \(.operatingContext.executionMode)",
    "simulation        \(.availability.simulation // "UNSPECIFIED")",
    "market_data       \(.availability.marketData)",
    "prediction        \(.availability.prediction)",
    "options           \(.availability.options)",
    "spreads           \(.availability.spreads)",
    "positions         \(.availability.positions)",
    "broker_write      \(.liveControl.brokerWriteCapability)",
    "generated_at      \(.provenance.generatedAt)"
  ' "${PROJECTION}"
fi

printf '\nNext activation:\n'
systemctl --user list-timers tasty6-market-session.timer --all --no-pager 2>/dev/null || true

printf '\nRecent service log:\n'
journalctl --user-unit tasty6-market-session.service -n 20 --no-pager 2>/dev/null || true
