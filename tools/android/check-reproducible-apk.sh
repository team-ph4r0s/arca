#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.
#
# Builds the Wasm guest, the native libraries and the Android package twice, from two copies
# of the tracked files in directories with different names, and fails unless the guest, each
# library and the *unsigned* package (the aligned package before apksigner) have the same SHA-256
# in both. A signature differs with the key and is not part of the comparison.
#
#   tools/android/check-reproducible-apk.sh
#
# Environment:
#   ANDROID_HOME / ANDROID_SDK_ROOT
#                        SDK root (fallback: $HOME/android-sdk, /root/android-sdk, /opt/android-sdk)
#   ANDROID_NDK_HOME / ANDROID_NDK_ROOT / NDK_HOME / ARCA_NDK
#                        NDK directory (fallback: newest valid under $ANDROID_HOME/ndk)
#   ARCA_BUILD_TOOLS     build-tools version directory name (validated before building)
#   ARCA_ABIS            ABIs to build and compare, space- or comma-separated
#                        (default: "arm64-v8a armeabi-v7a x86_64")
#   CARGO_TARGET_DIR     if set, isolated per-copy target directories are created inside it
#                        (cleaned up on exit) so each build stays independent and on that volume
#   ARCA_CARGO_FLAGS     extra flags passed to cargo (for example --offline)
#
# Needs the Android SDK (build-tools, the target platform) and the NDK, like the package job.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
work="$(mktemp -d)"
target_base=""
cleanup() {
    rm -rf "$work"
    if [ -n "$target_base" ]; then
        rm -rf "$target_base"
    fi
}
trap cleanup EXIT

die() { printf 'check-reproducible-apk: %s\n' "$*" >&2; exit 1; }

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

validate_build_tools() {
    local sdk="$1" available="" d=""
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
        [ -d "$sdk/build-tools/$ARCA_BUILD_TOOLS" ] \
            || die "ARCA_BUILD_TOOLS='$ARCA_BUILD_TOOLS' not found at $sdk/build-tools/$ARCA_BUILD_TOOLS (installed: $avail_csv; e.g. set ARCA_BUILD_TOOLS=36.0.0)"
    else
        [ -n "$available" ] || die "no build-tools installed under $sdk/build-tools"
    fi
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
export ANDROID_HOME NDK_HOME
validate_build_tools "$ANDROID_HOME"
parse_abis
ABIS_ENV="${ABIS[*]}"

if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    mkdir -p "$CARGO_TARGET_DIR"
    abs_target_root="$(cd "$CARGO_TARGET_DIR" && pwd)"
    target_base="$(mktemp -d "${abs_target_root%/}/.arca-repro-XXXXXX")"
fi

copies=("$work/first/arca" "$work/second/arca-copy-with-another-name")
guest_rel=wasm32-unknown-unknown/guest/arca_guest_xray.wasm
guest_paths=()
for idx in 0 1; do
    dir="${copies[$idx]}"
    if [ -n "$target_base" ]; then
        target_dir="$target_base/copy-$idx"
    else
        target_dir="$dir/target"
    fi
    guest_path="$target_dir/$guest_rel"
    guest_paths+=("$guest_path")
    mkdir -p "$dir" "$target_dir"
    (cd "$root" && git -c "safe.directory=$root" ls-files -z | tar --null -T - -cf -) | tar -xf - -C "$dir"
    (
        cd "$dir"
        export CARGO_TARGET_DIR="$target_dir"
        export ARCA_ABIS="$ABIS_ENV"
        . "$dir/tools/guest-env.sh"
        arca_guest_env "$dir"
        guest_log="$work/guest-$idx.log"
        arca_guest_build >"$guest_log" 2>&1 || { cat "$guest_log" >&2; exit 1; }
        # build-native.sh sets its own flags; the guest's must not leak into the libraries.
        unset RUSTFLAGS
        ARCA_GUEST_WASM="$guest_path" bash tools/android/build-native.sh >/dev/null
        ARCA_NATIVE_DIR="$dir/native" ARCA_OUT="$dir/dist" ARCA_THROWAWAY_KEY=1 \
            bash tools/android/build-apk.sh >/dev/null
    )
done

status=0
compare() {
    local what="$1" a="$2" b="$3"
    if [ "$a" = "$b" ]; then
        printf 'same   %s  %s\n' "${a:0:16}…" "$what"
    else
        printf 'DIFFER %s\n   first  %s\n   second %s\n' "$what" "$a" "$b" >&2
        status=1
    fi
}
sum() { sha256sum "$1" | cut -d' ' -f1; }
compare "the Wasm guest" "$(sum "${guest_paths[0]}")" "$(sum "${guest_paths[1]}")"
for abi in "${ABIS[@]}"; do
    compare "libarca_jni.so ($abi)" "$(sum "${copies[0]}/native/$abi/libarca_jni.so")" "$(sum "${copies[1]}/native/$abi/libarca_jni.so")"
done
u0="$(cut -d' ' -f1 "${copies[0]}"/dist/arca-*.unsigned.sha256)"
u1="$(cut -d' ' -f1 "${copies[1]}"/dist/arca-*.unsigned.sha256)"
compare "the unsigned package (everything but the signature)" "$u0" "$u1"
[ "$status" = 0 ] && echo "reproducible: the guest, the libraries and the unsigned package are the same in both builds"
exit "$status"
