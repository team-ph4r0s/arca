#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.
#
# Runs INSIDE a clean container (ubuntu:22.04, debian:bookworm, ...): installs rustup and the
# toolchain pinned by rust-toolchain.toml, builds arca_guest_xray.wasm from a copy of the source
# in a directory named after the container, and writes its SHA-256 to <outdir>/<label>.sha256.
# The CI job `reproducible-guest` runs this in two different distributions and fails unless the
# two hashes are equal (see docs/RELEASING.md).
#
#   docker run --rm --network host -v "$PWD:/src:ro" -v "$PWD/out:/out" ubuntu:22.04 \
#       bash /src/tools/repro-guest-container.sh ubuntu-22.04 /out
set -euo pipefail

die() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

sha256_file() {
    local dir="$1" file="$2"
    if command -v sha256sum >/dev/null 2>&1; then
        (cd -- "$dir" && sha256sum -- "$file")
    elif command -v shasum >/dev/null 2>&1; then
        (cd -- "$dir" && shasum -a 256 -- "$file")
    else
        die "neither sha256sum nor shasum is available to compute SHA-256"
    fi
}

usage="usage: repro-guest-container.sh <label> <outdir>"
label="${1:-}"
outdir="${2:-}"
[ -n "$label" ] || die "$usage"
[ -n "$outdir" ] || die "$usage"
if ! [[ "$label" =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]]; then
    die "invalid label '$label' (use letters, digits, '.', '_' or '-', not starting with '.')"
fi

repo_src="${ARCA_SRC_DIR:-/src}"
[ -d "$repo_src" ] || die "source directory not found: $repo_src"
[ -f "$repo_src/tools/guest-env.sh" ] || die "missing tools/guest-env.sh under $repo_src"

# Resolve outdir before changing working directory to $src so relative paths work.
mkdir -p -- "$outdir" || die "cannot create output directory: $outdir"
outdir="$(cd -- "$outdir" && pwd -P)" || die "cannot resolve output directory: $outdir"

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq -o APT::Update::Error-Mode=any -o Acquire::Retries=3
# build-essential is only the host linker for build scripts; no C code is compiled into the guest.
apt-get install -y -qq --no-install-recommends ca-certificates curl build-essential git >/dev/null

export RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo
export PATH="$CARGO_HOME/bin:$PATH"
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --default-toolchain none --profile minimal >/dev/null

# A different build directory per container, so a path leaking into the module shows up.
src="/build/arca-$label"
mkdir -p -- "$src" || die "cannot create build directory: $src"
cp -a -- "$repo_src/." "$src/"
cd -- "$src"
rustup toolchain install >/dev/null

export CARGO_TARGET_DIR="$src/target"
. "$src/tools/guest-env.sh"
arca_guest_env "$src"
arca_guest_build
wasm_name="arca_guest_xray.wasm"
wasm="$CARGO_TARGET_DIR/wasm32-unknown-unknown/guest/$wasm_name"
[ -f "$wasm" ] || die "expected guest artifact not found: $wasm"

rustc --version
wasm_dir="$(dirname -- "$wasm")"
hash_line="$(sha256_file "$wasm_dir" "$wasm_name")"
if ! [[ "$hash_line" =~ ^[0-9a-f]{64}[[:space:]]+\*?arca_guest_xray\.wasm$ ]]; then
    die "unexpected SHA-256 output for $wasm_name: $hash_line"
fi
out_file="$outdir/$label.sha256"
printf '%s\n' "$hash_line" | tee -- "$out_file"
