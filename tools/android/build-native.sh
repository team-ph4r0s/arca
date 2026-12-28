#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.
#
# Builds libarca_jni.so for the selected ABIs (the Wasm guest must be built first) with the NDK's
# linker, 16 KiB page alignment, full RELRO and a non-executable stack, checks every library
# (tools: arca-devtools elf-check) and writes $ARCA_NATIVE_DIR/<abi>/libarca_jni.so and SHA256SUMS.
# No C or C++ is compiled: the NDK's clang only links.
#
#   tools/android/build-native.sh
#
# Environment:
#   ANDROID_NDK_HOME / ANDROID_NDK_ROOT / NDK_HOME / ARCA_NDK
#                        the Android NDK (optional if installed under ANDROID_HOME/ndk)
#   ANDROID_HOME / ANDROID_SDK_ROOT
#                        SDK root used to auto-detect the NDK (fallback: $HOME/android-sdk,
#                        /root/android-sdk, /opt/android-sdk)
#   ANDROID_API_MIN      the API level of the linker wrapper (default 26)
#   ARCA_ABIS            ABIs to build, space- or comma-separated
#                        (default: "arm64-v8a armeabi-v7a x86_64")
#   CARGO_TARGET_DIR     Cargo target directory (default: target)
#   ARCA_GUEST_WASM      the guest module to embed
#                        (default: $CARGO_TARGET_DIR/wasm32-unknown-unknown/guest/arca_guest_xray.wasm)
#   ARCA_NATIVE_DIR      output directory for <abi>/libarca_jni.so (default: native)
#   ARCA_CARGO_FLAGS     extra flags passed to cargo (for example --offline)
#   ARCA_RELEASE=1       a release build (the attribution crate refuses placeholder URLs)
#
# Run from any copy of the tree: the paths are remapped to /arca, /cargo and /rustup, so that the
# libraries do not depend on where the tree lives (tools/android/check-reproducible-apk.sh).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

die() { printf 'build-native: %s\n' "$*" >&2; exit 1; }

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
        return 1
    fi
}

resolve_ndk() {
    local v="" ndk="" ndk_var="" sdk="" ndks="" cand=""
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
    sdk="$(resolve_sdk)" || die "set ANDROID_NDK_HOME/NDK_HOME or ANDROID_HOME to locate the Android NDK"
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

NDK_DIR="$(resolve_ndk)"
bin="$NDK_DIR/toolchains/llvm/prebuilt/linux-x86_64/bin"
api="${ANDROID_API_MIN:-26}"
[[ "$api" =~ ^[0-9]+$ ]] || die "ANDROID_API_MIN ('$api') must be numeric"
parse_abis

TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
TARGET_DIR="${TARGET_DIR%/}"
NATIVE="${ARCA_NATIVE_DIR:-$PWD/native}"
NATIVE="${NATIVE%/}"

export ARCA_GUEST_WASM="${ARCA_GUEST_WASM:-$TARGET_DIR/wasm32-unknown-unknown/guest/arca_guest_xray.wasm}"
[ -f "$ARCA_GUEST_WASM" ] \
    || die "missing guest module $ARCA_GUEST_WASM (build the guest first with tools/build-guest.sh)"

echo "using NDK: $NDK_DIR"
echo "using ABIs: ${ABIS[*]}"
echo "using target dir: $TARGET_DIR"

export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$bin/aarch64-linux-android$api-clang"
export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$bin/armv7a-linux-androideabi$api-clang"
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$bin/x86_64-linux-android$api-clang"
# Shared libraries are laid out for 16 KiB pages (Android 15+ devices, Google Play).
align="-C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-z,common-page-size=16384"
harden="-C link-arg=-Wl,-z,relro,-z,now -C link-arg=-Wl,-z,noexecstack"
remap="--remap-path-prefix=$PWD=/arca --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-D warnings $align $harden $remap"
export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_RUSTFLAGS="-D warnings $align $harden $remap"
export CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS="-D warnings $align $harden $remap"
# The environment's own RUSTFLAGS would take precedence over the per-target ones above.
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1700000000}"

for abi in "${ABIS[@]}"; do
    case "$abi" in
        arm64-v8a) linker="$CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER" ;;
        armeabi-v7a) linker="$CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER" ;;
        x86_64) linker="$CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER" ;;
    esac
    [ -x "$linker" ] || die "missing NDK linker wrapper for $abi (API $api): $linker"
done

mkdir -p "$NATIVE"
sha_inputs=()
for abi in "${ABIS[@]}"; do
    case "$abi" in
        arm64-v8a) triple=aarch64-linux-android; machine=aarch64 ;;
        armeabi-v7a) triple=armv7-linux-androideabi; machine=arm ;;
        x86_64) triple=x86_64-linux-android; machine=x86_64 ;;
    esac
    # shellcheck disable=SC2086
    cargo build --release --locked -p arca-jni --target "$triple" ${ARCA_CARGO_FLAGS:-}
    mkdir -p "$NATIVE/$abi"
    cp "$TARGET_DIR/$triple/release/libarca_jni.so" "$NATIVE/$abi/"
    # Every PT_LOAD segment must be 16 KiB aligned, and the machine must be the right one.
    # shellcheck disable=SC2086
    cargo run --quiet --locked -p arca-devtools ${ARCA_CARGO_FLAGS:-} -- elf-check "$NATIVE/$abi/libarca_jni.so" --align 16384 --harden --machine "$machine"
    so_path="$NATIVE/$abi/libarca_jni.so"
    sha_inputs+=("${so_path#"$PWD"/}")
done
guest_rel="${ARCA_GUEST_WASM#"$PWD"/}"
sha256sum "${sha_inputs[@]}" "$guest_rel" | tee "$NATIVE/SHA256SUMS"
