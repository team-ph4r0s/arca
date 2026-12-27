#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.
#
# Capture a live screenshot and UI hierarchy dump from a connected Android device.
# Usage:
#   tools/android/qa-capture.sh <out-dir> <shot-name> [--no-dump]
# Environment:
#   ANDROID_SERIAL   device serial (optional when exactly one device is connected)
#   ADB_BIN          adb executable (default: adb)
#   QA_RETRIES       retry count for flaky adb calls (default: 3)
#
# Never alters app source or default FLAG_SECURE behavior; if the active window has
# FLAG_SECURE enabled, screencap returns empty/black pixels or non-zero status and
# this script reports that clearly.

set -euo pipefail

if [ "$#" -lt 2 ]; then
    echo "usage: $0 <out-dir> <shot-name> [--no-dump]" >&2
    exit 2
fi

OUT_DIR="$1"
NAME="$2"
DUMP=1
if [ "${3:-}" = "--no-dump" ]; then
    DUMP=0
fi

SERIAL="${ANDROID_SERIAL:-}"
ADB="${ADB_BIN:-adb}"
RETRIES="${QA_RETRIES:-3}"
if [ -z "$SERIAL" ]; then
    mapfile -t attached < <("$ADB" devices | awk 'NR>1 && $2=="device" {print $1}')
    if [ "${#attached[@]}" -eq 1 ]; then
        SERIAL="${attached[0]}"
    else
        echo "error: set ANDROID_SERIAL=<serial> (found ${#attached[@]} connected device(s))" >&2
        exit 2
    fi
fi
REMOTE_PNG="/data/local/tmp/arca-qa-${NAME}.png"
REMOTE_XML="/data/local/tmp/arca-qa-${NAME}.xml"

mkdir -p "$OUT_DIR"

cleanup() {
    "$ADB" -s "$SERIAL" shell "rm -f '$REMOTE_PNG' '$REMOTE_XML'" >/dev/null 2>&1 || true
}
trap cleanup EXIT

retry() {
    local attempt=1
    while true; do
        if "$@"; then
            return 0
        fi
        if [ "$attempt" -ge "$RETRIES" ]; then
            return 1
        fi
        attempt=$((attempt + 1))
        sleep 1
    done
}

retry "$ADB" -s "$SERIAL" shell "screencap -p '$REMOTE_PNG'"
retry "$ADB" -s "$SERIAL" pull "$REMOTE_PNG" "$OUT_DIR/${NAME}.png" >/dev/null

if [ ! -s "$OUT_DIR/${NAME}.png" ]; then
    echo "qa-capture: empty PNG for ${NAME} (FLAG_SECURE active or display off?)" >&2
    exit 3
fi

if [ "$DUMP" -eq 1 ]; then
    if retry "$ADB" -s "$SERIAL" shell "uiautomator dump '$REMOTE_XML'" >/dev/null 2>&1; then
        retry "$ADB" -s "$SERIAL" pull "$REMOTE_XML" "$OUT_DIR/${NAME}.xml" >/dev/null 2>&1 || true
    fi
fi

echo "qa-capture: saved $OUT_DIR/${NAME}.png"
