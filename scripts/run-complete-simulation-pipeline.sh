#!/usr/bin/env bash

set -euo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
readonly SOURCE_DIR="${1:?usage: run-complete-simulation-pipeline.sh <recording-dir> <output-dir>}"
readonly OUTPUT_DIR="${2:?usage: run-complete-simulation-pipeline.sh <recording-dir> <output-dir>}"
readonly PRIMARY_SYMBOL="${TASTY6_PRIMARY_SYMBOL:-SPY}"
readonly MODEL="${TASTY6_OPTION_MODEL:-momentum}"
readonly HORIZON_SECONDS="${TASTY6_HORIZON_SECONDS:-300}"
readonly DECISION_INTERVAL_SECONDS="${TASTY6_DECISION_INTERVAL_SECONDS:-30}"
readonly MAX_SIMULATION_ORDERS_PER_FRAME="${TASTY6_MAX_SIMULATION_ORDERS_PER_FRAME:-8}"
readonly POSITION_EVALUATION_INTERVAL_MS="${TASTY6_POSITION_EVALUATION_INTERVAL_MS:-1000}"
readonly EXISTING_REPLAY_DIR="${TASTY6_EXISTING_REPLAY_DIR:-}"
readonly BIN_DIR="${REPOSITORY_DIR}/target/release"

if [[ -e "${OUTPUT_DIR}" ]]; then
  printf 'Refusing to overwrite pipeline output: %s\n' "${OUTPUT_DIR}" >&2
  exit 1
fi
if [[ -z "${EXISTING_REPLAY_DIR}" && ! -f "${SOURCE_DIR}/normalized.t6j" ]]; then
  printf 'Recording has no normalized journal: %s\n' "${SOURCE_DIR}" >&2
  exit 1
fi
if [[ -n "${EXISTING_REPLAY_DIR}" ]] \
  && [[ ! -f "${EXISTING_REPLAY_DIR}/canonical.t6j" || ! -f "${EXISTING_REPLAY_DIR}/snapshots.t6j" ]]; then
  printf 'Existing replay must contain canonical.t6j and snapshots.t6j: %s\n' "${EXISTING_REPLAY_DIR}" >&2
  exit 1
fi

cd -- "${REPOSITORY_DIR}"
cargo build --release --workspace --bins
mkdir -p -- "${OUTPUT_DIR}"

readonly REPLAY_DIR="${OUTPUT_DIR}/replay"
readonly MOVERS_DIR="${OUTPUT_DIR}/movers"
readonly PREDICTIONS_DIR="${OUTPUT_DIR}/predictions"
readonly LABELS_DIR="${OUTPUT_DIR}/labels"
readonly OPTIONS_DIR="${OUTPUT_DIR}/options"
readonly SIMULATION_DIR="${OUTPUT_DIR}/simulation"
readonly POSITIONS_DIR="${OUTPUT_DIR}/positions"
readonly MANAGEMENT_DIR="${OUTPUT_DIR}/position-management"
readonly RESEARCH_DIR="${OUTPUT_DIR}/research"
readonly UI_DIR="${OUTPUT_DIR}/ui"

if [[ -n "${EXISTING_REPLAY_DIR}" ]]; then
  ln -s -- "$(realpath -- "${EXISTING_REPLAY_DIR}")" "${REPLAY_DIR}"
else
  "${BIN_DIR}/tasty6-replay" normalized \
    "${SOURCE_DIR}/normalized.t6j" \
    --output-dir "${REPLAY_DIR}"
fi

readonly MOVER_SYMBOLS="$(awk '!/^#/ { for (i = 1; i <= NF; i++) print $i }' \
  "${REPOSITORY_DIR}/config/mover-universe.txt" | paste -sd,)"
"${BIN_DIR}/tasty6-movers" compute \
  "${REPLAY_DIR}" \
  --output-dir "${MOVERS_DIR}" \
  --symbols "${MOVER_SYMBOLS}" \
  --decision-interval-seconds "${DECISION_INTERVAL_SECONDS}" \
  --persist-direction-limit 10

"${BIN_DIR}/tasty6-predict" stream \
  "${REPLAY_DIR}" \
  --output-dir "${PREDICTIONS_DIR}" \
  --symbol "${PRIMARY_SYMBOL}" \
  --active-model "${MODEL}" \
  --active-horizon-seconds "${HORIZON_SECONDS}" \
  --decision-interval-seconds "${DECISION_INTERVAL_SECONDS}" \
  --movers-journal "${MOVERS_DIR}/movers.t6j"

"${BIN_DIR}/tasty6-label" \
  "${PREDICTIONS_DIR}" \
  "${REPLAY_DIR}" \
  --output-dir "${LABELS_DIR}"

mkdir -p -- "${OPTIONS_DIR}"
"${BIN_DIR}/tasty6-option-model" \
  "${REPLAY_DIR}/canonical.t6j" \
  --prediction-records "${PREDICTIONS_DIR}/observations.t6j" \
  --output "${OPTIONS_DIR}/option-model-report.json" \
  --contracts-ui-output "${OPTIONS_DIR}/contracts-ui.json" \
  --candidate-stream-output-dir "${OPTIONS_DIR}/input-stream" \
  --model "${MODEL}" \
  --horizon-seconds "${HORIZON_SECONDS}"

"${BIN_DIR}/tasty6-candidate-stream" \
  "${OPTIONS_DIR}/input-stream/candidate-inputs.jsonl" \
  --output-dir "${OPTIONS_DIR}/candidates" \
  --max-simulation-orders-per-frame "${MAX_SIMULATION_ORDERS_PER_FRAME}"

"${BIN_DIR}/tasty6-sim-exchange" \
  --market-journal "${REPLAY_DIR}/canonical.t6j" \
  --input "${OPTIONS_DIR}/candidates/simulation-input.json" \
  --output-dir "${SIMULATION_DIR}" \
  --source-mode replay

"${BIN_DIR}/tasty6-positions" import-simulation \
  --candidate-output "${OPTIONS_DIR}/candidates/candidate-outputs.jsonl" \
  --simulation-dir "${SIMULATION_DIR}" \
  --output-dir "${POSITIONS_DIR}"

"${BIN_DIR}/tasty6-positions" manage-replay \
  "${POSITIONS_DIR}" \
  "${REPLAY_DIR}/canonical.t6j" \
  --output-dir "${MANAGEMENT_DIR}" \
  --evaluation-interval-ms "${POSITION_EVALUATION_INTERVAL_MS}"

mkdir -p -- "${RESEARCH_DIR}"
"${BIN_DIR}/tasty6-research-project" \
  --predictions-journal "${PREDICTIONS_DIR}/observations.t6j" \
  --candidate-output "${OPTIONS_DIR}/candidates/candidate-outputs.jsonl" \
  --simulation-report "${SIMULATION_DIR}/sim-exchange-report.json" \
  --position-updates-journal "${MANAGEMENT_DIR}/position-updates.t6j" \
  --output "${RESEARCH_DIR}/observations.jsonl"

readonly CONFIG_HASH="$(jq -r '.config_hash' "${PREDICTIONS_DIR}/prediction-stream-report.json")"
"${BIN_DIR}/tasty6-research" \
  "${RESEARCH_DIR}/observations.jsonl" \
  --output "${RESEARCH_DIR}/research-report.json" \
  --experiment-name "complete-simulation-${PRIMARY_SYMBOL}" \
  --code-version "tasty6-pipeline-v1" \
  --config-hash "${CONFIG_HASH}" \
  --cost-model-version "conservative_quote_costs_v1" \
  --fill-policy-version "conservative_natural_side_v1"

mkdir -p -- "${UI_DIR}"
"${BIN_DIR}/tasty6-replay" project-ui \
  "${REPLAY_DIR}" \
  --symbol "${PRIMARY_SYMBOL}" \
  --output "${UI_DIR}/replay-view.json" \
  --movers-journal "${MOVERS_DIR}/movers.t6j" \
  --predictions-journal "${PREDICTIONS_DIR}/observations.t6j" \
  --prediction-model-version "FIXED_MOMENTUM_60S_V1" \
  --prediction-horizon-seconds "${HORIZON_SECONDS}" \
  --option-model-report "${OPTIONS_DIR}/option-model-report.json" \
  --contracts-json "${OPTIONS_DIR}/contracts-ui.json" \
  --spreads-json "${OPTIONS_DIR}/candidates/latest-spreads-ui.json" \
  --positions-journal "${MANAGEMENT_DIR}/position-updates.t6j" \
  --research-report "${RESEARCH_DIR}/research-report.json" \
  --tracking-roster "${MOVERS_DIR}/tracking-roster.json" \
  --views-dir "${UI_DIR}/views"

python3 - "${OUTPUT_DIR}" <<'PY'
import hashlib
import json
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
prediction = json.loads((root / "predictions/prediction-stream-report.json").read_text())
artifacts = [
    ("MARKET", "replay/canonical.t6j"),
    ("MOVERS", "movers/movers.t6j"),
    ("PREDICTIONS", "predictions/observations.t6j"),
    ("OUTCOMES", "labels/outcomes.t6j"),
    ("CANDIDATES", "options/candidates/candidate-outputs.jsonl"),
    ("EXECUTIONS", "simulation/execution.t6j"),
    ("POSITIONS", "position-management/position-updates.t6j"),
    ("LEDGER", "research/observations.jsonl"),
]
rows = []
for stage, relative in artifacts:
    path = root / relative
    data = path.read_bytes()
    rows.append({
        "stage": stage,
        "path": str(path),
        "sha256": hashlib.sha256(data).hexdigest(),
        "event_count": data.count(b"\n") if relative.endswith(".jsonl") else 1,
    })
document = {
    "session_id": prediction["session_id"],
    "expected_observations": prediction["completeness"]["expected_observations"],
    "actual_observations": prediction["completeness"]["actual_observations"],
    "missing_observations": prediction["completeness"]["missing_observations"],
    "reconstructable_pnl": True,
    "artifacts": rows,
}
(root / "engine-input.json").write_text(json.dumps(document, indent=2) + "\n")
PY

"${BIN_DIR}/tasty6-engine" \
  --mode simulation \
  --input "${OUTPUT_DIR}/engine-input.json" \
  --output "${OUTPUT_DIR}/engine-report.json"

"${BIN_DIR}/tasty6-journal" session-report "${OUTPUT_DIR}" \
  --output "${OUTPUT_DIR}/session-storage-report.json" \
  --event-count "$(jq -r '.completeness.actual_observations' "${PREDICTIONS_DIR}/prediction-stream-report.json")" \
  --symbol-count "$(jq -r '.tracked_symbols | length' "${MOVERS_DIR}/mover-report.json")" \
  --option-contract-count "$(jq -r '.selected_contracts' "${OPTIONS_DIR}/option-model-report.json")"

printf 'TASTY6_PIPELINE=PASS\nOUTPUT=%s\n' "${OUTPUT_DIR}"
