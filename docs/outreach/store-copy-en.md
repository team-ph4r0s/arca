# Arca v1.0.0 — English Store and Launch Copy

Draft copy for store listings, the GitHub release summary, and community launch posts for **Arca 1.0.0** (`org.arca.viewer`, `versionCode 1000000`). All drafts are written in a plain, non-commercial voice without tracking, ads, or promotional hype.

Before publishing, double-check platform character limits, confirm that CI and physical device checks listed in [v1.0.0 release notes](../releases/v1.0.0.md) are green, and host [Privacy Policy](../PRIVACY.md) at a public HTTPS URL where a store requires one.

## Reference facts (v1.0.0)

| Property | Value |
| --- | --- |
| App name / Package / Bundle ID | `Arca` / `org.arca.viewer` (iOS extension: `org.arca.viewer.ShareExtension`) |
| Version / Build | `1.0.0` / `versionCode 1000000` |
| Sandbox runtime / Protocol | `wasmi 2.0.6` (zero-import Wasm interpreter, no JIT) / `ABI 10` |
| License | `AGPL-3.0-only` with Section 7(b) attribution terms ([LICENSE_ADDITIONAL_TERMS.en.md](../../LICENSE_ADDITIONAL_TERMS.en.md)) |
| OS permissions (Android) | `0` (`INTERNET` and broad storage permissions are absent and enforced at build time) |
| Format coverage | 47+ formats identified by file bytes (PDF, OOXML, macros, ODF, OLE2, Visio, Access, RTF, EML, MSG, images, MMS, SMIL, vCard, iCalendar, ISOBMFF, AMR, WAV, OGG, MP3, Matroska/WebM, WAP MMS PDU) |
| Android baseline | Android 8.0–16 (`minSdk 26`, `targetSdk 36`), `arm64-v8a` / `armeabi-v7a` / `x86_64`, pure Java (`-source 8 -target 8`), no Gradle, no AndroidX, 16 KiB page alignment |
| iOS baseline | iOS 16+, SwiftUI client under `app/` (`ArcaKit`, `ArcaCore.xcframework`), `ShareExtension` (single local file, 256 MiB cap, `0o600`, `FileProtectionType.complete`, web URLs rejected) |
| Defaults | `FLAG_SECURE` ON (Android) / privacy veil (iOS); local aggregate Passport stats ON (wipes immediately on disable or reset) |
| Diagnostics | Built-in 8-step sandbox self-test on Android and iOS |
| Official Android cert SHA-256 | `3b3b819dea6a02ffdea05ac7ce53df9b2bdf004dac3082c048557383cfaf737e` |
| Repository | `https://github.com/team-ph4r0s/arca` |

Key reference documents: [README.en.md](../../README.en.md), [Architecture](../ARCHITECTURE.md), [Threat Model](../SECURITY_THREAT_MODEL.md), [Privacy Policy](../PRIVACY.md), [Distribution](../DISTRIBUTION.md), [PharosSuite Integration](../PHAROS_SUITE_INTEGRATION.md), [Android Guide](../ANDROID.md), [iOS Architecture](../IOS_ARCHITECTURE.md), [Image Handling](../IMAGES.md), and [Releasing](../RELEASING.md).

---

## F-Droid

Recipe template: [docs/fdroid/org.arca.viewer.yml](../fdroid/org.arca.viewer.yml).

- **Name:** `Arca`
- **Categories:** `Reading`, `Security`
- **License:** `AGPL-3.0-only` (additional attribution terms under AGPLv3 Section 7(b): preserve author attribution and the optional support link in the About screen; see `LICENSE_ADDITIONAL_TERMS.en.md`)
- **Anti-Features:** None (no tracking, ads, network services, or non-free dependencies)

### Summary (78 chars)

```text
Offline document and MMS viewer inside a zero-import Wasm sandbox. No network.
```

### Description

```text
Arca is a free, open-source offline document and attachment viewer built on a
simple premise: any file sent to you could carry hidden scripts, tracking
links, or malformed structures, so it should be read inside an isolated sandbox
before it reaches your screen.

There are no ads, no accounts, no analytics, and no network access. On Android,
Arca requests zero OS permissions — not even INTERNET. It is published under
AGPL-3.0-only with Section 7(b) attribution terms.

How it protects your reading:
- Safe Rust core (#![forbid(unsafe_code)]) running inside a disposable
  wasmi 2.0.6 WebAssembly sandbox (ABI 10) with zero host imports: no network,
  filesystem, clock, randomness, or IPC. Memory is wiped after every run.
- Android process isolation: each file runs in a non-exported
  isolatedProcess service (useAppZygote) separated from app data.
- Format detection strictly by file bytes and structure across 47+ formats:
  PDF, OOXML and macro formats (DOCX, DOCM, XLSX, XLSM, XLSB, PPTX, PPTM),
  ODF (ODT, ODS, ODP, ODG), legacy OLE2 (DOC, XLS, PPT, MSG), Visio (VSDX,
  VSD), Access (MDB, ACCDB), RTF, EML, SVG, WebP, TIFF, PNG, JPEG, GIF, BMP,
  SMIL, vCard, iCalendar, ISOBMFF (MP4, 3GP, 3G2, M4A, M4V, QT, HEIC, AVIF),
  AMR/AMR-WB, WAV, OGG, MP3, Matroska/WebM, and WAP MMS PDU.
- Disguised executables: rejects raw DEX/DEY files and APK-shaped ZIP archives
  that pose as documents or media attachments.
- Sterile copy export: strips macros, scripts, external links, comments,
  revision history, and personal metadata for OOXML, ODF, VSDX, PDF, and
  supported raster images (redrawn to clean PNG from raw pixels). Every sterile
  copy is independently re-scanned in a fresh sandbox. Encrypted Office and PDF
  files are decrypted only inside the sandbox; a decrypted sterile copy is
  written only after your explicit consent.
- Screen capture protection: FLAG_SECURE is ON by default (toggleable in
  Settings).
- Local Passport counter: ON by default, stores only flat aggregate totals on
  the device plus the calendar day of first launch. No filenames, paths,
  hashes, timestamps, or history. Disabling or resetting wipes it immediately.
- Built-in 8-step Diagnostics self-test verifying guest integrity and ABI 10,
  OOXML tracker scanning, PDF active-content blocking, disguised executable
  rejection, MMS SMIL inspection, preview extraction, sterile-copy round-trip
  verification, and sandbox isolation cleanup.
- PharosSuite integration: accepts content:// handoffs from PharosMessages,
  PharosFiles, and PharosNotes with pinned signing-certificate verification.

Four quiet themes (Light, Paper, Dark, OLED) plus System mode, with optional
Material You accent on Android 12+. Built without Gradle, AndroidX, or
third-party Java dependencies, with reproducible APK verification support.

Honest limits: a "Clean" verdict means the entire file was parsed
unambiguously and no threats known to Arca's detectors were found. It is not a
guarantee against unknown attacks, so parsing always stays sandboxed.
Encrypted ODF and legacy RC4-encrypted DOC/XLS/PPT files are not currently
supported and are reported as Unverified.
```

### What's new in 1.0.0 (`versionCode 1000000`)

```text
First stable 1.x release:
- Updated Wasm interpreter to wasmi 2.0.6 on ABI 10; tightened PDF and OOXML checks.
- Structural inspection for 47+ formats including MMS/SMS containers (SMIL, vCard, iCalendar, ISOBMFF, AMR, WAV, OGG, MP3, Matroska/WebM, WAP MMS PDU) and disguised DEX/APK rejection.
- PharosSuite integration over content:// handoffs with pinned certificate checks.
- Unified 4-theme interface (Light, Paper, Dark, OLED), System mode fix, and Android 12+ Material You accent.
- 8-step sandbox Diagnostics self-test, FLAG_SECURE on by default, and local aggregate Passport counter (wipes on disable or reset).
```

---

## Google Play

Existing Fastlane baseline: [fastlane/metadata/android/en-US/full_description.txt](../../fastlane/metadata/android/en-US/full_description.txt). Artifact helper: `tools/android/build-aab.sh` (`targetSdk 36`, 16 KiB native library alignment).

### Title (29 / 30 chars)

```text
Arca: Offline Document Viewer
```

### Short description (78 / 80 chars)

```text
Inspect and read documents offline in a Wasm sandbox. Zero permissions or ads.
```

### Full description (3715 / 4000 chars)

```text
Arca is an offline document, email, and attachment viewer built for reading untrusted files calmly and carefully. It is free, open-source (AGPL-3.0-only), and built without ads, accounts, analytics, or network access.

Before showing a file, Arca reads its raw bytes inside an isolated sandbox, ignores its filename extension, and presents a plain-language report alongside a safe preview.

What Arca checks and displays
- 47+ formats across documents, spreadsheets, slides, diagrams, databases, email, images, and MMS attachments: PDF, DOCX/DOCM/DOTX/DOTM, XLSX/XLSM/XLSB/XLTX/XLTM, PPTX/PPTM/POTX/POTM, ODT/ODS/ODP/ODG, legacy DOC/XLS/PPT, RTF, VSDX/VSD, MDB/ACCDB, EML/MSG, SVG, WebP, TIFF, PNG, JPEG, GIF, BMP, SMIL, vCard, iCalendar, ISOBMFF (MP4, 3GP, 3G2, M4A, M4V, QT, HEIC, AVIF), AMR/AMR-WB, WAV, OGG, MP3, Matroska/WebM, and WAP MMS PDU.
- Flags VBA and Excel 4.0 (XLM) macros, DDE formulas, OLE and ActiveX objects, PDF JavaScript and Launch actions, external links, tracking pixels, dangerous URI schemes, hidden text, GPS/camera EXIF metadata, trailing polyglot data, and disguised DEX or APK files.
- Never executes macros or scripts, and never loads remote images, fonts, or templates. Tapping a link shows the full address first so you decide whether to open it externally.

How isolation works
- Safe Rust parsers inside a disposable wasmi 2.0.6 WebAssembly sandbox (ABI 10) with zero host imports — no network, filesystem, clock, or IPC. Linear memory is wiped after every run.
- On Android, every file is parsed in a dedicated isolatedProcess service separated from app storage.
- Zero OS permissions: the manifest requests no permissions at all, not even INTERNET or broad storage access. Files enter only via the system picker or content:// handoffs (no file:// paths or browsable web links).

Sterile copies and encrypted files
- Export a cleaned copy for OOXML, ODF, VSDX, PDF, and supported raster images (PNG, JPEG, GIF, BMP redrawn from raw pixels without EXIF, GPS, or trailing bytes). Every sterile copy is checked by the host and re-scanned in a fresh sandbox before saving.
- Password-protected Office (ECMA-376) and PDF (RC4, AES-128, AES-256) files are decrypted inside the sandbox. Passwords are never saved, and an unencrypted sterile copy is created only after your explicit consent.

Privacy and local controls
- FLAG_SECURE is ON by default to block screenshots and screen recording (you can change this in Settings).
- Local Passport counter is ON by default. It stores only flat all-time totals on your device plus the calendar day of first launch — never filenames, paths, hashes, timestamps, or document history. Turning it off or resetting erases the totals immediately.
- 8-step Diagnostics self-test lets you verify guest integrity, ABI 10, tracker detection, PDF neutralization, disguised executable rejection, MMS SMIL inspection, preview extraction, sterile-copy round-trip verification, and sandbox cleanup right on your phone.
- Works cleanly with PharosSuite (PharosMessages, PharosFiles, PharosNotes) via explicit content:// handoffs with pinned certificate verification.
- Four calm themes (Light, Paper, Dark, OLED), System mode, and optional Material You accent on Android 12+.

Honest limits
A "Clean" verdict means the file was parsed unambiguously and no threats known to Arca's detectors were found. It is not a guarantee against unknown attacks, so reading always remains sandboxed. Encrypted ODF and legacy RC4-encrypted DOC/XLS/PPT files are not currently supported and are shown as Unverified.

Source code and privacy policy
Arca is free and open-source software with no paid tiers or third-party SDKs. Source code: https://github.com/team-ph4r0s/arca
```

### Release notes (`en-US`, 478 / 500 chars)

```text
Arca 1.0.0 (versionCode 1000000):
- Updated wasmi 2.0.6 zero-import Wasm sandbox (ABI 10) and tightened PDF/OOXML checks.
- 47+ formats including MMS/SMS containers (SMIL, vCard, iCalendar, ISOBMFF, AMR, WAV, OGG, MP3, Matroska/WebM, WAP MMS PDU) and disguised DEX/APK rejection.
- PharosSuite content:// handoff with certificate pinning.
- 4 unified themes (Light, Paper, Dark, OLED), Material You accent (Android 12+), FLAG_SECURE ON, local Passport stats, 8-step diagnostics.
```

### Google Play submission notes

- **Data Safety:** Select *No data collected* and *No data shared*. Encryption in transit is not applicable (no `INTERNET` permission, no network code).
- **Backup & permissions:** `android:allowBackup="false"`, `0` `<uses-permission>` entries, `content://` only via SAF / `ACTION_VIEW` / `ACTION_SEND`.
- **Policy URL:** Publish [docs/PRIVACY.md](../PRIVACY.md) over HTTPS and link it in Play Console.
- **Signing:** Decide between uploading the permanent release key or using a separate Play-managed key/package ID (see [docs/DISTRIBUTION.md](../DISTRIBUTION.md)).

---

## Apple App Store

Project spec: `app/project.yml` (`org.arca.viewer`, iOS 16.0+, `MARKETING_VERSION: "1.0.0"`, `CURRENT_PROJECT_VERSION: "1000000"`). Privacy manifest: `app/App/Resources/PrivacyInfo.xcprivacy` (`Data Not Collected`, `NSPrivacyTracking = false`). See [app/README.md](../../app/README.md), [iOS Architecture](../IOS_ARCHITECTURE.md), and [iOS Testing](../IOS_TESTING.md).

### Name (29 / 30 chars)

```text
Arca: Offline Document Viewer
```

### Subtitle (27 / 30 chars)

```text
Sandboxed file & MMS viewer
```

### Promotional text (163 / 170 chars)

```text
Inspect PDF, Office, image, and MMS attachments offline in a zero-import Wasm sandbox. Free, open-source, zero ads, zero telemetry, and no network access required.
```

### Keywords (98 / 100 chars)

```text
document,viewer,pdf,docx,xlsx,pptx,offline,privacy,sandbox,wasm,exif,metadata,mms,open-source,safe
```

### Description (3532 / 4000 chars)

```text
Arca is a free, open-source offline viewer for checking and reading documents, images, emails, and messaging attachments before you trust them. Built out of personal conviction with zero ads, zero accounts, zero analytics, and zero network connections.

Every incoming file is treated as untrusted. Arca identifies the format by byte signatures rather than extension, scans it inside a disposable WebAssembly sandbox, and shows you a clear verdict and report alongside a native preview.

Supported formats (47+)
- Office and open documents: DOCX, DOCM, DOTX, DOTM, XLSX, XLSM, XLSB, XLTX, XLTM, PPTX, PPTM, POTX, POTM, ODT, ODS, ODP, ODG, legacy DOC, XLS, PPT, and RTF.
- PDF, diagrams, and databases: PDF, Visio (VSDX, VSD), and Access (MDB, ACCDB).
- Email and messaging attachments: EML, MSG, SMIL, vCard, iCalendar, ISOBMFF (MP4, 3GP, 3G2, M4A, M4V, QT, HEIC, AVIF), AMR/AMR-WB, WAV, OGG, MP3, Matroska/WebM, and WAP MMS PDU.
- Images: PNG, JPEG, GIF, BMP, WebP, TIFF, and SVG — checking GPS tags, camera identity, hidden frames, thumbnails, XMP/ICC metadata, and trailing polyglot data.

What happens when you open a file
- Threat X-Ray flags VBA and XLM macros, DDE formulas, OLE and ActiveX objects, PDF JavaScript and Launch actions, external links, tracking pixels, dangerous URI schemes, bidi overrides, and disguised DEX or APK files.
- Macros and scripts never run. Remote images and fonts are never fetched. Tapping a link shows the full destination first so you decide what to do.
- Sterile copy export removes macros, scripts, external links, comments, revision history, and personal metadata for OOXML, ODF, VSDX, PDF, and supported raster images (redrawn to clean PNG from raw pixels). Every sterile copy is independently re-scanned in a fresh sandbox.
- Password-protected Office (ECMA-376) and PDF (RC4, AES-128, AES-256) documents are decrypted inside the sandbox. Passwords are never stored, and unencrypted sterile copies require explicit consent.

Privacy and iOS design
- ShareExtension lets you hand off a single local file, image, or video straight from Files or Messages (256 MiB cap, 0o600 permissions, complete file protection, web URLs rejected, zero networking APIs).
- Safe Rust core (#![forbid(unsafe_code)]) inside a wasmi 2.0.6 interpreter (ABI 10) with zero host imports and no JIT. Memory is wiped after every run.
- On-device Passport counter is ON by default and keeps only flat aggregate totals plus the calendar day of first launch in device-only Keychain (not synced to iCloud). Disabling or resetting wipes it immediately.
- Privacy veil hides document content in the app switcher when screen protection is enabled (ON by default). SafeClipboard writes local-only expiring items (no Universal Clipboard sync).
- Native SwiftUI rendering (no WKWebView), four quiet themes (Light, Paper, Dark, OLED), and a built-in 8-step Diagnostics self-test.
- App Store Privacy Label: Data Not Collected, tracking disabled.

Honest limits
Unlike Android's isolatedProcess, iOS does not expose a separate sandboxed worker process to third-party apps, so the wasmi interpreter runs inside the app process with strict memory and CPU fuel limits. A "Clean" verdict means the file was parsed unambiguously and no threats known to Arca's detectors were found — not a guarantee against every unknown attack. Encrypted ODF and legacy RC4-encrypted DOC/XLS/PPT remain unsupported (Unverified).

Arca is open-source software (AGPL-3.0-only with Section 7(b) attribution terms): https://github.com/team-ph4r0s/arca
```

### What's New (`1.0.0`)

```text
Initial 1.0.0 release for iOS and iPadOS:
- Full parity with the Android core: wasmi 2.0.6 zero-import Wasm sandbox on ABI 10 across 47+ document, image, email, and MMS formats.
- ShareExtension for single local files, images, and videos (256 MiB limit, complete file protection, web URLs rejected).
- Native SwiftUI document viewer (no WKWebView) with four themes: Light, Paper, Dark, and OLED.
- Built-in 8-step Diagnostics self-test, privacy veil (ON by default), SafeClipboard, and local device-only Passport counter (ON by default, wipes on disable or reset).
```

### App Review Notes (draft)

```text
Arca is an offline document viewer and inspector with no network APIs, no accounts, no ads, and no telemetry (see PrivacyInfo.xcprivacy: Data Not Collected, NSPrivacyTracking = false).

- All document parsing runs locally in a wasmi 2.0.6 WebAssembly interpreter (zero host imports, no JIT, compatible with iOS W^X rules).
- ShareExtension accepts a single local file, image, or video up to 256 MiB, writes it with 0o600 permissions and complete file protection, and explicitly rejects web URLs.
- To test: open the built-in Diagnostics screen to run the 8-step sandbox self-test, or open any sample PDF/DOCX/PNG from the Files app via Share -> Arca.
- The app includes pure-Rust cryptographic routines solely to decrypt user-supplied password-protected Office and PDF documents locally and compute SHA-256 checksums for sandbox guest verification.
- On iOS, the sandbox runs in-process inside wasmi because iOS does not expose an Android isolatedProcess equivalent. This limitation is documented in the app and README.
```

Before submitting to App Store Connect, maintainers must complete the AGPL-3.0 App Store licensing decision and export compliance review (`ITSAppUsesNonExemptEncryption: false`) noted in [docs/DISTRIBUTION.md](../DISTRIBUTION.md).

---

## GitHub Release Summary (`v1.0.0`)

Short companion summary for the GitHub release page (full changelog: [docs/releases/v1.0.0.md](../releases/v1.0.0.md)):

````markdown
Arca **1.0.0** (`versionCode 1000000`, `ABI 10`, sandbox `1.0.0`) is the first stable 1.x release.

Arca is a free, open-source (`AGPL-3.0-only`), zero-network document and MMS attachment viewer for Android and iOS. Files are parsed in safe Rust inside a disposable zero-import `wasmi 2.0.6` WebAssembly sandbox with zero OS permissions on Android, zero ads, and zero telemetry.

### Highlights
- **Core and sandbox:** `wasmi 2.0.6` interpreter, `ABI 10`, `#![forbid(unsafe_code)]` across parsers and inspection, stricter PDF/OOXML checks, and `O(N^2)` table rendering fix.
- **47+ formats:** PDF, OOXML and macro formats, ODF, legacy OLE2, Visio, Access, RTF, EML, MSG, SVG/WebP/TIFF/PNG/JPEG/GIF/BMP, plus structural MMS inspection (`SMIL`, `vCard`, `iCalendar`, `ISOBMFF`, `AMR`/`AMR-WB`, `WAV`, `OGG`, `MP3`, `Matroska`/`WebM`, `WAP MMS PDU`) and disguised DEX/APK rejection.
- **Sterile copy export:** strips active content and metadata, redrawn PNG for supported raster images, independent re-scan in a fresh sandbox, and explicit consent before saving decrypted copies.
- **Privacy defaults:** `FLAG_SECURE` ON by default (Android) and privacy veil (iOS); local aggregate Passport stats ON by default (flat totals + first-launch calendar day only, wiped immediately on disable or reset).
- **8-step Diagnostics:** self-test across guest integrity (`ABI 10`), OOXML trackers, PDF active content, disguised executables, MMS `SMIL`, preview extraction, sterile-copy round-trip, and isolation cleanup.
- **PharosSuite integration:** explicit `ACTION_SEND` `content://` handoffs from `PharosMessages`, `PharosFiles`, and `PharosNotes` with pinned certificate verification and fail-closed `INTERNET` rejection.
- **iOS parity (`app/`):** native SwiftUI viewer, four unified themes (`Light`, `Paper`, `Dark`, `OLED`), `PrivacyInfo.xcprivacy`, and `ShareExtension` (single local file, 256 MiB cap, `0o600`, `FileProtectionType.complete`, web URLs rejected).

### Verify the Android APK
Official release signing certificate SHA-256:

```text
3b3b819dea6a02ffdea05ac7ce53df9b2bdf004dac3082c048557383cfaf737e
```

```sh
sha256sum -c arca-1.0.0.apk.sha256
apksigner verify --verbose --print-certs --min-sdk-version 26 arca-1.0.0.apk
```

### Honest limits
A `Clean` verdict means the whole file was parsed unambiguously and no threats known to Arca's detectors were found — not a promise against unknown attacks. Encrypted ODF and legacy RC4-encrypted DOC/XLS/PPT remain unsupported (`Unverified`). On iOS, `wasmi` runs in-process because the platform does not expose an Android `isolatedProcess` equivalent.

Licensed under `AGPL-3.0-only` with Section 7(b) attribution terms (`LICENSE_ADDITIONAL_TERMS.en.md`). See [docs/releases/v1.0.0.md](https://github.com/team-ph4r0s/arca/blob/main/docs/releases/v1.0.0.md) for full details.
````

---

## Reddit — r/privacy

### Title

```text
Arca 1.0: a free, open-source offline document & MMS viewer with zero permissions (safe Rust + zero-import Wasm sandbox)
```

### Body

```text
I built Arca out of a simple frustration: whenever someone sends a PDF, Word file, spreadsheet, photo, or MMS attachment, opening it on a phone usually means handing it straight to a large parser with network access or trusting a previewer that silently loads remote links and keeps metadata intact.

Version 1.0.0 (`versionCode 1000000`) is out under AGPL-3.0-only, with no ads, no accounts, no telemetry, and no network access. On Android the manifest asks for 0 OS permissions — `INTERNET` is not there at all, and the build script fails if a permission ever creeps in.

What it actually does:
- Parses 47+ formats by file bytes rather than extension: PDF, OOXML and macro formats, ODF, legacy OLE2, Visio, Access, RTF, EML, MSG, PNG/JPEG/GIF/BMP/WebP/TIFF/SVG, and MMS/media containers (SMIL, vCard, iCalendar, ISOBMFF, AMR, WAV, OGG, MP3, Matroska/WebM, WAP MMS PDU). It also rejects disguised DEX files and APK-shaped ZIPs.
- Runs the parsers (safe Rust, `#![forbid(unsafe_code)]`) inside a disposable `wasmi 2.0.6` WebAssembly sandbox (`ABI 10`) with zero host imports: no network, filesystem, clock, randomness, or IPC. On Android it also sits inside a separate `isolatedProcess` service.
- Exports sterile copies (macros, scripts, external links, comments, revision history, and personal metadata removed; raster images redrawn from raw pixels into a clean PNG) and re-scans every copy in a fresh sandbox before giving it back. Encrypted Office and PDF files stay inside the sandbox; a decrypted copy is only emitted if you agree.
- Ships with `FLAG_SECURE` ON by default on Android (privacy veil on iOS), plus a built-in 8-step Diagnostics self-test you can run anytime.
- Keeps a local-only Passport counter ON by default. Being upfront about what it stores: flat all-time aggregate numbers plus the calendar day of first launch. No filenames, paths, hashes, per-file timestamps, or history, and turning it off or tapping reset wipes it immediately.

There is also an iOS client under `app/` with a `ShareExtension` (accepts one local file, image, or video up to 256 MiB with complete file protection and rejects web URLs; `PrivacyInfo.xcprivacy` declares no tracking and no collected data). To be honest about platform differences: iOS does not expose an Android `isolatedProcess`-style separate process, so `wasmi` runs in-process there with memory and CPU fuel limits.

On the verdict itself: "Clean" only means the whole file was read unambiguously and no threats known to Arca's detectors were found. It is not a guarantee against every unknown attack. Encrypted ODF and legacy RC4-encrypted DOC/XLS/PPT are currently unsupported (`Unverified`).

If you use PharosSuite (`PharosMessages`, `PharosFiles`, `PharosNotes`), Arca integrates over explicit `content://` handoffs with pinned certificate checks.

Source, reproducible build scripts, threat model, and APK verification instructions: https://github.com/team-ph4r0s/arca

Happy to answer questions about the threat model, what we missed, or what you would want audited next.
```

---

## Reddit — r/foss

### Title

```text
Arca 1.0.0 (AGPL-3.0-only): offline document and MMS viewer in safe Rust + zero-import Wasm, zero-dependency Java Android app, and SwiftUI iOS client
```

### Body

```text
Sharing Arca 1.0.0 (`versionCode 1000000`), a free and open-source offline document and attachment viewer for Android and iOS. No ads, no subscriptions, no telemetry, no third-party SDKs, and zero OS permissions on Android.

A few things that might interest FOSS folks:
- **Build stack:** The Android client is pure Java (`-source 8 -target 8`) with zero Gradle, zero AndroidX, and zero third-party Java dependencies. The Rust core pins `1.97.0` and ships reproducible build scripts for both the Wasm guest and the unsigned APK (`tools/check-reproducible.sh`, `tools/android/check-reproducible-apk.sh`).
- **Isolation:** Parsers are `#![forbid(unsafe_code)]` Rust compiled to a zero-import WebAssembly guest run under `wasmi 2.0.6` (`ABI 10`). On Android, it runs inside an `isolatedProcess` service; on iOS (`app/`), `wasmi` runs in-process as an interpreter (no JIT) alongside a native SwiftUI viewer and a local-only `ShareExtension` (256 MiB cap, `0o600`, `FileProtectionType.complete`, web URLs rejected).
- **Coverage:** 47+ formats detected by bytes — PDF, OOXML/macros, ODF, OLE2, Visio, Access, RTF, EML, MSG, images (including SVG/WebP/TIFF), and MMS containers (SMIL, vCard, iCalendar, ISOBMFF, AMR, WAV, OGG, MP3, Matroska/WebM, WAP MMS PDU), plus disguised DEX/APK rejection.
- **Extras:** Sterile copy export with independent re-scan in a fresh sandbox, `FLAG_SECURE` ON by default, 8-step Diagnostics self-test, four quiet themes (`Light`, `Paper`, `Dark`, `OLED`), local aggregate Passport stats ON by default (wipes on disable or reset), and PharosSuite integration over verified `content://` handoffs.
- **Distribution:** GitHub Releases (primary, signed APK with published cert SHA-256), PharosSuite, RuStore, and an F-Droid recipe template in `docs/fdroid/org.arca.viewer.yml` (zero anti-features, reproducible verification option ready).

License note: `AGPL-3.0-only` with Section 7(b) additional terms asking forks to preserve original author attribution and the optional support link in the About screen (`LICENSE_ADDITIONAL_TERMS.en.md`).

Honest limits: encrypted ODF and legacy RC4-encrypted DOC/XLS/PPT remain unsupported, and "Clean" only means nothing known to the detectors turned up on a complete parse.

Repo and docs: https://github.com/team-ph4r0s/arca
```

---

## Hacker News — Show HN

### Title (73 / 80 chars)

```text
Show HN: Arca 1.0 – Offline document viewer in a zero-import Wasm sandbox
```

### First comment

```text
Hi HN, we are releasing Arca 1.0.0 (`versionCode 1000000`), an open-source (`AGPL-3.0-only`) offline document and MMS attachment viewer for Android and iOS.

The core idea is to treat every incoming document, image, or messaging attachment as untrusted and never give its parser ambient authority. All parsing, X-Ray inspection, preview layout, and sterile-copy rebuilding are written in Rust (`#![forbid(unsafe_code)]`) and compiled to a `wasm32-unknown-unknown` guest executed by `wasmi 2.0.6` (interpreter, no JIT, compatible with iOS W^X) under a strict `ABI 10` wire contract. The guest has zero host imports — no filesystem, network, clock, randomness, or IPC. Host code re-validates every guest report under bounded codec limits and wipes linear memory after each run.

Some concrete engineering choices and trade-offs:
- **Android without Gradle/AndroidX:** pure `-source 8 -target 8` Java UI, zero third-party Java dependencies, `0` `<uses-permission>` entries (`INTERNET` absent and enforced by build checks), 16 KiB page alignment, and an `isolatedProcess="true"` service (`useAppZygote="true"`) wrapping the Wasm sandbox. Reproducible build checks cover the Wasm guest, native `.so`s, and unsigned aligned APK.
- **iOS parity (`app/`):** native SwiftUI viewer (no `WKWebView`), `ArcaCore.xcframework` over `crates/arca-ffi`, `PrivacyInfo.xcprivacy` with zero collected data, and a `ShareExtension` limited to one local file/image/video (256 MiB cap, `0o600`, `FileProtectionType.complete`, web URLs rejected, no network APIs). Trade-off: iOS does not give third-party apps an `isolatedProcess` equivalent, so `wasmi` runs in-process with memory and CPU fuel caps.
- **47+ formats by bytes, not extension:** PDF, OOXML/macros, ODF, OLE2, Visio, Access, RTF, EML, MSG, PNG/JPEG/GIF/BMP/WebP/TIFF/SVG, plus structural MMS inspection (`SMIL`, `vCard`, `iCalendar`, `ISOBMFF`, `AMR`/`AMR-WB`, `WAV`, `OGG`, `MP3`, `Matroska`/`WebM`, `WAP MMS PDU`) and disguised DEX/APK rejection.
- **Sterile copy double-check:** strips macros, active PDF tokens, external links, comments, and metadata (raster images redrawn to PNG from raw pixels), then hashes and re-scans the output in a fresh sandbox. Encrypted Office (ECMA-376) and PDF (RC4/AES-128/AES-256) decrypt strictly inside the sandbox; emitting an unencrypted sterile copy requires explicit user consent.
- **Defaults and self-test:** `FLAG_SECURE` ON by default on Android, local aggregate Passport counters ON by default (flat totals + first-launch calendar day only; wiped immediately on disable/reset), and an 8-step Diagnostics self-test (`guest_integrity`, `ooxml_tracker_scan`, `pdf_active_neutralize`, `disguised_exec_reject`, `mms_media_inspect`, `preview_extract`, `sanitize_verify`, `isolation_cleanup`).
- **PharosSuite integration:** explicit `ACTION_SEND` `content://` handoffs from `PharosMessages`/`PharosFiles`/`PharosNotes` with pinned release cert SHA-256 and fail-closed `INTERNET` rejection.

Honest limits: `Clean` only means the entire file was parsed unambiguously and no threats known to our detectors were found — not a proof against unknown vulnerabilities. Encrypted ODF and legacy RC4-encrypted DOC/XLS/PPT are currently `Unverified`. The malware lab (`tests/malware-test/`) holds 50 procedurally generated attack fixtures rather than live exploits.

Repo: https://github.com/team-ph4r0s/arca
Threat model: https://github.com/team-ph4r0s/arca/blob/main/docs/SECURITY_THREAT_MODEL.md

Would appreciate blunt feedback on the ABI design, sandbox limits, format parsers, or where you think the threat model has blind spots.
```

---

## Pre-publish checklist

- Confirm every relative link resolves and run `cargo run -p arca-devtools -- lint-copy . --strict` during the release gate.
- Verify the final release tag is published before posting the Show HN comment (note `docs/releases/v1.0.0.md` stays a draft until CI and physical device verification finish).
- Verify all store character limits in each web console before pasting (especially Google Play release notes and App Store keywords).
- Publish [docs/PRIVACY.md](../PRIVACY.md) at a stable HTTPS URL for store privacy fields (RuStore / Google Play / App Store).
- Keep attribution under `AGPL-3.0-only` Section 7(b) visible ([AUTHORS](../../AUTHORS), [NOTICE.md](../../NOTICE.md), [LICENSE_ADDITIONAL_TERMS.en.md](../../LICENSE_ADDITIONAL_TERMS.en.md)).
- Do not add live malware samples, secrets, personal emails, or internal triage references to public launch posts or store listings.
