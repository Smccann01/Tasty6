#!/usr/bin/env bash

set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
readonly SESSION_DATE="${1:-$(date +%Y%m%d)}"
readonly DURATION_SECONDS="${2:-24000}"
readonly SESSION_NAME="session-${SESSION_DATE}-SPY"
readonly SESSION_DIR="${REPOSITORY_DIR}/data/recordings/${SESSION_NAME}"
readonly BINARY_DIR="${REPOSITORY_DIR}/target/release"
readonly TOOLS_DIR="${SESSION_DIR}/tools"
readonly MINIMUM_FREE_BYTES="${TASTY6_MINIMUM_FREE_BYTES:-21474836480}"

if [[ ! "${SESSION_DATE}" =~ ^[0-9]{8}$ ]]; then
  printf 'session date must use YYYYMMDD: %s\n' "${SESSION_DATE}" >&2
  exit 2
fi
if [[ ! "${DURATION_SECONDS}" =~ ^[1-9][0-9]*$ ]]; then
  printf 'duration must be a positive integer: %s\n' "${DURATION_SECONDS}" >&2
  exit 2
fi
if [[ ! "${MINIMUM_FREE_BYTES}" =~ ^[1-9][0-9]*$ ]]; then
  printf 'minimum free bytes must be a positive integer: %s\n' \
    "${MINIMUM_FREE_BYTES}" >&2
  exit 2
fi

mkdir -p "${SESSION_DIR}" "${TOOLS_DIR}"
exec 9>"${SESSION_DIR}/qualification.lock"
if ! flock -n 9; then
  printf 'another qualification process holds %s\n' "${SESSION_DIR}/qualification.lock" >&2
  exit 1
fi
exec >>"${SESSION_DIR}/qualification.log" 2>&1

printf 'qualification_started=%s\n' "$(date --iso-8601=seconds)"
printf 'session_name=%s\n' "${SESSION_NAME}"
printf 'duration_seconds=%s\n' "${DURATION_SECONDS}"

available_bytes="$(df -B1 --output=avail "${REPOSITORY_DIR}" | tail -n 1 | tr -d ' ')"
if [[ ! "${available_bytes}" =~ ^[0-9]+$ ]] || ((available_bytes < MINIMUM_FREE_BYTES)); then
  printf 'insufficient free space: available=%s required=%s\n' \
    "${available_bytes}" "${MINIMUM_FREE_BYTES}" >&2
  exit 1
fi
printf 'available_bytes=%s\n' "${available_bytes}"

for executable in tasty6-recorder tasty6-session-audit tasty6-journal; do
  if [[ ! -x "${BINARY_DIR}/${executable}" ]]; then
    printf 'missing release executable: %s\n' "${BINARY_DIR}/${executable}" >&2
    exit 1
  fi
  install -m 0555 "${BINARY_DIR}/${executable}" "${TOOLS_DIR}/${executable}"
done
install -m 0555 "${BASH_SOURCE[0]}" "${TOOLS_DIR}/qualify-build1-session.sh"

(
  cd "${SESSION_DIR}"
  sha256sum \
    tools/qualify-build1-session.sh \
    tools/tasty6-recorder \
    tools/tasty6-session-audit \
    tools/tasty6-journal \
    >toolchain-checksums.sha256
)

"${TOOLS_DIR}/tasty6-recorder" \
  --symbol SPY \
  --max-contracts 12 \
  --max-mover-symbols 1 \
  --duration-seconds "${DURATION_SECONDS}" \
  --session-name "${SESSION_NAME}"

(
  cd "${SESSION_DIR}"
  tools/tasty6-session-audit \
    --raw raw.t6j \
    --normalized normalized.t6j \
    --option-contract-limit 12 \
    --report acceptance-report.json \
    --require-complete-session

  tools/tasty6-journal verify raw.t6j
  tools/tasty6-journal verify normalized.t6j
  tools/tasty6-journal finalize raw.t6j raw.manifest.json
  tools/tasty6-journal finalize normalized.t6j normalized.manifest.json
  tools/tasty6-journal verify raw.t6j --manifest raw.manifest.json
  tools/tasty6-journal verify normalized.t6j --manifest normalized.manifest.json

  sha256sum \
    raw.t6j \
    normalized.t6j \
    raw.manifest.json \
    normalized.manifest.json \
    acceptance-report.json \
    toolchain-checksums.sha256 \
    tools/qualify-build1-session.sh \
    tools/tasty6-recorder \
    tools/tasty6-session-audit \
    tools/tasty6-journal \
    >checksums.sha256
  sha256sum -c checksums.sha256

  completed_at="$(date --iso-8601=seconds)"
  printf '{\n  "schema_version": 1,\n  "session_name": "%s",\n  "completed_at": "%s",\n  "acceptance_report": "acceptance-report.json",\n  "checksum_manifest": "checksums.sha256",\n  "artifact_checksums_verified": true,\n  "result": "PASS"\n}\n' \
    "${SESSION_NAME}" "${completed_at}" \
    >qualification-complete.json.partial
  mv qualification-complete.json.partial qualification-complete.json
  sha256sum qualification-complete.json >qualification-complete.sha256
  sha256sum -c qualification-complete.sha256
)

printf 'qualification_completed=%s\n' "$(date --iso-8601=seconds)"
printf 'result=PASS\n'

if [[ "${TASTY6_CHAIN_BUILD2A:-1}" == "1" ]]; then
  printf 'build2a_chain_started=%s\n' "$(date --iso-8601=seconds)"
  "${REPOSITORY_DIR}/scripts/qualify-build2a-replay.sh" "${SESSION_DIR}"
  printf 'build2a_chain_completed=%s\n' "$(date --iso-8601=seconds)"
fi
