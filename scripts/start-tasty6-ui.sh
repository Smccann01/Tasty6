#!/usr/bin/env bash

set -Eeuo pipefail

readonly SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
readonly REPOSITORY_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
readonly UI_DIR="${REPOSITORY_DIR}/ui"

if [[ ! -f "${UI_DIR}/package-lock.json" ]]; then
  printf 'UI dependencies are not locked; run npm install in %s\n' "${UI_DIR}" >&2
  exit 1
fi
if [[ ! -d "${UI_DIR}/node_modules" ]]; then
  printf 'UI dependencies are not installed; run npm ci in %s\n' "${UI_DIR}" >&2
  exit 1
fi
if [[ ! -f "${UI_DIR}/public/replay-view.json" ]]; then
  printf 'authoritative market projection is unavailable: %s\n' \
    "${UI_DIR}/public/replay-view.json" >&2
  exit 1
fi

exec npm --prefix "${UI_DIR}" run dev
