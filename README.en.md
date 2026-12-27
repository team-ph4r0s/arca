# Arca

[Русский](README.md)

Offline document and MMS inspector and viewer for Android and iOS. Files are parsed in safe Rust inside a disposable WebAssembly sandbox (`wasmi`) with zero network permissions, zero telemetry, and no third-party SDKs.

[![CI](https://github.com/team-ph4r0s/arca/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/team-ph4r0s/arca/actions/workflows/ci.yml)
[![Android](https://github.com/team-ph4r0s/arca/actions/workflows/android.yml/badge.svg?branch=main)](https://github.com/team-ph4r0s/arca/actions/workflows/android.yml)
[![iOS](https://github.com/team-ph4r0s/arca/actions/workflows/ios.yml/badge.svg?branch=main)](https://github.com/team-ph4r0s/arca/actions/workflows/ios.yml)
[![ABI v10](https://img.shields.io/badge/ABI-v10-0B6B63?style=flat-square)](crates/arca-abi/src/lib.rs)

Version `1.0.0` · `ABI v10` · Sandbox `1.0.0` · Package `org.arca.viewer` · License `AGPL-3.0-only`

| Home and local stats | Threat X-Ray (DOCM) | PPTX slide preview | 8/8 sandbox self-test |
| :---: | :---: | :---: | :---: |
| ![Arca home screen with local Passport statistics on Android 15](docs/assets/home-en.png) | ![Arca Threat X-Ray report inspecting a DOCM file with macros](docs/assets/xray-en.png) | ![Arca PPTX slide preview rendered safely in sandbox](docs/assets/preview-en.png) | ![Arca 8-step sandbox diagnostics passing 8 of 8 checks](docs/assets/diagnostics-en.png) |

*Screenshots captured on a physical Android 15 device running Arca v1.0.0 (English interface).*

<p align="center">
  <img src="docs/assets/arca-demo-en.gif" alt="Short walkthrough of Arca screens on Android" width="280">
</p>

## Overview

Arca treats every incoming file as untrusted input. Before displaying content, it identifies the format by byte signatures rather than file extension, inspects active and external structures, and produces a plain-language report with one of five verdicts (`Clean`, `HiddenTrackers`, `Unverified`, `ActiveContentNeutralized`, `Rejected`).

Key properties:

- **Offline by design:** zero OS permissions on Android (`INTERNET` is absent from the manifest and enforced at build time); no network client, accounts, cloud sync, crash reporting, or analytics on Android or iOS.
- **Disposable Wasm sandbox:** all parsing runs inside `wasmi` with zero host imports (no filesystem, network, clock, randomness, or IPC), strict memory and CPU fuel limits, and post-run zeroization. The host re-validates every guest report under bounded wire-codec limits.
- **Memory-safe core:** parsers, X-Ray inspection, image decoding, preview layout, and sanitization are written in Rust with `#![forbid(unsafe_code)]`. `unsafe` is confined to the platform bridges (`crates/arca-jni`, `crates/arca-ffi`) and the `wasmi` runtime, audited by `tools/check-unsafe.sh`.
- **Password-protected files:** encrypted Office (ECMA-376 standard/agile) and PDF (RC4, AES-128, AES-256) files are decrypted strictly inside the sandbox. Decrypted sterile copies are emitted only after explicit user consent. Encrypted ODF and legacy RC4-encrypted DOC/XLS/PPT remain unsupported and are reported as `Unverified`.
- **Free and open-source:** no paid tiers, ads, or subscriptions. Four unified themes (`Light`, `Paper`, `Dark`, `OLED`) across Android and iOS, with optional Material You accent on Android 12+.

## Supported formats

Arca inspects 40+ document, email, archive, image, and messaging formats:

| Category | Formats | Inspection and viewing |
| --- | --- | --- |
| PDF | PDF | Active actions, JavaScript, Launch, `/Annots`, `/AP`, embedded files, Flate/CCITTFax checks, page rendering, sterile copy |
| OOXML and macro formats | DOCX, DOCM, DOTX, DOTM, XLSX, XLSM, XLSB, XLTX, XLTM, PPTX, PPTM, POTX, POTM | VBA/XLM macro intent classification, DDE, ActiveX, OLE, external templates, UNC/NTLM links, slides with cached charts, symbol fonts, vertical text, sterile copy |
| OpenDocument (ODF) | ODT, ODS, ODP | Scripts/Basic, external links, hidden content, page/sheet/slide preview, sterile copy |
| Legacy binary Office (OLE2) | DOC, XLS, PPT | Sector chain and FAT/MiniFAT anomaly checks, macros, embedded objects, Escher images, text and table preview |
| Diagrams and databases | VSDX, VSD, MDB, ACCDB | Visio vector shapes, themes, layers, embedded images, sterile copy (VSDX); Access table schema, indexes, and relationship diagram |
| Rich text and email | RTF, EML, MSG | Deep nesting and OLE package checks, headers, HTML/active content, attachments, text preview |
| Images | PNG, JPEG, GIF, BMP, WebP, TIFF, SVG | Safe Rust header/metadata inspection (GPS, camera identity, thumbnails, XMP/ICC, trailing polyglots), sandbox decoding; pixel-redrawn sterile PNG for PNG, JPEG, GIF, BMP (see [docs/IMAGES.md](docs/IMAGES.md)) |
| MMS and messaging containers | SMIL, vCard, iCalendar, ISOBMFF (MP4, 3GP, 3G2, M4A, M4V, QT, HEIC, AVIF), AMR/AMR-WB, WAV, OGG, MP3 (ID3v2), Matroska/WebM, WAP MMS PDU | Structural inspection without native media decoding; external URI, script, bidi override, `DOCTYPE`, base64 attachment, and GPS/XMP box checks; disguised `DEX`/`DEY` and APK-shaped ZIP rejection |

### Sterile copy export

For OOXML, ODF, VSDX, PDF, and supported raster images (`PNG`, `JPEG`, `GIF`, `BMP`), Arca can export a sanitized copy with macros, scripts, external links, comments, revision history, and personal metadata stripped. Every sterile copy is hashed by the host, checked for forbidden archive parts or active PDF tokens, and re-scanned in a fresh sandbox instance before it is offered to the user.

## PharosSuite integration

Arca acts as the isolated offline document and attachment viewer for the PharosSuite ecosystem (`PharosMessages`, `PharosFiles`, `PharosNotes`):

- **Explicit Android handoff:** caller apps verify the single official Arca signing certificate SHA-256 and pass only sanitized `content://` URIs via explicit `ACTION_SEND` (with `ClipData` fallback and no `file://` or `BROWSABLE` surface).
- **SMS/MMS inspection flow:** `PharosMessages` stages MMS parts into a short-lived private handoff cache (32 MiB limit, 5-minute TTL) for inspection inside Arca. Arca validates `SMIL`, `vCard`, `iCalendar`, `ISOBMFF`, `AMR`/`AMR-WB`, `WAV`, `OGG`, `MP3`, `Matroska`/`WebM`, and `WAP MMS PDU` structures, rejects disguised `DEX`/`DEY` and APK-shaped ZIP files, and flags active or external markers.
- **Catalog verification:** PharosSuite pins the official release certificate fingerprint and checks package name, SHA-256 checksums, version monotonicity, and the absence of `android.permission.INTERNET` before installation.

Full contract and format checks: [docs/PHAROS_SUITE_INTEGRATION.md](docs/PHAROS_SUITE_INTEGRATION.md).

## Platforms and installation

- **Android (8.0–16, API 26–36, `arm64-v8a` / `armeabi-v7a` / `x86_64`):**
  - Pure zero-dependency Java (`-source 8 -target 8`), no AndroidX, no Gradle.
  - Official release channels: [GitHub Releases](https://github.com/team-ph4r0s/arca/releases) (signed deterministic universal APK), PharosSuite, and RuStore.
  - F-Droid recipe prepared at [docs/fdroid/org.arca.viewer.yml](docs/fdroid/org.arca.viewer.yml).
  - Official release certificate SHA-256:
    `3b3b819dea6a02ffdea05ac7ce53df9b2bdf004dac3082c048557383cfaf737e`
  - Verify a downloaded APK with `apksigner verify --print-certs arca-1.0.0.apk`.
  - Details: [docs/ANDROID.md](docs/ANDROID.md) and [docs/DISTRIBUTION.md](docs/DISTRIBUTION.md).
- **iOS (16+, SwiftUI):**
  - Native client in [`app/`](app/) (`ArcaKit`, `ArcaCore.xcframework` built over `crates/arca-ffi`), including `ShareExtension` for receiving a single local file, image, or video (256 MiB cap, `0o600` permissions, `FileProtectionType.complete`, web URLs rejected, no networking APIs).
  - Details: [app/README.md](app/README.md), [docs/IOS_ARCHITECTURE.md](docs/IOS_ARCHITECTURE.md), and [docs/IOS_TESTING.md](docs/IOS_TESTING.md).

## Security and privacy

- **Zero network permissions:** Android requests `0` OS permissions (`android:allowBackup="false"`, `android:usesCleartextTraffic="false"`). iOS `PrivacyInfo.xcprivacy` declares zero tracking and zero collected data types.
- **Process isolation on Android:** each document runs inside a non-exported `.SandboxService` with `android:isolatedProcess="true"` and `android:useAppZygote="true"`, plus sync MTE where supported.
- **Local Passport statistics:** cumulative device-only counters (opened, verdicts, sterile copies, images) are **ON by default** on new installs, contain no filenames, paths, hashes, timestamps, or history, never leave the device, and are immediately wiped when disabled or reset in Settings.
- **Screen capture protection:** `FLAG_SECURE` is **ON by default** on Android to block screenshots and screen recording.
- **8-step sandbox diagnostics:** built-in self-test available on Android and iOS verifies guest integrity and `ABI 10`, OOXML tracker detection, PDF active-content neutralization, disguised executable rejection, MMS `SMIL` inspection, preview extraction, sterile-copy round-trip verification, and isolation cleanup.
- **Malware lab:** 50 procedurally generated attack fixtures covering reader exploits, parser bombs, and exfiltration vectors in [tests/malware-test/](tests/malware-test/README.md).
- **Policy and architecture:**
  - [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — layered architecture, ABI v10 wire protocol, and memory model
  - [docs/SECURITY_THREAT_MODEL.md](docs/SECURITY_THREAT_MODEL.md) — threat model, attack vectors, and honest verdict limits
  - [docs/PRIVACY.md](docs/PRIVACY.md) — privacy policy (Russian and English)
  - [SECURITY.md](SECURITY.md) — coordinated vulnerability disclosure policy

## Build and test

Pinned Rust toolchain: `1.97.0` (`rust-toolchain.toml`).

### Rust core and Wasm guest

```sh
cargo test --workspace
bash tools/build-guest.sh
ARCA_GUEST_WASM=$PWD/target/wasm32-unknown-unknown/guest/arca_guest_xray.wasm \
ARCA_CORPUS_DIR=$PWD/tests/fixtures \
    cargo test --release -p arca-guest-xray --test e2e_sandbox -- --include-ignored
bash tools/check-unsafe.sh
bash tools/check-malware-lab.sh
```

Note: host antivirus software may quarantine files under `tests/malware-test/`. Restore them with `git checkout -- tests/malware-test` or run `tools/check-malware-lab.sh` on a clean `git archive HEAD` export.

### Android (Gradle-free)

Requires JDK 17+, Android SDK (`platforms;android-36`, `build-tools;36.0.0`), and NDK linker:

```sh
bash tools/build-guest.sh
bash tools/android/check-android.sh
ARCA_GUEST_WASM=$PWD/target/wasm32-unknown-unknown/guest/arca_guest_xray.wasm \
ARCA_CORPUS_DIR=$PWD/tests/fixtures bash android/host-test/run.sh
ARCA_THROWAWAY_KEY=1 bash tools/android/build-apk.sh
```

See [docs/ANDROID.md](docs/ANDROID.md) and [docs/RELEASING.md](docs/RELEASING.md) for reproducible builds and signing.

### iOS (macOS)

Requires Xcode 15+ and Swift 5.9+:

```sh
bash tools/ios/check-ios.sh
```

## Documentation

- [Release notes v1.0.0](docs/releases/v1.0.0.md)
- [Architecture](docs/ARCHITECTURE.md)
- [Threat model](docs/SECURITY_THREAT_MODEL.md)
- [Privacy policy](docs/PRIVACY.md)
- [Distribution channels](docs/DISTRIBUTION.md)
- [Store screenshots](docs/store/README.md)
- [PharosSuite integration](docs/PHAROS_SUITE_INTEGRATION.md)
- [Android guide](docs/ANDROID.md)
- [iOS architecture](docs/IOS_ARCHITECTURE.md)
- [Image safety and stripping](docs/IMAGES.md)
- [Releasing and signing](docs/RELEASING.md)

## License and support

Arca is licensed under **GNU Affero General Public License v3 (`AGPL-3.0-only`)** ([LICENSE](LICENSE)) with additional attribution terms under AGPLv3 Section 7 ([LICENSE_ADDITIONAL_TERMS.md](LICENSE_ADDITIONAL_TERMS.md)). Modified versions and forks must preserve original author attribution ([AUTHORS](AUTHORS)) and the support link in the About screen (also listed in [NOTICE.md](NOTICE.md)).

Arca is free and open-source software without paid features or subscriptions. If the project is useful to you, voluntary support for the team is accepted on [Lava.top](https://app.lava.top/pharosteam).
