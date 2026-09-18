#!/usr/bin/env bash

set -uo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
readonly SESSION_DATE="${1:-$(date +%Y%m%d)}"
readonly SERVICE_UNIT="${2:-tasty6-qualification-20260916.service}"
readonly SESSION_NAME="session-${SESSION_DATE}-SPY"
readonly BUILD1_DIR="${REPOSITORY_DIR}/data/recordings/${SESSION_NAME}"
readonly BUILD2A_DIR="${REPOSITORY_DIR}/data/replay/golden-${SESSION_NAME}"
readonly BUILD2B_DIR="${REPOSITORY_DIR}/data/replay/normalized-${SESSION_NAME}"
readonly BUILD3_DIR="${REPOSITORY_DIR}/data/movers/golden-normalized-${SESSION_NAME}"
readonly PIPELINE_DIR="${REPOSITORY_DIR}/data/pipeline/${SESSION_NAME}"
readonly PIPELINE_UNIT="tasty6-qualified-pipeline@${SESSION_DATE}.service"
readonly PIPELINE_PATH_UNIT="tasty6-qualified-pipeline@${SESSION_DATE}.path"

printf 'TASTY 6 QUALIFICATION STATUS\n'
printf 'checked_at      %s\n' "$(date --iso-8601=seconds)"
printf 'session         %s\n' "${SESSION_NAME}"
printf 'service         %s\n' "$(systemctl --user is-active "${SERVICE_UNIT}" 2>/dev/null || true)"
printf 'service_result  %s\n' "$(systemctl --user show "${SERVICE_UNIT}" -p Result --value 2>/dev/null || true)"
printf 'main_pid        %s\n' "$(systemctl --user show "${SERVICE_UNIT}" -p MainPID --value 2>/dev/null || true)"
printf 'pipeline_watch  %s\n' "$(systemctl --user is-active "${PIPELINE_PATH_UNIT}" 2>/dev/null || true)"
printf 'pipeline        %s\n' "$(systemctl --user is-active "${PIPELINE_UNIT}" 2>/dev/null || true)"

show_gate() {
  local label="$1"
  local directory="$2"
  local marker="${directory}/qualification-complete.json"
  local state="WAITING"
  if [[ -f "${marker}" ]]; then
    state="$(jq -r '.result // "INVALID"' "${marker}" 2>/dev/null || printf 'INVALID')"
  elif [[ -d "${directory}" ]]; then
    state="RUNNING_OR_INCOMPLETE"
  fi
  printf '%-16s %-22s %s\n' "${label}" "${state}" "${directory}"
}

printf '\nGates:\n'
show_gate "Build 1" "${BUILD1_DIR}"
show_gate "Build 2A" "${BUILD2A_DIR}"
show_gate "Build 2B" "${BUILD2B_DIR}"
show_gate "Build 3" "${BUILD3_DIR}"
if [[ -f "${PIPELINE_DIR}/publication-complete.json" ]]; then
  printf '%-16s %-22s %s\n' "Builds 4-10" \
    "$(jq -r '.status // "INVALID"' "${PIPELINE_DIR}/publication-complete.json" 2>/dev/null || printf 'INVALID')" \
    "${PIPELINE_DIR}"
elif [[ -d "${PIPELINE_DIR}" ]]; then
  printf '%-16s %-22s %s\n' "Builds 4-10" "RUNNING_OR_INCOMPLETE" "${PIPELINE_DIR}"
else
  printf '%-16s %-22s %s\n' "Builds 4-10" "WAITING" "${PIPELINE_DIR}"
fi

printf '\nArtifact growth:\n'
for artifact in \
  "${BUILD1_DIR}/raw.t6j" \
  "${BUILD1_DIR}/normalized.t6j" \
  "${BUILD2A_DIR}/run-a/snapshots.t6j" \
  "${BUILD2B_DIR}/run-a/snapshots.t6j" \
  "${BUILD3_DIR}/raw-path/movers.t6j"; do
  if [[ -f "${artifact}" ]]; then
    stat --printf='%s bytes  %y  %n\n' "${artifact}"
  else
    printf 'waiting  %s\n' "${artifact}"
  fi
done

printf '\nQualification log tail:\n'
if [[ -f "${BUILD1_DIR}/qualification.log" ]]; then
  tail -n 30 "${BUILD1_DIR}/qualification.log"
else
  printf 'No qualification log exists yet.\n'
fi

printf '\nService journal tail:\n'
journalctl --user-unit "${SERVICE_UNIT}" -n 20 --no-pager 2>/dev/null || true
