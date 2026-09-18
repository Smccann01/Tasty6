#!/usr/bin/env bash

set -Eeuo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
readonly RECORDING_DIR="${1:?usage: run-multi-mover-predictions.sh <recording-dir> <output-dir>}"
readonly OUTPUT_DIR="${2:?usage: run-multi-mover-predictions.sh <recording-dir> <output-dir>}"
readonly MODEL="${TASTY6_OPTION_MODEL:-momentum}"
readonly HORIZON_SECONDS="${TASTY6_HORIZON_SECONDS:-300}"
readonly DECISION_INTERVAL_SECONDS="${TASTY6_DECISION_INTERVAL_SECONDS:-30}"
readonly EXISTING_REPLAY_DIR="${TASTY6_EXISTING_REPLAY_DIR:-}"
readonly BIN_DIR="${REPOSITORY_DIR}/target/release"

if [[ -e "${OUTPUT_DIR}" ]]; then
  printf 'Refusing to overwrite multi-mover output: %s\n' "${OUTPUT_DIR}" >&2
  exit 1
fi
if [[ -z "${EXISTING_REPLAY_DIR}" && ! -f "${RECORDING_DIR}/normalized.t6j" ]]; then
  printf 'Recording has no normalized journal: %s\n' "${RECORDING_DIR}" >&2
  exit 1
fi
if [[ -n "${EXISTING_REPLAY_DIR}" ]] \
  && [[ ! -f "${EXISTING_REPLAY_DIR}/canonical.t6j" || ! -f "${EXISTING_REPLAY_DIR}/snapshots.t6j" ]]; then
  printf 'Existing replay must contain canonical.t6j and snapshots.t6j: %s\n' "${EXISTING_REPLAY_DIR}" >&2
  exit 1
fi

for executable in tasty6-replay tasty6-movers tasty6-predict tasty6-label; do
  if [[ ! -x "${BIN_DIR}/${executable}" ]]; then
    printf 'Required release executable is missing: %s\n' "${BIN_DIR}/${executable}" >&2
    exit 1
  fi
done

mkdir -p -- "${OUTPUT_DIR}"
if [[ -n "${EXISTING_REPLAY_DIR}" ]]; then
  readonly REPLAY_DIR="${EXISTING_REPLAY_DIR}"
else
  readonly REPLAY_DIR="${OUTPUT_DIR}/replay"
fi
readonly MOVERS_DIR="${OUTPUT_DIR}/movers"
readonly PREDICTIONS_DIR="${OUTPUT_DIR}/predictions"
readonly LABELS_DIR="${OUTPUT_DIR}/labels"
readonly UI_DIR="${OUTPUT_DIR}/ui"
readonly VIEWS_DIR="${UI_DIR}/views"

if [[ -z "${EXISTING_REPLAY_DIR}" ]]; then
  "${BIN_DIR}/tasty6-replay" normalized \
    "${RECORDING_DIR}/normalized.t6j" \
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

mapfile -t ROSTER_SYMBOLS < <(
  jq -er '.tracked_symbols | if length > 0 and length <= 100 then .[] else error("session must contain 1-100 admitted symbols") end' \
    "${MOVERS_DIR}/mover-report.json"
)

mkdir -p -- "${PREDICTIONS_DIR}" "${LABELS_DIR}" "${VIEWS_DIR}"
for symbol in "${ROSTER_SYMBOLS[@]}"; do
  if [[ ! "${symbol}" =~ ^[A-Z][A-Z0-9./-]{0,14}$ ]]; then
    printf 'Tracking roster contains an invalid symbol\n' >&2
    exit 1
  fi
  symbol_predictions="${PREDICTIONS_DIR}/${symbol}"
  symbol_labels="${LABELS_DIR}/${symbol}"
  symbol_view="${VIEWS_DIR}/${symbol}.json"

  "${BIN_DIR}/tasty6-predict" stream \
    "${REPLAY_DIR}" \
    --output-dir "${symbol_predictions}" \
    --symbol "${symbol}" \
    --active-model "${MODEL}" \
    --active-horizon-seconds "${HORIZON_SECONDS}" \
    --decision-interval-seconds "${DECISION_INTERVAL_SECONDS}" \
    --movers-journal "${MOVERS_DIR}/movers.t6j" \
    --tracking-journal "${MOVERS_DIR}/tracking.t6j"

  "${BIN_DIR}/tasty6-label" \
    "${symbol_predictions}" \
    "${REPLAY_DIR}" \
    --output-dir "${symbol_labels}"

  active_model_version="$(jq -er '.active_model_version' \
    "${symbol_predictions}/prediction-stream-report.json")"
  "${BIN_DIR}/tasty6-replay" project-ui \
    "${REPLAY_DIR}" \
    --symbol "${symbol}" \
    --output "${symbol_view}" \
    --movers-journal "${MOVERS_DIR}/movers.t6j" \
    --predictions-journal "${symbol_predictions}/observations.t6j" \
    --prediction-model-version "${active_model_version}" \
    --prediction-horizon-seconds "${HORIZON_SECONDS}"
done

mapfile -t FINAL_ROSTER_SYMBOLS < <(
  jq -er '.roster | if length > 0 and length <= 20 then .[].symbol else error("final roster must contain 1-20 symbols") end' \
    "${MOVERS_DIR}/tracking-roster.json"
)
PRIMARY_VIEW_SYMBOL="${FINAL_ROSTER_SYMBOLS[0]}"
for symbol in "${FINAL_ROSTER_SYMBOLS[@]}"; do
  if [[ "${symbol}" == "AMD" ]]; then
    PRIMARY_VIEW_SYMBOL="AMD"
    break
  fi
done
readonly PRIMARY_VIEW_SYMBOL
readonly PRIMARY_MODEL_VERSION="$(jq -er '.active_model_version' \
  "${PREDICTIONS_DIR}/${PRIMARY_VIEW_SYMBOL}/prediction-stream-report.json")"
readonly ROSTER_VIEWS_DIR="${UI_DIR}/roster-views"
"${BIN_DIR}/tasty6-replay" project-ui \
  "${REPLAY_DIR}" \
  --symbol "${PRIMARY_VIEW_SYMBOL}" \
  --output "${UI_DIR}/replay-view.json" \
  --movers-journal "${MOVERS_DIR}/movers.t6j" \
  --predictions-journal "${PREDICTIONS_DIR}/${PRIMARY_VIEW_SYMBOL}/observations.t6j" \
  --prediction-model-version "${PRIMARY_MODEL_VERSION}" \
  --prediction-horizon-seconds "${HORIZON_SECONDS}" \
  --tracking-roster "${MOVERS_DIR}/tracking-roster.json" \
  --views-dir "${ROSTER_VIEWS_DIR}"

for symbol in "${ROSTER_SYMBOLS[@]}"; do
  symbol_view="${VIEWS_DIR}/${symbol}.json"
  jq --slurpfile aggregate "${UI_DIR}/replay-view.json" \
    '.movers = $aggregate[0].movers | .availability.movers = $aggregate[0].availability.movers' \
    "${symbol_view}" >"${symbol_view}.partial"
  mv -- "${symbol_view}.partial" "${symbol_view}"
done

python3 - "${OUTPUT_DIR}" "${ROSTER_SYMBOLS[@]}" <<'PY'
import hashlib
import json
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
symbols = sys.argv[2:]
artifacts = []
for symbol in symbols:
    prediction_report = root / "predictions" / symbol / "prediction-stream-report.json"
    label_report = root / "labels" / symbol / "label-report.json"
    view = root / "ui" / "views" / f"{symbol}.json"
    report = json.loads(prediction_report.read_text())
    if report["symbol"] != symbol or report["completeness"]["missing_observations"] != 0:
        raise SystemExit(f"incomplete prediction evidence for {symbol}")
    for kind, path in (("PREDICTION", prediction_report), ("LABEL", label_report), ("UI", view)):
        artifacts.append({
            "symbol": symbol,
            "kind": kind,
            "path": str(path.relative_to(root)),
            "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
        })

main_view = root / "ui" / "replay-view.json"
main_document = json.loads(main_view.read_text())
artifacts.append({
    "symbol": main_document["symbol"],
    "kind": "UI_MAIN",
    "path": str(main_view.relative_to(root)),
    "sha256": hashlib.sha256(main_view.read_bytes()).hexdigest(),
})

document = {
    "schema_version": 1,
    "status": "MULTI_MOVER_PREDICTIONS_COMPLETE",
    "symbols": symbols,
    "symbol_count": len(symbols),
    "broker_write_capability": "NONE",
    "primary_view_symbol": main_document["symbol"],
    "artifacts": artifacts,
}
(root / "multi-mover-report.json").write_text(json.dumps(document, indent=2) + "\n")
PY

(
  cd -- "${OUTPUT_DIR}"
  find predictions labels ui/views ui/replay-view.json -type f -print0 \
    | sort -z \
    | xargs -0 sha256sum > checksums.sha256
  sha256sum -c checksums.sha256
)

printf 'MULTI_MOVER_PREDICTIONS=PASS\n'
printf 'SYMBOLS=%s\n' "$(IFS=,; printf '%s' "${ROSTER_SYMBOLS[*]}")"
printf 'OUTPUT=%s\n' "${OUTPUT_DIR}"
printf 'BROKER_WRITE_CAPABILITY=NONE\n'
