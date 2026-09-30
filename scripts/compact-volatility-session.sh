#!/usr/bin/env bash

set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
readonly VOLATILITY_ROOT="${REPOSITORY_DIR}/data/volatility-live"

if [[ "${1:-}" != "--apply" ]] || [[ -z "${2:-}" ]] || [[ -n "${3:-}" ]]; then
  printf 'usage: %s --apply SESSION_DIRECTORY\n' "$0" >&2
  exit 2
fi

session_path="$(realpath -e -- "$2")"
root_path="$(realpath -e -- "${VOLATILITY_ROOT}")"
session_name="$(basename -- "${session_path}")"
if [[ "$(dirname -- "${session_path}")" != "${root_path}" ]] \
  || [[ ! "${session_name}" =~ ^volatility-shadow-[0-9]{8}T[0-9]{6}Z-[A-Za-z][A-Za-z0-9._-]{0,31}$ ]] \
  || [[ -L "${session_path}" ]]; then
  printf 'refusing to compact a non-canonical volatility session: %s\n' "${session_path}" >&2
  exit 1
fi

while read -r recorder_pid; do
  [[ -n "${recorder_pid}" ]] || continue
  if tr '\0' '\n' <"/proc/${recorder_pid}/cmdline" 2>/dev/null \
    | grep -Fxq -- "${session_name}"; then
    printf 'refusing to compact an active volatility session: %s\n' "${session_name}" >&2
    exit 1
  fi
done < <(pgrep -f "^${REPOSITORY_DIR}/target/release/tasty6-recorder( |$)" 2>/dev/null || true)

latest_report="$({
  find "${session_path}/reports" -mindepth 2 -maxdepth 2 \
    -name volatility-report.json -type f -size +0c -printf '%T@ %p\n' 2>/dev/null || true
} | sort -nr | head -n 1 | cut -d' ' -f2-)"
published_reports="$({
  find "${session_path}/reports" -mindepth 2 -maxdepth 2 \
    -name volatility-report.json -type f -size +0c -print 2>/dev/null || true
} | wc -l)"
latest_report_sha256=''
if [[ -n "${latest_report}" ]]; then
  install -m 0444 "${latest_report}" "${session_path}/latest-volatility-report.json.partial"
  mv -- "${session_path}/latest-volatility-report.json.partial" \
    "${session_path}/latest-volatility-report.json"
  latest_report_sha256="$(sha256sum "${session_path}/latest-volatility-report.json" | cut -d' ' -f1)"
fi

transient_bytes=0
compacted_paths=()
for relative in raw.t6j normalized.t6j reports; do
  path="${session_path}/${relative}"
  if [[ -f "${path}" ]]; then
    transient_bytes="$((transient_bytes + $(stat -c %s -- "${path}")))"
    compacted_paths+=("${relative}")
  elif [[ -d "${path}" && ! -L "${path}" ]]; then
    transient_bytes="$((transient_bytes + $(du -sb -- "${path}" | cut -f1)))"
    compacted_paths+=("${relative}")
  elif [[ -L "${path}" ]]; then
    printf 'refusing to remove symlinked volatility path: %s\n' "${path}" >&2
    exit 1
  fi
done

compacted_paths_json="$(printf '%s\n' "${compacted_paths[@]}" | jq -Rsc 'split("\n") | map(select(length > 0))')"
jq -n \
  --arg session "${session_name}" \
  --arg compacted_at "$(date --iso-8601=seconds)" \
  --arg latest_report_sha256 "${latest_report_sha256}" \
  --argjson published_reports "${published_reports}" \
  --argjson purged_bytes "${transient_bytes}" \
  --argjson compacted_paths "${compacted_paths_json}" \
  '{schemaVersion:1,status:"VOLATILITY_SESSION_COMPACTED",session:$session,compactedAt:$compacted_at,publishedReports:$published_reports,latestReportSha256:(if $latest_report_sha256 == "" then null else $latest_report_sha256 end),purgedBytes:$purged_bytes,compactedPaths:$compacted_paths,authority:"DERIVED_SHADOW_EVIDENCE_NO_BROKER_WRITE_AUTHORITY"}' \
  >"${session_path}/volatility-session-summary.json.partial"
mv -- "${session_path}/volatility-session-summary.json.partial" \
  "${session_path}/volatility-session-summary.json"

rm -f -- "${session_path}/raw.t6j" "${session_path}/normalized.t6j"
if [[ -d "${session_path}/reports" && ! -L "${session_path}/reports" ]]; then
  rm -rf -- "${session_path}/reports"
fi

printf 'VOLATILITY_SESSION_COMPACTED session=%s reports=%s purged_bytes=%s\n' \
  "${session_name}" "${published_reports}" "${transient_bytes}"
