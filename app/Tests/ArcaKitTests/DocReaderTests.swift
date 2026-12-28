// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import CoreGraphics
import SwiftUI
import XCTest

@testable import ArcaKit

final class DocReaderTests: XCTestCase {
    // MARK: - DocSearch

    func testDocSearchMatchesAllItemKindsCaseAndDiacriticInsensitively() async {
        let search = DocSearch()
        let itemsBySection: [Int: [PreviewItem]] = [
            0: [
                .paragraph(Paragraph(style: "Body", marker: "1.", runs: [TextRun(text: "Résumé summary")])),
                .tableRow(TableRow(columns: 1, cells: [
                    TableCell(paragraphs: [Paragraph(runs: [TextRun(text: "Café budget")])]),
                ])),
                .gridHeader(GridHeader(cols: 1, widths: [10], totalRows: 1, isTruncated: false)),
                .gridRow(GridRow(index: 0, isHidden: false, cells: [
                    GridCell(column: 0, kind: 0, text: "Naïve estimate"),
                ])),
                .image(ImagePlaceholder(alt: "Château plan", media: "png", byteSize: 512, isExternal: false, imageId: 1)),
                .horizontalRule,
            ],
        ]

        let paraHits = await search.search(query: "resume", itemsBySection: itemsBySection)
        XCTAssertEqual(paraHits.map(\.id), ["0:0"])
        XCTAssertEqual(paraHits.first?.snippet, "1. Résumé summary")

        let tableHits = await search.search(query: "CAFE", itemsBySection: itemsBySection)
        XCTAssertEqual(tableHits.map(\.id), ["0:1"])

        let gridHits = await search.search(query: "naive", itemsBySection: itemsBySection)
        XCTAssertEqual(gridHits.map(\.id), ["0:3"])

        let imageHits = await search.search(query: "chateau", itemsBySection: itemsBySection)
        XCTAssertEqual(imageHits.map(\.id), ["0:4"])
    }

    func testDocSearchEmptyQueryMaxHitsAndMatchedIndices() async {
        let search = DocSearch()
        let itemsBySection: [Int: [PreviewItem]] = [
            2: [
                .paragraph(Paragraph(runs: [TextRun(text: "alpha one")])),
                .paragraph(Paragraph(runs: [TextRun(text: "alpha two")])),
            ],
            0: [
                .paragraph(Paragraph(runs: [TextRun(text: "alpha zero")])),
                .paragraph(Paragraph(runs: [TextRun(text: "other")])),
            ],
        ]

        let emptyHits = await search.search(query: "   \n\t ", itemsBySection: itemsBySection)
        XCTAssertTrue(emptyHits.isEmpty)

        let zeroCap = await search.search(query: "alpha", itemsBySection: itemsBySection, maxHits: 0)
        XCTAssertTrue(zeroCap.isEmpty)

        let capped = await search.search(query: "alpha", itemsBySection: itemsBySection, maxHits: 2)
        XCTAssertEqual(capped.map(\.id), ["0:0", "2:0"])

        let synthetic = [
            SearchHit(id: "1:5", section: 1, itemIndex: 5, snippet: "a"),
            SearchHit(id: "1:2", section: 1, itemIndex: 2, snippet: "b"),
            SearchHit(id: "1:5-dup", section: 1, itemIndex: 5, snippet: "c"),
            SearchHit(id: "0:1", section: 0, itemIndex: 1, snippet: "other section"),
        ]
        XCTAssertEqual(DocSearch.matchedIndices(in: synthetic, section: 1, keepHeader: true), [0, 2, 5])
        XCTAssertEqual(DocSearch.matchedIndices(in: synthetic, section: 1, keepHeader: false), [2, 5])
        XCTAssertEqual(DocSearch.matchedIndices(in: synthetic, section: 9, keepHeader: true), [0])
        XCTAssertEqual(DocSearch.matchedIndices(in: synthetic, section: 9, keepHeader: false), [])
    }

    // MARK: - DocOutline

    func testDocOutlineExtractsLevelsSkipsEmptyCapsTitleAndSortsSections() async {
        let outline = DocOutline()
        let longTitle = String(repeating: "A", count: DocOutline.maxTitleLength + 25)
        let itemsBySection: [Int: [PreviewItem]] = [
            3: [
                .paragraph(Paragraph(style: "Heading6", runs: [TextRun(text: "Six")])),
                .paragraph(Paragraph(style: "Heading2", runs: [TextRun(text: "   \n  ")])),
                .paragraph(Paragraph(style: "Heading4", runs: [TextRun(text: longTitle)])),
            ],
            1: [
                .paragraph(Paragraph(style: "Title", runs: [TextRun(text: "Doc\nTitle")])),
                .paragraph(Paragraph(style: "Body", runs: [TextRun(text: "Ignored body")])),
                .horizontalRule,
                .paragraph(Paragraph(style: "Heading1", runs: [TextRun(text: "One")])),
                .paragraph(Paragraph(style: "Heading2", runs: [TextRun(text: "Two")])),
                .paragraph(Paragraph(style: "Heading3", runs: [TextRun(text: "Three")])),
                .paragraph(Paragraph(style: "Heading5", runs: [TextRun(text: "Five")])),
            ],
        ]

        let entries = await outline.extract(itemsBySection: itemsBySection)
        XCTAssertEqual(entries.map(\.id), ["1:0", "1:3", "1:4", "1:5", "1:6", "3:0", "3:2"])
        XCTAssertEqual(entries.map(\.level), [0, 1, 2, 3, 5, 6, 4])
        XCTAssertEqual(entries[0].title, "Doc Title")
        XCTAssertEqual(entries[6].title.count, DocOutline.maxTitleLength)
        XCTAssertEqual(entries[6].title, String(repeating: "A", count: DocOutline.maxTitleLength))
    }

    // MARK: - BookmarksStore

    func testBookmarksStoreToggleSortContainsRemoveResetAndLabelNormalization() {
        var store = BookmarksStore()
        XCTAssertFalse(store.contains(section: 0, itemIndex: 1))

        let overlongLabel = "  Line one\nline two " + String(repeating: "x", count: BookmarksStore.maxLabelLength)
        store.toggle(section: 2, itemIndex: 4, label: "Second section")
        store.toggle(section: 0, itemIndex: 9, label: overlongLabel)
        store.toggle(section: 0, itemIndex: 1, label: "  First\r\nentry  ")

        XCTAssertEqual(store.entries.map(\.id), ["0:1", "0:9", "2:4"])
        XCTAssertTrue(store.contains(section: 0, itemIndex: 9))
        XCTAssertEqual(store.entries[0].label, "First  entry")
        XCTAssertEqual(store.entries[1].label.count, BookmarksStore.maxLabelLength)
        XCTAssertTrue(store.entries[1].label.hasPrefix("Line one line two"))

        // Toggling an existing coordinate removes it.
        store.toggle(section: 0, itemIndex: 1, label: "unused")
        XCTAssertFalse(store.contains(section: 0, itemIndex: 1))
        XCTAssertEqual(store.entries.map(\.id), ["0:9", "2:4"])

        store.remove(id: "missing:0")
        XCTAssertEqual(store.entries.count, 2)
        store.remove(id: "0:9")
        XCTAssertEqual(store.entries.map(\.id), ["2:4"])

        store.reset()
        XCTAssertTrue(store.entries.isEmpty)
        XCTAssertFalse(store.contains(section: 2, itemIndex: 4))
    }

    // MARK: - PageCanvasRenderer Helpers

    func testNormalizedDashDropsInvalidAndDoublesOddLength() {
        XCTAssertEqual(PageCanvasRenderer.normalizedDash([]), [])
        XCTAssertEqual(PageCanvasRenderer.normalizedDash([4]), [])
        XCTAssertEqual(PageCanvasRenderer.normalizedDash([0, 0]), [])
        XCTAssertEqual(PageCanvasRenderer.normalizedDash([-3, -1]), [])
        XCTAssertEqual(PageCanvasRenderer.normalizedDash([.nan, .infinity, -.infinity]), [])
        XCTAssertEqual(PageCanvasRenderer.normalizedDash([4, -1, .nan, .infinity, 2]), [4, 2])
        XCTAssertEqual(PageCanvasRenderer.normalizedDash([4, 2, 1]), [4, 2, 1, 4, 2, 1])
        XCTAssertEqual(PageCanvasRenderer.normalizedDash([6, 3]), [6, 3])
    }

    func testToneColorIdentityAndDarkPaperInversion() {
        XCTAssertEqual(PageCanvasRenderer.toneColor(0xFFFF_FFFF, invert: false), 0xFFFF_FFFF)
        XCTAssertEqual(PageCanvasRenderer.toneColor(0x8012_3456, invert: false), 0x8012_3456)

        let whiteToDark = PageCanvasRenderer.toneColor(0x80FF_FFFF, invert: true)
        XCTAssertEqual(whiteToDark >> 24, 0x80)
        XCTAssertLessThan(DocumentColors.luminance(whiteToDark), 0.1)

        let darkToLight = PageCanvasRenderer.toneColor(0xA000_0000, invert: true)
        XCTAssertEqual(darkToLight >> 24, 0xA0)
        XCTAssertGreaterThan(DocumentColors.luminance(darkToLight), 0.9)
    }

    func testSafeGradientStopsClampsMonotonicOffsetsAndAppliesTone() {
        let gradient = PageDrawing.Gradient(
            isRadial: false,
            coords: [0, 0, 100, 0, 0, 0],
            offsets: [-0.4, 0.7, 0.25, 1.8],
            colors: [0xFFFF_FFFF, 0xFF00_0000, 0x80FF_FFFF, 0xFF33_6699]
        )

        let lightStops = PageCanvasRenderer.safeGradientStops(gradient, invert: false)
        XCTAssertEqual(lightStops.count, 4)
        XCTAssertEqual(lightStops.map(\.location), [0.0, 0.7, 0.7, 1.0])
        XCTAssertEqual(lightStops[0].color, Color(.sRGB, red: 1, green: 1, blue: 1, opacity: 1))
        XCTAssertEqual(lightStops[1].color, Color(.sRGB, red: 0, green: 0, blue: 0, opacity: 1))

        let darkStops = PageCanvasRenderer.safeGradientStops(gradient, invert: true)
        XCTAssertEqual(darkStops.map(\.location), [0.0, 0.7, 0.7, 1.0])
        let invertedWhite = PageCanvasRenderer.toneColor(0x80FF_FFFF, invert: true)
        let expectedColor = Color(
            .sRGB,
            red: Double((invertedWhite >> 16) & 0xFF) / 255.0,
            green: Double((invertedWhite >> 8) & 0xFF) / 255.0,
            blue: Double(invertedWhite & 0xFF) / 255.0,
            opacity: Double((invertedWhite >> 24) & 0xFF) / 255.0
        )
        XCTAssertEqual(darkStops[2].color, expectedColor)
    }

    func testHitTestImagePicksLastValidAndRejectsSingularAndInvalidIds() {
        let drawing = PageDrawing(
            width: 300,
            height: 200,
            primitives: [
                .image(matrix: [100, 0, 0, 50, 10, 20], label: "back", id: 1),
                .image(matrix: [100, 0, 0, 50, 60, 20], label: "front", id: 2),
                // Singular matrix must be ignored even though it comes later.
                .image(matrix: [0, 0, 0, 50, 60, 20], label: "singular", id: 3),
                // Sentinel / out-of-range ids must be ignored.
                .image(matrix: [200, 0, 0, 100, 0, 0], label: "none", id: ImagePlaceholder.imageNone),
                .image(matrix: [200, 0, 0, 100, 0, 0], label: "overflow", id: Int(Int32.max)),
                .image(matrix: [200, 0, 0, 100, 0, 0], label: "negative", id: -1),
            ]
        )

        let backHit = PageCanvasRenderer.hitTestImage(in: drawing, at: CGPoint(x: 20, y: 40))
        XCTAssertEqual(backHit, 1)

        let overlapHit = PageCanvasRenderer.hitTestImage(in: drawing, at: CGPoint(x: 80, y: 40))
        XCTAssertEqual(overlapHit, 2)

        XCTAssertNil(PageCanvasRenderer.hitTestImage(in: drawing, at: CGPoint(x: 250, y: 150)))
    }

    // MARK: - ArcaStrings

    func testArcaStringsCoreKeysExistAndDifferBetweenEnglishAndRussian() {
        let keys = [
            "home.open_file",
            "settings.title",
            "pages.title",
            "privacy_veil.label",
            "preview.search_placeholder",
            "preview.bookmarks",
            "verdict.clean",
        ]

        for key in keys {
            let en = ArcaStrings.text(key, language: .english)
            let ru = ArcaStrings.text(key, language: .russian)
            XCTAssertFalse(en.isEmpty, "Empty EN string for \(key)")
            XCTAssertFalse(ru.isEmpty, "Empty RU string for \(key)")
            XCTAssertNotEqual(en, key, "Unlocalized EN key \(key)")
            XCTAssertNotEqual(ru, key, "Unlocalized RU key \(key)")
            XCTAssertNotEqual(en, ru, "EN and RU should differ for \(key)")
        }
    }
}
