#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
CONFIG_ROOT="${XDG_CONFIG_HOME:-${HOME}/.config}"
ENVIRONMENT_DIR="${CONFIG_ROOT}/tasty6"
UNIT_DIR="${CONFIG_ROOT}/systemd/user"

install -d -m 0700 "${ENVIRONMENT_DIR}"
install -d -m 0755 "${UNIT_DIR}"

escaped_root="${ROOT//\\/\\\\}"
escaped_root="${escaped_root//\"/\\\"}"
environment_tmp="$(mktemp "${ENVIRONMENT_DIR}/environment.XXXXXX")"
trap 'rm -f -- "${environment_tmp}"' EXIT
printf 'TASTY6_HOME="%s"\n' "${escaped_root}" >"${environment_tmp}"
chmod 0600 "${environment_tmp}"
mv -f -- "${environment_tmp}" "${ENVIRONMENT_DIR}/environment"
trap - EXIT

for unit in "${ROOT}"/ops/systemd/tasty6-*.service "${ROOT}"/ops/systemd/tasty6-*.timer; do
  install -m 0644 "${unit}" "${UNIT_DIR}/$(basename -- "${unit}")"
done

path_template="${ROOT}/ops/systemd/tasty6-qualified-pipeline@.path.in"
path_tmp="$(mktemp "${UNIT_DIR}/tasty6-qualified-pipeline@.path.XXXXXX")"
trap 'rm -f -- "${path_tmp}"' EXIT
while IFS= read -r line || [[ -n "${line}" ]]; do
  printf '%s\n' "${line//@TASTY6_HOME@/${ROOT}}"
done <"${path_template}" >"${path_tmp}"
chmod 0644 "${path_tmp}"
mv -f -- "${path_tmp}" "${UNIT_DIR}/tasty6-qualified-pipeline@.path"
trap - EXIT

systemctl --user daemon-reload
printf 'Installed Tasty6 user services with TASTY6_HOME=%s\n' "${ROOT}"
