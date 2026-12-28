// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import CoreFoundation
import Foundation

/// The vector drawing of one page, as produced by the sandboxed renderer (`ARCA_OP_RENDER`).
///
/// The wire format is `{"w","h","index","pages","truncated","approx","p":[...]}` where each
/// primitive is an array that starts with a letter (see `render::page_json` in arca-engine):
/// `["P", fill, stroke, width, evenOdd, [ops]]`,
/// `["X", fill, stroke, width, evenOdd, [ops], [dash], dashOffset, cap, join, miterLimit, gradient?]`,
/// `["T", x, y, size, angle, width, style, color, "text"]`,
/// `["I", a, b, c, d, e, f, "label", "id"]`, `["S"]`, `["R"]`, `["C", x, y, w, h]`,
/// `["K", evenOdd, [ops]]`.
/// Colours are `0xAARRGGBB`; an alpha of 0 means "none".
public struct PageDrawing: Sendable, Equatable {
    /// Linear or radial gradient fill for `.pathEx` primitives.
    public struct Gradient: Sendable, Equatable {
        public let isRadial: Bool
        /// Canonical `[x0, y0, x1, y1, r0, r1]` in page points (`r0`/`r1` unused for linear).
        public let coords: [Double]
        /// Non-decreasing stop offsets clamped to `0...1`.
        public let offsets: [Double]
        /// Stop colours as packed `0xAARRGGBB`.
        public let colors: [UInt32]

        public init(isRadial: Bool, coords: [Double], offsets: [Double], colors: [UInt32]) {
            self.isRadial = isRadial
            self.coords = coords
            self.offsets = offsets
            self.colors = colors
        }
    }

    public enum Primitive: Sendable, Equatable {
        /// `ops`: `0 x y` move, `1 x y` line, `2 x1 y1 x2 y2 x y` curve, `3` close.
        case path(fill: UInt32, stroke: UInt32, width: Double, evenOdd: Bool, ops: [Double])
        /// Extended path with stroke dash/cap/join/miter settings and optional gradient fill.
        case pathEx(
            fill: UInt32, stroke: UInt32, width: Double, evenOdd: Bool, ops: [Double],
            dash: [Double], dashOffset: Double, cap: Int, join: Int, miterLimit: Double,
            gradient: Gradient?)
        case text(
            x: Double, y: Double, size: Double, angle: Double, advance: Double,
            style: UInt32, color: UInt32, text: String)
        /// `matrix` is `[a, b, c, d, e, f]`: it maps the unit square onto the page.
        case image(matrix: [Double], label: String, id: Int)
        case save
        case restore
        case clip(x: Double, y: Double, width: Double, height: Double)
        case clipPath(evenOdd: Bool, ops: [Double])
    }

    public static let capButt = 0
    public static let capRound = 1
    public static let capSquare = 2

    public static let joinMiter = 0
    public static let joinRound = 1
    public static let joinBevel = 2

    public static let maxDashLen = 64
    public static let maxGradientStops = 64
    public static let maxPrims = 200_000

    public static let bold: UInt32 = 1
    public static let italic: UInt32 = 2
    public static let mono: UInt32 = 4
    public static let serif: UInt32 = 8

    public let width: Double
    public let height: Double
    public let index: Int
    public let pages: Int
    public let isTruncated: Bool
    public let isApproximate: Bool
    public let primitives: [Primitive]

    public init(
        width: Double, height: Double, index: Int = 0, pages: Int = 1,
        isTruncated: Bool = false, isApproximate: Bool = false, primitives: [Primitive]
    ) {
        self.width = width
        self.height = height
        self.index = index
        self.pages = pages
        self.isTruncated = isTruncated
        self.isApproximate = isApproximate
        self.primitives = primitives
    }

    /// The ids of every picture on the page (`Op::Image` takes them), in drawing order.
    public var imageIds: [Int] {
        var seen = Set<Int>()
        var ids: [Int] = []
        for case .image(_, _, let id) in primitives
        where id >= 0 && id < Int(Int32.max) && seen.insert(id).inserted {
            ids.append(id)
        }
        return ids
    }

    /// The matrix that puts a picture stored top row first into the frame of an image primitive.
    ///
    /// The engine gives the matrix `[a, b, c, d, e, f]` of the unit square with the convention of
    /// a PDF page: the origin of the square is the picture's *bottom* left corner and its second
    /// axis runs up the picture. An image is stored the other way round (its first row is the
    /// top), so drawing it straight into the unit square shows it upside down. This is the
    /// matrix of the square with the second axis turned over, in which the image is drawn as is.
    public static func topDownMatrix(_ m: [Double]) -> [Double] {
        guard m.count >= 6 else { return [1, 0, 0, 1, 0, 0] }
        return [m[0], m[1], -m[2], -m[3], m[4] + m[2], m[5] + m[3]]
    }

    public enum ParseError: Error, Equatable {
        case notAnObject
        case badPrimitive(Int)
    }

    /// Parses the JSON text returned by `ArcaEngine.renderPage`.
    public static func parse(_ json: String) throws -> PageDrawing {
        try parse(data: Data(json.utf8))
    }

    public static func parse(data: Data) throws -> PageDrawing {
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw ParseError.notAnObject
        }
        let rawPrims = root["p"] as? [Any] ?? []
        let primLimit = min(rawPrims.count, maxPrims)
        var prims: [Primitive] = []
        prims.reserveCapacity(primLimit)
        for (n, raw) in rawPrims.prefix(primLimit).enumerated() {
            guard let a = raw as? [Any], let tag = a.first as? String else {
                throw ParseError.badPrimitive(n)
            }
            func num(_ i: Int) -> Double { a.count > i ? finiteDouble(a[i]) : 0 }
            func uint(_ i: Int) -> UInt32 { a.count > i ? uint32Value(a[i]) : 0 }
            switch tag {
            case "P":
                let ops = a.count > 5 ? parseOps(a[5]) : []
                prims.append(
                    .path(fill: uint(1), stroke: uint(2), width: num(3), evenOdd: num(4) != 0, ops: ops))
            case "X":
                guard a.count >= 11 else { continue }
                let cap = clampedInt(num(8), min: capButt, max: capSquare)
                let join = clampedInt(num(9), min: joinMiter, max: joinBevel)
                let rawMiter = num(10)
                let miterLimit = rawMiter > 0 ? rawMiter : 4
                let gradient = a.count > 11 ? parseGradient(a[11]) : nil
                prims.append(
                    .pathEx(
                        fill: uint(1), stroke: uint(2), width: num(3), evenOdd: num(4) != 0,
                        ops: parseOps(a[5]), dash: parseDash(a[6]), dashOffset: num(7),
                        cap: cap, join: join, miterLimit: miterLimit, gradient: gradient))
            case "T":
                let text = (a.count > 8 ? a[8] as? String : nil) ?? ""
                prims.append(
                    .text(
                        x: num(1), y: num(2), size: num(3), angle: num(4), advance: num(5),
                        style: uint(6), color: uint(7), text: text))
            case "I":
                let matrix = (1...6).map { num($0) }
                let label = (a.count > 7 ? a[7] as? String : nil) ?? ""
                // The id is a decimal string so that a reader of floats never rounds it.
                let id = Int((a.count > 8 ? a[8] as? String : nil) ?? "") ?? -1
                prims.append(.image(matrix: matrix, label: label, id: id))
            case "S": prims.append(.save)
            case "R": prims.append(.restore)
            case "C": prims.append(.clip(x: num(1), y: num(2), width: num(3), height: num(4)))
            case "K":
                guard a.count >= 3, a[2] is [Any] else { continue }
                prims.append(.clipPath(evenOdd: num(1) != 0, ops: parseOps(a[2])))
            default: throw ParseError.badPrimitive(n)
            }
        }
        return PageDrawing(
            width: finiteDouble(root["w"]),
            height: finiteDouble(root["h"]),
            index: (root["index"] as? NSNumber)?.intValue ?? 0,
            pages: (root["pages"] as? NSNumber)?.intValue ?? 1,
            isTruncated: (root["truncated"] as? NSNumber)?.boolValue ?? false,
            isApproximate: (root["approx"] as? NSNumber)?.boolValue ?? false,
            primitives: prims)
    }

    private static func numericValue(_ value: Any?) -> NSNumber? {
        guard let number = value as? NSNumber else { return nil }
        return CFGetTypeID(number as CFTypeRef) == CFBooleanGetTypeID() ? nil : number
    }

    private static func finiteDouble(_ value: Any?) -> Double {
        guard let number = numericValue(value) else { return 0 }
        let v = number.doubleValue
        return v.isFinite ? v : 0
    }

    private static func uint32Value(_ value: Any?) -> UInt32 {
        guard let number = numericValue(value) else { return 0 }
        return UInt32(truncatingIfNeeded: number.uint64Value)
    }

    private static func clampedInt(_ value: Double, min lower: Int, max upper: Int) -> Int {
        guard value.isFinite else { return lower }
        if value <= Double(lower) { return lower }
        if value >= Double(upper) { return upper }
        return Int(value)
    }

    private static func parseOps(_ raw: Any?) -> [Double] {
        guard let list = raw as? [Any] else { return [] }
        return list.map { finiteDouble($0) }
    }

    private static func parseDash(_ raw: Any?) -> [Double] {
        guard let list = raw as? [Any] else { return [] }
        let limit = min(list.count, maxDashLen)
        var out: [Double] = []
        out.reserveCapacity(limit)
        for i in 0..<limit {
            let v = finiteDouble(list[i])
            if v >= 0 {
                out.append(v)
            }
        }
        return out
    }

    private static func parseGradient(_ raw: Any?) -> Gradient? {
        guard let m = raw as? [String: Any], let type = m["t"] as? String else { return nil }
        let isRadial: Bool
        switch type {
        case "l": isRadial = false
        case "r": isRadial = true
        default: return nil
        }
        guard let cList = m["c"] as? [Any] else { return nil }
        let minCoords = isRadial ? 6 : 4
        guard cList.count >= minCoords else { return nil }
        var coords = [Double](repeating: 0, count: 6)
        for i in 0..<min(cList.count, 6) {
            guard let number = numericValue(cList[i]) else {
                if i < minCoords { return nil }
                break
            }
            let v = number.doubleValue
            coords[i] = v.isFinite ? v : 0
        }
        guard let sList = m["s"] as? [Any], sList.count >= 2 else { return nil }
        var offsets: [Double] = []
        var colors: [UInt32] = []
        let stopCap = min(sList.count, maxGradientStops)
        offsets.reserveCapacity(stopCap)
        colors.reserveCapacity(stopCap)
        var prev = 0.0
        for entry in sList {
            if offsets.count >= maxGradientStops { break }
            guard let pair = entry as? [Any], pair.count >= 2,
                let offNum = numericValue(pair[0]),
                let colNum = numericValue(pair[1])
            else { continue }
            var off = offNum.doubleValue.isFinite ? offNum.doubleValue : 0
            if off < 0 {
                off = 0
            } else if off > 1 {
                off = 1
            }
            if off < prev {
                off = prev
            }
            prev = off
            offsets.append(off)
            colors.append(UInt32(truncatingIfNeeded: colNum.uint64Value))
        }
        guard offsets.count >= 2 else { return nil }
        return Gradient(isRadial: isRadial, coords: coords, offsets: offsets, colors: colors)
    }
}
