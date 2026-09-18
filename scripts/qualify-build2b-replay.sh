#!/usr/bin/env bash

set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
readonly SESSION_DIR="${1:?usage: qualify-build2b-replay.sh BUILD1_SESSION_DIR BUILD2A_DIR [OUTPUT_DIR]}"
readonly BUILD2A_DIR="${2:?usage: qualify-build2b-replay.sh BUILD1_SESSION_DIR BUILD2A_DIR [OUTPUT_DIR]}"
readonly OUTPUT_DIR="${3:-${REPOSITORY_DIR}/data/replay/normalized-$(basename -- "${SESSION_DIR}")}"
readonly BINARY_DIR="${REPOSITORY_DIR}/target/release"
readonly TOOLS_DIR="${OUTPUT_DIR}/tools"
readonly MINIMUM_FREE_BYTES="${TASTY6_REPLAY_MINIMUM_FREE_BYTES:-21474836480}"

for prerequisite in \
  "${SESSION_DIR}/qualification-complete.json" \
  "${BUILD2A_DIR}/qualification-complete.json"; do
  if [[ ! -f "${prerequisite}" ]]; then
    printf 'qualification prerequisite is missing: %s\n' "${prerequisite}" >&2
    exit 1
  fi
done
(
  cd "${SESSION_DIR}"
  sha256sum -c qualification-complete.sha256
  sha256sum -c checksums.sha256
)
(
  cd "${BUILD2A_DIR}"
  sha256sum -c qualification-complete.sha256
  sha256sum -c checksums.sha256
)
python3 - \
  "${SESSION_DIR}/qualification-complete.json" \
  "${BUILD2A_DIR}/qualification-complete.json" <<'PY'
import json
import sys
for path in sys.argv[1:]:
    with open(path, encoding="utf-8") as source:
        marker = json.load(source)
    if marker.get("result") != "PASS" or marker.get("artifact_checksums_verified") is not True:
        raise SystemExit(f"qualification prerequisite is not a verified PASS: {path}")
PY

if [[ -e "${OUTPUT_DIR}" ]]; then
  printf 'refusing to overwrite existing replay qualification directory: %s\n' \
    "${OUTPUT_DIR}" >&2
  exit 1
fi
available_bytes="$(df -B1 --output=avail "${REPOSITORY_DIR}" | tail -n 1 | tr -d ' ')"
if [[ ! "${available_bytes}" =~ ^[0-9]+$ ]] || ((available_bytes < MINIMUM_FREE_BYTES)); then
  printf 'insufficient free space: available=%s required=%s\n' \
    "${available_bytes}" "${MINIMUM_FREE_BYTES}" >&2
  exit 1
fi

mkdir -p "${TOOLS_DIR}" "${OUTPUT_DIR}/run-a" "${OUTPUT_DIR}/run-b"
exec 9>"${OUTPUT_DIR}/qualification.lock"
if ! flock -n 9; then
  printf 'another normalized replay qualification process holds the lock\n' >&2
  exit 1
fi
exec >>"${OUTPUT_DIR}/qualification.log" 2>&1

for executable in tasty6-replay tasty6-journal; do
  if [[ ! -x "${BINARY_DIR}/${executable}" ]]; then
    printf 'missing release executable: %s\n' "${BINARY_DIR}/${executable}" >&2
    exit 1
  fi
  install -m 0555 "${BINARY_DIR}/${executable}" "${TOOLS_DIR}/${executable}"
done
install -m 0555 "${BASH_SOURCE[0]}" "${TOOLS_DIR}/qualify-build2b-replay.sh"

printf 'qualification_started=%s\n' "$(date --iso-8601=seconds)"
printf 'source_session=%s\n' "${SESSION_DIR}"
printf 'raw_golden=%s\n' "${BUILD2A_DIR}"

for run in run-a run-b; do
  "${TOOLS_DIR}/tasty6-replay" normalized "${SESSION_DIR}/normalized.t6j" \
    --output-dir "${OUTPUT_DIR}/${run}" \
    --raw-report "${BUILD2A_DIR}/golden-replay-report.json" \
    --speed max
  "${TOOLS_DIR}/tasty6-journal" verify \
    "${OUTPUT_DIR}/${run}/canonical.t6j" \
    --manifest "${OUTPUT_DIR}/${run}/canonical.manifest.json"
  "${TOOLS_DIR}/tasty6-journal" verify \
    "${OUTPUT_DIR}/${run}/snapshots.t6j" \
    --manifest "${OUTPUT_DIR}/${run}/snapshots.manifest.json"
  "${TOOLS_DIR}/tasty6-replay" compare \
    "${BUILD2A_DIR}/run-a" "${OUTPUT_DIR}/${run}"
done

cmp \
  "${OUTPUT_DIR}/run-a/normalized-replay-report.json" \
  "${OUTPUT_DIR}/run-b/normalized-replay-report.json"
install -m 0444 \
  "${OUTPUT_DIR}/run-a/normalized-replay-report.json" \
  "${OUTPUT_DIR}/golden-normalized-replay-report.json"

(
  cd "${OUTPUT_DIR}"
  sha256sum \
    golden-normalized-replay-report.json \
    run-a/canonical.t6j \
    run-a/snapshots.t6j \
    run-a/canonical.manifest.json \
    run-a/snapshots.manifest.json \
    run-b/canonical.t6j \
    run-b/snapshots.t6j \
    run-b/canonical.manifest.json \
    run-b/snapshots.manifest.json \
    tools/tasty6-replay \
    tools/tasty6-journal \
    tools/qualify-build2b-replay.sh \
    >checksums.sha256
  sha256sum -c checksums.sha256

  completed_at="$(date --iso-8601=seconds)"
  printf '{\n  "schema_version": 1,\n  "source_session": "%s",\n  "completed_at": "%s",\n  "golden_report": "golden-normalized-replay-report.json",\n  "raw_normalized_equivalent": true,\n  "repeated_reports_identical": true,\n  "artifact_checksums_verified": true,\n  "result": "PASS"\n}\n' \
    "$(basename -- "${SESSION_DIR}")" "${completed_at}" \
    >qualification-complete.json.partial
  mv qualification-complete.json.partial qualification-complete.json
  sha256sum qualification-complete.json >qualification-complete.sha256
  sha256sum -c qualification-complete.sha256
)

printf 'qualification_completed=%s\n' "$(date --iso-8601=seconds)"
printf 'result=PASS\n'

if [[ "${TASTY6_CHAIN_BUILD3:-1}" == "1" ]]; then
  printf 'build3_chain_started=%s\n' "$(date --iso-8601=seconds)"
  "${REPOSITORY_DIR}/scripts/qualify-build3-movers.sh" \
    "${BUILD2A_DIR}" "${OUTPUT_DIR}"
  printf 'build3_chain_completed=%s\n' "$(date --iso-8601=seconds)"
fi
