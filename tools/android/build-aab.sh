#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.
#
# Builds a deterministic Android App Bundle (.aab) without Gradle, AndroidX, or external Java
# dependencies: aapt2 (--proto-format), javac, d8, zip/unzip, and bundletool.
#
#   tools/android/build-aab.sh [--help]
#
# Inputs (environment):
#   ANDROID_HOME            SDK root (default: $ANDROID_SDK_ROOT, then $HOME/android-sdk,
#                           /root/android-sdk, /opt/android-sdk)
#   ARCA_BUILD_TOOLS        build-tools version directory name (default: newest installed with aapt2;
#                           in arca-dev pass ARCA_BUILD_TOOLS=36.0.0)
#   ARCA_ABIS               ABIs to package, space- or comma-separated
#                           (default: "arm64-v8a armeabi-v7a x86_64")
#   ARCA_NATIVE_DIR         directory with <abi>/libarca_jni.so for every selected ABI
#   ARCA_VERSION_NAME       default: versionName from the manifest
#   ARCA_VERSION_CODE       default: versionCode from the manifest
#   ARCA_OUT                output directory (default: dist)
#   ARCA_CARGO_FLAGS        extra flags passed to cargo (for example --offline)
#   ARCA_THIRD_PARTY_NOTICES
#                           optional path to a pre-generated THIRD_PARTY_NOTICES.txt
#                           (default: generated via cargo run -p arca-devtools -- third-party)
#   ARCA_BUNDLETOOL         path to a bundletool executable or bundletool-all-*.jar
#                           (default: bundletool or bundletool-all on PATH; never auto-downloaded)
#   SOURCE_DATE_EPOCH       fixed Unix timestamp for archive entries (default: 1700000000)
#   Signing (optional; omitted -> outputs unsigned deterministic .aab):
#     ARCA_KEYSTORE, ARCA_KEYSTORE_PASS, ARCA_KEY_ALIAS [, ARCA_KEY_PASS]   release key (jarsigner)
#     ARCA_THROWAWAY_KEY=1  ephemeral self-signed RSA key for local smoke testing only
#
# Output:
#   $ARCA_OUT/arca-<version>.aab
#   $ARCA_OUT/arca-<version>.aab.sha256
#   $ARCA_OUT/arca-<version>.unsigned.sha256   (written when signing is enabled)
#
# If bundletool is not installed, the deterministic base module is written to
# $ARCA_OUT/arca-<version>-base.zip and the script exits non-zero with install instructions.
#
# Reproducibility: every file added to the base module and the unsigned .aab receives the timestamp
# SOURCE_DATE_EPOCH in UTC and is added in LC_ALL=C sorted order with zip -X -D.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1700000000}"
export TZ=UTC LC_ALL=C
APP="$ROOT/android/app/src/main"
OUT="${ARCA_OUT:-$ROOT/dist}"
MIN_SDK=26
TARGET_SDK=36

die() { printf 'build-aab: %s\n' "$*" >&2; exit 1; }
step() { printf '\n== %s\n' "$*"; }

usage() {
    sed -n '5,41p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

for arg in "$@"; do
    case "$arg" in
        -h|--help)
            usage
            exit 0
            ;;
        *)
            die "unknown option '$arg' (try --help)"
            ;;
    esac
done

[[ "$SOURCE_DATE_EPOCH" =~ ^[0-9]+$ ]] || die "SOURCE_DATE_EPOCH must be a non-negative integer"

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

resolve_build_tools() {
    local sdk="$1" available="" d="" cand=""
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
        die "ARCA_BUILD_TOOLS='$ARCA_BUILD_TOOLS' not found at $sdk/build-tools/$ARCA_BUILD_TOOLS (installed: $avail_csv; e.g. set ARCA_BUILD_TOOLS=$TARGET_SDK.0.0)"
    fi
    [ -n "$available" ] || die "no build-tools installed under $sdk/build-tools (install build-tools;$TARGET_SDK.0.0)"
    local sorted_desc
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

BUNDLETOOL_MODE=""
BUNDLETOOL_PATH=""
resolve_bundletool() {
    if [ -n "${ARCA_BUNDLETOOL:-}" ]; then
        if [ -x "$ARCA_BUNDLETOOL" ] && [ -f "$ARCA_BUNDLETOOL" ]; then
            BUNDLETOOL_MODE="exec"
            BUNDLETOOL_PATH="$ARCA_BUNDLETOOL"
            return 0
        elif [ -f "$ARCA_BUNDLETOOL" ] && [[ "$ARCA_BUNDLETOOL" == *.jar ]]; then
            command -v java >/dev/null 2>&1 || die "java is required to run ARCA_BUNDLETOOL=$ARCA_BUNDLETOOL"
            BUNDLETOOL_MODE="jar"
            BUNDLETOOL_PATH="$ARCA_BUNDLETOOL"
            return 0
        fi
        die "ARCA_BUNDLETOOL ($ARCA_BUNDLETOOL) is neither an executable file nor a .jar file"
    fi
    if command -v bundletool >/dev/null 2>&1; then
        BUNDLETOOL_MODE="exec"
        BUNDLETOOL_PATH="$(command -v bundletool)"
        return 0
    fi
    if command -v bundletool-all >/dev/null 2>&1; then
        BUNDLETOOL_MODE="exec"
        BUNDLETOOL_PATH="$(command -v bundletool-all)"
        return 0
    fi
    return 1
}

run_bundletool() {
    if [ "$BUNDLETOOL_MODE" = "jar" ]; then
        java -jar "$BUNDLETOOL_PATH" "$@"
    else
        "$BUNDLETOOL_PATH" "$@"
    fi
}

print_bundletool_help() {
    cat >&2 <<'EOF'
build-aab: bundletool was not found on PATH and ARCA_BUNDLETOOL is not set.
To finish assembling a valid Android App Bundle (.aab with BundleConfig.pb):
  1. Download the official bundletool-all-<version>.jar release from:
       https://github.com/google/bundletool/releases
  2. Verify the download checksum before running it.
  3. Either pass ARCA_BUNDLETOOL=/path/to/bundletool-all-<version>.jar
     or install an executable 'bundletool' wrapper on PATH.
No binary was downloaded automatically.
EOF
}

sha256_file() {
    local target="$1"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$target" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$target" | awk '{print $1}'
    else
        die "sha256sum or shasum is required"
    fi
}

write_sha256_sidecar() {
    local file="$1" sidecar="$2" label="${3:-$(basename "$file")}" hash
    hash="$(sha256_file "$file")"
    printf '%s  %s\n' "$hash" "$label" > "$sidecar"
    printf '%s\n' "$hash"
}

strip_xml_comments() {
    awk '
    {
        line = $0
        while (length(line) > 0) {
            if (in_comment) {
                end = index(line, "-->")
                if (end == 0) {
                    line = ""
                } else {
                    line = substr(line, end + 3)
                    in_comment = 0
                }
            } else {
                start = index(line, "<!--")
                if (start == 0) {
                    printf "%s", line
                    line = ""
                } else {
                    printf "%s", substr(line, 1, start - 1)
                    line = substr(line, start + 4)
                    in_comment = 1
                }
            }
        }
        printf "\n"
    }
    '
}

check_manifest_text_zero_permissions() {
    local label="$1" clean="$2" hits
    hits="$(printf '%s\n' "$clean" | grep -iE '<[[:space:]]*([A-Za-z0-9_.-]+:)?uses-permission(-sdk-[0-9]+)?([[:space:]/>]|$)' || true)"
    if [ -n "$hits" ]; then
        printf 'build-aab: forbidden uses-permission in %s:\n%s\n' "$label" "$hits" >&2
        exit 1
    fi
    hits="$(printf '%s\n' "$clean" | grep -iE 'uses-implied-permission' || true)"
    if [ -n "$hits" ]; then
        printf 'build-aab: forbidden uses-implied-permission in %s:\n%s\n' "$label" "$hits" >&2
        exit 1
    fi
    if printf '%s\n' "$clean" | grep -qiE 'android\.permission\.INTERNET'; then
        die "forbidden android.permission.INTERNET reference in $label"
    fi
    if printf '%s\n' "$clean" | grep -qiE 'android:debuggable[[:space:]]*=[[:space:]]*"true"'; then
        die "android:debuggable=\"true\" is forbidden in $label"
    fi
}

deterministic_zip_dir() {
    local src_dir="$1" out_zip="$2"
    rm -f "$out_zip"
    find "$src_dir" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
    (cd "$src_dir" && find . -type f | sed 's|^\./||' | LC_ALL=C sort | zip -X -q -D "$out_zip" -@)
}

# ---- tools & inputs ----------------------------------------------------------------------------
parse_abis
SDK="$(resolve_sdk)"
BT_NAME="$(resolve_build_tools "$SDK")"
BT="$SDK/build-tools/$BT_NAME"
AAPT2="$BT/aapt2"
D8="$BT/d8"
for t in "$AAPT2" "$D8"; do [ -x "$t" ] || die "missing $t"; done
ANDROID_JAR="$SDK/platforms/android-$TARGET_SDK/android.jar"
[ -f "$ANDROID_JAR" ] || die "missing $ANDROID_JAR (sdkmanager \"platforms;android-$TARGET_SDK\")"
command -v zip >/dev/null 2>&1 || die "zip is required"
command -v unzip >/dev/null 2>&1 || die "unzip is required"
command -v javac >/dev/null 2>&1 || die "a JDK (javac) is required"
if ! command -v sha256sum >/dev/null 2>&1 && ! command -v shasum >/dev/null 2>&1; then
    die "sha256sum or shasum is required"
fi

NATIVE="${ARCA_NATIVE_DIR:-}"
[ -d "$NATIVE" ] || die "set ARCA_NATIVE_DIR to the directory with <abi>/libarca_jni.so"
for abi in "${ABIS[@]}"; do
    [ -s "$NATIVE/$abi/libarca_jni.so" ] || die "missing $NATIVE/$abi/libarca_jni.so"
done

MANIFEST="$APP/AndroidManifest.xml"
[ -f "$MANIFEST" ] || die "missing $MANIFEST"

# Fail closed before compiling if the manifest requests any permission.
SOURCE_MANIFEST_CLEAN="$(strip_xml_comments < "$MANIFEST")"
check_manifest_text_zero_permissions "$MANIFEST" "$SOURCE_MANIFEST_CLEAN"

manifest_attr() { sed -n "s/.*android:$1=\"\([^\"]*\)\".*/\1/p" "$MANIFEST" | head -n1; }
VERSION_NAME="${ARCA_VERSION_NAME:-$(manifest_attr versionName)}"
VERSION_CODE="${ARCA_VERSION_CODE:-$(manifest_attr versionCode)}"
[[ "$VERSION_CODE" =~ ^[0-9]+$ ]] || die "bad version code '$VERSION_CODE'"
[[ "$VERSION_NAME" =~ ^[0-9A-Za-z._+-]+$ ]] || die "bad version name '$VERSION_NAME'"

HAS_BUNDLETOOL=0
if resolve_bundletool; then
    HAS_BUNDLETOOL=1
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$OUT"
AAB="$OUT/arca-$VERSION_NAME.aab"

# ---- 1. resources (proto format) ---------------------------------------------------------------
step "1. resources (aapt2 $BT_NAME --proto-format, minSdk $MIN_SDK, targetSdk $TARGET_SDK)"
"$AAPT2" compile --dir "$APP/res" -o "$WORK/res.zip"

ASSETS="$WORK/assets"
mkdir -p "$ASSETS"
if [ -n "${ARCA_THIRD_PARTY_NOTICES:-}" ]; then
    [ -f "$ARCA_THIRD_PARTY_NOTICES" ] || die "ARCA_THIRD_PARTY_NOTICES ($ARCA_THIRD_PARTY_NOTICES) does not exist"
    cp "$ARCA_THIRD_PARTY_NOTICES" "$ASSETS/THIRD_PARTY_NOTICES.txt"
else
    command -v cargo >/dev/null 2>&1 || die "cargo is required to generate THIRD_PARTY_NOTICES.txt (or set ARCA_THIRD_PARTY_NOTICES)"
    # shellcheck disable=SC2086
    cargo run --quiet --locked --manifest-path "$ROOT/Cargo.toml" -p arca-devtools ${ARCA_CARGO_FLAGS:-} -- third-party --root "$ROOT" --out "$ASSETS/THIRD_PARTY_NOTICES.txt"
fi

mkdir -p "$WORK/gen"
"$AAPT2" link \
    --proto-format \
    -I "$ANDROID_JAR" \
    --manifest "$MANIFEST" \
    --min-sdk-version "$MIN_SDK" --target-sdk-version "$TARGET_SDK" \
    --version-code "$VERSION_CODE" --version-name "$VERSION_NAME" --replace-version \
    -A "$ASSETS" \
    --java "$WORK/gen" \
    --no-auto-version \
    -o "$WORK/base-proto.zip" "$WORK/res.zip"

# ---- 2. Java -----------------------------------------------------------------------------------
step "2. Java sources -> classes"
find "$APP/java" -name '*.java' | LC_ALL=C sort > "$WORK/sources.txt"
find "$WORK/gen" -name '*.java' | LC_ALL=C sort >> "$WORK/sources.txt"
mkdir -p "$WORK/classes"
javac -nowarn -Xlint:-options -source 8 -target 8 -encoding UTF-8 \
    -bootclasspath "$ANDROID_JAR" -d "$WORK/classes" @"$WORK/sources.txt"
echo "$(find "$WORK/classes" -name '*.class' | wc -l) classes"

# ---- 3. dex ------------------------------------------------------------------------------------
step "3. dex (d8, min-api $MIN_SDK)"
mkdir -p "$WORK/dex"
find "$WORK/classes" -name '*.class' -print0 | LC_ALL=C sort -z | xargs -0 "$D8" --release --min-api "$MIN_SDK" \
    --lib "$ANDROID_JAR" --output "$WORK/dex"
[ -f "$WORK/dex/classes.dex" ] || die "d8 produced no classes.dex"
ls -l "$WORK/dex"

# ---- 4. assemble base module -------------------------------------------------------------------
step "4. assemble deterministic base module"
BASE_STAGE="$WORK/base-stage"
mkdir -p "$BASE_STAGE/manifest" "$BASE_STAGE/dex"
unzip -q "$WORK/base-proto.zip" -d "$BASE_STAGE"
[ -s "$BASE_STAGE/AndroidManifest.xml" ] || die "aapt2 --proto-format produced no AndroidManifest.xml"
mv "$BASE_STAGE/AndroidManifest.xml" "$BASE_STAGE/manifest/AndroidManifest.xml"
[ -s "$BASE_STAGE/resources.pb" ] || die "aapt2 --proto-format produced no resources.pb"
[ -s "$BASE_STAGE/assets/THIRD_PARTY_NOTICES.txt" ] || die "missing assets/THIRD_PARTY_NOTICES.txt in base module"
cp "$WORK/dex"/classes*.dex "$BASE_STAGE/dex/"
for abi in "${ABIS[@]}"; do
    mkdir -p "$BASE_STAGE/lib/$abi"
    cp "$NATIVE/$abi/libarca_jni.so" "$BASE_STAGE/lib/$abi/"
done

deterministic_zip_dir "$BASE_STAGE" "$WORK/base.zip"
BASE_SHA="$(sha256_file "$WORK/base.zip")"
echo "base module SHA-256: $BASE_SHA"

if [ "$HAS_BUNDLETOOL" != 1 ]; then
    cp "$WORK/base.zip" "$OUT/arca-$VERSION_NAME-base.zip"
    write_sha256_sidecar "$OUT/arca-$VERSION_NAME-base.zip" "$OUT/arca-$VERSION_NAME-base.zip.sha256" >/dev/null
    print_bundletool_help
    die "wrote base module to $OUT/arca-$VERSION_NAME-base.zip; install bundletool to produce $AAB"
fi

# ---- 5. build deterministic .aab ---------------------------------------------------------------
step "5. build and normalize .aab (bundletool)"
run_bundletool build-bundle --modules="$WORK/base.zip" --output="$WORK/bundletool-out.aab"

AAB_STAGE="$WORK/aab-stage"
mkdir -p "$AAB_STAGE"
unzip -q "$WORK/bundletool-out.aab" -d "$AAB_STAGE"
[ -s "$AAB_STAGE/BundleConfig.pb" ] || die "bundletool output is missing BundleConfig.pb"
deterministic_zip_dir "$AAB_STAGE" "$WORK/unsigned.aab"

run_bundletool validate --bundle="$WORK/unsigned.aab"

# Verify compiled manifest from the finished bundle.
BUNDLE_MANIFEST="$(run_bundletool dump manifest --bundle="$WORK/unsigned.aab")"
BUNDLE_MANIFEST_CLEAN="$(printf '%s\n' "$BUNDLE_MANIFEST" | strip_xml_comments)"
check_manifest_text_zero_permissions "bundled AndroidManifest.xml" "$BUNDLE_MANIFEST_CLEAN"
printf '%s\n' "$BUNDLE_MANIFEST_CLEAN" | grep -q 'package="org.arca.viewer"' \
    || die "bundled manifest package is not org.arca.viewer"
printf '%s\n' "$BUNDLE_MANIFEST_CLEAN" | grep -q "android:versionCode=\"$VERSION_CODE\"" \
    || die "bundled manifest versionCode does not match $VERSION_CODE"
printf '%s\n' "$BUNDLE_MANIFEST_CLEAN" | grep -q "android:versionName=\"$VERSION_NAME\"" \
    || die "bundled manifest versionName does not match $VERSION_NAME"
printf '%s\n' "$BUNDLE_MANIFEST_CLEAN" | grep -q "android:minSdkVersion=\"$MIN_SDK\"" \
    || die "bundled manifest minSdkVersion does not match $MIN_SDK"
printf '%s\n' "$BUNDLE_MANIFEST_CLEAN" | grep -q "android:targetSdkVersion=\"$TARGET_SDK\"" \
    || die "bundled manifest targetSdkVersion does not match $TARGET_SDK"

UNSIGNED_SHA="$(sha256_file "$WORK/unsigned.aab")"
echo "unsigned bundle SHA-256: $UNSIGNED_SHA"

# ---- 6. optional signing (jarsigner) -----------------------------------------------------------
SIGNING="unsigned"
if [ -n "${ARCA_KEYSTORE:-}" ]; then
    step "6. sign with jarsigner (release key)"
    [ -f "$ARCA_KEYSTORE" ] || die "ARCA_KEYSTORE ($ARCA_KEYSTORE) does not exist"
    : "${ARCA_KEYSTORE_PASS:?set ARCA_KEYSTORE_PASS}" "${ARCA_KEY_ALIAS:?set ARCA_KEY_ALIAS}"
    export ARCA_KEY_PASS="${ARCA_KEY_PASS:-$ARCA_KEYSTORE_PASS}"
    command -v jarsigner >/dev/null 2>&1 || die "jarsigner (JDK) is required for signing"
    KS="$ARCA_KEYSTORE"
    KEY_ALIAS="$ARCA_KEY_ALIAS"
    SIGNING="release key"
elif [ "${ARCA_THROWAWAY_KEY:-0}" = 1 ]; then
    step "6. sign with jarsigner (THROWAWAY key)"
    SIGNING="THROWAWAY key (generated for this build; later builds cannot update this install)"
    command -v keytool >/dev/null 2>&1 || die "keytool (JDK) is required for ARCA_THROWAWAY_KEY=1"
    command -v jarsigner >/dev/null 2>&1 || die "jarsigner (JDK) is required for ARCA_THROWAWAY_KEY=1"
    KS="$WORK/throwaway.p12"
    ARCA_KEYSTORE_PASS="$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')"
    export ARCA_KEYSTORE_PASS ARCA_KEY_PASS="$ARCA_KEYSTORE_PASS"
    KEY_ALIAS=arca-throwaway
    keytool -genkeypair -keystore "$KS" -storetype PKCS12 -storepass:env ARCA_KEYSTORE_PASS \
        -keypass:env ARCA_KEY_PASS -alias "$KEY_ALIAS" -keyalg RSA -keysize 3072 -validity 3650 \
        -dname "CN=Arca throwaway build key, O=Arca" >/dev/null
fi

if [ "$SIGNING" != "unsigned" ]; then
    printf '%s  arca-%s.unsigned.aab\n' "$UNSIGNED_SHA" "$VERSION_NAME" > "$OUT/arca-$VERSION_NAME.unsigned.sha256"
    cp "$WORK/unsigned.aab" "$WORK/signed.aab"
    # Passwords are supplied through the environment, not the command line.
    jarsigner -digestalg SHA-256 -keystore "$KS" \
        -storepass:env ARCA_KEYSTORE_PASS -keypass:env ARCA_KEY_PASS \
        "$WORK/signed.aab" "$KEY_ALIAS" >/dev/null
    verify_out="$(jarsigner -verify "$WORK/signed.aab")"
    printf '%s\n' "$verify_out" | grep -q 'jar verified\.' || { printf '%s\n' "$verify_out" >&2; die "jarsigner verification failed"; }
    run_bundletool validate --bundle="$WORK/signed.aab"
    cp "$WORK/signed.aab" "$AAB"
else
    step "6. signing skipped (no ARCA_KEYSTORE and ARCA_THROWAWAY_KEY != 1)"
    cp "$WORK/unsigned.aab" "$AAB"
fi

AAB_SHA="$(write_sha256_sidecar "$AAB" "$AAB.sha256")"
printf '%s  %s\n' "$AAB_SHA" "$(basename "$AAB")"
echo
echo "built: $AAB ($(wc -c <"$AAB") bytes), $SIGNING"
