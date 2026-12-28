// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import CoreGraphics
import Foundation
import SwiftUI

/// Renders a sandbox-produced ``PageDrawing`` onto a SwiftUI ``GraphicsContext``.
/// Untrusted values (non-finite numbers, singular matrices, odd/zero-sum dashes, degenerate
/// gradients, unbalanced save/restore) are sanitized before reaching CoreGraphics or SwiftUI.
enum PageCanvasRenderer: Sendable {
    private static let unitRect = CGRect(x: 0, y: 0, width: 1, height: 1)
    private static let measureBox = CGSize(width: 100_000, height: 100_000)
    private static let maxSaveDepth = 512
    private static let minDeterminant = 1e-12
    private static let minGradientLengthSq = 1e-6
    private static let maxOpenableImageId = Int(Int32.max)

    // MARK: - Pure testable helpers

    /// Filters non-finite/negative values, returns `[]` if `< 2` entries or sum `<= 0` / non-finite,
    /// and doubles odd-length arrays so CoreGraphics / SwiftUI `StrokeStyle` never traps.
    static func normalizedDash(_ raw: [Double]) -> [CGFloat] {
        guard !raw.isEmpty else { return [] }
        var cleaned: [CGFloat] = []
        cleaned.reserveCapacity(raw.count)
        var sum = 0.0
        for value in raw where value.isFinite && value >= 0 {
            cleaned.append(value == 0 ? 0 : CGFloat(value))
            sum += value
        }
        guard cleaned.count >= 2, sum.isFinite, sum > 0 else { return [] }
        if cleaned.count % 2 == 1 { cleaned.append(contentsOf: cleaned) }
        return cleaned
    }

    /// Applies Dark Paper tone inversion to `0xAARRGGBB`, preserving alpha.
    static func toneColor(_ argb: UInt32, invert: Bool) -> UInt32 {
        invert ? DocumentColors.invertTone(argb) : argb
    }

    /// Converts a packed `0xAARRGGBB` color into a SwiftUI sRGB `Color`.
    static func color(_ argb: UInt32, invert: Bool = false) -> Color {
        let c = toneColor(argb, invert: invert)
        return Color(
            .sRGB,
            red: Double((c >> 16) & 0xFF) / 255.0,
            green: Double((c >> 8) & 0xFF) / 255.0,
            blue: Double(c & 0xFF) / 255.0,
            opacity: Double((c >> 24) & 0xFF) / 255.0
        )
    }

    /// Returns the last openable image id (`0 <= id < Int32.max`) covering `pagePoint`
    /// via explicit 2D affine inversion of `[a, b, c, d, e, f]`, safe against singular matrices.
    static func hitTestImage(in drawing: PageDrawing, at pagePoint: CGPoint) -> Int? {
        let px = Double(pagePoint.x), py = Double(pagePoint.y)
        guard px.isFinite, py.isFinite else { return nil }
        for primitive in drawing.primitives.reversed() {
            guard case .image(let m, _, let id) = primitive,
                id >= 0, id < maxOpenableImageId, m.count >= 6,
                m.prefix(6).allSatisfy(\.isFinite)
            else { continue }
            let det = m[0] * m[3] - m[1] * m[2]
            guard det.isFinite, abs(det) > minDeterminant else { continue }
            let dx = px - m[4], dy = py - m[5]
            let u = (m[3] * dx - m[2] * dy) / det
            let v = (-m[1] * dx + m[0] * dy) / det
            if u.isFinite, v.isFinite, u >= 0, u <= 1, v >= 0, v <= 1 { return id }
        }
        return nil
    }

    /// Returns clamped (`0...1`), non-decreasing stops with `toneColor` applied, or `[]` if `< 2`.
    static func safeGradientStops(_ gradient: PageDrawing.Gradient, invert: Bool) -> [Gradient.Stop] {
        safeGradientPairs(gradient, invert: invert).map {
            Gradient.Stop(color: color($0.argb), location: $0.offset)
        }
    }

    // MARK: - Painting entry point

    /// Paints the sheet background and all primitives of `drawing` into `context`.
    static func paint(
        _ drawing: PageDrawing,
        pictures: [Int: CGImage],
        invertSheet: Bool,
        in context: inout GraphicsContext,
        size: CGSize
    ) {
        guard size.width.isFinite, size.height.isFinite, size.width > 0, size.height > 0 else { return }
        context.fill(
            Path(CGRect(origin: .zero, size: size)),
            with: .color(color(0xFFFF_FFFF, invert: invertSheet))
        )
        let pageWidth = drawing.width.isFinite && drawing.width > 0 ? CGFloat(drawing.width) : 1
        let scale = size.width / pageWidth
        guard scale.isFinite, scale > 0 else { return }

        var c = context
        c.scaleBy(x: scale, y: scale)
        var saved: [GraphicsContext] = []
        var droppedSaves = 0
        for primitive in drawing.primitives {
            switch primitive {
            case .save:
                if saved.count < maxSaveDepth { saved.append(c) } else { droppedSaves += 1 }
            case .restore:
                if droppedSaves > 0 { droppedSaves -= 1 } else if let prev = saved.popLast() { c = prev }
            case .clip(let x, let y, let w, let h):
                guard x.isFinite, y.isFinite, w.isFinite, h.isFinite else { continue }
                c.clip(to: Path(CGRect(x: x, y: y, width: w, height: h).standardized))
            case .clipPath(let evenOdd, let ops):
                c.clip(to: buildPath(from: ops), style: FillStyle(eoFill: evenOdd))
            case .path(let fill, let stroke, let width, let evenOdd, let ops):
                let p = buildPath(from: ops)
                if (fill >> 24) != 0 {
                    c.fill(p, with: .color(color(fill, invert: invertSheet)), style: FillStyle(eoFill: evenOdd))
                }
                if (stroke >> 24) != 0 {
                    let lw = effectiveLineWidth(width, scale: scale)
                    c.stroke(p, with: .color(color(stroke, invert: invertSheet)), lineWidth: lw)
                }
            case .pathEx(
                let fill, let stroke, let width, let evenOdd, let ops,
                let dash, let dashOffset, let cap, let join, let miterLimit, let gradient
            ):
                let p = buildPath(from: ops)
                var filled = false
                if let gradient {
                    filled = drawGradientFill(gradient, in: p, evenOdd: evenOdd, invert: invertSheet, context: &c)
                }
                if !filled, (fill >> 24) != 0 {
                    c.fill(p, with: .color(color(fill, invert: invertSheet)), style: FillStyle(eoFill: evenOdd))
                }
                if (stroke >> 24) != 0 {
                    let style = strokeStyle(
                        width: width, scale: scale, dash: dash, dashOffset: dashOffset,
                        cap: cap, join: join, miterLimit: miterLimit
                    )
                    c.stroke(p, with: .color(color(stroke, invert: invertSheet)), style: style)
                }
            case .text(let x, let y, let fontSize, let angle, let advance, let style, let rgba, let string):
                drawText(x: x, y: y, fontSize: fontSize, angle: angle, advance: advance, style: style, rgba: rgba, string: string, invert: invertSheet, in: c)
            case .image(let m, let label, let id):
                guard m.count == 6, m.allSatisfy(\.isFinite) else { continue }
                if let picture = pictures[id] {
                    var ic = c
                    ic.concatenate(transform(PageDrawing.topDownMatrix(m)))
                    ic.draw(Image(decorative: picture, scale: 1), in: unitRect)
                } else {
                    drawImagePlaceholder(matrix: m, label: label, scale: scale, invert: invertSheet, in: c)
                }
            }
        }
    }

    // MARK: - Primitive & geometry helpers

    private static func drawGradientFill(
        _ gradient: PageDrawing.Gradient, in path: Path,
        evenOdd: Bool, invert: Bool, context: inout GraphicsContext
    ) -> Bool {
        let pairs = safeGradientPairs(gradient, invert: invert)
        guard pairs.count >= 2 else { return false }
        guard !path.isEmpty else { return true }
        let co = gradient.coords
        let fillStyle = FillStyle(eoFill: evenOdd)
        let fallback = color(pairs[0].argb)

        if gradient.isRadial {
            guard co.count >= 6, co.prefix(6).allSatisfy(\.isFinite), co[5] > 0 else {
                context.fill(path, with: .color(fallback), style: fillStyle)
                return true
            }
            let startCenter = CGPoint(x: co[0], y: co[1]), endCenter = CGPoint(x: co[2], y: co[3])
            let startRadius = max(0, co[4]), endRadius = co[5]
            guard !(startCenter == endCenter && startRadius == endRadius),
                let space = CGColorSpace(name: CGColorSpace.sRGB),
                let cgGrad = CGGradient(
                    colorsSpace: space,
                    colors: pairs.map { cgColor($0.argb) } as CFArray,
                    locations: pairs.map(\.offset)
                )
            else {
                context.fill(path, with: .color(fallback), style: fillStyle)
                return true
            }
            context.withCGContext { cg in
                cg.saveGState()
                defer { cg.restoreGState() }
                cg.addPath(path.cgPath)
                cg.clip(using: evenOdd ? .evenOdd : .winding)
                cg.drawRadialGradient(
                    cgGrad, startCenter: startCenter, startRadius: CGFloat(startRadius),
                    endCenter: endCenter, endRadius: CGFloat(endRadius),
                    options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
                )
            }
            return true
        }

        guard co.count >= 4, co.prefix(4).allSatisfy(\.isFinite) else {
            context.fill(path, with: .color(fallback), style: fillStyle)
            return true
        }
        let dx = co[2] - co[0], dy = co[3] - co[1]
        guard (dx * dx + dy * dy).isFinite, dx * dx + dy * dy > minGradientLengthSq else {
            context.fill(path, with: .color(fallback), style: fillStyle)
            return true
        }
        let stops = pairs.map { Gradient.Stop(color: color($0.argb), location: $0.offset) }
        context.fill(
            path,
            with: .linearGradient(Gradient(stops: stops), startPoint: CGPoint(x: co[0], y: co[1]), endPoint: CGPoint(x: co[2], y: co[3])),
            style: fillStyle
        )
        return true
    }

    private static func drawText(
        x: Double, y: Double, fontSize: Double, angle: Double, advance: Double,
        style: UInt32, rgba: UInt32, string: String, invert: Bool, in context: GraphicsContext
    ) {
        guard !string.isEmpty, fontSize.isFinite, fontSize > 0,
            x.isFinite, y.isFinite, angle.isFinite, (rgba >> 24) != 0
        else { return }
        var t = context
        t.translateBy(x: CGFloat(x), y: CGFloat(y))
        t.rotate(by: .radians(angle))
        var font = Font.system(
            size: CGFloat(fontSize),
            weight: (style & PageDrawing.bold) != 0 ? .bold : .regular,
            design: (style & PageDrawing.mono) != 0 ? .monospaced
                : (style & PageDrawing.serif) != 0 ? .serif : .default
        )
        if (style & PageDrawing.italic) != 0 { font = font.italic() }
        let resolved = t.resolve(Text(string).font(font).foregroundColor(color(rgba, invert: invert)))
        let natural = resolved.measure(in: measureBox).width
        if advance.isFinite, advance > 0, natural > 0 {
            t.scaleBy(x: min(2, max(0.5, CGFloat(advance) / natural)), y: 1)
        }
        let baseline = resolved.firstBaseline(in: measureBox)
        t.draw(resolved, at: CGPoint(x: 0, y: -baseline), anchor: .topLeading)
    }

    private static func drawImagePlaceholder(
        matrix m: [Double], label: String, scale: CGFloat, invert: Bool, in context: GraphicsContext
    ) {
        let quad = Path(unitRect).applying(transform(m))
        context.fill(quad, with: .color(Color(white: invert ? 0.16 : 0.90)))
        context.stroke(quad, with: .color(Color(white: invert ? 0.30 : 0.78)), lineWidth: 1 / scale)
        guard !label.isEmpty else { return }
        let width = hypot(m[0], m[1]), height = hypot(m[2], m[3])
        guard width > 12, height > 10 else { return }
        var labelContext = context
        labelContext.clip(to: quad)
        let center = CGPoint(x: m[4] + (m[0] + m[2]) / 2, y: m[5] + (m[1] + m[3]) / 2)
        let fontSize = CGFloat(max(6, min(14, min(width, height) / 6)))
        let ink = Color(white: invert ? 0.72 : 0.34)
        let resolved = labelContext.resolve(Text(label).font(.system(size: fontSize)).foregroundColor(ink))
        labelContext.draw(resolved, at: center, anchor: .center)
    }

    private static func safeGradientPairs(
        _ gradient: PageDrawing.Gradient, invert: Bool
    ) -> [(offset: CGFloat, argb: UInt32)] {
        let limit = min(min(gradient.offsets.count, gradient.colors.count), PageDrawing.maxGradientStops)
        guard limit >= 2 else { return [] }
        var pairs: [(offset: CGFloat, argb: UInt32)] = []
        pairs.reserveCapacity(limit)
        var prev = 0.0
        for i in 0..<limit {
            let raw = gradient.offsets[i]
            guard raw.isFinite else { continue }
            let clamped = max(prev, min(1.0, max(0.0, raw)))
            prev = clamped
            pairs.append((offset: CGFloat(clamped), argb: toneColor(gradient.colors[i], invert: invert)))
        }
        return pairs.count >= 2 ? pairs : []
    }

    private static func strokeStyle(
        width: Double, scale: CGFloat, dash: [Double], dashOffset: Double,
        cap: Int, join: Int, miterLimit: Double
    ) -> StrokeStyle {
        let lineCap: CGLineCap = cap == PageDrawing.capRound ? .round
            : cap == PageDrawing.capSquare ? .square : .butt
        let lineJoin: CGLineJoin = join == PageDrawing.joinRound ? .round
            : join == PageDrawing.joinBevel ? .bevel : .miter
        let miter = miterLimit.isFinite && miterLimit > 0 ? CGFloat(miterLimit) : 4
        let pattern = normalizedDash(dash)
        let phase = !pattern.isEmpty && dashOffset.isFinite ? CGFloat(dashOffset) : 0
        return StrokeStyle(
            lineWidth: effectiveLineWidth(width, scale: scale),
            lineCap: lineCap, lineJoin: lineJoin, miterLimit: miter, dash: pattern, dashPhase: phase
        )
    }

    private static func effectiveLineWidth(_ width: Double, scale: CGFloat) -> CGFloat {
        width.isFinite && width > 0 ? CGFloat(width) : 1 / scale
    }

    private static func buildPath(from ops: [Double]) -> Path {
        var path = Path()
        var i = 0
        while i < ops.count {
            let code = ops[i]
            guard code.isFinite else { break }
            if code == 0, i + 2 < ops.count {
                let x = ops[i + 1], y = ops[i + 2]
                guard x.isFinite, y.isFinite else { break }
                path.move(to: CGPoint(x: x, y: y))
                i += 3
            } else if code == 1, i + 2 < ops.count {
                let x = ops[i + 1], y = ops[i + 2]
                guard x.isFinite, y.isFinite else { break }
                path.addLine(to: CGPoint(x: x, y: y))
                i += 3
            } else if code == 2, i + 6 < ops.count {
                guard ops[i + 1].isFinite, ops[i + 2].isFinite, ops[i + 3].isFinite,
                    ops[i + 4].isFinite, ops[i + 5].isFinite, ops[i + 6].isFinite else { break }
                path.addCurve(to: CGPoint(x: ops[i + 5], y: ops[i + 6]), control1: CGPoint(x: ops[i + 1], y: ops[i + 2]), control2: CGPoint(x: ops[i + 3], y: ops[i + 4]))
                i += 7
            } else if code == 3 {
                path.closeSubpath()
                i += 1
            } else {
                break
            }
        }
        return path
    }

    private static func transform(_ m: [Double]) -> CGAffineTransform {
        CGAffineTransform(a: CGFloat(m[0]), b: CGFloat(m[1]), c: CGFloat(m[2]), d: CGFloat(m[3]), tx: CGFloat(m[4]), ty: CGFloat(m[5]))
    }

    private static func cgColor(_ argb: UInt32) -> CGColor {
        CGColor(srgbRed: CGFloat((argb >> 16) & 0xFF) / 255.0, green: CGFloat((argb >> 8) & 0xFF) / 255.0, blue: CGFloat(argb & 0xFF) / 255.0, alpha: CGFloat((argb >> 24) & 0xFF) / 255.0)
    }
}
