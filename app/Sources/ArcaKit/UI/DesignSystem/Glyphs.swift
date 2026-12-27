// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// Single understated geometric shield emblem aligned with Android's 24dp verdict icons.
public struct ArcaShieldShape: Shape, Sendable {
    public init() {}

    public func path(in rect: CGRect) -> Path {
        let sx = rect.width / 14.0
        let sy = rect.height / 18.0
        func pt(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
            CGPoint(x: rect.minX + (x - 5.0) * sx, y: rect.minY + (y - 3.0) * sy)
        }
        var path = Path()
        path.move(to: pt(12, 3))
        path.addLine(to: pt(19, 5.8))
        path.addLine(to: pt(19, 11.5))
        path.addCurve(to: pt(12, 21), control1: pt(19, 16), control2: pt(16, 19.2))
        path.addCurve(to: pt(5, 11.5), control1: pt(8, 19.2), control2: pt(5, 16))
        path.addLine(to: pt(5, 5.8))
        path.closeSubpath()
        return path
    }
}

/// Monochrome vector glyph kinds drawn on a 24x24 geometric grid.
public enum ArcaGlyphKind: Sendable, Hashable {
    case shield, shieldCheck, shieldAlert, shieldCross
    case document, macro, externalLink, metadata, table, image, sanitize, passport
    case lock, unlock, check, warning, error
    case close, back, arrowLeft, chevronRight, chevronDown, chevronUp
    case share, settings, search, copy, info, list, bookmark
    case minus, plus, eye, eyeOff, fullscreen, fullscreenExit
}

/// Crisp monochrome vector glyph view matching Android's 24dp stroke icons.
public struct ArcaGlyph: View {
    public let kind: ArcaGlyphKind
    public var size: CGFloat = 20
    public var color: Color = .primary

    public init(_ kind: ArcaGlyphKind, size: CGFloat = 20, color: Color = .primary) {
        self.kind = kind
        self.size = size
        self.color = color
    }

    public var body: some View {
        Canvas { context, canvasSize in
            let sx = canvasSize.width / 24.0
            let sy = canvasSize.height / 24.0
            let stroke = StrokeStyle(
                lineWidth: max(1.5, size * (2.0 / 24.0)),
                lineCap: .round,
                lineJoin: .round
            )
            var path = Path()
            var dots: [(CGFloat, CGFloat, CGFloat)] = []

            func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x * sx, y: y * sy) }
            func rc(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat) -> CGRect {
                CGRect(x: x * sx, y: y * sy, width: w * sx, height: h * sy)
            }
            func corner(_ r: CGFloat) -> CGSize { CGSize(width: r * sx, height: r * sy) }
            func line(_ x1: CGFloat, _ y1: CGFloat, _ x2: CGFloat, _ y2: CGFloat) {
                path.move(to: p(x1, y1))
                path.addLine(to: p(x2, y2))
            }
            func polyline(_ pts: [(CGFloat, CGFloat)]) {
                guard let first = pts.first else { return }
                path.move(to: p(first.0, first.1))
                for point in pts.dropFirst() { path.addLine(to: p(point.0, point.1)) }
            }
            func foldedPage() {
                path.move(to: p(7, 3.5))
                path.addLine(to: p(13.5, 3.5))
                path.addLine(to: p(18.5, 8.5))
                path.addLine(to: p(18.5, 19))
                path.addQuadCurve(to: p(17, 20.5), control: p(18.5, 20.5))
                path.addLine(to: p(7, 20.5))
                path.addQuadCurve(to: p(5.5, 19), control: p(5.5, 20.5))
                path.addLine(to: p(5.5, 5))
                path.addQuadCurve(to: p(7, 3.5), control: p(5.5, 3.5))
                path.closeSubpath()
                polyline([(13.5, 3.5), (13.5, 8.5), (18.5, 8.5)])
            }
            func eyeOutline() {
                path.move(to: p(2.5, 12))
                path.addCurve(to: p(12, 5.5), control1: p(5, 7.5), control2: p(8.3, 5.5))
                path.addCurve(to: p(21.5, 12), control1: p(15.7, 5.5), control2: p(19, 7.5))
                path.addCurve(to: p(12, 18.5), control1: p(19, 16.5), control2: p(15.7, 18.5))
                path.addCurve(to: p(2.5, 12), control1: p(8.3, 18.5), control2: p(5, 16.5))
                path.closeSubpath()
                path.addEllipse(in: rc(9.2, 9.2, 5.6, 5.6))
            }

            switch kind {
            case .shield:
                path.addPath(ArcaShieldShape().path(in: rc(5, 3, 14, 18)))
            case .shieldCheck:
                path.addPath(ArcaShieldShape().path(in: rc(5, 3, 14, 18)))
                polyline([(8.8, 12), (11, 14.2), (15.4, 9.6)])
            case .shieldAlert:
                path.addPath(ArcaShieldShape().path(in: rc(5, 3, 14, 18)))
                line(12, 8, 12, 12.5)
                dots.append((12, 15.8, 1.15))
            case .shieldCross:
                path.addPath(ArcaShieldShape().path(in: rc(5, 3, 14, 18)))
                line(9.2, 9.2, 14.8, 14.8)
                line(14.8, 9.2, 9.2, 14.8)
            case .document:
                foldedPage()
                line(9, 12.5, 15, 12.5)
                line(9, 16, 13.5, 16)
            case .sanitize:
                foldedPage()
                polyline([(9, 14.5), (11.2, 16.7), (15.2, 12)])
            case .macro:
                polyline([(9, 8), (4.5, 12), (9, 16)])
                polyline([(15, 8), (19.5, 12), (15, 16)])
                line(13.5, 6.5, 10.5, 17.5)
            case .externalLink:
                polyline([(13.5, 5), (19, 5), (19, 10.5)])
                line(19, 5, 11, 13)
                path.move(to: p(16.5, 13))
                path.addLine(to: p(16.5, 17.5))
                path.addQuadCurve(to: p(15, 19), control: p(16.5, 19))
                path.addLine(to: p(6.5, 19))
                path.addQuadCurve(to: p(5, 17.5), control: p(5, 19))
                path.addLine(to: p(5, 9))
                path.addQuadCurve(to: p(6.5, 7.5), control: p(5, 7.5))
                path.addLine(to: p(11, 7.5))
            case .metadata:
                line(5, 7, 19, 7)
                line(5, 12, 19, 12)
                line(5, 17, 13, 17)
            case .table:
                path.addRoundedRect(in: rc(4, 5, 16, 14), cornerSize: corner(1.5))
                line(4, 10, 20, 10)
                line(12, 5, 12, 19)
            case .image:
                path.addRoundedRect(in: rc(4, 5, 16, 14), cornerSize: corner(1.5))
                polyline([(6.5, 16), (10.5, 11.5), (13.5, 14.5), (16, 12), (18, 16)])
                dots.append((9, 9, 1.1))
            case .passport:
                path.addRoundedRect(in: rc(4.5, 3.5, 15, 17), cornerSize: corner(2))
                path.addEllipse(in: rc(9, 7.5, 6, 6))
                line(8.5, 16.5, 15.5, 16.5)
            case .lock:
                path.addRoundedRect(in: rc(5.5, 11, 13, 9), cornerSize: corner(1.5))
                path.move(to: p(8.5, 11))
                path.addLine(to: p(8.5, 8))
                path.addCurve(to: p(15.5, 8), control1: p(8.5, 3.5), control2: p(15.5, 3.5))
                path.addLine(to: p(15.5, 11))
            case .unlock:
                path.addRoundedRect(in: rc(5.5, 11, 13, 9), cornerSize: corner(1.5))
                path.move(to: p(8.5, 11))
                path.addLine(to: p(8.5, 8))
                path.addCurve(to: p(15.5, 7.5), control1: p(8.5, 3.5), control2: p(15.5, 3.5))
            case .close:
                line(6, 6, 18, 18)
                line(18, 6, 6, 18)
            case .back:
                polyline([(15, 5), (8, 12), (15, 19)])
            case .chevronRight:
                polyline([(9, 6), (15, 12), (9, 18)])
            case .chevronDown:
                polyline([(6, 9), (12, 15), (18, 9)])
            case .chevronUp:
                polyline([(6, 15), (12, 9), (18, 15)])
            case .arrowLeft:
                polyline([(11, 6), (5, 12), (11, 18)])
                line(5, 12, 19, 12)
            case .share:
                line(12, 15, 12, 4)
                polyline([(8, 8), (12, 4), (16, 8)])
                path.move(to: p(6, 12))
                path.addLine(to: p(6, 18))
                path.addQuadCurve(to: p(8, 20), control: p(6, 20))
                path.addLine(to: p(16, 20))
                path.addQuadCurve(to: p(18, 18), control: p(18, 20))
                path.addLine(to: p(18, 12))
            case .check:
                polyline([(5, 12.5), (9.8, 17.3), (19, 7.5)])
            case .settings:
                line(4, 7, 20, 7)
                line(4, 12, 20, 12)
                line(4, 17, 20, 17)
                dots.append(contentsOf: [(9, 7, 2.2), (15, 12, 2.2), (8, 17, 2.2)])
            case .search:
                path.addEllipse(in: rc(4, 4, 13, 13))
                line(15.2, 15.2, 20, 20)
            case .copy:
                path.addRoundedRect(in: rc(7.5, 9, 12, 11.5), cornerSize: corner(1.5))
                path.move(to: p(5.5, 15))
                path.addLine(to: p(5, 15))
                path.addQuadCurve(to: p(3.5, 13.5), control: p(3.5, 15))
                path.addLine(to: p(3.5, 5))
                path.addQuadCurve(to: p(5, 3.5), control: p(3.5, 3.5))
                path.addLine(to: p(13.5, 3.5))
                path.addQuadCurve(to: p(15, 5), control: p(15, 3.5))
                path.addLine(to: p(15, 5.5))
            case .info:
                path.addEllipse(in: rc(3.5, 3.5, 17, 17))
                line(12, 11, 12, 16)
                dots.append((12, 7.2, 1.15))
            case .minus:
                line(5, 12, 19, 12)
            case .plus:
                line(12, 5, 12, 19)
                line(5, 12, 19, 12)
            case .eye:
                eyeOutline()
            case .eyeOff:
                eyeOutline()
                line(4, 20, 20, 4)
            case .fullscreen:
                polyline([(4, 9), (4, 4), (9, 4)])
                polyline([(15, 4), (20, 4), (20, 9)])
                polyline([(20, 15), (20, 20), (15, 20)])
                polyline([(9, 20), (4, 20), (4, 15)])
            case .fullscreenExit:
                polyline([(9, 4), (9, 9), (4, 9)])
                polyline([(15, 4), (15, 9), (20, 9)])
                polyline([(20, 15), (15, 15), (15, 20)])
                polyline([(4, 15), (9, 15), (9, 20)])
            case .list:
                line(9, 6, 20, 6)
                line(9, 12, 20, 12)
                line(9, 18, 20, 18)
                dots.append(contentsOf: [(4.6, 6, 1.15), (4.6, 12, 1.15), (4.6, 18, 1.15)])
            case .bookmark:
                path.move(to: p(6.5, 5))
                path.addQuadCurve(to: p(8, 3.5), control: p(6.5, 3.5))
                path.addLine(to: p(16, 3.5))
                path.addQuadCurve(to: p(17.5, 5), control: p(17.5, 3.5))
                path.addLine(to: p(17.5, 20))
                path.addLine(to: p(12, 16))
                path.addLine(to: p(6.5, 20))
                path.closeSubpath()
            case .warning:
                path.move(to: p(12, 4))
                path.addLine(to: p(20.5, 19))
                path.addQuadCurve(to: p(19.6, 20), control: p(21, 20))
                path.addLine(to: p(4.4, 20))
                path.addQuadCurve(to: p(3.5, 19), control: p(3, 20))
                path.closeSubpath()
                line(12, 9.5, 12, 13.5)
                dots.append((12, 16.6, 1.1))
            case .error:
                path.addEllipse(in: rc(3.5, 3.5, 17, 17))
                line(9, 9, 15, 15)
                line(15, 9, 9, 15)
            }

            context.stroke(path, with: .color(color), style: stroke)
            for (cx, cy, r) in dots {
                context.fill(Path(ellipseIn: rc(cx - r, cy - r, r * 2, r * 2)), with: .color(color))
            }
        }
        .frame(width: size, height: size)
    }
}
