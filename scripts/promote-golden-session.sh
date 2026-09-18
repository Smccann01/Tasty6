#!/usr/bin/env bash

set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
readonly SESSION_ROOT="${1:-}"
readonly GOLDEN_ROOT="${REPOSITORY_DIR}/data/golden"
readonly JOURNAL_BIN="${REPOSITORY_DIR}/target/release/tasty6-journal"
readonly MAXIMUM_GOLDEN_SESSIONS=5

if [[ -z "${SESSION_ROOT}" || ! -d "${SESSION_ROOT}" ]]; then
  printf 'usage: %s <verified-session-directory>\n' "$0" >&2
  exit 2
fi
if [[ ! -x "${JOURNAL_BIN}" ]]; then
  printf 'missing release journal tool: %s\n' "${JOURNAL_BIN}" >&2
  exit 1
fi

readonly CANONICAL_SESSION="$(cd -- "${SESSION_ROOT}" && pwd)"
readonly SESSION_NAME="$(basename -- "${CANONICAL_SESSION}")"
if [[ ! "${SESSION_NAME}" =~ ^read-only-[A-Za-z0-9._-]+$ ]]; then
  printf 'refusing non-session directory: %s\n' "${CANONICAL_SESSION}" >&2
  exit 2
fi
if [[ "$(jq -r '.status // empty' "${CANONICAL_SESSION}/learning-bundle-verified.json" 2>/dev/null)" != "LEARNING_BUNDLE_VERIFIED" ]]; then
  printf 'session has no verified learning bundle\n' >&2
  exit 1
fi
if [[ "$(jq -r '.session // empty' "${CANONICAL_SESSION}/learning-bundle-verified.json")" != "${SESSION_NAME}" ]]; then
  printf 'learning bundle belongs to another session\n' >&2
  exit 1
fi

mkdir -p -- "${GOLDEN_ROOT}"
readonly EXISTING_COUNT="$(find "${GOLDEN_ROOT}" -mindepth 1 -maxdepth 1 -type d -name 'golden-*' -printf '.' | wc -c)"
if ((EXISTING_COUNT >= MAXIMUM_GOLDEN_SESSIONS)); then
  printf 'golden-session limit of %d has been reached\n' "${MAXIMUM_GOLDEN_SESSIONS}" >&2
  exit 1
fi
readonly DESTINATION="${GOLDEN_ROOT}/golden-${SESSION_NAME}"
if [[ -e "${DESTINATION}" ]]; then
  printf 'golden destination already exists: %s\n' "${DESTINATION}" >&2
  exit 1
fi

TEMP_ROOT="$(mktemp -d "${GOLDEN_ROOT}/.promote-${SESSION_NAME}.XXXXXX")"
cleanup() {
  if [[ -n "${TEMP_ROOT:-}" && -d "${TEMP_ROOT}" && "$(dirname -- "${TEMP_ROOT}")" == "${GOLDEN_ROOT}" ]]; then
    rm -r -- "${TEMP_ROOT}"
  fi
}
trap cleanup EXIT

for stream in raw normalized; do
  source_journal="${CANONICAL_SESSION}/${stream}.t6j"
  manifest="${TEMP_ROOT}/${stream}.manifest.json"
  archive="${TEMP_ROOT}/${stream}.t6j.zst"
  restored="${TEMP_ROOT}/${stream}.restored.t6j"
  "${JOURNAL_BIN}" finalize "${source_journal}" "${manifest}"
  "${JOURNAL_BIN}" archive "${source_journal}" "${manifest}" "${archive}"
  "${JOURNAL_BIN}" restore "${archive}" "${manifest}" "${restored}"
  rm -- "${restored}"
done

install -m 0444 "${CANONICAL_SESSION}/learning-bundle-verified.json" "${TEMP_ROOT}/learning-bundle-verified.json"
install -m 0444 "${CANONICAL_SESSION}/session-storage-report.json" "${TEMP_ROOT}/session-storage-report.json"
jq -n \
  --arg session "${SESSION_NAME}" \
  --arg promoted_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  '{schemaVersion:1,status:"GOLDEN_VERIFIED",sourceSession:$session,promotedAt:$promoted_at,checks:["manifest","sha256","replay_restore"],brokerWriteCapability:"NONE"}' \
  >"${TEMP_ROOT}/golden-session.json"
(
  cd -- "${TEMP_ROOT}"
  sha256sum -- *.json *.zst >checksums.sha256
  sha256sum --check checksums.sha256
)
mv -- "${TEMP_ROOT}" "${DESTINATION}"
trap - EXIT

printf 'GOLDEN_SESSION_VERIFIED=%s\n' "${DESTINATION}"
printf 'SOURCE_SESSION_REMAINS_TRANSIENT=%s\n' "${CANONICAL_SESSION}"
