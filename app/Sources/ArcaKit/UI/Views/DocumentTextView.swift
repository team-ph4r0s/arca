// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import CoreGraphics
import SwiftUI

/// Renders flowing document paragraphs, Word-style tables, image placeholders, and rules.
struct DocumentTextView: View {
    let items: [PreviewItem]
    let itemIndices: [Int]
    let scale: CGFloat
    let searchQuery: String
    let currentHitItemIndex: Int?
    let onOpenLink: (URL) -> Void
    let onHasSynthetic: () -> Void

    @EnvironmentObject private var state: AppState

    init(
        items: [PreviewItem], itemIndices: [Int], scale: CGFloat, searchQuery: String,
        currentHitItemIndex: Int?, onOpenLink: @escaping (URL) -> Void, onHasSynthetic: @escaping () -> Void
    ) {
        self.items = items; self.itemIndices = itemIndices; self.scale = scale; self.searchQuery = searchQuery
        self.currentHitItemIndex = currentHitItemIndex; self.onOpenLink = onOpenLink; self.onHasSynthetic = onHasSynthetic
    }

    private var foldedNeedle: String {
        let trimmed = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "" }
        return DocSearch.fold(trimmed.count > 200 ? String(trimmed.prefix(200)) : trimmed)
    }

    private var clampedScale: CGFloat {
        scale.isFinite ? min(max(scale, 0.6), 3.0) : 1.0
    }

    var body: some View {
        let needle = foldedNeedle
        let pageBg = state.theme.palette.bg | 0xFF00_0000

        LazyVStack(alignment: .leading, spacing: 4) {
            ForEach(Array(items.enumerated()), id: \.offset) { offset, item in
                let originalIndex = offset < itemIndices.count ? itemIndices[offset] : offset
                let isCurrentHit = currentHitItemIndex == originalIndex
                renderItem(item, pageBg: pageBg, needle: needle, isCurrentHit: isCurrentHit)
                    .id(originalIndex)
            }
        }
        .environment(\.openURL, OpenURLAction { url in
            onOpenLink(url)
            return .handled
        })
    }

    // MARK: - Item Dispatch

    @ViewBuilder
    private func renderItem(_ item: PreviewItem, pageBg: UInt32, needle: String, isCurrentHit: Bool) -> some View {
        switch item {
        case .paragraph(let para):
            renderParagraph(para, bgARGB: pageBg, forcedInk: nil, isHeader: false, needle: needle, isCurrentHit: isCurrentHit)
        case .tableRow(let row): renderTableRow(row, needle: needle, isCurrentHit: isCurrentHit)
        case .image(let placeholder): InlineImageCard(placeholder: placeholder)
        case .horizontalRule:
            Rectangle().fill(state.theme.outline).frame(maxWidth: .infinity).frame(height: 1)
                .padding(.vertical, 8).accessibilityHidden(true)
        case .gridHeader, .gridRow: EmptyView()
        }
    }

    // MARK: - Paragraphs

    private func renderParagraph(
        _ para: Paragraph, bgARGB: UInt32, forcedInk: UInt32?,
        isHeader: Bool, needle: String, isCurrentHit: Bool
    ) -> some View {
        let spec = styleSpec(for: para.style, isHeader: isHeader)
        let borderARGB = UInt32(bitPattern: Int32(truncatingIfNeeded: para.border))
        let isRule = para.style == "Quote" || para.style == "Note"
        let hasBox = !isRule && borderARGB != 0
        let ruleColor = Self.borderColor(borderARGB, on: bgARGB, fallback: para.style == "Note" ? state.theme.accent : state.theme.outline)
        let levelPad = CGFloat(max(0, min(12, para.level))) * 16
        let leftPad = CGFloat(max(0, min(400, para.indentLeft * 0.5)))
        // Shift positive first-line indent without altering text selection/search offsets.
        let firstPad = para.indentFirst > 0 ? CGFloat(min(60, para.indentFirst * 0.5)) : 0
        let hangPull: CGFloat = (para.indentFirst < 0 && !para.marker.isEmpty) ? 6 : 0
        let spacingFactor = para.lineSpacing > 0 ? CGFloat(min(500, para.lineSpacing)) / 100.0 : 1.0
        let lineSpace = min(28, max(2, spec.size * 0.22 * spacingFactor))
        let marker = para.marker.count > 16 ? String(para.marker.prefix(16)) : para.marker
        let defaultInk = forcedInk ?? spec.inkARGB(theme: state.theme)
        let attrText = buildAttributed(
            para, spec: spec, defaultInk: defaultInk, bgARGB: bgARGB, needle: needle, isCurrentHit: isCurrentHit
        )

        return HStack(alignment: .top, spacing: 6) {
            if !marker.isEmpty {
                Text(marker)
                    .font(.system(size: spec.size, weight: spec.weight, design: spec.isMono ? .monospaced : .default))
                    .foregroundColor(forcedInk.map(Self.color) ?? state.theme.accent)
                    .frame(minWidth: 18, alignment: .trailing)
                    .padding(.leading, -hangPull)
            }
            Text(attrText)
                .foregroundColor(Self.color(defaultInk))
                .multilineTextAlignment(para.align == 1 ? .center : (para.align == 2 ? .trailing : .leading))
                .lineSpacing(lineSpace)
                .frame(maxWidth: .infinity, alignment: para.align == 1 ? .center : (para.align == 2 ? .trailing : .leading))
                .textSelection(.enabled)
        }
        .padding(.leading, levelPad + leftPad + firstPad + (isRule ? 12 : 0))
        .padding(.top, spec.top)
        .padding(.bottom, spec.bottom)
        .padding(.horizontal, para.style == "Code" || hasBox ? 8 : 0)
        .background { if para.style == "Code" { RoundedRectangle(cornerRadius: 6).fill(state.theme.surfaceSecondary) } }
        .overlay(alignment: .leading) {
            if isRule { RoundedRectangle(cornerRadius: 1.5).fill(ruleColor).frame(width: 3).padding(.vertical, 2) }
        }
        .overlay { if hasBox { RoundedRectangle(cornerRadius: 6).strokeBorder(ruleColor, lineWidth: 1) } }
        .onAppear { if para.hasSynthetic { onHasSynthetic() } }
    }

    private func buildAttributed(
        _ para: Paragraph, spec: StyleSpec, defaultInk: UInt32,
        bgARGB: UInt32, needle: String, isCurrentHit: Bool
    ) -> AttributedString {
        let isDark = state.theme.isDark
        let codeBg: UInt32 = isDark ? 0xFF1E_262C : 0xFFEE_F1F3
        var result = AttributedString()

        for run in para.runs where !run.text.isEmpty {
            var seg = AttributedString(run.text)
            let st = run.style
            let isMono = st.contains(.mono)
            let isItalic = spec.isItalic || st.contains(.italic) || st.contains(.hidden) || st.contains(.synthetic)
            var size = spec.size
            if let rawScale = run.fontScale {
                size = CGFloat(min(max(Double(spec.size) * min(max(Double(rawScale), 50), 400) / 100.0, 8), 72))
            }
            if st.contains(.super) { seg.baselineOffset = size * 0.35; size = max(8, size * 0.72) }
            else if st.contains(.sub) { seg.baselineOffset = -size * 0.2; size = max(8, size * 0.72) }

            let font = Font.system(size: size, weight: st.contains(.bold) ? .bold : spec.weight, design: isMono ? .monospaced : .default)
            seg.font = isItalic ? font.italic() : font
            if st.contains(.underline) || st.contains(.inserted) { seg.underlineStyle = .single }
            if st.contains(.strike) || st.contains(.deleted) { seg.strikethroughStyle = .single }

            var resolvedBg = bgARGB
            if let rawBg = run.backgroundColor, let safeBg = DocumentColors.highlight(rawBg, isDark: isDark) {
                seg.backgroundColor = Self.color(safeBg)
                resolvedBg = safeBg | 0xFF00_0000
            } else if isMono {
                seg.backgroundColor = Self.color(codeBg)
                resolvedBg = codeBg
            }
            if let rawFg = run.foregroundColor, let safeFg = DocumentColors.readable(rawFg, onBackground: resolvedBg) {
                seg.foregroundColor = Self.color(safeFg)
            } else if resolvedBg != bgARGB && DocumentColors.contrast(defaultInk, resolvedBg) < 4.5 {
                seg.foregroundColor = Self.color(Self.bestInk(on: resolvedBg))
            }

            if st.contains(.hidden) { seg.foregroundColor = Self.color(isDark ? 0xFF8A_98A3 : 0xFF5D_6A74) }
            if st.contains(.synthetic) { seg.foregroundColor = state.theme.textSecondary }
            if st.contains(.deleted) { seg.foregroundColor = state.theme.dangerColor }
            if st.contains(.inserted) { seg.foregroundColor = state.theme.safeColor }
            if run.href != nil {
                seg.foregroundColor = state.theme.accent
                seg.underlineStyle = .single
                if let url = ExternalLink.url(from: run.href) { seg.link = url }
            }
            result.append(seg)
        }
        return needle.isEmpty ? result : applySearchHighlight(result, needle: needle, isCurrentHit: isCurrentHit, isDark: isDark)
    }

    private func applySearchHighlight(_ input: AttributedString, needle: String, isCurrentHit: Bool, isDark: Bool) -> AttributedString {
        let plain = String(input.characters)
        guard !plain.isEmpty, !needle.isEmpty else { return input }
        let hitBg = Self.color(isCurrentHit ? (isDark ? 0xFF8A_5A10 : 0xFFFF_B347) : (isDark ? 0xFF16_4641 : 0xFFD6_EFEA))
        let hitFg = Self.color(isDark ? 0xFFED_F2F4 : 0xFF11_181C)
        let folded = DocSearch.fold(plain)
        let ranges = folded.count == plain.count
            ? Self.matchRanges(in: folded, needle: needle)
            : Self.matchRangesMapped(plain: plain, needle: needle)

        var output = input
        let limit = output.characters.count
        for (low, high) in ranges where low >= 0 && high <= limit && low < high {
            let start = output.characters.index(output.startIndex, offsetBy: low)
            let end = output.characters.index(output.startIndex, offsetBy: high)
            output[start..<end].backgroundColor = hitBg
            output[start..<end].foregroundColor = hitFg
        }
        return output
    }

    // MARK: - Rich Word Tables

    @ViewBuilder
    private func renderTableRow(_ row: TableRow, needle: String, isCurrentHit: Bool) -> some View {
        if row.cells.isEmpty {
            EmptyView()
        } else {
            let spanSum = row.cells.reduce(0) { $0 + Self.clampedSpan($1.span) }
            let totalCols = max(1, min(64, max(row.columns, spanSum)))
            if totalCols > 3 || row.cells.count > 3 {
                ScrollView(.horizontal, showsIndicators: true) {
                    HStack(alignment: .top, spacing: 0) {
                        ForEach(Array(row.cells.enumerated()), id: \.offset) { idx, cell in
                            tableCell(cell, idx: idx, isLastRow: row.isLast, fixedWidth: CGFloat(Self.clampedSpan(cell.span)) * 124, needle: needle, isCurrentHit: isCurrentHit)
                        }
                    }
                    .fixedSize(horizontal: false, vertical: true)
                }
            } else {
                Grid(horizontalSpacing: 0, verticalSpacing: 0) {
                    SwiftUI.GridRow {
                        ForEach(Array(row.cells.enumerated()), id: \.offset) { idx, cell in
                            tableCell(cell, idx: idx, isLastRow: row.isLast, fixedWidth: nil, needle: needle, isCurrentHit: isCurrentHit)
                                .gridCellColumns(Self.clampedSpan(cell.span))
                        }
                    }
                }
            }
        }
    }

    private func tableCell(
        _ cell: TableCell, idx: Int, isLastRow: Bool, fixedWidth: CGFloat?, needle: String, isCurrentHit: Bool
    ) -> some View {
        let hasFill = (cell.fill >> 24) != 0
        let bgARGB: UInt32 = hasFill
            ? (cell.fill | 0xFF00_0000)
            : ((cell.isHeader ? state.theme.palette.surfaceAlt : state.theme.palette.surface) | 0xFF00_0000)
        let inkARGB: UInt32? = hasFill ? Self.bestInk(on: bgARGB) : nil

        return VStack(alignment: .leading, spacing: 2) {
            if cell.paragraphs.isEmpty {
                Color.clear.frame(height: 20)
            } else {
                ForEach(Array(cell.paragraphs.enumerated()), id: \.offset) { _, para in
                    renderParagraph(para, bgARGB: bgARGB, forcedInk: inkARGB, isHeader: cell.isHeader, needle: needle, isCurrentHit: isCurrentHit)
                }
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .frame(minWidth: fixedWidth, maxWidth: fixedWidth ?? .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Self.color(bgARGB))
        .overlay(alignment: .top) { if cell.verticalMerge != 2 { state.theme.outline.frame(height: 1) } }
        .overlay(alignment: .bottom) { if isLastRow { state.theme.outline.frame(height: 1) } }
        .overlay(alignment: .leading) { if idx == 0 { state.theme.outline.frame(width: 1) } }
        .overlay(alignment: .trailing) { state.theme.outline.frame(width: 1) }
    }

    // MARK: - Helpers

    private struct StyleSpec {
        let size: CGFloat; let weight: Font.Weight; let isItalic: Bool; let isMono: Bool
        let secondary: Bool; let top: CGFloat; let bottom: CGFloat
        func inkARGB(theme: ArcaTheme) -> UInt32 { (secondary ? theme.palette.textSecondary : theme.palette.text) | 0xFF00_0000 }
    }

    private func styleSpec(for style: String, isHeader: Bool) -> StyleSpec {
        let s = clampedScale
        let w: Font.Weight = isHeader ? .bold : .regular
        switch style {
        case "Title": return StyleSpec(size: 26 * s, weight: .bold, isItalic: false, isMono: false, secondary: false, top: 12, bottom: 8)
        case "Subtitle": return StyleSpec(size: 19 * s, weight: w, isItalic: false, isMono: false, secondary: true, top: 2, bottom: 8)
        case "Heading1": return StyleSpec(size: 22 * s, weight: .bold, isItalic: false, isMono: false, secondary: false, top: 14, bottom: 6)
        case "Heading2": return StyleSpec(size: 19 * s, weight: .semibold, isItalic: false, isMono: false, secondary: false, top: 12, bottom: 4)
        case "Heading3": return StyleSpec(size: 17 * s, weight: .semibold, isItalic: false, isMono: false, secondary: false, top: 10, bottom: 4)
        case "Heading4": return StyleSpec(size: 16 * s, weight: .semibold, isItalic: false, isMono: false, secondary: false, top: 8, bottom: 2)
        case "Heading5": return StyleSpec(size: 15 * s, weight: .semibold, isItalic: false, isMono: false, secondary: false, top: 8, bottom: 2)
        case "Heading6": return StyleSpec(size: 14 * s, weight: .semibold, isItalic: false, isMono: false, secondary: true, top: 8, bottom: 2)
        case "Quote": return StyleSpec(size: 15 * s, weight: w, isItalic: true, isMono: false, secondary: true, top: 4, bottom: 4)
        case "Code": return StyleSpec(size: 13 * s, weight: w, isItalic: false, isMono: true, secondary: false, top: 6, bottom: 6)
        case "Note", "Comment", "Footnote", "HeaderFooter":
            return StyleSpec(size: 13 * s, weight: w, isItalic: false, isMono: false, secondary: true, top: 3, bottom: 3)
        default: return StyleSpec(size: (isHeader ? 14 : 15) * s, weight: w, isItalic: false, isMono: false, secondary: false, top: 2, bottom: 2)
        }
    }

    private static func clampedSpan(_ span: Int) -> Int { min(32, max(1, span)) }

    private static func bestInk(on fillARGB: UInt32) -> UInt32 {
        let dark: UInt32 = 0xFF11_181C
        let light: UInt32 = 0xFFED_F2F4
        return DocumentColors.contrast(dark, fillARGB) >= DocumentColors.contrast(light, fillARGB) ? dark : light
    }

    private static func borderColor(_ argb: UInt32, on bg: UInt32, fallback: Color) -> Color {
        guard argb != 0, let safe = DocumentColors.readable(argb, onBackground: bg) else { return fallback }
        return color(safe)
    }

    private static func color(_ argb: UInt32) -> Color {
        Color(.sRGB, red: Double((argb >> 16) & 0xFF) / 255, green: Double((argb >> 8) & 0xFF) / 255, blue: Double(argb & 0xFF) / 255)
    }

    private static func matchRanges(in haystack: String, needle: String) -> [(Int, Int)] {
        var ranges: [(Int, Int)] = []
        var cursor = haystack.startIndex
        while cursor < haystack.endIndex, let r = haystack.range(of: needle, range: cursor..<haystack.endIndex) {
            ranges.append((haystack.distance(from: haystack.startIndex, to: r.lowerBound), haystack.distance(from: haystack.startIndex, to: r.upperBound)))
            cursor = r.upperBound
        }
        return ranges
    }

    private static func matchRangesMapped(plain: String, needle: String) -> [(Int, Int)] {
        var folded = ""
        var map: [Int] = []
        for (idx, ch) in plain.enumerated() {
            let piece = DocSearch.fold(String(ch))
            folded.append(piece)
            for _ in piece { map.append(idx) }
        }
        return matchRanges(in: folded, needle: needle).compactMap { low, high in
            guard low >= 0, high > low, high - 1 < map.count else { return nil }
            return (map[low], map[high - 1] + 1)
        }
    }
}

// MARK: - Inline Image Placeholder & Sandbox Raster

private struct InlineImageCard: View {
    let placeholder: ImagePlaceholder

    @EnvironmentObject private var state: AppState
    @State private var cgImage: CGImage?
    @State private var isLoading = false
    @State private var loadFailed = false
    @State private var isFolded = false

    private var canDecode: Bool { !placeholder.isExternal && placeholder.hasValidImageId }
    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.preferredLanguages.first?.hasPrefix("ru") ?? false
        }
    }

    var body: some View {
        Group {
            if let image = cgImage, !isFolded, canDecode { decodedView(image) } else { placeholderCard }
        }
        .padding(.vertical, 4)
        .task(id: placeholder.imageId) {
            guard canDecode, !isFolded else { return }
            if let cached = state.decodedPictures[placeholder.imageId] { cgImage = cached }
            else if state.autoImages && cgImage == nil && !loadFailed { await loadPicture() }
        }
    }

    private func decodedView(_ image: CGImage) -> some View {
        let alt = clipped(placeholder.alt, limit: 200)
        return VStack(alignment: .leading, spacing: 6) {
            Button {
                if canDecode { state.inspectImage(imageId: placeholder.imageId) }
            } label: {
                Image(decorative: image, scale: 1.0)
                    .resizable().aspectRatio(contentMode: .fit)
                    .frame(maxWidth: .infinity, maxHeight: 460, alignment: .leading)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
            }
            .buttonStyle(.plain)
            .frame(minHeight: 44)
            .accessibilityLabel(alt.isEmpty ? ArcaStrings.text("image.title", language: state.appLanguage) : alt)

            HStack(spacing: 8) {
                if !alt.isEmpty {
                    Text(alt).font(.caption).foregroundColor(state.theme.textSecondary).lineLimit(2)
                }
                Spacer(minLength: 4)
                Button { isFolded = true } label: {
                    Text(isRussian ? "Скрыть" : "Hide")
                        .font(.subheadline.weight(.medium)).foregroundColor(state.theme.accent)
                        .padding(.horizontal, 10).frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }

    private var placeholderCard: some View {
        let alt = clipped(placeholder.alt, limit: 200)
        return VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 10) {
                ArcaGlyph(.image, size: 22, color: state.theme.textSecondary)
                VStack(alignment: .leading, spacing: 3) {
                    Text(metadataLine).font(.subheadline.weight(.medium)).foregroundColor(state.theme.textPrimary)
                    if !alt.isEmpty { Text(alt).font(.subheadline).foregroundColor(state.theme.textSecondary).lineLimit(3) }
                    if placeholder.isExternal {
                        Text(isRussian ? "Внешнее изображение. Не загружается автоматически." : "External image. Not loaded automatically.")
                            .font(.caption.weight(.medium)).foregroundColor(state.theme.warnColor)
                    } else if !placeholder.hasValidImageId {
                        Text(ArcaStrings.text("image.unsupported", language: state.appLanguage))
                            .font(.caption).foregroundColor(state.theme.textSecondary)
                    } else if isLoading {
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.small)
                            Text(ArcaStrings.text("image.loading", language: state.appLanguage))
                                .font(.caption).foregroundColor(state.theme.textSecondary)
                        }
                    } else if loadFailed {
                        Text(ArcaStrings.text("image.failed", language: state.appLanguage))
                            .font(.caption).foregroundColor(state.theme.dangerColor)
                    }
                }
                Spacer(minLength: 0)
            }
            if canDecode && !isLoading {
                Button { isFolded = false; loadFailed = false; Task { await loadPicture() } } label: {
                    Text(ArcaStrings.text(loadFailed ? "common.retry" : "verdict.view_picture", language: state.appLanguage))
                        .font(.subheadline.weight(.semibold)).foregroundColor(state.theme.accent)
                        .padding(.horizontal, 14).frame(minWidth: 44, minHeight: 44)
                        .background(state.theme.surfaceSecondary).clipShape(RoundedRectangle(cornerRadius: 8))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(12)
        .background(state.theme.surface)
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(state.theme.outline, lineWidth: 1))
        .clipShape(RoundedRectangle(cornerRadius: 10))
    }

    private var metadataLine: String {
        let title = ArcaStrings.text("image.title", language: state.appLanguage)
        let media = clipped(placeholder.media, limit: 16).uppercased()
        var parts: [String] = []
        if !media.isEmpty { parts.append(media) }
        if placeholder.byteSize > 0 { parts.append(Self.formatBytes(placeholder.byteSize)) }
        return parts.isEmpty ? title : "\(title) (\(parts.joined(separator: ", ")))"
    }

    private func loadPicture() async {
        guard canDecode, !isLoading else { return }
        isLoading = true
        let image = await state.picture(id: placeholder.imageId)
        guard !Task.isCancelled else { return }
        isLoading = false
        if let image { cgImage = image } else { loadFailed = true }
    }

    private func clipped(_ text: String, limit: Int) -> String {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.count > limit ? String(trimmed.prefix(limit)) : trimmed
    }

    private static func formatBytes(_ bytes: Int64) -> String {
        if bytes >= 1 << 20 { return String(format: "%.1f MB", Double(bytes) / Double(1 << 20)) }
        return bytes >= 1 << 10 ? "\(bytes >> 10) KB" : "\(bytes) B"
    }
}
