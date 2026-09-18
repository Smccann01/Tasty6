#!/usr/bin/env bash

set -Eeuo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
readonly ENVIRONMENT="${1:-prod}"
readonly UI_PUBLIC="${REPOSITORY_DIR}/ui/public"
readonly CURRENT_PROJECTION="${UI_PUBLIC}/replay-view.json"
readonly GATEWAY="${REPOSITORY_DIR}/target/release/tasty6-live-gateway"
readonly PUBLISHED_AT="$(date -u +%Y%m%dT%H%M%SZ)"
readonly HISTORY_DIR="${REPOSITORY_DIR}/data/ui-history/live-account/${PUBLISHED_AT}"

if [[ "${ENVIRONMENT}" != "prod" && "${ENVIRONMENT}" != "cert" ]]; then
  printf 'environment must be prod or cert\n' >&2
  exit 2
fi
if [[ ! -x "${GATEWAY}" ]]; then
  printf 'missing release gateway: %s\n' "${GATEWAY}" >&2
  exit 1
fi
if [[ ! -f "${CURRENT_PROJECTION}" ]]; then
  printf 'current UI projection is missing: %s\n' "${CURRENT_PROJECTION}" >&2
  exit 1
fi

exec 9>"${REPOSITORY_DIR}/data/qualification/live-position-refresh.lock"
if ! flock -n 9; then
  printf 'another live-position refresh is already running\n' >&2
  exit 1
fi

temporary_dir="$(mktemp -d)"
cleanup() {
  rm -rf -- "${temporary_dir}"
}
trap cleanup EXIT INT TERM
readonly CANDIDATE="${temporary_dir}/replay-view.json"

"${GATEWAY}" project-live-positions \
  "${CURRENT_PROJECTION}" \
  --environment "${ENVIRONMENT}" \
  --output "${CANDIDATE}"

if [[ "$(jq -r '.provenance.dataState' "${CANDIDATE}")" != "HYBRID_READ_ONLY" ]] \
  || [[ "$(jq -r '.liveControl.brokerWriteCapability' "${CANDIDATE}")" != "NONE" ]] \
  || [[ "$(jq -r '.operatingContext.executionMode' "${CANDIDATE}")" != "SIM" ]]; then
  printf 'candidate projection failed the read-only publication boundary\n' >&2
  exit 1
fi

mkdir -p -- "${HISTORY_DIR}"
install -m 0444 "${CURRENT_PROJECTION}" "${HISTORY_DIR}/replay-view.json"
install -m 0444 "${CANDIDATE}" "${CURRENT_PROJECTION}.partial"
mv -- "${CURRENT_PROJECTION}.partial" "${CURRENT_PROJECTION}"

if systemctl --user is-active --quiet tasty6-ui.service; then
  systemctl --user restart tasty6-ui.service
fi

printf 'LIVE_POSITION_REFRESH=PASS\n'
printf 'ENVIRONMENT=%s\n' "${ENVIRONMENT^^}"
printf 'LIVE_POSITIONS=%s\n' "$(jq '[.positions[] | select(.source == "LIVE")] | length' "${CURRENT_PROJECTION}")"
printf 'BROKER_WRITE_CAPABILITY=NONE\n'
printf 'ARCHIVE=%s\n' "${HISTORY_DIR}/replay-view.json"
