#!/usr/bin/env bash

set -Eeuo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
readonly SESSION_DATE="${1:?usage: run-qualified-complete-pipeline.sh YYYYMMDD [SYMBOL]}"
readonly SYMBOL="${2:-SPY}"
readonly SESSION_NAME="session-${SESSION_DATE}-${SYMBOL}"
readonly RECORDING_DIR="${REPOSITORY_DIR}/data/recordings/${SESSION_NAME}"
readonly BUILD3_DIR="${REPOSITORY_DIR}/data/movers/golden-normalized-${SESSION_NAME}"
readonly MARKER="${BUILD3_DIR}/qualification-complete.json"
readonly OUTPUT_DIR="${REPOSITORY_DIR}/data/pipeline/${SESSION_NAME}"
readonly UI_PUBLIC="${REPOSITORY_DIR}/ui/public"
readonly HISTORY_ROOT="${REPOSITORY_DIR}/data/ui-history/${SESSION_DATE}"

if [[ ! "${SESSION_DATE}" =~ ^[0-9]{8}$ ]]; then
  printf 'session date must use YYYYMMDD\n' >&2
  exit 2
fi
if [[ ! "${SYMBOL}" =~ ^[A-Z][A-Z0-9./-]{0,14}$ ]]; then
  printf 'symbol is invalid\n' >&2
  exit 2
fi
if [[ ! -f "${MARKER}" ]]; then
  printf 'Build 3 qualification marker is not present: %s\n' "${MARKER}" >&2
  exit 1
fi
if [[ "$(jq -r '.result' "${MARKER}")" != "PASS" ]] \
  || [[ "$(jq -r '.artifact_checksums_verified' "${MARKER}")" != "true" ]]; then
  printf 'Build 3 qualification marker is not an accepted PASS\n' >&2
  exit 1
fi

if [[ ! -f "${OUTPUT_DIR}/engine-report.json" ]]; then
  if [[ -e "${OUTPUT_DIR}" ]]; then
    printf 'Incomplete pipeline output already exists; refusing to overwrite: %s\n' "${OUTPUT_DIR}" >&2
    exit 1
  fi
  "${REPOSITORY_DIR}/scripts/run-complete-simulation-pipeline.sh" \
    "${RECORDING_DIR}" "${OUTPUT_DIR}"
fi

if [[ "$(jq -r '.status' "${OUTPUT_DIR}/engine-report.json")" \
  != "BUILD_9_FULL_SIMULATION_EVIDENCE_COMPLETE" ]]; then
  printf 'full-simulation engine report is not complete\n' >&2
  exit 1
fi
if [[ "$(jq -r '.status' "${OUTPUT_DIR}/research/research-report.json")" \
  != "BUILD_10_RESEARCH_COMPLETE" ]]; then
  printf 'research report is not complete\n' >&2
  exit 1
fi
if [[ "$(jq -r '.liveControl.brokerWriteCapability' "${OUTPUT_DIR}/ui/replay-view.json")" != "NONE" ]]; then
  printf 'refusing to publish a projection with broker-write capability\n' >&2
  exit 1
fi

readonly PUBLISHED_AT="$(date -u +%Y%m%dT%H%M%SZ)"
readonly HISTORY_DIR="${HISTORY_ROOT}/before-${SESSION_NAME}-${PUBLISHED_AT}"
readonly NEW_MOVER_COUNT="$(jq '.movers | length' "${OUTPUT_DIR}/ui/replay-view.json")"
CURRENT_MOVER_COUNT=0
if [[ -f "${UI_PUBLIC}/replay-view.json" ]]; then
  CURRENT_MOVER_COUNT="$(jq '.movers | length' "${UI_PUBLIC}/replay-view.json" 2>/dev/null || printf '0')"
fi
UI_PUBLICATION="PUBLISHED_DEFAULT"
if (( CURRENT_MOVER_COUNT > NEW_MOVER_COUNT )); then
  UI_PUBLICATION="RETAINED_BROADER_DEFAULT"
else
  mkdir -p -- "${HISTORY_DIR}" "${UI_PUBLIC}"
  if [[ -f "${UI_PUBLIC}/replay-view.json" ]]; then
    mv -- "${UI_PUBLIC}/replay-view.json" "${HISTORY_DIR}/replay-view.json"
  fi
  if [[ -d "${UI_PUBLIC}/views" ]]; then
    mv -- "${UI_PUBLIC}/views" "${HISTORY_DIR}/views"
  fi

  install -m 0444 "${OUTPUT_DIR}/ui/replay-view.json" "${UI_PUBLIC}/replay-view.json.partial"
  mv -- "${UI_PUBLIC}/replay-view.json.partial" "${UI_PUBLIC}/replay-view.json"
  mkdir -p -- "${UI_PUBLIC}/views"
  if compgen -G "${OUTPUT_DIR}/ui/views/*.json" >/dev/null; then
    install -m 0444 "${OUTPUT_DIR}"/ui/views/*.json "${UI_PUBLIC}/views/"
  fi
  if systemctl --user is-active --quiet tasty6-ui.service; then
    systemctl --user restart tasty6-ui.service
  fi
fi

jq -n \
  --arg session "${SESSION_NAME}" \
  --arg output "${OUTPUT_DIR}" \
  --arg published_at "${PUBLISHED_AT}" \
  --arg ui_publication "${UI_PUBLICATION}" \
  --argjson new_mover_count "${NEW_MOVER_COUNT}" \
  --argjson prior_mover_count "${CURRENT_MOVER_COUNT}" \
  '{schema_version:1,status:"QUALIFIED_COMPLETE_PIPELINE_COMPLETE",session:$session,output:$output,published_at:$published_at,broker_write_capability:"NONE",ui_publication:$ui_publication,new_mover_count:$new_mover_count,prior_mover_count:$prior_mover_count}' \
  >"${OUTPUT_DIR}/publication-complete.json.partial"
mv -- "${OUTPUT_DIR}/publication-complete.json.partial" "${OUTPUT_DIR}/publication-complete.json"

printf 'QUALIFIED_PIPELINE=PASS\n'
printf 'SESSION=%s\n' "${SESSION_NAME}"
printf 'OUTPUT=%s\n' "${OUTPUT_DIR}"
printf 'UI_PUBLICATION=%s\n' "${UI_PUBLICATION}"
printf 'BROKER_WRITE_CAPABILITY=NONE\n'
