#!/usr/bin/env bash
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
for manifest in \
  "$repo_root/volatility/Cargo.toml" \
  "$repo_root/structure/Cargo.toml" \
  "$repo_root/variance/Cargo.toml"
do
  if rg -n 'tasty6-market|tasty6-platform|reqwest|secret-service' "$manifest"; then
    echo "forbidden market/write dependency in $manifest" >&2
    exit 1
  fi
done

if rg -n 'BrokerWriteAdapter|submit_confirmed_live|SubmitBrokerOrder' \
  "$repo_root/volatility" "$repo_root/structure" "$repo_root/variance"; then
  echo "volatility domain acquired broker-write vocabulary" >&2
  exit 1
fi

echo "volatility boundary verified: no broker-write dependencies or APIs"
