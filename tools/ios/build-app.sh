#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.
#
# Builds the Arca app for iPhone and iPad from app/project.yml (XcodeGen) and the ArcaKit package.
#
#   tools/ios/build-app.sh project     only writes app/Xcode/Arca.xcodeproj: open it in Xcode, choose
#                                      your Team (Signing & Capabilities), pick the iPhone, press Run
#   tools/ios/build-app.sh simulator   target/ios-app/Arca-simulator.app.zip
#                                      (install: xcrun simctl install booted Arca.app)
#   tools/ios/build-app.sh device      target/ios-app/Arca-unsigned.ipa
#                                      (unsigned: sign it with your own Apple ID, e.g. in Xcode's
#                                      Devices window or with a sideloading tool)
#
# Needs macOS with Xcode 15+ and XcodeGen (brew install xcodegen). Builds ArcaCore.xcframework first
# if it is not there.

set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT="$(pwd)"
# shellcheck source=tools/ios/common.sh
source tools/ios/common.sh

require_macos build-app

sha256_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1"
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1"
    else
        echo "build-app: neither sha256sum nor shasum is available" >&2
        exit 1
    fi
}

MODE="${1:-}"
case "$MODE" in
    project | simulator | device) ;;
    *)
        echo "usage: tools/ios/build-app.sh project|simulator|device" >&2
        exit 2
        ;;
esac

if ! command -v xcodegen >/dev/null 2>&1; then
    echo "build-app: XcodeGen is needed: brew install xcodegen" >&2
    exit 1
fi

if [[ ! -d app/Frameworks/ArcaCore.xcframework ]]; then
    bash tools/ios/build-xcframework.sh
fi

echo "=== Writing app/Xcode/Arca.xcodeproj from app/project.yml ==="
mkdir -p app/Xcode
xcodegen generate --spec app/project.yml --project app/Xcode

if [[ "$MODE" == "project" ]]; then
    echo "Open app/Xcode/Arca.xcodeproj in Xcode, set the Team of the Arca target, choose the iPhone, Run."
    exit 0
fi

PROJECT="app/Xcode/Arca.xcodeproj"
DERIVED="$ROOT/target/ios-derived"
OUT="$ROOT/target/ios-app"
mkdir -p "$OUT"

if [[ "$MODE" == "simulator" ]]; then
    run_xcodebuild app-simulator build \
        -project "$PROJECT" -scheme Arca -configuration Debug \
        -sdk iphonesimulator -destination 'generic/platform=iOS Simulator' \
        -derivedDataPath "$DERIVED" \
        CODE_SIGNING_ALLOWED=NO
    APP="$DERIVED/Build/Products/Debug-iphonesimulator/Arca.app"
    if [[ ! -d "$APP" ]]; then
        echo "build-app: $APP was not produced" >&2
        exit 1
    fi
    rm -f "$OUT/Arca-simulator.app.zip"
    (cd "$(dirname "$APP")" && zip -qry "$OUT/Arca-simulator.app.zip" Arca.app)
    echo "Built $OUT/Arca-simulator.app.zip"
else
    version="$(sed -nE 's/^[[:space:]]*MARKETING_VERSION:[[:space:]]*"([0-9]+\.[0-9]+\.[0-9]+)"[[:space:]]*$/\1/p' app/project.yml | sed -n '1p')"
    [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || {
        echo "build-app: invalid MARKETING_VERSION in app/project.yml" >&2
        exit 1
    }
    run_xcodebuild app-device build \
        -project "$PROJECT" -scheme Arca -configuration Release \
        -sdk iphoneos -destination 'generic/platform=iOS' \
        -derivedDataPath "$DERIVED" \
        CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY=
    APP="$DERIVED/Build/Products/Release-iphoneos/Arca.app"
    if [[ ! -d "$APP" ]]; then
        echo "build-app: $APP was not produced" >&2
        exit 1
    fi
    ipa="$OUT/arca-${version}-ios.ipa"
    rm -rf "$OUT/ipa" "$OUT/Arca-unsigned.ipa" "$ipa" "$ipa.sha256" "$OUT/Arca-unsigned.ipa.sha256"
    mkdir -p "$OUT/ipa/Payload"
    cp -R "$APP" "$OUT/ipa/Payload/"
    (cd "$OUT/ipa" && zip -qry "$ipa" Payload)
    rm -rf "$OUT/ipa"
    sha256_file "$ipa" > "$ipa.sha256"
    # Keep the stable compatibility name for local sideload documentation and older callers.
    cp "$ipa" "$OUT/Arca-unsigned.ipa"
    cp "$ipa.sha256" "$OUT/Arca-unsigned.ipa.sha256"
    echo "Built $ipa"
fi
