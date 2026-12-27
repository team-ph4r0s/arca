// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import CoreGraphics
import Foundation
import SwiftUI

/// Fullscreen sandboxed image viewer with cached raster decoding and hidden-parts inspection.
public struct ImageViewer: View {
    public let image: DecodedImage
    @EnvironmentObject private var state: AppState
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @State private var cgImage: CGImage?
    @State private var scale: CGFloat = 1.0
    @State private var gestureBaseScale: CGFloat = 1.0
    @State private var offset: CGSize = .zero
    @State private var gestureBaseOffset: CGSize = .zero
    @State private var containerSize: CGSize = .zero
    @State private var didCopyMetadata = false
    @State private var copyResetTask: Task<Void, Never>?

    private static let minScale: CGFloat = 1.0, maxScale: CGFloat = 8.0, doubleTapScale: CGFloat = 2.5
    private static let snapThreshold: CGFloat = 0.05, checkerCell: CGFloat = 8.0, minTapTarget: CGFloat = 44.0
    // Mirror arca_image::flag / Android ImageFacts.
    private static let flagHasAlpha = 1, flagAnimated = 1 << 1, flagDamaged = 1 << 7
    private static let flagDownscaled = 1 << 8, flagOriented = 1 << 9, flagCmyk = 1 << 11
    // Locked Arca OLED palette matching Android ImageViewer.
    private static let bgOled = ArcaTheme.color(0x0E1215), controlFill = ArcaTheme.color(0x171D22)
    private static let textPrimary = ArcaTheme.color(0xF1F5F7), textSecondary = ArcaTheme.color(0x95A3AD)
    private static let accentWarn = ArcaTheme.color(0xFBBF24), dividerColor = ArcaTheme.color(0x242D35)
    private static let checkerLight = ArcaTheme.color(0xFFFFFF), checkerDark = ArcaTheme.color(0xD9D9D9)

    public init(image: DecodedImage) {
        self.image = image
        _cgImage = State(initialValue: AppState.makeCGImage(from: image))
    }

    public var body: some View {
        VStack(spacing: 0) {
            topBar; dividerLine; imageViewport; dividerLine; metadataPanel
        }
        .background(Self.bgOled.ignoresSafeArea())
        .onDisappear { copyResetTask?.cancel(); copyResetTask = nil }
    }

    private var topBar: some View {
        HStack(spacing: 10) {
            Button { ArcaHaptics.selection(); dismiss() } label: {
                ArcaGlyph(.close, size: 18, color: Self.textPrimary)
                    .frame(minWidth: Self.minTapTarget, minHeight: Self.minTapTarget)
                    .background(Self.controlFill).clipShape(Circle()).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(text("common.close"))

            VStack(alignment: .leading, spacing: 2) {
                Text(text("image.title")).font(.headline.weight(.semibold))
                    .foregroundColor(Self.textPrimary).lineLimit(1).accessibilityAddTraits(.isHeader)
                Text(headerSubtitle).font(.system(size: 12, weight: .medium, design: .monospaced))
                    .foregroundColor(Self.textSecondary).lineLimit(1)
            }
            Spacer(minLength: 8)
            if isZoomed {
                Button { resetZoom() } label: {
                    HStack(spacing: 6) {
                        ArcaGlyph(.minus, size: 14, color: Self.textPrimary)
                        Text(text("image.zoom_reset")).font(.caption.weight(.semibold))
                            .foregroundColor(Self.textPrimary).lineLimit(1)
                    }
                    .padding(.horizontal, 12).frame(minWidth: Self.minTapTarget, minHeight: Self.minTapTarget)
                    .background(Self.controlFill).clipShape(Capsule())
                    .overlay(Capsule().strokeBorder(Self.dividerColor, lineWidth: 1)).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(text("image.zoom_reset"))
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 6).background(Self.bgOled)
    }

    private var imageViewport: some View {
        GeometryReader { geo in
            let fitted = fittedSize(in: geo.size)
            ZStack {
                Self.bgOled
                if let rendered = cgImage, fitted.width > 0, fitted.height > 0 {
                    ZStack {
                        if hasFlag(Self.flagHasAlpha) { checkerboard.accessibilityHidden(true) }
                        Image(decorative: rendered, scale: 1.0)
                            .resizable().interpolation(.high).aspectRatio(contentMode: .fit)
                    }
                    .frame(width: fitted.width, height: fitted.height)
                    .scaleEffect(scale).offset(offset)
                    .gesture(magnificationGesture(in: geo.size))
                    .simultaneousGesture(panGesture(in: geo.size))
                    .onTapGesture(count: 2) { toggleDoubleTapZoom() }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("\(text("image.title")), \(headerSubtitle)")
                    .accessibilityHint(loc("image.zoom_hint", "Pinch to zoom, double-tap to fit"))
                } else {
                    Text(text("image.failed")).font(.body).foregroundColor(Self.textPrimary)
                        .multilineTextAlignment(.center).padding(24)
                }
            }
            .frame(width: geo.size.width, height: geo.size.height).clipped()
            .onAppear { containerSize = geo.size }
            .onChange(of: geo.size) { newSize in
                containerSize = newSize
                offset = clampedOffset(offset, scale: scale, in: newSize)
                gestureBaseOffset = offset
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var checkerboard: some View {
        Canvas { context, size in
            let c = Self.checkerCell
            for r in 0..<Int(ceil(size.height / c)) {
                for col in 0..<Int(ceil(size.width / c)) {
                    let color = (r + col).isMultiple(of: 2) ? Self.checkerLight : Self.checkerDark
                    context.fill(Path(CGRect(x: CGFloat(col) * c, y: CGFloat(r) * c, width: c, height: c)), with: .color(color))
                }
            }
        }
    }

    private func magnificationGesture(in size: CGSize) -> some Gesture {
        MagnificationGesture()
            .onChanged { value in scale = min(max(gestureBaseScale * value, Self.minScale), Self.maxScale); offset = clampedOffset(offset, scale: scale, in: size) }
            .onEnded { _ in
                if abs(scale - Self.minScale) < Self.snapThreshold { resetZoom(); return }
                gestureBaseScale = scale; offset = clampedOffset(offset, scale: scale, in: size); gestureBaseOffset = offset
            }
    }

    private func panGesture(in size: CGSize) -> some Gesture {
        DragGesture(minimumDistance: 2)
            .onChanged { value in
                guard scale > Self.minScale + 0.01 else { return }
                offset = clampedOffset(CGSize(width: gestureBaseOffset.width + value.translation.width, height: gestureBaseOffset.height + value.translation.height), scale: scale, in: size)
            }
            .onEnded { _ in gestureBaseOffset = offset }
    }

    private func toggleDoubleTapZoom() {
        let zoomIn = scale <= Self.minScale + Self.snapThreshold
        animateZoom {
            scale = zoomIn ? Self.doubleTapScale : Self.minScale
            gestureBaseScale = scale
            offset = zoomIn ? clampedOffset(offset, scale: scale, in: containerSize) : .zero
            gestureBaseOffset = offset
        }
        ArcaHaptics.scaleSnap()
    }

    private func resetZoom() {
        animateZoom { scale = Self.minScale; gestureBaseScale = Self.minScale; offset = .zero; gestureBaseOffset = .zero }
        ArcaHaptics.scaleSnap()
    }

    private func animateZoom(_ updates: () -> Void) {
        if reduceMotion { updates() } else { withAnimation(.arcaSpring) { updates() } }
    }

    private func fittedSize(in container: CGSize) -> CGSize {
        let iw = CGFloat(image.facts.width), ih = CGFloat(image.facts.height)
        guard container.width > 0, container.height > 0, iw > 0, ih > 0 else { return .zero }
        let fit = min(container.width / iw, container.height / ih)
        return CGSize(width: iw * fit, height: ih * fit)
    }

    private func clampedOffset(_ proposed: CGSize, scale s: CGFloat, in container: CGSize) -> CGSize {
        let fitted = fittedSize(in: container)
        let maxX = max(0, (fitted.width * s - container.width) / 2.0)
        let maxY = max(0, (fitted.height * s - container.height) / 2.0)
        return CGSize(width: min(max(proposed.width, -maxX), maxX), height: min(max(proposed.height, -maxY), maxY))
    }

    private var metadataPanel: some View {
        let hidden = hiddenLines
        return VStack(spacing: 0) {
            HStack(spacing: 8) {
                Text(headerSubtitle).font(.system(size: 12, weight: .semibold, design: .monospaced))
                    .foregroundColor(Self.textPrimary).lineLimit(1)
                Spacer(minLength: 8); copyMetadataButton
            }
            .padding(.horizontal, 16).padding(.vertical, 4)
            dividerLine
            ScrollView(.vertical, showsIndicators: true) {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(Array(processingLines.enumerated()), id: \.offset) { _, line in
                        Text(line).font(.footnote).foregroundColor(Self.textPrimary).fixedSize(horizontal: false, vertical: true)
                    }
                    if !hidden.isEmpty {
                        dividerLine.padding(.vertical, 4)
                        Text(text("image.hidden_parts")).font(.caption.weight(.semibold)).foregroundColor(Self.accentWarn).accessibilityAddTraits(.isHeader)
                        ForEach(Array(hidden.enumerated()), id: \.offset) { _, line in
                            Text("• \(line)").font(.footnote).foregroundColor(Self.textSecondary).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16).padding(.vertical, 10)
            }
            .frame(maxHeight: min(max(containerSize.height * 0.45, 160), 260))
        }
        .background(Self.bgOled)
    }

    private var copyMetadataButton: some View {
        let labelKey = didCopyMetadata ? "common.copied" : "common.copy"
        return Button {
            SafeClipboard.copy(metadataClipboardText); didCopyMetadata = true; ArcaHaptics.selection()
            copyResetTask?.cancel()
            copyResetTask = Task {
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                if !Task.isCancelled { didCopyMetadata = false }
            }
        } label: {
            HStack(spacing: 5) {
                ArcaGlyph(didCopyMetadata ? .check : .copy, size: 14, color: Self.textPrimary)
                Text(text(labelKey)).font(.caption.weight(.semibold)).foregroundColor(Self.textPrimary)
            }
            .padding(.horizontal, 10).frame(minWidth: Self.minTapTarget, minHeight: Self.minTapTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(text(labelKey))
    }

    private var dividerLine: some View {
        Rectangle().fill(Self.dividerColor).frame(height: 1).accessibilityHidden(true)
    }

    private var isZoomed: Bool {
        scale > Self.minScale + Self.snapThreshold || abs(offset.width) > 0.5 || abs(offset.height) > 0.5
    }

    private var headerSubtitle: String {
        let w = image.facts.srcWidth > 0 ? image.facts.srcWidth : image.facts.width
        let h = image.facts.srcHeight > 0 ? image.facts.srcHeight : image.facts.height
        return "\(formattedFormat) · \(w) × \(h)"
    }

    private var formattedFormat: String {
        switch image.facts.format.lowercased() {
        case "png": return "PNG"
        case "jpeg", "jpg": return "JPEG"
        case "gif": return "GIF"
        case "bmp": return "BMP"
        case "webp": return "WebP"
        case "tiff", "tif": return "TIFF"
        default: let c = Self.safeText(image.facts.format, maxLength: 16); return c.isEmpty ? "—" : c.uppercased()
        }
    }

    private var processingLines: [String] {
        let f = image.facts
        let ow = f.srcWidth > 0 ? f.srcWidth : f.width, oh = f.srcHeight > 0 ? f.srcHeight : f.height
        var out = ["\(loc("image.info.original", "Original")): \(ow) × \(oh)"]
        if hasFlag(Self.flagDownscaled) || (f.srcWidth > 0 && f.srcHeight > 0 && (f.width != f.srcWidth || f.height != f.srcHeight)) {
            out.append("\(loc("image.info.reduced", "Shown reduced to")) \(f.width) × \(f.height)")
        }
        if hasFlag(Self.flagOriented) || (f.exif?.orientation ?? 1) != 1 { out.append(loc("image.info.upright", "Turned upright by the orientation in the file")) }
        if hasFlag(Self.flagAnimated) && f.frames > 1 { out.append("\(loc("image.info.frames", "Animation frames (first shown)")): \(f.frames)") }
        if hasFlag(Self.flagCmyk) { out.append(loc("image.info.cmyk", "CMYK colours are converted approximately")) }
        if hasFlag(Self.flagDamaged) { out.append(loc("image.info.damaged", "The picture is damaged: what could be read is shown")) }
        return out
    }

    private var hiddenLines: [String] {
        let f = image.facts
        var out: [String] = []
        if let e = f.exif {
            if e.hasGps { let p = Self.safeText(e.position ?? "", maxLength: 40); out.append("\(loc("image.info.gps", "Location")): \(p.isEmpty ? "?" : p)") }
            let cam = ["\(e.make) \(e.model)".trimmingCharacters(in: .whitespaces), e.owner, e.artist].map { Self.safeText($0, maxLength: 60) }.filter { !$0.isEmpty }
            if !cam.isEmpty { out.append("\(loc("image.info.camera", "Camera or owner")): \(cam.joined(separator: " · "))") }
            if !e.software.isEmpty { out.append("\(loc("image.info.software", "Software")): \(Self.safeText(e.software, maxLength: 60))") }
            if !e.datetime.isEmpty { out.append("\(loc("image.info.datetime", "Date")): \(Self.safeText(e.datetime, maxLength: 40))") }
            if !e.copyright.isEmpty { out.append("\(loc("image.info.copyright", "Copyright")): \(Self.safeText(e.copyright, maxLength: 80))") }
            if e.hasSerial { out.append(loc("image.info.serial", "A serial number is recorded")) }
            if e.hasThumbnail { out.append(loc("image.info.thumbnail", "An embedded small copy of the picture")) }
            if e.hasMakerNote { out.append(loc("image.info.maker_note", "Camera maker notes are recorded")) }
            if e.hasFreeText { out.append(loc("image.info.free_text", "Free text (description, comment, title or keywords) is recorded")) }
        }
        if f.metadataBytes > 0 { out.append("\(loc("image.info.metadata", "Metadata (comments, XMP, profiles)")): \(Self.formatBytes(f.metadataBytes))") }
        if f.trailingBytes > 0 { out.append("\(loc("image.info.trailing", "Data after the end of the picture")): \(Self.formatBytes(f.trailingBytes))") }
        if f.unaccountedBytes > 0 { out.append("\(loc("image.info.unaccounted", "Unaccounted data (private blocks, gaps or padding)")): \(Self.formatBytes(f.unaccountedBytes))") }
        return out
    }

    private var metadataClipboardText: String {
        var lines = ["\(text("image.title")): \(headerSubtitle)"] + processingLines
        let hidden = hiddenLines
        if !hidden.isEmpty { lines += ["", text("image.hidden_parts")] + hidden.map { "- \($0)" } }
        return lines.joined(separator: "\n")
    }

    private func hasFlag(_ bit: Int) -> Bool { (image.facts.flags & bit) != 0 }
    private func text(_ key: String) -> String { ArcaStrings.text(key, language: state.appLanguage) }
    private func loc(_ key: String, _ fallback: String) -> String {
        let v = ArcaStrings.text(key, language: state.appLanguage); return v == key ? fallback : v
    }
    private static func formatBytes(_ bytes: Int64) -> String { ByteCountFormatter.string(fromByteCount: bytes, countStyle: .binary) }
    private static func safeText(_ raw: String, maxLength: Int) -> String {
        var result = ""
        for scalar in raw.unicodeScalars where result.count < maxLength {
            let v = scalar.value
            if v < 0x20 || (v >= 0x7F && v <= 0x9F) || v == 0xFEFF || (v >= 0x200B && v <= 0x200F)
                || (v >= 0x202A && v <= 0x202E) || (v >= 0x2066 && v <= 0x2069) { continue }
            result.unicodeScalars.append(scalar)
        }
        return result.trimmingCharacters(in: .whitespaces)
    }
}
