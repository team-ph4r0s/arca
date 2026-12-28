// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// Spreadsheet and database-table grid renderer matching Android's `PreviewGrid`.
///
/// Shares one horizontal scroll viewport between a sticky column header row and a lazy vertical
/// row stack, keeps `1pt` hairline borders across dynamically scaled cell heights, highlights
/// search matches, and opens a full row-detail sheet from a `44pt+` row-number gutter button.
struct DocumentGridView: View {
    let header: GridHeader?; let rows: [(itemIndex: Int, row: GridRow)]; let columnNames: [String]
    let scale: CGFloat; let searchQuery: String; let currentHitItemIndex: Int?; let onOpenLink: (URL) -> Void
    @EnvironmentObject private var state: AppState
    @State private var selectedRow: SelectedGridRow?
    private static let maxCols = 200
    private static let errorLiterals: Set<String> = ["#VALUE!", "#REF!", "#NAME?", "#DIV/0!", "#N/A", "#NUM!", "#NULL!", "#SPILL!", "#CALC!"]

    init(header: GridHeader?, rows: [(itemIndex: Int, row: GridRow)], columnNames: [String], scale: CGFloat, searchQuery: String, currentHitItemIndex: Int?, onOpenLink: @escaping (URL) -> Void) {
        self.header = header; self.rows = rows; self.columnNames = columnNames; self.scale = scale
        self.searchQuery = searchQuery; self.currentHitItemIndex = currentHitItemIndex; self.onOpenLink = onOpenLink
    }

    var body: some View {
        let metrics = GridMetrics(
            scale: scale, columnCount: computedColumnCount, header: header,
            columnNames: columnNames, maxRowNumber: computedMaxRowNumber
        )
        let query = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)

        ScrollView(.horizontal, showsIndicators: true) {
            VStack(alignment: .leading, spacing: 0) {
                stickyHeaderRow(metrics: metrics)
                ScrollView(.vertical, showsIndicators: true) {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(rows, id: \.itemIndex) { entry in
                            gridRowView(entry: entry, metrics: metrics, query: query)
                        }
                    }
                }
            }
            .frame(minWidth: metrics.totalWidth, alignment: .leading)
        }
        .background(state.theme.surface)
        .sheet(item: $selectedRow) { selection in
            GridRowDetailSheet(
                row: selection.row, columnNames: columnNames, isRussian: isRussian,
                theme: state.theme, onOpenLink: onOpenLink, onClose: { selectedRow = nil }
            )
            .preferredColorScheme(state.theme.colorScheme)
        }
    }

    private func stickyHeaderRow(metrics: GridMetrics) -> some View {
        HStack(spacing: 0) {
            Color.clear.frame(width: metrics.gutterWidth).frame(minHeight: metrics.headerMinHeight, maxHeight: .infinity)
                .background(state.theme.surfaceSecondary)
                .overlay(CellHairlineBorder(color: state.theme.outline, includeTop: true, includeLeading: true))
                .accessibilityHidden(true)
            ForEach(0..<metrics.columnCount, id: \.self) { col in
                Text(Self.headerLabel(for: col, columnNames: columnNames))
                    .font(.system(size: metrics.fontSize, weight: .bold, design: .monospaced))
                    .foregroundColor(state.theme.textSecondary).lineLimit(2).multilineTextAlignment(.center)
                    .padding(.horizontal, metrics.padH).padding(.vertical, metrics.padV)
                    .frame(width: metrics.columnWidth(at: col), alignment: .center)
                    .frame(minHeight: metrics.headerMinHeight, maxHeight: .infinity, alignment: .center)
                    .background(state.theme.surfaceSecondary)
                    .overlay(CellHairlineBorder(color: state.theme.outline, includeTop: true, includeLeading: false))
            }
        }.fixedSize(horizontal: false, vertical: true)
    }

    private func gridRowView(entry: (itemIndex: Int, row: GridRow), metrics: GridMetrics, query: String) -> some View {
        let row = entry.row
        let displayRow = max(1, row.index)
        let isCurrentHit = (currentHitItemIndex == entry.itemIndex)
        var byColumn: [Int: GridCell] = [:]
        for cell in row.cells where cell.column >= 0 && cell.column < metrics.columnCount && byColumn[cell.column] == nil {
            byColumn[cell.column] = cell
        }
        return HStack(spacing: 0) {
            Button { selectedRow = SelectedGridRow(id: entry.itemIndex, row: row); ArcaHaptics.selection() } label: {
                Text("\(displayRow)").font(.system(size: metrics.fontSize, weight: .medium, design: .monospaced))
                    .foregroundColor(state.theme.textSecondary).lineLimit(1).minimumScaleFactor(0.75)
                    .padding(.horizontal, metrics.padH).padding(.vertical, metrics.padV)
                    .frame(width: metrics.gutterWidth, alignment: .center)
                    .frame(minHeight: metrics.rowMinHeight, maxHeight: .infinity, alignment: .center)
                    .background(isCurrentHit ? state.theme.warnColor.opacity(0.22) : state.theme.surfaceSecondary)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain).opacity(row.isHidden ? 0.55 : 1.0)
            .overlay(CellHairlineBorder(color: state.theme.outline, includeTop: false, includeLeading: true))
            .accessibilityLabel(isRussian ? "Строка \(displayRow)" : "Row \(displayRow)")
            ForEach(0..<metrics.columnCount, id: \.self) { col in
                cellView(cell: byColumn[col], width: metrics.columnWidth(at: col), metrics: metrics, isHiddenRow: row.isHidden, isCurrentHit: isCurrentHit, query: query)
            }
        }.fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private func cellView(
        cell: GridCell?, width: CGFloat, metrics: GridMetrics,
        isHiddenRow: Bool, isCurrentHit: Bool, query: String
    ) -> some View {
        let align = Self.cellAlignment(for: cell)
        let framed = cellContent(cell: cell, metrics: metrics, isCurrentHit: isCurrentHit, query: query)
            .padding(.horizontal, metrics.padH).padding(.vertical, metrics.padV)
            .frame(width: width, alignment: align)
            .frame(minHeight: metrics.rowMinHeight, maxHeight: .infinity, alignment: align)
            .background(state.theme.surface)
            .opacity(isHiddenRow ? 0.55 : 1.0)
            .overlay(CellHairlineBorder(color: state.theme.outline, includeTop: false, includeLeading: false))
        if let url = ExternalLink.url(from: cell?.href) {
            Button { onOpenLink(url) } label: { framed.contentShape(Rectangle()) }
                .buttonStyle(.plain)
                .accessibilityHint(isRussian ? "Показать адрес ссылки" : "Show link address")
        } else {
            framed
        }
    }

    @ViewBuilder
    private func cellContent(cell: GridCell?, metrics: GridMetrics, isCurrentHit: Bool, query: String) -> some View {
        if let cell, !cell.text.isEmpty {
            let isError = Self.isErrorCell(cell)
            let isLink = ExternalLink.url(from: cell.href) != nil
            let isFormula = cell.kind == 5 || cell.kind == 6
            let color: Color = isLink ? state.theme.accent
                : (isError ? state.theme.dangerColor : (isFormula ? state.theme.accent : state.theme.textPrimary))
            let baseFont = Font.system(size: metrics.fontSize, weight: isError ? .semibold : .regular, design: .monospaced)
            Text(highlightedText(cell.text, query: query, isCurrentHit: isCurrentHit, isLink: isLink))
                .font(isFormula ? baseFont.italic() : baseFont)
                .foregroundColor(color).lineLimit(4).multilineTextAlignment(Self.textAlignment(for: cell))
        } else {
            Text("").font(.system(size: metrics.fontSize, design: .monospaced))
        }
    }

    private func highlightedText(_ raw: String, query: String, isCurrentHit: Bool, isLink: Bool) -> AttributedString {
        var result = AttributedString(raw)
        if isLink { result.underlineStyle = .single }
        guard !query.isEmpty else { return result }
        var searchRange = raw.startIndex..<raw.endIndex
        while let match = raw.range(of: query, options: [.caseInsensitive], range: searchRange) {
            guard match.lowerBound < match.upperBound else { break }
            if let lower = AttributedString.Index(match.lowerBound, within: result),
               let upper = AttributedString.Index(match.upperBound, within: result) {
                result[lower..<upper].backgroundColor = isCurrentHit
                    ? state.theme.warnColor : state.theme.accent.opacity(state.theme.isDark ? 0.35 : 0.18)
                if isCurrentHit { result[lower..<upper].foregroundColor = state.theme.isDark ? .black : .white }
            }
            searchRange = match.upperBound..<raw.endIndex
        }
        return result
    }

    private var computedColumnCount: Int {
        var count = max(header?.cols ?? 0, header?.widths.count ?? 0, columnNames.count)
        if count == 0 {
            count = rows.reduce(0) { acc, e in e.row.cells.reduce(acc) { $1.column >= 0 ? max($0, $1.column + 1) : $0 } }
        }
        return min(Self.maxCols, max(0, count))
    }

    private var computedMaxRowNumber: Int64 {
        rows.reduce(max(Int64(1), header?.totalRows ?? 1)) { max($0, max(Int64(1), $1.row.index)) }
    }

    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.preferredLanguages.first?.hasPrefix("ru") ?? false
        }
    }

    static func headerLabel(for col: Int, columnNames: [String]) -> String {
        (col >= 0 && col < columnNames.count && !columnNames[col].isEmpty) ? columnNames[col] : columnLetter(col)
    }

    static func columnLetter(_ index: Int) -> String {
        var n = max(0, index), name = ""
        repeat { name = String(UnicodeScalar(UInt8(65 + n % 26))) + name; n = n / 26 - 1 } while n >= 0
        return name
    }

    static func isErrorCell(_ cell: GridCell) -> Bool {
        cell.kind == 4 || errorLiterals.contains(cell.text.trimmingCharacters(in: .whitespaces))
    }

    static func looksNumeric(_ text: String) -> Bool {
        let trimmed = text.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty else { return false }
        var hasDigit = false
        for s in trimmed.unicodeScalars {
            if s.value >= 0x30 && s.value <= 0x39 { hasDigit = true }
            else if !("+-., %$€£¥\u{00A0}".unicodeScalars.contains(s)) { return false }
        }
        return hasDigit
    }

    private static func cellAlignment(for cell: GridCell?) -> Alignment {
        guard let cell else { return .leading }
        if isErrorCell(cell) || cell.kind == 3 { return .center }
        if cell.kind == 1 || cell.kind == 2 || cell.kind == 5 { return .trailing }
        return (cell.kind == 6 && looksNumeric(cell.text)) ? .trailing : .leading
    }

    private static func textAlignment(for cell: GridCell) -> TextAlignment {
        cellAlignment(for: cell) == .center ? .center : (cellAlignment(for: cell) == .trailing ? .trailing : .leading)
    }
}

private struct SelectedGridRow: Identifiable { let id: Int; let row: GridRow }

private struct GridMetrics {
    let fontSize, padH, padV, headerMinHeight, rowMinHeight, gutterWidth, totalWidth: CGFloat
    let columnCount: Int
    let columnWidths: [CGFloat]

    init(scale: CGFloat, columnCount: Int, header: GridHeader?, columnNames: [String], maxRowNumber: Int64) {
        let safeScale: CGFloat = scale.isFinite ? min(3.0, max(0.6, scale)) : 1.0
        fontSize = 13.0 * safeScale
        padH = max(6.0, (6.0 * min(safeScale, 2.0)).rounded())
        padV = max(5.0, (5.0 * min(safeScale, 2.0)).rounded())
        let charWidth = max(6.0, fontSize * 0.62)
        let singleLine = (fontSize * 1.25).rounded(.up)
        headerMinHeight = max(36.0, singleLine + padV * 2.0)
        rowMinHeight = max(44.0, singleLine + padV * 2.0)
        self.columnCount = columnCount
        let digits = String(max(Int64(1), maxRowNumber)).count + 1
        gutterWidth = max(44.0, (CGFloat(digits + 1) * charWidth + padH * 2.0).rounded(.up))
        let hPad = padH
        columnWidths = (0..<columnCount).map { col in
            let nameLen = (col < columnNames.count && !columnNames[col].isEmpty) ? columnNames[col].count : 0
            let specLen = (col < (header?.widths.count ?? 0)) ? (header?.widths[col] ?? 4) : 4
            let chars = min(40, max(4, max(specLen, nameLen)))
            return ((CGFloat(chars) + 2.0) * charWidth + hPad * 2.0).rounded(.up)
        }
        totalWidth = gutterWidth + columnWidths.reduce(0, +)
    }

    func columnWidth(at index: Int) -> CGFloat {
        index >= 0 && index < columnWidths.count ? columnWidths[index] : 88.0
    }
}

private struct CellHairlineBorder: View {
    let color: Color; let includeTop: Bool; let includeLeading: Bool
    var body: some View {
        ZStack {
            if includeTop { VStack(spacing: 0) { Rectangle().fill(color).frame(height: 1); Spacer(minLength: 0) } }
            if includeLeading { HStack(spacing: 0) { Rectangle().fill(color).frame(width: 1); Spacer(minLength: 0) } }
            VStack(spacing: 0) { Spacer(minLength: 0); Rectangle().fill(color).frame(height: 1) }
            HStack(spacing: 0) { Spacer(minLength: 0); Rectangle().fill(color).frame(width: 1) }
        }.allowsHitTesting(false)
    }
}

private struct GridRowDetailSheet: View {
    let row: GridRow; let columnNames: [String]; let isRussian: Bool; let theme: ArcaTheme
    let onOpenLink: (URL) -> Void; let onClose: () -> Void
    @State private var copiedKey: String?

    var body: some View {
        let rowNum = max(1, row.index)
        let nonEmpty = row.cells.filter { !$0.text.isEmpty || ExternalLink.url(from: $0.href) != nil }
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(isRussian ? "Строка \(rowNum)" : "Row \(rowNum)").font(.headline)
                        .foregroundColor(theme.textPrimary).accessibilityAddTraits(.isHeader)
                    if row.isHidden {
                        Text(isRussian ? "Скрытая строка" : "Hidden row").font(.caption).foregroundColor(theme.textSecondary)
                    }
                }
                Spacer()
                if !nonEmpty.isEmpty { copyAllButton(nonEmpty) }
                Button(action: onClose) {
                    ArcaGlyph(.close, size: 18, color: theme.textPrimary).frame(width: 44, height: 44).contentShape(Rectangle())
                }.buttonStyle(.plain).accessibilityLabel(isRussian ? "Закрыть" : "Close")
            }
            .padding(.horizontal, 16).padding(.vertical, 6).background(theme.surface)
            Rectangle().fill(theme.outline).frame(height: 1)
            ScrollView(.vertical, showsIndicators: true) {
                if nonEmpty.isEmpty {
                    Text(isRussian ? "В этой строке нет значений." : "This row has no values.")
                        .font(.body).foregroundColor(theme.textSecondary).frame(maxWidth: .infinity, alignment: .leading).padding(20)
                } else {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(nonEmpty.enumerated()), id: \.offset) { offset, cell in
                            detailRow(cell: cell, key: "cell-\(offset)")
                            if offset + 1 < nonEmpty.count { Rectangle().fill(theme.outline).frame(height: 1).padding(.leading, 20) }
                        }
                    }
                }
            }
        }
        .background(theme.background.ignoresSafeArea())
        #if os(macOS)
        .frame(minWidth: 420, idealWidth: 500, minHeight: 340, idealHeight: 460)
        #endif
    }

    private func copyAllButton(_ cells: [GridCell]) -> some View {
        Button {
            SafeClipboard.copy(cells.map { cell in
                let label = DocumentGridView.headerLabel(for: cell.column, columnNames: columnNames)
                let val = cell.text.isEmpty ? (ExternalLink.url(from: cell.href)?.absoluteString ?? "") : cell.text
                return "\(label)\n\(val)"
            }.joined(separator: "\n\n"))
            copiedKey = "all"; ArcaHaptics.selection()
        } label: {
            HStack(spacing: 6) {
                ArcaGlyph(copiedKey == "all" ? .check : .copy, size: 14, color: theme.accent)
                Text(copiedKey == "all" ? (isRussian ? "Скопировано" : "Copied") : (isRussian ? "Копировать" : "Copy"))
                    .font(.subheadline.weight(.medium)).foregroundColor(theme.accent)
            }.frame(minHeight: 44).padding(.horizontal, 8).contentShape(Rectangle())
        }.buttonStyle(.plain)
    }

    private func detailRow(cell: GridCell, key: String) -> some View {
        let name = DocumentGridView.headerLabel(for: cell.column, columnNames: columnNames)
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text(name).font(.caption.weight(.semibold)).foregroundColor(theme.textSecondary)
                Spacer()
                if !cell.text.isEmpty {
                    Button { SafeClipboard.copy(cell.text); copiedKey = key; ArcaHaptics.selection() } label: {
                        ArcaGlyph(copiedKey == key ? .check : .copy, size: 14, color: theme.accent)
                            .frame(width: 44, height: 44).contentShape(Rectangle())
                    }.buttonStyle(.plain).accessibilityLabel(isRussian ? "Копировать значение" : "Copy value")
                }
            }
            if !cell.text.isEmpty {
                Text(cell.text).font(.system(.body, design: .monospaced))
                    .foregroundColor(DocumentGridView.isErrorCell(cell) ? theme.dangerColor : theme.textPrimary)
                    .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
            }
            if let url = ExternalLink.url(from: cell.href) {
                Button { onClose(); onOpenLink(url) } label: {
                    HStack(spacing: 6) {
                        ArcaGlyph(.externalLink, size: 14, color: theme.accent)
                        Text(url.absoluteString).font(.caption).foregroundColor(theme.accent).underline()
                            .lineLimit(2).multilineTextAlignment(.leading)
                    }.frame(minHeight: 44, alignment: .leading).contentShape(Rectangle())
                }.buttonStyle(.plain)
            }
        }
        .padding(.horizontal, 20).padding(.vertical, 10).background(theme.surface)
    }
}
