#!/usr/bin/env bash

set -Eeuo pipefail

readonly REPOSITORY_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
readonly BIN_DIR="${REPOSITORY_DIR}/target/release"
readonly OUTPUT="${1:-${REPOSITORY_DIR}/data/operations/v31-release-sha256.json}"
readonly BINARIES=(
  tasty6-recorder
  tasty6-forecast-sidecar
  tasty6-session-engine
  tasty6-trade-qualification-sidecar
  tasty6-learning-compiler
  tasty6-learner-policy
  tasty6-compatibility-qualify
  tasty6-projection-server
)

if ! git -C "${REPOSITORY_DIR}" diff --quiet \
  || ! git -C "${REPOSITORY_DIR}" diff --cached --quiet \
  || [[ -n "$(git -C "${REPOSITORY_DIR}" ls-files --others --exclude-standard)" ]]; then
  printf 'refusing to pin release binaries from a dirty source tree\n' >&2
  exit 1
fi

mkdir -p -- "$(dirname -- "${OUTPUT}")"
binary_json='{}'
for executable in "${BINARIES[@]}"; do
  path="${BIN_DIR}/${executable}"
  if [[ ! -x "${path}" ]]; then
    printf 'missing release executable: %s\n' "${path}" >&2
    exit 1
  fi
  digest="$(sha256sum -- "${path}" | cut -d' ' -f1)"
  binary_json="$(jq --arg name "${executable}" --arg digest "${digest}" \
    '. + {($name):$digest}' <<<"${binary_json}")"
done

partial="${OUTPUT}.partial"
jq -n \
  --arg commit "$(git -C "${REPOSITORY_DIR}" rev-parse HEAD)" \
  --arg generated_at "$(date --iso-8601=seconds)" \
  --argjson binaries "${binary_json}" \
  '{schemaVersion:1,sourceCommit:$commit,generatedAt:$generated_at,binaries:$binaries}' \
  >"${partial}"
chmod 0600 -- "${partial}"
mv -- "${partial}" "${OUTPUT}"
printf 'V3_1_RELEASE_PINNED=%s\n' "${OUTPUT}"
