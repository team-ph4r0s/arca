// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import XCTest
import Foundation
@testable import ArcaKit

/// The real Rust core and its Wasm guest (libarca_ffi, linked in by `tools/ios/check-ios.sh`)
/// running on an iOS Simulator: the first proof that the engine starts, scans, opens a protected file
/// and writes a sterile copy where the app will run. The documents are the repository's benign
/// fixtures (`tests/fixtures`), read from the host by path.
final class ArcaEngineTests: XCTestCase {

    /// `<repository>/tests/fixtures`: this file is `<repository>/app/Tests/ArcaKitTests/ArcaEngineTests.swift`.
    private static let fixtures: URL = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()  // ArcaKitTests
        .deletingLastPathComponent()  // Tests
        .deletingLastPathComponent()  // app
        .deletingLastPathComponent()  // repository root
        .appendingPathComponent("tests", isDirectory: true)
        .appendingPathComponent("fixtures", isDirectory: true)

    private func fixture(_ name: String) throws -> URL {
        let url = Self.fixtures.appendingPathComponent(name)
        try XCTSkipUnless(
            FileManager.default.fileExists(atPath: url.path),
            "fixture \(name) is not reachable from the test process at \(url.path)")
        return url
    }

    private func scan(_ name: String, password: String? = nil) async throws -> Report {
        let engine = ArcaEngine.shared
        let session = try await engine.openDocument(at: try fixture(name))
        defer { session.close() }
        return try await engine.scan(document: session, password: password).report
    }

    // MARK: - The engine itself

    func testEngineStartsWithTheEmbeddedGuest() async throws {
        let engine = ArcaEngine.shared
        try await engine.initialize()
        let hasGuest = await engine.hasGuest
        XCTAssertTrue(hasGuest, "libarca_ffi was built without the Wasm guest (ARCA_GUEST_WASM)")

        let facts = try await engine.engineInfo()
        XCTAssertFalse(facts.guestSha256.isEmpty)
        XCTAssertEqual(facts.guestSha256.count, 64)
        print("arca engine: abi=\(facts.abi) arch=\(facts.arch) os=\(facts.os) guest=\(facts.guestSha256)")
    }

    func testBuiltInSelfTestPasses() async throws {
        let report = try await ArcaEngine.shared.selfTest()
        for step in report.steps where !step.isOk {
            XCTFail("self-test step \(step.name) failed: \(step.detail)")
        }
        XCTAssertTrue(report.isOk)
        XCTAssertFalse(report.steps.isEmpty)
    }

    func testAboutScreenCarriesTheUpstreamCardFirst() async throws {
        // AGPLv3 section 7(b): the card of the authors of the original core is always the first.
        for russian in [true, false] {
            let about = try await ArcaEngine.shared.about(isRussian: russian)
            XCTAssertFalse(about.screen.cards.isEmpty)
            XCTAssertTrue(about.screen.cards[0].isUpstream, "russian=\(russian)")
        }
    }

    // MARK: - Documents

    func testOpensOfficeDocumentsAndNeverCallsThemRejected() async throws {
        for name in ["report.docx", "sheet.xlsx", "slides.pptx", "report.pdf", "report.rtf", "report.odt"] {
            let report = try await scan(name)
            XCTAssertNotEqual(report.verdict, .rejected, name)
            XCTAssertFalse(report.sha256.isEmpty, name)
            XCTAssertFalse(report.needsPassword, name)
        }
    }

    func testPreviewOfADocumentHasContent() async throws {
        let engine = ArcaEngine.shared
        let session = try await engine.openDocument(at: try fixture("report.docx"))
        defer { session.close() }
        let meta = try await engine.previewMeta(document: session)
        XCTAssertGreaterThan(meta.totalItems, 0)
        XCTAssertFalse(meta.sections.isEmpty)
        let items = try await engine.previewItems(document: session, section: 0, from: 0, count: 20)
        XCTAssertFalse(items.isEmpty)
    }

    func testPreviewItemDecodesEngineRichRunJSON() throws {
        let data = Data(#"[{"k":"p","s":"Heading1","a":3,"il":24,"if":-12,"ls":150,"bd":4281549909,"r":[["Title",1025,"",4294901760,4278190335,175],["NoAlpha",0,"",16711680,0,100]]}]"#.utf8)
        let raw = try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [[String: Any]])
        guard case .paragraph(let paragraph) = try PreviewItem.parse(from: raw[0]) else {
            return XCTFail("expected a paragraph")
        }
        XCTAssertEqual(paragraph.align, 3)
        XCTAssertEqual(paragraph.indentLeft, 24)
        XCTAssertEqual(paragraph.indentFirst, -12)
        XCTAssertEqual(paragraph.lineSpacing, 150)
        XCTAssertEqual(paragraph.border, 0xFF33_4455)
        XCTAssertTrue(paragraph.hasSynthetic)
        XCTAssertEqual(paragraph.runs.first?.style, [.bold, .synthetic])
        XCTAssertEqual(paragraph.runs.first?.foregroundColor, 0xFFFF_0000)
        XCTAssertEqual(paragraph.runs.first?.backgroundColor, 0xFF00_00FF)
        XCTAssertEqual(paragraph.runs.first?.fontScale, 175)
        XCTAssertNil(paragraph.runs[1].foregroundColor)
        XCTAssertNil(paragraph.runs[1].backgroundColor)
    }

    func testPreviewItemClampsParagraphMetricsAndHandlesImageNone() throws {
        let paraObj: [String: Any] = [
            "k": "p", "il": 5000, "if": -5000, "ls": 999,
            "r": [["Synthetic", RunStyle.synthetic.rawValue]]
        ]
        guard case .paragraph(let para) = try PreviewItem.parse(from: paraObj) else {
            return XCTFail("expected a paragraph")
        }
        XCTAssertEqual(para.indentLeft, 2000)
        XCTAssertEqual(para.indentFirst, -2000)
        XCTAssertEqual(para.lineSpacing, 500)
        XCTAssertTrue(para.hasSynthetic)

        let badIds: [Any?] = [
            nil,
            NSNumber(value: UInt32.max),
            NSNumber(value: Int32.max),
            NSNumber(value: -1),
        ]
        for rawId in badIds {
            var imgObj: [String: Any] = ["k": "i", "alt": "x", "media": "png", "bytes": 10, "ext": false]
            if let rawId { imgObj["id"] = rawId }
            guard case .image(let placeholder) = try PreviewItem.parse(from: imgObj) else {
                return XCTFail("expected an image placeholder")
            }
            XCTAssertEqual(placeholder.imageId, ImagePlaceholder.imageNone)
            XCTAssertFalse(placeholder.hasValidImageId)
        }

        let validObj: [String: Any] = ["k": "i", "alt": "ok", "media": "png", "bytes": 10, "ext": false, "id": 7]
        guard case .image(let valid) = try PreviewItem.parse(from: validObj) else {
            return XCTFail("expected a valid image placeholder")
        }
        XCTAssertEqual(valid.imageId, 7)
        XCTAssertTrue(valid.hasValidImageId)
    }

    func testDecodeImageRejectsImageNoneAndOutOfRangeIds() async throws {
        let engine = ArcaEngine.shared
        let session = try await engine.openDocument(data: Data("x".utf8))
        defer { session.close() }
        for badId in [ImagePlaceholder.imageNone, -1, Int(Int32.max)] {
            do {
                _ = try await engine.decodeImage(document: session, imageId: badId)
                XCTFail("expected ArcaError.badArgument for imageId=\(badId)")
            } catch let error as ArcaError {
                XCTAssertEqual(error, .badArgument)
            }
        }
    }

    func testPreviewItemRejectsUnknownKindInsteadOfDroppingIt() throws {
        XCTAssertThrowsError(try PreviewItem.parse(from: ["k": "future-item"])) { error in
            XCTAssertTrue(error.localizedDescription.contains("future-item"))
        }
    }

    @MainActor
    func testAppStateLoadsPreviewForItsOpenDocument() async throws {
        let state = AppState()
        state.openDocument(from: try fixture("report.docx"))
        for _ in 0..<600 {
            if case .report = state.currentScreen { break }
            if let error = state.activeError { throw error }
            try await Task.sleep(nanoseconds: 100_000_000)
        }
        guard case .report = state.currentScreen else {
            XCTFail("Document did not reach the report screen")
            return
        }
        let items = try await state.previewItems(section: 0, from: 0, count: 20)
        XCTAssertFalse(items.isEmpty)
        state.closeDocument()
        do {
            _ = try await state.previewItems(section: 0, from: 0, count: 20)
            XCTFail("A closed document must not provide preview items")
        } catch let error as ArcaError {
            XCTAssertEqual(error, .badHandle)
        }
    }

    func testEncryptedDocumentAsksForAPasswordAndOpensWithIt() async throws {
        let locked = try await scan("enc-agile.docx")
        XCTAssertTrue(locked.needsPassword, "the app must ask for a password, not show a report")

        let engine = ArcaEngine.shared
        let session = try await engine.openDocument(at: try fixture("enc-agile.docx"))
        defer { session.close() }
        // A wrong password does not open it: refused as `wrongPassword`, or the file is reported locked again.
        do {
            let wrong = try await engine.scan(document: session, password: "wrong").report
            XCTAssertTrue(wrong.needsPassword, "a wrong password must not open the file")
        } catch let error as ArcaError {
            XCTAssertEqual(error, .wrongPassword)
        }
        let opened = try await engine.scan(document: session, password: "пароль-123").report
        XCTAssertFalse(opened.needsPassword)
        XCTAssertEqual(opened.format, "Docx")
    }

    func testACopyOfADecryptedDocumentNeedsConsent() async throws {
        let engine = ArcaEngine.shared
        let session = try await engine.openDocument(at: try fixture("enc-agile.xlsx"))
        defer { session.close() }
        do {
            _ = try await engine.sanitize(document: session, password: "s3cret")
            XCTFail("an unencrypted copy of an encrypted document must not be made without consent")
        } catch let error as ArcaError {
            XCTAssertEqual(error, .decryptedCopyRefused)
        }
        let copy = try await engine.sanitize(
            document: session, flags: ArcaFlag.sanitizeAll | ArcaFlag.allowDecryptedCopy, password: "s3cret")
        XCTAssertEqual(Array(copy.bytes.prefix(2)), [0x50, 0x4B], "an ordinary, unencrypted package")
    }

    func testSterileCopyIsVerifiedClean() async throws {
        let engine = ArcaEngine.shared
        let session = try await engine.openDocument(at: try fixture("report.docx"))
        defer { session.close() }
        let copy = try await engine.sanitize(document: session)
        XCTAssertEqual(copy.info.verification.verdict, .clean)
        XCTAssertFalse(copy.bytes.isEmpty)
        // A new OOXML package: a zip.
        XCTAssertEqual(Array(copy.bytes.prefix(2)), [0x50, 0x4B])
    }

    func testAGarbageFileIsRefusedNotCrashed() async throws {
        let engine = ArcaEngine.shared
        let junk = Data((0..<4096).map { UInt8(truncatingIfNeeded: $0 &* 31 &+ 7) })
        let session = try await engine.openDocument(data: junk)
        defer { session.close() }
        do {
            let report = try await engine.scan(document: session).report
            XCTAssertNotEqual(report.verdict, .clean, "bytes that are no document are never reported clean")
        } catch is ArcaError {
            // Refused with a status: also right. What must not happen is a crash or a "clean".
        }
    }

    func testAClosedSessionIsABadHandleNotAFault() async throws {
        let engine = ArcaEngine.shared
        let session = try await engine.openDocument(data: Data("x".utf8))
        session.close()
        do {
            _ = try await engine.scan(document: session)
            XCTFail("a closed session cannot be scanned")
        } catch let error as ArcaError {
            XCTAssertEqual(error, .badHandle)
        }
    }
}
