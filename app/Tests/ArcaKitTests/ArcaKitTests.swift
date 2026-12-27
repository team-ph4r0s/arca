// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import XCTest
@testable import ArcaKit

final class ArcaKitTests: XCTestCase {

    func testArcaErrorMapping() {
        XCTAssertEqual(ArcaError(code: 0), .ok)
        XCTAssertEqual(ArcaError(code: 1), .cancelled)
        XCTAssertEqual(ArcaError(code: 4), .rejected)
        XCTAssertEqual(ArcaError(code: 6), .encrypted)
        XCTAssertEqual(ArcaError(code: 10), .badHandle)
        XCTAssertEqual(ArcaError(code: 14), .wrongPassword)
        XCTAssertEqual(ArcaError(code: 15), .decryptedCopyRefused)

        XCTAssertEqual(ArcaError(handleOrCode: -10), .badHandle)
        XCTAssertEqual(ArcaError(handleOrCode: 42), .ok)
        XCTAssertNotNil(ArcaError.rejected.errorDescription)
    }

    func testVerdictDecodingSafety() throws {
        let decoder = JSONDecoder()

        let cleanJson = Data("\"Clean\"".utf8)
        XCTAssertEqual(try decoder.decode(Verdict.self, from: cleanJson), .clean)

        let rejectedJson = Data("\"Rejected\"".utf8)
        XCTAssertEqual(try decoder.decode(Verdict.self, from: rejectedJson), .rejected)

        // Security check: unknown strings must never fall back to clean!
        let unknownJson = Data("\"FutureSafeOrWhatever\"".utf8)
        XCTAssertEqual(try decoder.decode(Verdict.self, from: unknownJson), .unverified)
    }

    func testReportDecoding() throws {
        let json = """
        {
            "format": "Docx",
            "family": "Text",
            "verdict": "HiddenTrackers",
            "rejection": "",
            "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "counters": {
                "trackers": 2,
                "active": 0,
                "findings": 3
            },
            "findings": [
                {
                    "kind": "ExternalImage",
                    "cat": "RemoteContent",
                    "sev": "Medium",
                    "loc": "word/_rels/document.xml.rels",
                    "detail": "https://example.com/pixel.png",
                    "blocked": true
                },
                {
                    "kind": "AuthorLeak",
                    "cat": "PrivacyLeak",
                    "sev": "Low",
                    "loc": "docProps/core.xml",
                    "detail": "John Doe",
                    "blocked": false
                }
            ],
            "macros": [],
            "refs": [
                {
                    "target": "https://example.com/pixel.png",
                    "kind": "Image",
                    "class": "Web",
                    "loc": "word/document.xml",
                    "auto": true
                }
            ],
            "meta": [
                {
                    "key": "Author",
                    "name": "Creator",
                    "value": "John Doe",
                    "src": "core.xml"
                }
            ],
            "embedded": [],
            "stats": {
                "parts": 12,
                "xmlEvents": 1420,
                "inflated": 84200,
                "nesting": 2
            }
        }
        """.data(using: .utf8)!

        let report = try JSONDecoder().decode(Report.self, from: json)
        XCTAssertEqual(report.format, "Docx")
        XCTAssertEqual(report.family, "Text")
        XCTAssertEqual(report.verdict, .hiddenTrackers)
        XCTAssertEqual(report.trackers, 2)
        XCTAssertEqual(report.active, 0)
        XCTAssertEqual(report.findings.count, 2)
        XCTAssertEqual(report.topSeverityRank, 2) // Medium = 2
        XCTAssertFalse(report.needsPassword)
        XCTAssertEqual(report.refs.first?.isAuto, true)
        XCTAssertEqual(report.meta.first?.key, "Author")
        XCTAssertEqual(report.inflated, 84200)
    }

    func testPreviewItemsParsing() throws {
        let jsonArray: [[String: Any]] = [
            [
                "k": "p",
                "s": "Heading1",
                "a": 0,
                "l": 0,
                "m": "1.",
                "r": [
                    ["Section One: Introduction", 1, ""],
                    [" (External link)", 0, "https://example.com"]
                ]
            ],
            [
                "k": "tr",
                "n": 2,
                "first": true,
                "last": false,
                "cells": [
                    [
                        "c": 1,
                        "h": true,
                        "p": [
                            ["s": "Body", "a": 0, "l": 0, "m": "", "r": [["Header Col", 1]]]
                        ]
                    ]
                ]
            ],
            [
                "k": "gh",
                "cols": 3,
                "w": [10, 20, 15],
                "rows": 100,
                "trunc": false
            ],
            [
                "k": "gr",
                "i": 0,
                "h": false,
                "c": [
                    [0, 0, "Alice"],
                    [1, 1, "42"]
                ]
            ],
            [
                "k": "i",
                "alt": "Chart",
                "media": "png",
                "bytes": 2048,
                "ext": false,
                "id": 4
            ],
            [
                "k": "r"
            ]
        ]

        let items = try jsonArray.map { try PreviewItem.parse(from: $0) }
        XCTAssertEqual(items.count, 6)

        if case .paragraph(let para) = items[0] {
            XCTAssertEqual(para.style, "Heading1")
            XCTAssertEqual(para.marker, "1.")
            XCTAssertEqual(para.runs.count, 2)
            XCTAssertEqual(para.plainText, "Section One: Introduction (External link)")
            XCTAssertTrue(para.runs[0].style.contains(.bold))
            XCTAssertEqual(para.runs[1].href, "https://example.com")
        } else {
            XCTFail("Expected paragraph")
        }

        if case .tableRow(let row) = items[1] {
            XCTAssertEqual(row.columns, 2)
            XCTAssertTrue(row.isFirst)
            XCTAssertEqual(row.cells.count, 1)
            XCTAssertTrue(row.cells[0].isHeader)
        } else {
            XCTFail("Expected table row")
        }

        if case .gridHeader(let gh) = items[2] {
            XCTAssertEqual(gh.cols, 3)
            XCTAssertEqual(gh.widths, [10, 20, 15])
            XCTAssertEqual(gh.totalRows, 100)
        } else {
            XCTFail("Expected grid header")
        }

        if case .gridRow(let gr) = items[3] {
            XCTAssertEqual(gr.index, 0)
            XCTAssertFalse(gr.isHidden)
            XCTAssertEqual(gr.cells.count, 2)
            XCTAssertEqual(gr.cells[0].text, "Alice")
        } else {
            XCTFail("Expected grid row")
        }

        if case .image(let img) = items[4] {
            XCTAssertEqual(img.alt, "Chart")
            XCTAssertEqual(img.byteSize, 2048)
            XCTAssertEqual(img.imageId, 4)
        } else {
            XCTFail("Expected image item")
        }

        if case .horizontalRule = items[5] {
            // Success
        } else {
            XCTFail("Expected horizontal rule")
        }
    }

    func testSanitizedInfoDecoding() throws {
        let json = """
        {
            "format": "Docx",
            "size": 45120,
            "actions": [
                {
                    "kind": "StripMetadata",
                    "target": "docProps/core.xml"
                },
                {
                    "kind": "RemoveMacros",
                    "target": "word/vbaProject.bin"
                }
            ],
            "verification": {
                "verdict": "Clean",
                "sha256": "4b227777d4dd1fc61c6f884f48641d02b4d121d3fd328cb08b5531fcacdabf8a",
                "findings": 0
            }
        }
        """.data(using: .utf8)!

        let sanitized = try JSONDecoder().decode(SanitizedInfo.self, from: json)
        XCTAssertEqual(sanitized.format, "Docx")
        XCTAssertEqual(sanitized.size, 45120)
        XCTAssertEqual(sanitized.actions.count, 2)
        XCTAssertEqual(sanitized.verification.verdict, .clean)
        XCTAssertEqual(sanitized.verification.findings, 0)
    }

    func testPatronAboutDecoding() throws {
        let json = """
        {
            "appName": "Arca",
            "fingerprint": "a1b2c3d4e5f600112233445566778899aabbccddeeff00112233445566778899",
            "screen": {
                "lang": "ru",
                "cards": [
                    {
                        "role": "Upstream",
                        "title": "Создатели оригинального ядра Arca",
                        "project": "Arca Document Engine",
                        "people": [
                            { "name": "Pharos", "url": "https://example.com" }
                        ],
                        "supportLabel": "Поддержать авторов",
                        "support": [
                            { "label": "Lava.top", "url": "https://lava.top/arca" }
                        ],
                        "homepage": "https://github.com/team-ph4r0s/arca",
                        "source": "https://github.com/team-ph4r0s/arca",
                        "modifications": ""
                    }
                ],
                "legal": "AGPLv3",
                "modified": ""
            }
        }
        """.data(using: .utf8)!

        let about = try JSONDecoder().decode(AboutInfo.self, from: json)
        XCTAssertEqual(about.appName, "Arca")
        XCTAssertEqual(about.screen.cards.count, 1)
        XCTAssertTrue(about.screen.cards[0].isUpstream)
        XCTAssertEqual(about.screen.cards[0].people.first?.name, "Pharos")
    }

    func testLockedV1ThemesAndContrast() {
        XCTAssertEqual(ArcaTheme.allCases, [.light, .paper, .dark, .oled])
        XCTAssertEqual(ArcaTheme.allCases.filter(\.isDark), [.dark, .oled])

        let expected: [(ArcaTheme, UInt32, UInt32, UInt32, UInt32, UInt32, UInt32, UInt32, UInt32)] = [
            (.light, 0xF7F8F9, 0xFFFFFF, 0xEEF1F3, 0xDCE2E6, 0x11181C, 0x4C5962, 0x0B6B63, 0xFFFFFF),
            (.paper, 0xF5F0E6, 0xFBF8F1, 0xEDE5D6, 0xDDD4C3, 0x1F1D1A, 0x575047, 0x0B5D56, 0xFFFFFF),
            (.dark, 0x111518, 0x191F24, 0x222A30, 0x2D3740, 0xEDF2F4, 0x9BA8B2, 0x4FD1C5, 0x072624),
            (.oled, 0x000000, 0x0E1215, 0x171D22, 0x242D35, 0xF1F5F7, 0x95A3AD, 0x4FD1C5, 0x062220),
        ]

        let lightVerdicts: [UInt32] = [0x0D6E48, 0x9A5500, 0xB91C1C, 0x475569]
        let darkVerdicts: [UInt32] = [0x4ADE80, 0xFBBF24, 0xF87171, 0x94A3B8]

        for (theme, bg, surface, surfaceAlt, border, text, textSecondary, accent, accentText) in expected {
            let p = theme.palette
            XCTAssertEqual(p.bg, bg, theme.rawValue)
            XCTAssertEqual(p.surface, surface, theme.rawValue)
            XCTAssertEqual(p.surfaceAlt, surfaceAlt, theme.rawValue)
            XCTAssertEqual(p.border, border, theme.rawValue)
            XCTAssertEqual(p.text, text, theme.rawValue)
            XCTAssertEqual(p.textSecondary, textSecondary, theme.rawValue)
            XCTAssertEqual(p.accent, accent, theme.rawValue)
            XCTAssertEqual(p.accentText, accentText, theme.rawValue)
            XCTAssertEqual(ArcaTheme(rawValue: theme.rawValue), theme, theme.rawValue)

            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.text, p.bg), 4.5, "\(theme.rawValue) text/bg")
            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.text, p.surface), 4.5, "\(theme.rawValue) text/surface")
            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.textSecondary, p.bg), 4.5, "\(theme.rawValue) textSecondary/bg")
            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.textSecondary, p.surface), 4.5, "\(theme.rawValue) textSecondary/surface")
            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.accentText, p.accent), 4.5, "\(theme.rawValue) accentText/accent")

            let verdicts = theme.isDark ? darkVerdicts : lightVerdicts
            XCTAssertEqual(theme.safeColor, ArcaTheme.color(verdicts[0]), theme.rawValue)
            XCTAssertEqual(theme.warnColor, ArcaTheme.color(verdicts[1]), theme.rawValue)
            XCTAssertEqual(theme.dangerColor, ArcaTheme.color(verdicts[2]), theme.rawValue)
            XCTAssertEqual(theme.unknownColor, ArcaTheme.color(verdicts[3]), theme.rawValue)
            for v in verdicts {
                XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(v, p.bg), 4.5, "\(theme.rawValue) verdict/bg")
                XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(v, p.surface), 4.5, "\(theme.rawValue) verdict/surface")
            }
        }

        XCTAssertEqual(ArcaTheme.cleanGreen, ArcaTheme.color(0x0D6E48))
        XCTAssertEqual(ArcaTheme.trackerAmber, ArcaTheme.color(0x9A5500))
        XCTAssertEqual(ArcaTheme.activeRed, ArcaTheme.color(0xB91C1C))
        XCTAssertEqual(ArcaTheme.rejectedCrimson, ArcaTheme.color(0xB91C1C))
        XCTAssertEqual(ArcaTheme.unverifiedSlate, ArcaTheme.color(0x475569))
    }

    func testCapabilitiesWave6FormatsAndPreferPages() {
        XCTAssertTrue(Capabilities.canPreview("Svg"))
        XCTAssertTrue(Capabilities.canRender("Svg"))
        XCTAssertTrue(Capabilities.canSanitize("Svg"))
        XCTAssertTrue(Capabilities.preferPages("Svg"))
        XCTAssertFalse(Capabilities.isPictureFormat("Svg"))

        XCTAssertTrue(Capabilities.canPreview("Eml"))
        XCTAssertFalse(Capabilities.canRender("Eml"))
        XCTAssertFalse(Capabilities.canSanitize("Eml"))
        XCTAssertFalse(Capabilities.preferPages("Eml"))
        XCTAssertFalse(Capabilities.isPictureFormat("Eml"))

        for pic in ["Webp", "Tiff"] {
            XCTAssertTrue(Capabilities.canPreview(pic), pic)
            XCTAssertTrue(Capabilities.canSanitize(pic), pic)
            XCTAssertTrue(Capabilities.isPictureFormat(pic), pic)
            XCTAssertFalse(Capabilities.canRender(pic), pic)
            XCTAssertFalse(Capabilities.preferPages(pic), pic)
        }

        for paged in ["Pdf", "Pptx", "Odp", "Vsdx", "Odg", "AccessAce", "Svg"] {
            XCTAssertTrue(Capabilities.preferPages(paged), paged)
        }
        for nonPaged in ["Docx", "Xlsx", "Eml", "Msg", "PlainText", "Png", "Unknown"] {
            XCTAssertFalse(Capabilities.preferPages(nonPaged), nonPaged)
        }
    }

    func testDocumentColorsContrastReadableHighlightAndInvertTone() {
        XCTAssertEqual(DocumentColors.contrast(0xFF00_0000, 0xFFFF_FFFF), 21.0, accuracy: 0.01)
        XCTAssertEqual(DocumentColors.contrast(0x0000_0000, 0xFFFF_FFFF), 21.0, accuracy: 0.01)
        XCTAssertEqual(DocumentColors.contrast(0xFF33_4455, 0xFF33_4455), 1.0, accuracy: 0.001)

        // 0 means "use the viewer's default ink", never pure black.
        XCTAssertNil(DocumentColors.readable(0, onBackground: DocumentColors.lightSurface))
        XCTAssertNil(DocumentColors.readable(0, onBackground: DocumentColors.darkSurface))

        // Non-zero RGB without an alpha byte is treated as opaque.
        XCTAssertEqual(DocumentColors.readable(0x0011_2233, onBackground: DocumentColors.lightSurface), 0xFF11_2233)

        if let adjustedLight = DocumentColors.readable(0xFFEE_EEEE, onBackground: DocumentColors.lightSurface) {
            XCTAssertEqual(adjustedLight >> 24, 0xFF)
            XCTAssertGreaterThanOrEqual(DocumentColors.contrast(adjustedLight, DocumentColors.lightSurface), 4.5)
        } else {
            XCTFail("Expected adjusted readable color on light surface")
        }

        if let adjustedDark = DocumentColors.readable(0xFF11_1111, onBackground: DocumentColors.darkSurface) {
            XCTAssertEqual(adjustedDark >> 24, 0xFF)
            XCTAssertGreaterThanOrEqual(DocumentColors.contrast(adjustedDark, DocumentColors.darkSurface), 4.5)
        } else {
            XCTFail("Expected adjusted readable color on dark surface")
        }

        XCTAssertNil(DocumentColors.highlight(0, text: 0xFF00_0000, onBackground: DocumentColors.lightSurface))
        XCTAssertNil(DocumentColors.highlight(0xFF11_1111, text: 0xFF00_0000, onBackground: DocumentColors.lightSurface))
        XCTAssertEqual(
            DocumentColors.highlight(0x00FF_EE88, text: 0xFF11_1111, onBackground: DocumentColors.lightSurface),
            0xFFFF_EE88
        )

        XCTAssertNil(DocumentColors.highlight(0, isDark: false))
        XCTAssertNil(DocumentColors.highlight(0, isDark: true))
        if let hiLight = DocumentColors.highlight(0x80FF_F0AA, isDark: false) {
            XCTAssertEqual(hiLight >> 24, 0x80)
            XCTAssertGreaterThanOrEqual(DocumentColors.contrast(hiLight, DocumentColors.lightSurface), 4.5)
        } else {
            XCTFail("Expected adjusted highlight for light surface")
        }
        if let hiDark = DocumentColors.highlight(0x0022_2244, isDark: true) {
            XCTAssertEqual(hiDark >> 24, 0xFF)
            XCTAssertGreaterThanOrEqual(DocumentColors.contrast(hiDark, DocumentColors.darkSurface), 4.5)
        } else {
            XCTFail("Expected adjusted highlight for dark surface")
        }

        XCTAssertEqual(DocumentColors.invertTone(0xFFFF_FFFF), 0xFF00_0000)
        XCTAssertEqual(DocumentColors.invertTone(0xFF00_0000), 0xFFFF_FFFF)
        XCTAssertEqual(DocumentColors.invertTone(0x80FF_FFFF), 0x8000_0000)
        let invertedYellow = DocumentColors.invertTone(0xFFFF_FFAA)
        XCTAssertLessThan(DocumentColors.luminance(invertedYellow), DocumentColors.luminance(0xFFFF_FFAA))
        let roundTrip = DocumentColors.invertTone(invertedYellow)
        XCTAssertEqual(roundTrip >> 24, 0xFF)
        XCTAssertLessThanOrEqual(abs(Int((roundTrip >> 16) & 0xFF) - 0xFF), 2)
        XCTAssertLessThanOrEqual(abs(Int((roundTrip >> 8) & 0xFF) - 0xFF), 2)
        XCTAssertLessThanOrEqual(abs(Int(roundTrip & 0xFF) - 0xAA), 2)
    }

    func testArcaStatsDefaultsOnAndTurningOffWipesCounters() {
        let suiteName = "org.arca.tests.stats.\(UUID().uuidString)"
        guard let defaults = UserDefaults(suiteName: suiteName) else {
            return XCTFail("Failed to create isolated UserDefaults suite")
        }
        defer {
            ArcaStats.reset(defaults)
            defaults.removePersistentDomain(forName: suiteName)
        }

        XCTAssertTrue(ArcaStats.isEnabled(defaults))
        XCTAssertEqual(ArcaStats.summary(defaults: defaults)?.empty, true)

        ArcaStats.setEnabled(false, defaults)
        XCTAssertFalse(ArcaStats.isEnabled(defaults))
        ArcaStats.recordScan(verdict: .hiddenTrackers, trackers: 2, active: 0, defaults: defaults)
        XCTAssertNil(ArcaStats.summary(defaults: defaults))

        defaults.set(Data([1, 2, 3]), forKey: "arca.stats.blob")
        ArcaStats.purgeIfOff(defaults)
        XCTAssertNil(defaults.data(forKey: "arca.stats.blob"))

        ArcaStats.setEnabled(true, defaults)
        XCTAssertTrue(ArcaStats.isEnabled(defaults))
        XCTAssertEqual(ArcaStats.summary(defaults: defaults)?.empty, true)

        ArcaStats.recordScan(verdict: .hiddenTrackers, trackers: 2, active: 0, defaults: defaults)
        ArcaStats.recordEvent(1, defaults: defaults)
        let recorded = ArcaStats.summary(defaults: defaults)
        XCTAssertEqual(recorded?.empty, false)
        XCTAssertEqual(recorded?.all.opened, 1)
        XCTAssertEqual(recorded?.all.trackers, 2)
        XCTAssertEqual(recorded?.all.sterile, 1)

        ArcaStats.setEnabled(false, defaults)
        XCTAssertFalse(ArcaStats.isEnabled(defaults))
        XCTAssertNil(ArcaStats.summary(defaults: defaults))

        ArcaStats.setEnabled(true, defaults)
        let fresh = ArcaStats.summary(defaults: defaults)
        XCTAssertEqual(fresh?.empty, true)
        XCTAssertEqual(fresh?.all.opened, 0)
        XCTAssertEqual(fresh?.all.trackers, 0)
        XCTAssertEqual(fresh?.all.sterile, 0)
    }

    func testCapabilitiesMessagingFormatsAndMediaContainer() {
        for fmt in ["Smil", "Vcard", "Icalendar"] {
            XCTAssertTrue(Capabilities.canPreview(fmt), fmt)
            XCTAssertFalse(Capabilities.canRender(fmt), fmt)
            XCTAssertFalse(Capabilities.canSanitize(fmt), fmt)
            XCTAssertFalse(Capabilities.preferPages(fmt), fmt)
            XCTAssertFalse(Capabilities.isPictureFormat(fmt), fmt)
        }

        XCTAssertFalse(Capabilities.canPreview("MediaContainer"))
        XCTAssertFalse(Capabilities.canRender("MediaContainer"))
        XCTAssertFalse(Capabilities.canSanitize("MediaContainer"))
        XCTAssertFalse(Capabilities.preferPages("MediaContainer"))
        XCTAssertFalse(Capabilities.isPictureFormat("MediaContainer"))
    }

    func testEngineFactsDecodesSandboxVersionAndDefaultsWhenOmitted() throws {
        let withSandbox = """
        {
            "engine": "1.0.0",
            "sandboxVersion": "arca-sandbox/1.0",
            "abi": 10,
            "guestSha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "arch": "arm64",
            "os": "ios",
            "appName": "Arca",
            "maxInputBytes": 67108864,
            "maxMemoryBytes": 268435456
        }
        """.data(using: .utf8)!

        let decoded = try JSONDecoder().decode(EngineFacts.self, from: withSandbox)
        XCTAssertEqual(decoded.engine, "1.0.0")
        XCTAssertEqual(decoded.sandboxVersion, "arca-sandbox/1.0")
        XCTAssertEqual(decoded.abi, 10)
        XCTAssertEqual(decoded.os, "ios")

        let legacy = """
        {
            "engine": "0.8.1",
            "abi": 9,
            "guestSha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "arch": "arm64",
            "os": "ios",
            "appName": "Arca",
            "maxInputBytes": 67108864,
            "maxMemoryBytes": 268435456
        }
        """.data(using: .utf8)!

        let legacyDecoded = try JSONDecoder().decode(EngineFacts.self, from: legacy)
        XCTAssertEqual(legacyDecoded.sandboxVersion, "")
        XCTAssertEqual(legacyDecoded.abi, 9)
    }

    @MainActor
    func testThemeModeResolutionAgainstSystemColorScheme() {
        let keys = ["arca.theme", "arca.themeMode", "arca.lightPalette", "arca.darkPalette"]
        let defaults = UserDefaults.standard
        let saved = Dictionary(uniqueKeysWithValues: keys.map { ($0, defaults.object(forKey: $0)) })
        defer {
            for key in keys {
                if let value = saved[key] ?? nil {
                    defaults.set(value, forKey: key)
                } else {
                    defaults.removeObject(forKey: key)
                }
            }
        }

        let suiteName = "org.arca.tests.theme.\(UUID().uuidString)"
        let isolatedDefaults = UserDefaults(suiteName: suiteName) ?? defaults
        defer {
            if isolatedDefaults !== defaults {
                isolatedDefaults.removePersistentDomain(forName: suiteName)
            }
        }

        XCTAssertEqual(ThemeMode.allCases, [.system, .light, .dark])

        let state = AppState(patronStore: PatronStore(userDefaults: isolatedDefaults))
        state.lightPalette = .paper
        state.darkPalette = .oled

        state.themeMode = .system
        state.updateSystemColorScheme(.light)
        XCTAssertNil(state.preferredColorScheme)
        XCTAssertEqual(state.theme, .paper)

        state.updateSystemColorScheme(.dark)
        XCTAssertNil(state.preferredColorScheme)
        XCTAssertEqual(state.theme, .oled)

        state.themeMode = .light
        state.updateSystemColorScheme(.dark)
        XCTAssertEqual(state.preferredColorScheme, .light)
        XCTAssertEqual(state.theme, .paper)

        state.themeMode = .dark
        state.updateSystemColorScheme(.light)
        XCTAssertEqual(state.preferredColorScheme, .dark)
        XCTAssertEqual(state.theme, .oled)

        state.lightPalette = .oled
        XCTAssertEqual(state.lightPalette, .light)
        state.darkPalette = .paper
        XCTAssertEqual(state.darkPalette, .dark)
    }

    func testPatronStoreDefaultsOnAndTurningOffWipesCounters() async {
        let suiteName = "org.arca.tests.patron.\(UUID().uuidString)"
        guard let defaults = UserDefaults(suiteName: suiteName) else {
            return XCTFail("Failed to create isolated UserDefaults suite")
        }
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let store = PatronStore(userDefaults: defaults)

        XCTAssertNil(defaults.object(forKey: PatronStore.enabledKey))
        let initiallyEnabled = await store.isEnabled
        XCTAssertTrue(initiallyEnabled)

        await store.recordDocumentOpened(trackers: 3, active: 1)
        let whileOn = await store.loadRecord()
        XCTAssertEqual(whileOn.count, 36)

        await store.setEnabled(false)
        let afterDisable = await store.isEnabled
        XCTAssertFalse(afterDisable)
        let wipedWhileOff = await store.loadRecord()
        XCTAssertTrue(wipedWhileOff.isEmpty)

        await store.recordDocumentOpened(trackers: 1, active: 0)
        let stillOff = await store.loadRecord()
        XCTAssertTrue(stillOff.isEmpty)

        let reloaded = PatronStore(userDefaults: defaults)
        let reloadedEnabled = await reloaded.isEnabled
        XCTAssertFalse(reloadedEnabled)
        let reloadedRecord = await reloaded.loadRecord()
        XCTAssertTrue(reloadedRecord.isEmpty)

        await store.setEnabled(true)
        let afterReenable = await store.loadRecord()
        XCTAssertTrue(afterReenable.isEmpty)

        await store.reset()
    }
}
