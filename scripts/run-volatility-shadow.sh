#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 3 || $# -gt 5 ]]; then
  echo "usage: $0 CANONICAL_JOURNAL UNDERLYING OUTPUT_DIRECTORY [CANDIDATE_INPUT] [MANAGEMENT_CONTEXT]" >&2
  exit 2
fi

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
journal_path=$1
underlying=$2
output_directory=$3
candidate_input=${4:-}
management_context=${5:-}

mkdir -p "$output_directory"
input_path="$output_directory/volatility-input.json"
report_path="$output_directory/volatility-report.json"
sim_path="$output_directory/variance-sim-report.json"
ledger_path="$output_directory/candidate-evidence.sqlite"

adapter_arguments=(
  "$journal_path"
  --underlying "$underlying"
  --output "$input_path"
)
if [[ -n "$candidate_input" ]]; then
  adapter_arguments+=(--candidate-input "$candidate_input")
fi
if [[ -n "$management_context" ]]; then
  adapter_arguments+=(--management-context "$management_context")
fi

cd "$repo_root"
cargo run -p tasty6-volatility-app --bin tasty6-volatility-journal -- "${adapter_arguments[@]}"
cargo run -p tasty6-volatility-app --bin tasty6-volatility -- \
  "$input_path" --output "$report_path"

latest_report=${TASTY6_VOLATILITY_LATEST:-"$repo_root/data/operations/volatility-report.json"}
mkdir -p "$(dirname "$latest_report")"
latest_partial="${latest_report}.partial"
install -m 0600 "$report_path" "$latest_partial"
mv "$latest_partial" "$latest_report"

if [[ -n "$candidate_input" ]]; then
  cargo run -p tasty6-volatility-app --bin tasty6-variance-sim -- \
    "$candidate_input" "$report_path" \
    --evidence-ledger "$ledger_path" \
    --output "$sim_path"
fi

echo "VOLATILITY_SHADOW=COMPLETE"
echo "AUTHORITY=REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY"
echo "LATEST_REPORT=$latest_report"
