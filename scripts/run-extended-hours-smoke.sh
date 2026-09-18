#!/usr/bin/env bash

set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
readonly DURATION_SECONDS="${1:-120}"
readonly SYMBOL="${2:-SPY}"
readonly SAFE_SYMBOL="${SYMBOL//\//_}"
readonly SESSION_NAME="extended-$(date -u +%Y%m%dT%H%M%SZ)-${SAFE_SYMBOL}"
readonly SESSION_DIR="${REPOSITORY_DIR}/data/extended-hours/${SESSION_NAME}"
readonly REPLAY_DIR="${SESSION_DIR}/replay"
readonly MOVERS_DIR="${SESSION_DIR}/movers"
readonly BINARY_DIR="${REPOSITORY_DIR}/target/release"
readonly PROJECTION="${SESSION_DIR}/authoritative-ui-view.json"
readonly MOVER_SYMBOLS="$(awk '{ sub(/#.*/, ""); for (i = 1; i <= NF; ++i) print $i }' "${REPOSITORY_DIR}/config/mover-universe.txt" | paste -sd, -)"

if [[ ! "${DURATION_SECONDS}" =~ ^[0-9]+$ ]] || ((DURATION_SECONDS < 30 || DURATION_SECONDS > 900)); then
  printf 'duration must be between 30 and 900 seconds\n' >&2
  exit 2
fi

for executable in tasty6-recorder tasty6-replay tasty6-movers tasty6-journal; do
  if [[ ! -x "${BINARY_DIR}/${executable}" ]]; then
    printf 'missing release executable: %s\n' "${BINARY_DIR}/${executable}" >&2
    exit 1
  fi
done

mkdir -p "${SESSION_DIR}"

"${BINARY_DIR}/tasty6-recorder" \
  --symbol "${SYMBOL}" \
  --max-contracts 4 \
  --duration-seconds "${DURATION_SECONDS}" \
  --data-dir "${REPOSITORY_DIR}/data/extended-hours" \
  --session-name "${SESSION_NAME}" \
  --require-overnight-permitted \
  | tee "${SESSION_DIR}/recorder.log"

"${BINARY_DIR}/tasty6-journal" verify "${SESSION_DIR}/raw.t6j"
"${BINARY_DIR}/tasty6-journal" verify "${SESSION_DIR}/normalized.t6j"

"${BINARY_DIR}/tasty6-replay" raw "${SESSION_DIR}/raw.t6j" \
  --output-dir "${REPLAY_DIR}" \
  --symbol "${SYMBOL}" \
  --max-contracts 4 \
  --mover-symbols "${MOVER_SYMBOLS}" \
  --speed max

"${BINARY_DIR}/tasty6-movers" compute "${REPLAY_DIR}" \
  --output-dir "${MOVERS_DIR}" \
  --symbols "${MOVER_SYMBOLS}" \
  --windows 60,300,900,23400

"${BINARY_DIR}/tasty6-replay" project-ui "${REPLAY_DIR}" \
  --symbol "${SYMBOL}" \
  --movers-journal "${MOVERS_DIR}/movers.t6j" \
  --output "${PROJECTION}"

market_events="$(
  "${BINARY_DIR}/tasty6-journal" dump "${REPLAY_DIR}/canonical.t6j" \
    | rg -c $'\tMARKET_(QUOTE|TRADE)\t' || true
)"
market_events="${market_events:-0}"

python3 - "${PROJECTION}" "${market_events}" <<'PY'
import json
import sys

projection_path, market_events_text = sys.argv[1:]
with open(projection_path, encoding="utf-8") as source:
    view = json.load(source)

failures = []
if view.get("provenance", {}).get("dataState") != "REPLAY":
    failures.append("projection is not read-only replay authority")
if len(view.get("actual") or []) < 1:
    failures.append("projection has no authoritative underlying price point")
if view.get("forecast"):
    failures.append("projection unexpectedly contains forecasts")
if view.get("contracts"):
    failures.append("projection unexpectedly contains option candidates")
if view.get("spreads"):
    failures.append("projection unexpectedly contains spread candidates")
if int(market_events_text) < 1:
    failures.append("DXLink produced no underlying quote/trade event")
if view.get("operatingContext", {}).get("marketHours") != "EXTENDED" \
        or "eligible" not in (view.get("marketState") or "").lower():
    failures.append("equity metadata did not confirm extended-hours eligibility")
movers = view.get("movers") or []
if not movers:
    failures.append("bounded discovery universe produced no fresh mover rows")
for direction in ("UP", "DOWN"):
    ranks = [item.get("rank") for item in movers if item.get("direction") == direction]
    if len(ranks) != len(set(ranks)):
        failures.append(f"{direction} mover ranks are not unique in the latest frame")
if any(item.get("direction") not in ("UP", "DOWN") for item in movers):
    failures.append("projection exposed a flat or ambiguous mover row")

if failures:
    raise SystemExit("; ".join(failures))
PY

publish_projection() {
  local destination="$1"
  local partial="${destination}.partial"
  install -m 0444 "${PROJECTION}" "${partial}"
  mv -f "${partial}" "${destination}"
}

publish_projection "${REPOSITORY_DIR}/ui/public/replay-view.json"
if [[ -d "${REPOSITORY_DIR}/ui/dist" ]]; then
  publish_projection "${REPOSITORY_DIR}/ui/dist/replay-view.json"
fi

underlying_points="$(jq '.actual | length' "${PROJECTION}")"

(
  cd "${SESSION_DIR}"
  sha256sum \
    raw.t6j \
    normalized.t6j \
    replay/canonical.t6j \
    replay/snapshots.t6j \
    replay/replay-report.json \
    movers/movers.t6j \
    movers/mover-report.json \
    authoritative-ui-view.json \
    >checksums.sha256
  sha256sum -c checksums.sha256
)

printf 'EXTENDED_HOURS_SMOKE=PASS\n'
printf 'SESSION=%s\n' "${SESSION_NAME}"
printf 'MARKET_EVENTS=%s\n' "${market_events}"
printf 'UNDERLYING_POINTS=%s\n' "${underlying_points}"
printf 'MOVER_ROWS=%s\n' "$(jq '.movers | length' "${PROJECTION}")"
printf 'PROJECTION=%s\n' "${PROJECTION}"
printf 'UI_SOURCE=%s\n' "${REPOSITORY_DIR}/ui/public/replay-view.json"
