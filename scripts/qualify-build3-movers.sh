#!/usr/bin/env bash

set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
readonly BUILD2A_DIR="${1:?usage: qualify-build3-movers.sh BUILD2A_DIR BUILD2B_DIR [OUTPUT_DIR]}"
readonly BUILD2B_DIR="${2:?usage: qualify-build3-movers.sh BUILD2A_DIR BUILD2B_DIR [OUTPUT_DIR]}"
readonly OUTPUT_DIR="${3:-${REPOSITORY_DIR}/data/movers/golden-$(basename -- "${BUILD2B_DIR}")}"
readonly BINARY_DIR="${REPOSITORY_DIR}/target/release"
readonly TOOLS_DIR="${OUTPUT_DIR}/tools"

for prerequisite in \
  "${BUILD2A_DIR}/qualification-complete.json" \
  "${BUILD2B_DIR}/qualification-complete.json"; do
  if [[ ! -f "${prerequisite}" ]]; then
    printf 'qualification prerequisite is missing: %s\n' "${prerequisite}" >&2
    exit 1
  fi
done
(
  cd "${BUILD2A_DIR}"
  sha256sum -c qualification-complete.sha256
  sha256sum -c checksums.sha256
)
(
  cd "${BUILD2B_DIR}"
  sha256sum -c qualification-complete.sha256
  sha256sum -c checksums.sha256
)
python3 - \
  "${BUILD2A_DIR}/qualification-complete.json" \
  "${BUILD2B_DIR}/qualification-complete.json" <<'PY'
import json
import sys
for path in sys.argv[1:]:
    with open(path, encoding="utf-8") as source:
        marker = json.load(source)
    if marker.get("result") != "PASS" or marker.get("artifact_checksums_verified") is not True:
        raise SystemExit(f"qualification prerequisite is not a verified PASS: {path}")
PY

if [[ -e "${OUTPUT_DIR}" ]]; then
  printf 'refusing to overwrite existing mover qualification directory: %s\n' \
    "${OUTPUT_DIR}" >&2
  exit 1
fi
mkdir -p "${TOOLS_DIR}"
exec 9>"${OUTPUT_DIR}/qualification.lock"
if ! flock -n 9; then
  printf 'another mover qualification process holds the lock\n' >&2
  exit 1
fi
exec >>"${OUTPUT_DIR}/qualification.log" 2>&1

for executable in tasty6-movers tasty6-replay tasty6-journal; do
  if [[ ! -x "${BINARY_DIR}/${executable}" ]]; then
    printf 'missing release executable: %s\n' "${BINARY_DIR}/${executable}" >&2
    exit 1
  fi
  install -m 0555 "${BINARY_DIR}/${executable}" "${TOOLS_DIR}/${executable}"
done
install -m 0555 "${BASH_SOURCE[0]}" "${TOOLS_DIR}/qualify-build3-movers.sh"

"${TOOLS_DIR}/tasty6-movers" compute "${BUILD2A_DIR}/run-a" \
  --output-dir "${OUTPUT_DIR}/raw-path" --symbols SPY
"${TOOLS_DIR}/tasty6-movers" compute "${BUILD2B_DIR}/run-a" \
  --output-dir "${OUTPUT_DIR}/normalized-path" --symbols SPY
"${TOOLS_DIR}/tasty6-movers" compare \
  "${OUTPUT_DIR}/raw-path/mover-report.json" \
  "${OUTPUT_DIR}/normalized-path/mover-report.json"

for path in raw-path normalized-path; do
  "${TOOLS_DIR}/tasty6-journal" verify \
    "${OUTPUT_DIR}/${path}/movers.t6j" \
    --manifest "${OUTPUT_DIR}/${path}/movers.manifest.json"
done

"${TOOLS_DIR}/tasty6-replay" project-ui "${BUILD2B_DIR}/run-a" \
  --symbol SPY \
  --movers-journal "${OUTPUT_DIR}/normalized-path/movers.t6j" \
  --output "${OUTPUT_DIR}/authoritative-ui-view.json"

(
  cd "${OUTPUT_DIR}"
  sha256sum \
    raw-path/mover-report.json \
    raw-path/movers.t6j \
    raw-path/movers.manifest.json \
    normalized-path/mover-report.json \
    normalized-path/movers.t6j \
    normalized-path/movers.manifest.json \
    authoritative-ui-view.json \
    tools/tasty6-movers \
    tools/tasty6-replay \
    tools/tasty6-journal \
    tools/qualify-build3-movers.sh \
    >checksums.sha256
  sha256sum -c checksums.sha256

  completed_at="$(date --iso-8601=seconds)"
  printf '{\n  "schema_version": 1,\n  "completed_at": "%s",\n  "raw_normalized_rankings_equivalent": true,\n  "artifact_checksums_verified": true,\n  "result": "PASS"\n}\n' \
    "${completed_at}" >qualification-complete.json.partial
  mv qualification-complete.json.partial qualification-complete.json
  sha256sum qualification-complete.json >qualification-complete.sha256
  sha256sum -c qualification-complete.sha256
)

publish_projection() {
  local destination="$1"
  local partial="${destination}.partial"
  install -m 0444 "${OUTPUT_DIR}/authoritative-ui-view.json" "${partial}"
  mv "${partial}" "${destination}"
}

publish_projection "${REPOSITORY_DIR}/ui/public/replay-view.json"
if [[ -d "${REPOSITORY_DIR}/ui/dist" ]]; then
  publish_projection "${REPOSITORY_DIR}/ui/dist/replay-view.json"
fi

printf 'qualification_completed=%s\n' "$(date --iso-8601=seconds)"
printf 'result=PASS\n'
