// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import XCTest

@testable import ArcaKit

final class PageDrawingTests: XCTestCase {
    private let sample = """
        {"w":595.0,"h":842.0,"index":0,"pages":3,"truncated":false,"approx":true,"p":[
          ["S"],["C",10,10,500,700],
          ["P",4294967295,0,1.5,0,[0,10,10,1,100,10,2,100,50,150,50,150,10,3]],
          ["T",72,100,12,0.0,300,5,4278190080,"Hello, Arca"],
          ["I",100,0,0,50,20,200,"photo","12345678901234"],
          ["R"]
        ]}
        """

    func testParsesEveryKindOfPrimitive() throws {
        let page = try PageDrawing.parse(sample)
        XCTAssertEqual(page.width, 595)
        XCTAssertEqual(page.height, 842)
        XCTAssertEqual(page.pages, 3)
        XCTAssertTrue(page.isApproximate)
        XCTAssertFalse(page.isTruncated)
        XCTAssertEqual(page.primitives.count, 6)

        guard case .path(let fill, let stroke, let width, let evenOdd, let ops) = page.primitives[2] else {
            return XCTFail("third primitive is a path")
        }
        XCTAssertEqual(fill, 0xFFFF_FFFF)
        XCTAssertEqual(stroke, 0)
        XCTAssertEqual(width, 1.5)
        XCTAssertFalse(evenOdd)
        XCTAssertEqual(ops.count, 14)

        guard case .text(let x, let y, let size, _, let advance, let style, let color, let text) = page.primitives[3]
        else { return XCTFail("fourth primitive is text") }
        XCTAssertEqual([x, y, size, advance], [72, 100, 12, 300])
        XCTAssertEqual(style, PageDrawing.bold | PageDrawing.mono)
        XCTAssertEqual(color, 0xFF00_0000)
        XCTAssertEqual(text, "Hello, Arca")
    }

    func testImageIdsAreDecimalStringsAndRejectIdsOverInt32Max() throws {
        let page = try PageDrawing.parse(sample)
        XCTAssertEqual(page.imageIds, [])
        guard case .image(let matrix, let label, let id) = page.primitives[4] else {
            return XCTFail("fifth primitive is a picture")
        }
        XCTAssertEqual(matrix, [100, 0, 0, 50, 20, 200])
        XCTAssertEqual(label, "photo")
        XCTAssertEqual(id, 12_345_678_901_234)
    }

    func testClipPathEvenOddAndMalformedEntriesAreSkipped() throws {
        let json = """
            {"w":100,"h":100,"p":[
              ["K",0,[0,0,0,1,10,0,1,10,10,3]],
              ["K",1,[0,5,5,1,20,5,3]],
              ["K"],
              ["K",0],
              ["K",0,"not-an-array"]
            ]}
            """
        let page = try PageDrawing.parse(json)
        XCTAssertEqual(page.primitives.count, 2)
        guard case .clipPath(let evenOddFalse, let opsFalse) = page.primitives[0] else {
            return XCTFail("expected first clipPath")
        }
        XCTAssertFalse(evenOddFalse)
        XCTAssertEqual(opsFalse.count, 10)
        guard case .clipPath(let evenOddTrue, let opsTrue) = page.primitives[1] else {
            return XCTFail("expected second clipPath")
        }
        XCTAssertTrue(evenOddTrue)
        XCTAssertEqual(opsTrue.count, 7)
    }

    func testPathExDashCapJoinMiterAndGradients() throws {
        let json = """
            {"w":200,"h":200,"p":[
              ["X",4294901760,4278190080,2.5,1,[0,0,0,1,50,50],[4,2,-1],1.5,1,2,8.0,
                {"t":"l","c":[0,0,100,100],"s":[[0,4294901760],[1,4278190335]]}],
              ["X",0,4278190080,1.0,0,[0,10,10],[],0,99,-5,0,
                {"t":"r","c":[50,50,60,60,5,40],"s":[[0.2,4294901760],[0.8,4278190335]]}],
              ["X",0,0,1,0,[]]
            ]}
            """
        let page = try PageDrawing.parse(json)
        XCTAssertEqual(page.primitives.count, 2)

        guard case .pathEx(
            let fill, let stroke, let width, let evenOdd, let ops,
            let dash, let dashOffset, let cap, let join, let miterLimit, let gradient
        ) = page.primitives[0] else {
            return XCTFail("expected linear gradient pathEx")
        }
        XCTAssertEqual(fill, 0xFFFF_0000)
        XCTAssertEqual(stroke, 0xFF00_0000)
        XCTAssertEqual(width, 2.5)
        XCTAssertTrue(evenOdd)
        XCTAssertEqual(ops, [0, 0, 0, 1, 50, 50])
        XCTAssertEqual(dash, [4, 2])
        XCTAssertEqual(dashOffset, 1.5)
        XCTAssertEqual(cap, PageDrawing.capRound)
        XCTAssertEqual(join, PageDrawing.joinBevel)
        XCTAssertEqual(miterLimit, 8.0)
        XCTAssertEqual(
            gradient,
            PageDrawing.Gradient(
                isRadial: false,
                coords: [0, 0, 100, 100, 0, 0],
                offsets: [0, 1],
                colors: [0xFFFF_0000, 0xFF00_00FF]
            )
        )

        guard case .pathEx(_, _, _, _, _, _, _, let clampedCap, let clampedJoin, let defaultMiter, let radial) = page.primitives[1] else {
            return XCTFail("expected radial gradient pathEx")
        }
        XCTAssertEqual(clampedCap, PageDrawing.capSquare)
        XCTAssertEqual(clampedJoin, PageDrawing.joinMiter)
        XCTAssertEqual(defaultMiter, 4.0)
        XCTAssertEqual(
            radial,
            PageDrawing.Gradient(
                isRadial: true,
                coords: [50, 50, 60, 60, 5, 40],
                offsets: [0.2, 0.8],
                colors: [0xFFFF_0000, 0xFF00_00FF]
            )
        )
    }

    func testPathExEnforcesSafetyBounds() throws {
        let longDash = Array(repeating: 2, count: PageDrawing.maxDashLen + 16)
        let dashJSON = longDash.map(String.init).joined(separator: ",")
        let json = """
            {"w":100,"h":100,"p":[
              ["X",0,4278190080,"bad",0,[0,"bad",null,true],[ \(dashJSON) ],null,0,0,-2,
                {"t":"l","c":[0,0,10,10],"s":[[-0.5,4294901760],[0.6,4278255360],[0.2,4278190335],[1.8,4294967295]]}],
              ["X",0,4278190080,1,0,[],[],0,0,0,4,
                {"t":"l","c":[0,0,10,10],"s":[[0,4294901760]]}]
            ]}
            """
        let page = try PageDrawing.parse(json)
        XCTAssertEqual(page.primitives.count, 2)

        guard case .pathEx(_, _, let width, _, let ops, let dash, let offset, _, _, let miter, let grad) = page.primitives[0] else {
            return XCTFail("expected bounded pathEx")
        }
        XCTAssertEqual(width, 0)
        XCTAssertEqual(ops, [0, 0, 0, 0])
        XCTAssertEqual(dash.count, PageDrawing.maxDashLen)
        XCTAssertEqual(offset, 0)
        XCTAssertEqual(miter, 4.0)
        XCTAssertEqual(grad?.offsets, [0.0, 0.6, 0.6, 1.0])

        guard case .pathEx(_, _, _, _, _, _, _, _, _, _, let droppedGrad) = page.primitives[1] else {
            return XCTFail("expected pathEx with dropped gradient")
        }
        XCTAssertNil(droppedGrad)
    }

    func testAPictureIsDrawnTopRowFirstInAFrameWhoseOriginIsItsBottomLeftCorner() {
        // A picture 100 x 50 whose frame has its top left corner at (10, 150).
        let frame: [Double] = [100, 0, 0, -50, 10, 200]
        let top = PageDrawing.topDownMatrix(frame)
        func map(_ m: [Double], _ u: Double, _ v: Double) -> [Double] {
            [m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5]]
        }
        XCTAssertEqual(map(frame, 0, 0), [10, 200], "the engine's origin is the bottom left corner")
        XCTAssertEqual(map(top, 0, 0), [10, 150], "the first row is the top of the frame")
        XCTAssertEqual(map(top, 1, 1), [110, 200], "the last row is the bottom")
        XCTAssertEqual(PageDrawing.topDownMatrix([1, 2]), [1, 0, 0, 1, 0, 0])
    }

    func testEveryPaletteKeepsItsTextReadable() {
        XCTAssertEqual(ArcaTheme.allCases.count, 4)
        XCTAssertEqual(ArcaTheme.allCases.filter(\.isDark).count, 2)
        for theme in ArcaTheme.allCases {
            let p = theme.palette
            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.text, p.bg), 7, theme.rawValue)
            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.text, p.surface), 7, theme.rawValue)
            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.textSecondary, p.bg), 4.5, theme.rawValue)
            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.textSecondary, p.surface), 4.5, theme.rawValue)
            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.textSecondary, p.surfaceAlt), 4.5, theme.rawValue)
            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.accent, p.surface), 4.5, theme.rawValue)
            XCTAssertGreaterThanOrEqual(ArcaTheme.contrast(p.accentText, p.accent), 4.5, theme.rawValue)
            XCTAssertEqual(ArcaTheme(rawValue: theme.rawValue), theme, "the stored name finds the palette again")
        }
    }

    func testRejectsAnUnknownPrimitive() {
        XCTAssertThrowsError(try PageDrawing.parse(#"{"w":1,"h":1,"p":[["Z"]]}"#)) { error in
            XCTAssertEqual(error as? PageDrawing.ParseError, .badPrimitive(0))
        }
        XCTAssertThrowsError(try PageDrawing.parse("[]")) { error in
            XCTAssertEqual(error as? PageDrawing.ParseError, .notAnObject)
        }
    }

    func testDiagnosticsKeepRealFiguresWhenBuiltDirectly() {
        let d = RunDiagnostics(fuel: 1_234, fuelLimit: 9_999, peakMemory: 4 << 20, wallMs: 17)
        XCTAssertEqual([d.fuel, d.fuelLimit, d.peakMemory, d.wallMs], [1_234, 9_999, 4 << 20, 17])
    }
}

final class TableCellTests: XCTestCase {
    func testAFillAndAVerticalMergeAreParsedFromTheRowJSON() throws {
        let row: [String: Any] = [
            "k": "tr", "n": 2, "first": true, "last": false,
            "cells": [
                ["c": 1, "h": false, "f": NSNumber(value: 4_292_734_719 as UInt64), "v": 1, "p": []],
                ["c": 1, "h": false, "v": 2, "p": []],
                ["c": 1, "h": false, "p": []],
            ],
        ]
        guard case .tableRow(let parsed) = try PreviewItem.parse(from: row) else {
            return XCTFail("a table row")
        }
        XCTAssertEqual(parsed.cells.map(\.fill), [0xFFDD_EEFF, 0, 0])
        XCTAssertEqual(parsed.cells.map(\.verticalMerge), [1, 2, 0])
    }
}
