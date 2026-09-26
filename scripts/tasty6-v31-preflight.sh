#!/usr/bin/env bash

set -Eeuo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
manifest="${REPOSITORY_DIR}/config/strike-campaign-v3.1.json"
learning_root="${REPOSITORY_DIR}/data/learning"
release_manifest="${REPOSITORY_DIR}/data/operations/v31-release-sha256.json"
operating_pins=''
research_pins=''
output=''

while (($#)); do
  case "$1" in
    --manifest) manifest="$2"; shift 2 ;;
    --learning-root) learning_root="$2"; shift 2 ;;
    --release-sha-manifest) release_manifest="$2"; shift 2 ;;
    --operating-pins) operating_pins="$2"; shift 2 ;;
    --research-pins) research_pins="$2"; shift 2 ;;
    --output) output="$2"; shift 2 ;;
    *) printf 'unknown argument: %s\n' "$1" >&2; exit 2 ;;
  esac
done

failures=()
passes=()
pass() { passes+=("$1"); }
fail() { failures+=("$1"); }

if jq -e '
  .schemaVersion == 1 and .campaignId == "TASTYCAST_V3_1_CAMPAIGN_001"
  and .status == "FROZEN" and .control == "TASTYCAST_BARRIER_ANALYTICAL_V1"
  and .challenger == "TASTYCAST_EMPIRICAL_DISCRETE_HAZARD_V1"
  and .interimReviewDays == [10,20] and .primaryReviewDay == 40
  and .samplingPolicyVersion == "TASTY6_COUNTERFACTUAL_STRATIFIED_HASH_V2"
  and .thinningPolicyVersion == "SYMBOL_SIDE_DISTANCE_60_SECOND_BUCKET_V1"
' "${manifest}" >/dev/null 2>&1; then
  pass 'frozen strike campaign manifest is valid'
else
  fail 'frozen strike campaign manifest is missing or invalid'
fi

if [[ -f "${release_manifest}" ]] && jq -e '.schemaVersion == 1 and (.binaries | type == "object")' \
  "${release_manifest}" >/dev/null 2>&1; then
  expected_commit="$(jq -r '.sourceCommit' "${release_manifest}")"
  current_commit="$(git -C "${REPOSITORY_DIR}" rev-parse HEAD)"
  if [[ "${expected_commit}" == "${current_commit}" ]]; then
    pass 'release source commit matches the checked-out source'
  else
    fail 'release source commit does not match the checked-out source'
  fi
  while IFS=$'\t' read -r executable expected; do
    path="${REPOSITORY_DIR}/target/release/${executable}"
    if [[ -x "${path}" ]] && [[ "$(sha256sum -- "${path}" | cut -d' ' -f1)" == "${expected}" ]]; then
      pass "release SHA matches: ${executable}"
    else
      fail "release SHA mismatch: ${executable}"
    fi
  done < <(jq -r '.binaries | to_entries[] | [.key,.value] | @tsv' "${release_manifest}")
else
  fail 'release SHA manifest is missing; run scripts/pin-v31-release.sh after the release build'
fi

database="${learning_root}/learning.sqlite"
if [[ ! -f "${database}" ]]; then
  pass 'learning database is explicitly warming'
else
  learning_schema="$(sqlite3 "${database}" "SELECT value FROM metadata WHERE key='schema_version';" 2>/dev/null)"
  if [[ "${learning_schema}" == '11' ]]; then
    pass 'learning schema is version 11'
  elif [[ "${learning_schema}" =~ ^([1-9]|10)$ ]]; then
    pass "learning schema version ${learning_schema} is supported and will atomically migrate to version 11 at compilation"
  else
    fail 'learning database schema is not version 11 or a supported migration source'
  fi
fi


for shadow_artifact in \
  conditional-hazard-shadow.json \
  competing-risk-shadow.json \
  barrier-router-shadow.json \
  joint-price-iv-shadow.json; do
  artifact="${learning_root}/${shadow_artifact}"
  if [[ ! -f "${artifact}" ]]; then
    pass "${shadow_artifact} is explicitly warming"
  elif jq -e --arg today "$(date +%F)" '
    .status == "SHADOW" and .trainingCutoffDate < $today
    and (.authority | startswith("SHADOW_ONLY_"))
  ' "${artifact}" >/dev/null 2>&1; then
    pass "${shadow_artifact} is prior-day-only and shadow-authorized"
  elif jq -e --arg today "$(date +%F)" '
    .status == "SHADOW" and .trainingCutoffDate == $today
    and (.authority | startswith("SHADOW_ONLY_"))
  ' "${artifact}" >/dev/null 2>&1; then
    pass "${shadow_artifact} is same-day shadow evidence and will be ignored on restart"
  else
    fail "${shadow_artifact} violates shadow authority or chronology"
  fi
done

hazard="${learning_root}/barrier-hazard-shadow.json"
if [[ ! -f "${hazard}" ]]; then
  pass 'hazard challenger is explicitly warming'
elif jq -e --arg today "$(date +%F)" '
  .schemaVersion == 2 and .status == "SHADOW"
  and .authority == "SHADOW_ONLY_UNCALIBRATED"
  and .trainingCutoffDate < $today
  and .thinningPolicyVersion == "SYMBOL_SIDE_DISTANCE_60_SECOND_BUCKET_V1"
' "${hazard}" >/dev/null 2>&1; then
  pass 'hazard challenger is prior-day-only and shadow-authorized'
elif jq -e --arg today "$(date +%F)" '
  .schemaVersion == 2 and .status == "SHADOW"
  and .authority == "SHADOW_ONLY_UNCALIBRATED"
  and .trainingCutoffDate == $today
  and .thinningPolicyVersion == "SYMBOL_SIDE_DISTANCE_60_SECOND_BUCKET_V1"
' "${hazard}" >/dev/null 2>&1; then
  pass 'hazard challenger is same-day shadow evidence and will be ignored on restart'
else
  fail 'hazard challenger violates schema, authority, thinning, or chronology'
fi

if [[ ! -e "${learning_root}/forecast-compatibility-activation.json" ]]; then
  pass 'compatibility policy is SHADOW (no activation artifact)'
else
  fail 'compatibility activation exists during the SHADOW campaign'
fi

matrix="${learning_root}/skill-matrix-v4.json"
if [[ ! -f "${matrix}" ]]; then
  pass 'V4 skill matrix is explicitly warming'
elif jq -e --arg today "$(date +%F)" '
  .schemaVersion == 1 and .status == "RESEARCH_ONLY"
  and .authority == "RESEARCH_ONLY_NO_PROMOTION_AUTHORITY"
  and .trainingCutoffDate < $today
' "${matrix}" >/dev/null 2>&1; then
  pass 'V4 skill matrix is prior-day-only research evidence'
elif jq -e --arg today "$(date +%F)" '
  .schemaVersion == 1 and .status == "RESEARCH_ONLY"
  and .authority == "RESEARCH_ONLY_NO_PROMOTION_AUTHORITY"
  and .trainingCutoffDate == $today
' "${matrix}" >/dev/null 2>&1; then
  pass 'V4 skill matrix is same-day research evidence and will be ignored on restart'
else
  fail 'V4 skill matrix violates research-only authority or chronology'
fi

campaign_state="${learning_root}/campaign-state-v4.json"
if [[ ! -f "${campaign_state}" ]]; then
  pass 'V4 campaign state is explicitly absent'
elif jq -e '
  .schemaVersion == 1 and .status == "EVIDENCE_ONLY"
  and .authority == "NO_PROMOTION_AUTHORITY"
  and .liveTradingAuthority == "NONE"
  and .assignedLifecycle != "SOFT_AUTHORITY"
  and .assignedLifecycle != "HARD_AUTHORITY"
' "${campaign_state}" >/dev/null 2>&1; then
  pass 'V4 campaign state is research-only and cannot self-promote'
else
  fail 'V4 campaign state claims promotion or live authority'
fi

after_cost_edge="${learning_root}/after-cost-edge-shadow.json"
if [[ ! -f "${after_cost_edge}" ]]; then
  pass 'after-cost edge calibration is explicitly warming'
elif jq -e '
  .schemaVersion == 1
  and .modelVersion == "TASTY6_AFTER_COST_EDGE_CALIBRATION_V1"
  and .authority == "SHADOW_ONLY_NO_EXECUTION_AUTHORITY"
  and .sourceLane == "ADMISSION_EXPLORATION"
  and .minimumSamples >= 100 and .minimumEvidenceDays >= 5
  and ([.segments[]?.status] | all(. == "INSUFFICIENT_EVIDENCE" or . == "NO_CONSERVATIVE_EDGE" or . == "REVIEW_ELIGIBLE"))
' "${after_cost_edge}" >/dev/null 2>&1; then
  pass 'after-cost edge calibration is shadow-only and cannot self-promote'
else
  fail 'after-cost edge calibration violates schema or research-only authority'
fi

trade_learners="${learning_root}/trade-multi-learner-shadow.json"
trade_learner_marker="${learning_root}/trade-multi-learner-shadow.marker.json"
if [[ ! -f "${trade_learners}" ]]; then
  pass 'trade multi-learner artifact is explicitly warming'
elif jq -e --arg today "$(date +%F)" '
  .schemaVersion == 2
  and .learnerVersion == "TASTY6_TRADE_MULTI_LEARNER_V2_WALK_FORWARD"
  and .authority == "SHADOW_ONLY_NO_EXECUTION_AUTHORITY"
  and .trainedThrough <= $today
  and (.learners | length) == 7
  and ([.learners[].authority] | all(. == "SHADOW_ONLY_NO_EXECUTION_AUTHORITY"))
  and ([.learners[].segments[]?.status] | all(. == "INSUFFICIENT_EVIDENCE" or . == "EVIDENCE_SUFFICIENT_FOR_REVIEW"))
  and .qualificationPolicy.policyVersion == "TASTY6_TRADE_LEARNER_WALK_FORWARD_V1"
  and ([.recommendations[]?.authority] | all(. == "SHADOW_ONLY_NO_EXECUTION_AUTHORITY"))
' "${trade_learners}" >/dev/null 2>&1; then
  if [[ -f "${trade_learner_marker}" ]] \
    && jq -e \
      --arg digest "$(sha256sum -- "${trade_learners}" | cut -d' ' -f1)" \
      --arg version "$(jq -r '.learnerVersion' "${trade_learners}")" '
        .schemaVersion == 1
        and .markerVersion == "TASTY6_TRADE_LEARNER_ARTIFACT_MARKER_V1"
        and .artifactSha256 == $digest
        and .learnerVersion == $version
        and .authority == "SHADOW_ONLY_NO_EXECUTION_AUTHORITY"
      ' "${trade_learner_marker}" >/dev/null 2>&1; then
    pass 'seven trade learners are bounded, hash-bound, and shadow-authorized'
  else
    fail 'trade multi-learner artifact has no matching integrity marker'
  fi
else
  fail 'trade multi-learner artifact violates chronology, schema, or authority'
fi

trade_learner_activation="${learning_root}/trade-learner-activation.json"
if [[ ! -f "${trade_learner_activation}" ]]; then
  pass 'trade learners remain shadow-only; no reviewed activation is installed'
elif jq -e '
  .schemaVersion == 1
  and .activationVersion == "TASTY6_TRADE_LEARNER_ACTIVATION_V1"
  and .authority == "SIM_ONLY_SAFETY_TIGHTENING"
  and .executionScope == "SIM_SELECTION_BLOCK_ONLY"
  and .effectiveTradingDate > .trainedThrough
  and ([.rules[]?] | all(
    .learner == "STRUCTURE"
    and .action == "BLOCK_PROFILE"
    and (.recommendationId | length) == 32
    and (.segment | length) > 0
  ))
' "${trade_learner_activation}" >/dev/null 2>&1; then
  pass 'reviewed trade-learner activation is bounded to SIM structure blocks'
else
  fail 'trade-learner activation exceeds its bounded authority'
fi

if [[ -n "${operating_pins}" && -n "${research_pins}" \
  && "$(realpath -m -- "${operating_pins}")" != "$(realpath -m -- "${research_pins}")" ]]; then
  pass 'operating and research pin channels are separate'
else
  fail 'operating and research pin channels are not separate'
fi

if [[ -w "${learning_root}" ]]; then
  pass 'learning and counterfactual evidence root is writable'
else
  fail 'learning and counterfactual evidence root is not writable'
fi

if ! pgrep -f '[/]tasty6-live-gateway' >/dev/null 2>&1; then
  pass 'broker write gateway is absent'
else
  fail 'broker write gateway is running'
fi

if curl --fail --silent --max-time 3 http://127.0.0.1:4175/projection-api/health \
  | jq -e '.authority == "READ_ONLY_PROJECTION"' >/dev/null 2>&1; then
  pass 'projection transport is healthy and read-only'
else
  fail 'projection transport health check failed'
fi

manifest_sha="$(sha256sum -- "${manifest}" 2>/dev/null | cut -d' ' -f1 || true)"
status='V3_1_CAMPAIGN_READY'
if ((${#failures[@]})); then status='V3_1_CAMPAIGN_BLOCKED'; fi
passes_json="$(jq -cn '$ARGS.positional' --args "${passes[@]}")"
failures_json="$(jq -cn '$ARGS.positional' --args "${failures[@]}")"
report="$(jq -n \
  --arg status "${status}" \
  --arg checked_at "$(date --iso-8601=seconds)" \
  --arg manifest_sha "${manifest_sha}" \
  --argjson passes "${passes_json}" \
  --argjson failures "${failures_json}" \
  '{schemaVersion:1,status:$status,checkedAt:$checked_at,campaignManifestSha256:$manifest_sha,passes:$passes,failures:$failures,brokerWriteCapability:"NONE"}')"

if [[ -n "${output}" ]]; then
  mkdir -p -- "$(dirname -- "${output}")"
  printf '%s\n' "${report}" >"${output}.partial"
  mv -- "${output}.partial" "${output}"
fi
printf '%s\n' "${report}"
if ((${#failures[@]})); then exit 1; fi
