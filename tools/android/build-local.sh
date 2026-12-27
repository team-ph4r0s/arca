#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.
#
# Builds the signed package on a developer machine (Linux or WSL) the same way the `package`
# job of .github/workflows/android.yml does: Wasm guest -> native libraries for the selected ABIs
# (16 KiB page size, linker only from the NDK) -> tools/android/build-apk.sh.
#
#   tools/android/build-local.sh
#
# Environment:
#   ANDROID_HOME / ANDROID_SDK_ROOT
#                       SDK root with build-tools, platforms;android-36 and the NDK
#                       (fallback: $HOME/android-sdk, /root/android-sdk, /opt/android-sdk)
#   ANDROID_NDK_HOME / ANDROID_NDK_ROOT / NDK_HOME / ARCA_NDK
#                       NDK directory (default: newest valid under $ANDROID_HOME/ndk)
#   ARCA_BUILD_TOOLS    build-tools version directory name (default: 36.0.0 if installed,
#                       else newest installed with aapt2)
#   ARCA_ABIS           ABIs to build and package, space- or comma-separated
#                       (default: "arm64-v8a armeabi-v7a x86_64")
#   CARGO_TARGET_DIR    Cargo target directory (default: target)
#   ARCA_NATIVE_DIR     directory for <abi>/libarca_jni.so (default: native)
#   ARCA_CARGO_FLAGS    extra flags passed to cargo (for example --offline)
#   ARCA_RELEASE=1      release build: refuses placeholder attribution (use for tagged builds)
#   ARCA_KEYSTORE, ARCA_KEYSTORE_PASS, ARCA_KEY_ALIAS [, ARCA_KEY_PASS]
#                       the release key; without it ARCA_THROWAWAY_KEY=1 is used (test builds)
#   ARCA_OUT            output directory (default: dist)
# The passwords are read from the environment only; they are never printed or written.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
die() { printf 'build-local: %s\n' "$*" >&2; exit 1; }

resolve_sdk() {
    if [ -n "${ANDROID_HOME:-}" ]; then
        [ -d "$ANDROID_HOME" ] || die "ANDROID_HOME ($ANDROID_HOME) does not exist"
        printf '%s\n' "$ANDROID_HOME"
    elif [ -n "${ANDROID_SDK_ROOT:-}" ]; then
        [ -d "$ANDROID_SDK_ROOT" ] || die "ANDROID_SDK_ROOT ($ANDROID_SDK_ROOT) does not exist"
        printf '%s\n' "$ANDROID_SDK_ROOT"
    else
        local cand
        for cand in "$HOME/android-sdk" /root/android-sdk /opt/android-sdk; do
            if [ -d "$cand" ]; then
                printf '%s\n' "$cand"
                return 0
            fi
        done
        die "set ANDROID_HOME to the Android SDK (checked \$HOME/android-sdk, /root/android-sdk, /opt/android-sdk)"
    fi
}

resolve_ndk() {
    local sdk="$1" v="" ndk="" ndk_var="" ndks="" cand=""
    for v in ANDROID_NDK_HOME ANDROID_NDK_ROOT NDK_HOME ARCA_NDK; do
        if [ -n "${!v:-}" ]; then
            ndk="${!v}"
            ndk_var="$v"
            break
        fi
    done
    if [ -n "$ndk" ]; then
        [ -d "$ndk" ] || die "$ndk_var ($ndk) does not exist"
        [ -d "$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin" ] \
            || die "$ndk_var ($ndk) is missing toolchains/llvm/prebuilt/linux-x86_64/bin"
        printf '%s\n' "$ndk"
        return 0
    fi
    if [ -d "$sdk/ndk" ]; then
        ndks="$(find "$sdk/ndk" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | LC_ALL=C sort -V -r || true)"
        while IFS= read -r cand; do
            [ -n "$cand" ] || continue
            if [ -d "$cand/toolchains/llvm/prebuilt/linux-x86_64/bin" ]; then
                printf '%s\n' "$cand"
                return 0
            fi
        done <<< "$ndks"
    fi
    die "no usable Android NDK found under $sdk/ndk (set ANDROID_NDK_HOME or NDK_HOME)"
}

resolve_build_tools() {
    local sdk="$1" available="" d="" cand="" sorted_desc=""
    if [ -d "$sdk/build-tools" ]; then
        for d in "$sdk/build-tools"/*; do
            [ -d "$d" ] || continue
            available+="${available:+$'\n'}$(basename "$d")"
        done
        [ -n "$available" ] && available="$(printf '%s\n' "$available" | LC_ALL=C sort -V)"
    fi
    local avail_csv="${available//$'\n'/, }"
    [ -n "$avail_csv" ] || avail_csv="none"
    if [ -n "${ARCA_BUILD_TOOLS:-}" ]; then
        if [ -d "$sdk/build-tools/$ARCA_BUILD_TOOLS" ]; then
            printf '%s\n' "$ARCA_BUILD_TOOLS"
            return 0
        fi
        die "ARCA_BUILD_TOOLS='$ARCA_BUILD_TOOLS' not found at $sdk/build-tools/$ARCA_BUILD_TOOLS (installed: $avail_csv; e.g. set ARCA_BUILD_TOOLS=36.0.0)"
    fi
    if [ -x "$sdk/build-tools/36.0.0/aapt2" ]; then
        printf '%s\n' "36.0.0"
        return 0
    fi
    [ -n "$available" ] || die "no build-tools installed under $sdk/build-tools (install build-tools;36.0.0)"
    sorted_desc="$(printf '%s\n' "$available" | LC_ALL=C sort -V -r)"
    while IFS= read -r cand; do
        [ -n "$cand" ] || continue
        if [ -x "$sdk/build-tools/$cand/aapt2" ]; then
            printf '%s\n' "$cand"
            return 0
        fi
    done <<< "$sorted_desc"
    die "no usable build-tools (with aapt2) found under $sdk/build-tools (installed: $avail_csv)"
}

parse_abis() {
    local raw="${ARCA_ABIS:-arm64-v8a armeabi-v7a x86_64}"
    local tokens=() want_arm64=0 want_armv7=0 want_x86_64=0 tok
    raw="${raw//,/ }"
    read -r -a tokens <<< "$raw" || true
    [ "${#tokens[@]}" -gt 0 ] || die "ARCA_ABIS must not be empty"
    for tok in "${tokens[@]}"; do
        case "$tok" in
            arm64-v8a) want_arm64=1 ;;
            armeabi-v7a) want_armv7=1 ;;
            x86_64) want_x86_64=1 ;;
            *) die "unknown ABI '$tok' in ARCA_ABIS (expected: arm64-v8a, armeabi-v7a, x86_64)" ;;
        esac
    done
    ABIS=()
    if [ "$want_arm64" = 1 ]; then ABIS+=(arm64-v8a); fi
    if [ "$want_armv7" = 1 ]; then ABIS+=(armeabi-v7a); fi
    if [ "$want_x86_64" = 1 ]; then ABIS+=(x86_64); fi
}

ANDROID_HOME="$(resolve_sdk)"
NDK_HOME="$(resolve_ndk "$ANDROID_HOME")"
ARCA_BUILD_TOOLS="$(resolve_build_tools "$ANDROID_HOME")"
parse_abis
ARCA_ABIS="${ABIS[*]}"
export ANDROID_HOME NDK_HOME ARCA_BUILD_TOOLS ARCA_ABIS

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
TARGET_DIR="${TARGET_DIR%/}"
NATIVE="${ARCA_NATIVE_DIR:-$ROOT/native}"
NATIVE="${NATIVE%/}"
export ARCA_OUT="${ARCA_OUT:-$ROOT/dist}"

if [ -z "${ARCA_KEYSTORE:-}" ]; then export ARCA_THROWAWAY_KEY=1; fi

echo "== Wasm guest"
bash tools/build-guest.sh

echo "== native libraries (${ABIS[*]})"
export ARCA_GUEST_WASM="${ARCA_GUEST_WASM:-$TARGET_DIR/wasm32-unknown-unknown/guest/arca_guest_xray.wasm}"
rm -rf "$NATIVE"; mkdir -p "$NATIVE"
ARCA_NATIVE_DIR="$NATIVE" bash tools/android/build-native.sh

echo "== package"
ARCA_NATIVE_DIR="$NATIVE" bash tools/android/build-apk.sh
cp "$NATIVE/SHA256SUMS" "$ARCA_OUT/native.SHA256SUMS"
