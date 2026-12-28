#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.
#
# Runs the Arca design, parity, copy, and size-budget checks via arca-devtools.
#
#   tools/check-devtools.sh            # default (non-strict) mode
#   tools/check-devtools.sh --strict   # pass --strict to strict-capable checks
set -euo pipefail
cd "$(dirname "$0")/.."

strict=0
for arg in "$@"; do
  case "$arg" in
    --strict)
      strict=1
      ;;
    -h|--help)
      printf 'usage: %s [--strict]\n' "$0"
      exit 0
      ;;
    *)
      printf 'check-devtools: unknown argument: %s\n' "$arg" >&2
      exit 2
      ;;
  esac
done

for cmd in check-tokens check-parity lint-copy; do
  printf '=== arca-devtools %s ===\n' "$cmd"
  if [ "$strict" -eq 1 ]; then
    # shellcheck disable=SC2086
    cargo run --quiet -p arca-devtools --locked ${ARCA_CARGO_FLAGS:-} -- "$cmd" . --strict
  else
    # shellcheck disable=SC2086
    cargo run --quiet -p arca-devtools --locked ${ARCA_CARGO_FLAGS:-} -- "$cmd" .
  fi
done

printf '=== arca-devtools check-budget ===\n'
# shellcheck disable=SC2086
cargo run --quiet -p arca-devtools --locked ${ARCA_CARGO_FLAGS:-} -- check-budget .
