#!/usr/bin/env bash
#
# Tasty6 morning startup/readiness gate.
#
# Safe defaults:
#   - Starts only the read-only projection + UI services.
#   - Never starts the broker-write gateway.
#   - Does not start the market session unless --start-session is supplied.
#   - Reuses the repository's authoritative V3.1 preflight instead of duplicating policy.
#
# Examples:
#   bash scripts/tasty6-morning-startup.sh
#   bash scripts/tasty6-morning-startup.sh --start-session
#   bash scripts/tasty6-morning-startup.sh --start-session --wait-seconds 180
#
set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
readonly OPERATIONS_DIR="${REPOSITORY_DIR}/data/operations"
readonly LEARNING_ROOT="${REPOSITORY_DIR}/data/learning"
readonly RUNTIME_ROOT="${XDG_RUNTIME_DIR:-/run/user/${UID}}/tasty6"
readonly RUNTIME_PROJECTION="${RUNTIME_ROOT}/projections/replay-view.json"
readonly RELEASE_MANIFEST="${OPERATIONS_DIR}/v31-release-sha256.json"
readonly STRIKE_CAMPAIGN_MANIFEST="${REPOSITORY_DIR}/config/strike-campaign-v3.1.json"
readonly PREFLIGHT_SCRIPT="${REPOSITORY_DIR}/scripts/tasty6-v31-preflight.sh"
readonly STATUS_SCRIPT="${REPOSITORY_DIR}/scripts/market-session-status.sh"
readonly PREFLIGHT_OPERATING_PINS="${OPERATIONS_DIR}/morning-operating-pins.json"
readonly PREFLIGHT_RESEARCH_PINS="${OPERATIONS_DIR}/morning-research-pins.json"
readonly PREFLIGHT_OUTPUT="${OPERATIONS_DIR}/morning-v31-preflight.json"

START_SESSION=false
WAIT_SECONDS=120
SKIP_FETCH=false

usage() {
  cat <<'EOF'
Usage: tasty6-morning-startup.sh [options]

Options:
  --start-session       Start tasty6-market-session.service after readiness passes.
  --wait-seconds N      Wait up to N seconds for live runtime evidence after starting (default: 120).
  --skip-fetch          Do not fetch origin/main while checking source synchronization.
  -h, --help            Show this help.

The script never starts tasty6-live-gateway and fails if that process is already running.
EOF
}

while (($#)); do
  case "$1" in
    --start-session)
      START_SESSION=true
      shift
      ;;
    --wait-seconds)
      WAIT_SECONDS="${2:-}"
      shift 2
      ;;
    --skip-fetch)
      SKIP_FETCH=true
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'unknown argument: %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ ! "${WAIT_SECONDS}" =~ ^[0-9]+$ ]] || ((WAIT_SECONDS < 0 || WAIT_SECONDS > 900)); then
  printf 'wait seconds must be between 0 and 900\n' >&2
  exit 2
fi

command_required() {
  command -v "$1" >/dev/null 2>&1 || {
    printf 'BLOCKED  missing command: %s\n' "$1" >&2
    exit 1
  }
}

for command in git jq curl systemctl pgrep df sha256sum; do
  command_required "${command}"
done

pass() { printf 'PASS     %s\n' "$*"; }
warn() { printf 'WARN     %s\n' "$*"; }
block() { printf 'BLOCKED  %s\n' "$*"; FAILURES=$((FAILURES + 1)); }
info() { printf 'INFO     %s\n' "$*"; }

FAILURES=0

# The normal market-session runner creates these runtime evidence directories before preflight.
# Morning readiness must do the same so a fresh/deployed clone is not falsely reported as
# "learning root not writable" merely because the runtime data tree has not been created yet.
if ! mkdir -p -- "${OPERATIONS_DIR}" "${LEARNING_ROOT}/calibration" "${LEARNING_ROOT}/daily"; then
  printf 'BLOCKED  unable to create runtime operations/learning directories\n' >&2
  exit 1
fi

printf '\nTASTY6 MORNING STARTUP / READINESS\n'
printf '==================================\n'
printf 'checked_at  %s\n' "$(date --iso-8601=seconds)"
printf 'repository  %s\n\n' "${REPOSITORY_DIR}"

# ---------------------------------------------------------------------------
# 1. Source / release identity
# ---------------------------------------------------------------------------
HEAD_SHA="$(git -C "${REPOSITORY_DIR}" rev-parse HEAD)"
BRANCH="$(git -C "${REPOSITORY_DIR}" branch --show-current)"
printf 'SOURCE\n'
printf '  branch    %s\n' "${BRANCH}"
printf '  commit    %s\n' "${HEAD_SHA}"

if [[ -z "$(git -C "${REPOSITORY_DIR}" status --porcelain)" ]]; then
  pass 'git worktree is clean'
else
  block 'git worktree has local changes'
fi

if [[ "${SKIP_FETCH}" == false ]] && git -C "${REPOSITORY_DIR}" remote get-url origin >/dev/null 2>&1; then
  if git -C "${REPOSITORY_DIR}" fetch --quiet origin main; then
    ORIGIN_SHA="$(git -C "${REPOSITORY_DIR}" rev-parse refs/remotes/origin/main)"
    if [[ "${HEAD_SHA}" == "${ORIGIN_SHA}" ]]; then
      pass 'local HEAD matches origin/main'
    else
      block "local HEAD does not match origin/main (origin ${ORIGIN_SHA})"
    fi
  else
    warn 'could not fetch origin/main; release pin will still be checked locally'
  fi
else
  info 'origin fetch skipped'
fi

if [[ -f "${RELEASE_MANIFEST}" ]]; then
  PINNED_SHA="$(jq -r '.sourceCommit // empty' "${RELEASE_MANIFEST}")"
  if [[ -n "${PINNED_SHA}" && "${PINNED_SHA}" == "${HEAD_SHA}" ]]; then
    pass 'release manifest sourceCommit matches HEAD'
  else
    block "release manifest sourceCommit does not match HEAD (pinned: ${PINNED_SHA:-missing})"
  fi
else
  block "release SHA manifest missing: ${RELEASE_MANIFEST}"
fi

# ---------------------------------------------------------------------------
# 2. Host safety / disk / authority
# ---------------------------------------------------------------------------
printf '\nHOST / AUTHORITY\n'
AVAILABLE_BYTES="$(df --output=avail -B1 "${REPOSITORY_DIR}" | tail -n 1 | tr -d ' ')"
MINIMUM_FREE_BYTES=$((20 * 1024 * 1024 * 1024))
if [[ "${AVAILABLE_BYTES}" =~ ^[0-9]+$ ]] && ((AVAILABLE_BYTES >= MINIMUM_FREE_BYTES)); then
  AVAILABLE_GIB=$((AVAILABLE_BYTES / 1024 / 1024 / 1024))
  pass "disk headroom ${AVAILABLE_GIB} GiB (minimum 20 GiB)"
else
  block "disk headroom below 20 GiB"
fi

if pgrep -f '[/]tasty6-live-gateway' >/dev/null 2>&1; then
  block 'tasty6-live-gateway is running; morning SIM/read-only startup refuses broker-write capability'
else
  pass 'broker-write gateway is absent'
fi

FAST_ACTIVATION="${LEARNING_ROOT}/fast-wave-activation.json"
if [[ -f "${FAST_ACTIVATION}" ]]; then
  info 'fast-wave activation file is present; runtime must still validate it before SIM authority'
else
  info 'fast-wave activation absent: bounded SIM_LEARNING_ACTIVE is enabled; broker writes remain disabled'
fi

# ---------------------------------------------------------------------------
# 3. Read-only UI/projection services
# ---------------------------------------------------------------------------
printf '\nREAD-ONLY SERVICES\n'
for service in tasty6-projection.service tasty6-ui.service; do
  state="$(systemctl --user is-active "${service}" 2>/dev/null || true)"
  if [[ "${state}" != active ]]; then
    info "starting ${service}"
    if ! systemctl --user start "${service}"; then
      block "failed to start ${service}"
      continue
    fi
  fi
  state="$(systemctl --user is-active "${service}" 2>/dev/null || true)"
  if [[ "${state}" == active ]]; then
    pass "${service} active"
  else
    block "${service} is ${state:-unknown}"
  fi
done

if curl --fail --silent --max-time 3 http://127.0.0.1:4175/projection-api/health \
  | jq -e '.authority == "READ_ONLY_PROJECTION"' >/dev/null 2>&1; then
  pass 'projection API is healthy and READ_ONLY_PROJECTION'
else
  block 'projection API health check failed'
fi

# ---------------------------------------------------------------------------
# 4. Repository preflight
# ---------------------------------------------------------------------------
printf '\nV3.1 PREFLIGHT\n'
mkdir -p -- "${OPERATIONS_DIR}"
printf '{"symbols":[],"authority":"MORNING_READINESS_OPERATING_PINS"}\n' >"${PREFLIGHT_OPERATING_PINS}.partial"
mv -- "${PREFLIGHT_OPERATING_PINS}.partial" "${PREFLIGHT_OPERATING_PINS}"
printf '{"symbols":[],"authority":"MORNING_READINESS_RESEARCH_PINS"}\n' >"${PREFLIGHT_RESEARCH_PINS}.partial"
mv -- "${PREFLIGHT_RESEARCH_PINS}.partial" "${PREFLIGHT_RESEARCH_PINS}"

if [[ ! -x "${PREFLIGHT_SCRIPT}" ]]; then
  block "preflight script missing or not executable: ${PREFLIGHT_SCRIPT}"
else
  if "${PREFLIGHT_SCRIPT}" \
    --manifest "${STRIKE_CAMPAIGN_MANIFEST}" \
    --learning-root "${LEARNING_ROOT}" \
    --release-sha-manifest "${RELEASE_MANIFEST}" \
    --operating-pins "${PREFLIGHT_OPERATING_PINS}" \
    --research-pins "${PREFLIGHT_RESEARCH_PINS}" \
    --output "${PREFLIGHT_OUTPUT}" >/tmp/tasty6-morning-preflight.json; then
    PREFLIGHT_STATUS="$(jq -r '.status // "UNKNOWN"' /tmp/tasty6-morning-preflight.json)"
    PREFLIGHT_FAILURES="$(jq -r '.failures | length' /tmp/tasty6-morning-preflight.json)"
    if [[ "${PREFLIGHT_STATUS}" == V3_1_CAMPAIGN_READY && "${PREFLIGHT_FAILURES}" == 0 ]]; then
      pass 'V3_1_CAMPAIGN_READY with zero failures'
    else
      block "preflight returned ${PREFLIGHT_STATUS} with ${PREFLIGHT_FAILURES} failures"
    fi
  else
    block 'V3.1 preflight command failed'
    if [[ -s /tmp/tasty6-morning-preflight.json ]]; then
      jq -r '.failures[]? | "         " + .' /tmp/tasty6-morning-preflight.json >&2 || true
    fi
  fi
fi

if ((FAILURES > 0)); then
  printf '\nRESULT: BLOCKED — %d readiness failure(s). Market session was not started.\n' "${FAILURES}" >&2
  exit 1
fi

# ---------------------------------------------------------------------------
# 5. Optional market-session start
# ---------------------------------------------------------------------------
if [[ "${START_SESSION}" == true ]]; then
  printf '\nMARKET SESSION\n'
  session_state="$(systemctl --user is-active tasty6-market-session.service 2>/dev/null || true)"
  if [[ "${session_state}" == active ]]; then
    pass 'tasty6-market-session.service already active'
  else
    info 'starting tasty6-market-session.service'
    if systemctl --user start tasty6-market-session.service; then
      pass 'market-session start requested successfully'
    else
      printf 'BLOCKED  failed to start tasty6-market-session.service\n' >&2
      exit 1
    fi
  fi

  if ((WAIT_SECONDS > 0)); then
    info "waiting up to ${WAIT_SECONDS}s for runtime projection/control-plane evidence"
    deadline=$((SECONDS + WAIT_SECONDS))
    while ((SECONDS < deadline)); do
      if [[ -s "${RUNTIME_PROJECTION}" ]] \
        && jq -e '.controlPlane and .provenance and .operatingContext' "${RUNTIME_PROJECTION}" >/dev/null 2>&1; then
        break
      fi
      sleep 2
    done
  fi
fi

# ---------------------------------------------------------------------------
# 6. Runtime summary
# ---------------------------------------------------------------------------
printf '\nRUNTIME\n'
if [[ -s "${RUNTIME_PROJECTION}" ]]; then
  jq -r '
    "  data_state       \(.provenance.dataState)",
    "  connection       \(.operatingContext.connectionState)",
    "  execution_mode   \(.operatingContext.executionMode)",
    "  market_data      \(.availability.marketData)",
    "  prediction       \(.availability.prediction)",
    "  options          \(.availability.options)",
    "  spreads          \(.availability.spreads)",
    "  broker_write     \(.liveControl.brokerWriteCapability)",
    "  generated_at     \(.provenance.generatedAt)",
    (if .controlPlane then
       "  engine           \(.controlPlane.engine.state)",
       "  source_lag_ms    \(.controlPlane.engine.sourceLagMs)",
       "  performance      \(.controlPlane.engine.performanceMode)"
     else empty end),
    (if .controlPlane.fastEntry then
       "  fast_activation  \(.controlPlane.fastEntry.activationState)",
       "  focus W/H/A      \(.controlPlane.fastEntry.focus.watch|length) / \(.controlPlane.fastEntry.focus.hot|length) / \(.controlPlane.fastEntry.focus.attack|length)",
       "  oi_symbols       \(.controlPlane.fastEntry.oiLandscapeSymbols|length)",
       "  armed/S/B        \(.controlPlane.fastEntry.armed) / \(.controlPlane.fastEntry.staged) / \(.controlPlane.fastEntry.blocked)",
       "  warm_failures    \(.controlPlane.fastEntry.warmBuildFailures)",
       "  trace_pending    \(.controlPlane.fastEntry.pendingTraceAudits)",
       "  trace_overflows  \(.controlPlane.fastEntry.traceAuditOverflows)"
     else empty end)
  ' "${RUNTIME_PROJECTION}"

  PRIMARY_SYMBOL="$(jq -r '.symbol // empty' "${RUNTIME_PROJECTION}")"
  if [[ -n "${PRIMARY_SYMBOL}" ]]; then
    TRACE="$(jq -c --arg symbol "${PRIMARY_SYMBOL}" '
      .controlPlane.fastEntry.decisionTraces[]? | select(.symbol == $symbol)
    ' "${RUNTIME_PROJECTION}" | head -n 1)"
    if [[ -n "${TRACE}" ]]; then
      BLOCKER="$(jq -r '.primaryBlocker.code // "NONE"' <<<"${TRACE}")"
      NEXT="$(jq -r '.nextCondition // "UNKNOWN"' <<<"${TRACE}")"
      DISP="$(jq -r '.disposition // "UNKNOWN"' <<<"${TRACE}")"
      printf '  primary_trace    %s\n' "${PRIMARY_SYMBOL}"
      printf '  disposition      %s\n' "${DISP}"
      printf '  blocker          %s\n' "${BLOCKER}"
      printf '  next_condition   %s\n' "${NEXT}"
    fi
  fi

  OVERFLOWS="$(jq -r '.controlPlane.fastEntry.traceAuditOverflows // 0' "${RUNTIME_PROJECTION}")"
  if [[ "${OVERFLOWS}" =~ ^[0-9]+$ ]] && ((OVERFLOWS > 0)); then
    printf '\nRESULT: BLOCKED — decision-trace audit overflow is non-zero.\n' >&2
    exit 1
  fi

  BROKER_WRITE="$(jq -r '.liveControl.brokerWriteCapability // "UNKNOWN"' "${RUNTIME_PROJECTION}")"
  if [[ "${BROKER_WRITE}" != NONE ]]; then
    printf '\nRESULT: BLOCKED — broker write is not NONE.\n' >&2
    exit 1
  fi

  DATA_STATE="$(jq -r '.provenance.dataState // "UNKNOWN"' "${RUNTIME_PROJECTION}")"
  CONNECTION="$(jq -r '.operatingContext.connectionState // "UNKNOWN"' "${RUNTIME_PROJECTION}")"
  if [[ "${DATA_STATE}" == LIVE_HEALTHY && "${CONNECTION}" == CONNECTED ]]; then
    printf '\nRESULT: READY TO OBSERVE / SIM — live source and control plane are healthy.\n'
  elif [[ "${START_SESSION}" == true ]]; then
    printf '\nRESULT: STARTED / WARMING — use the Why no trade? trace for the exact next condition.\n'
  else
    printf '\nRESULT: READY TO START SESSION — static readiness gates passed.\n'
  fi
else
  if [[ "${START_SESSION}" == true ]]; then
    printf '\nRESULT: STARTED / WARMING — runtime projection not available yet.\n'
  else
    printf '\nRESULT: READY TO START SESSION — static readiness gates passed; no live runtime projection is present.\n'
  fi
fi

printf '\nSTATUS SNAPSHOT\n'
if [[ -x "${STATUS_SCRIPT}" ]]; then
  "${STATUS_SCRIPT}" || true
fi
