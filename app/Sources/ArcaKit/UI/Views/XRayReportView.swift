// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// Document-first inspection report matching Android's calm `ResultScreen`.
public struct XRayReportView: View {
    public let report: Report
    public let diagnostics: RunDiagnostics

    @EnvironmentObject private var state: AppState
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    #endif

    @State private var showDetails = false
    @State private var copiedId: String?
    @State private var copyResetTask: Task<Void, Never>?

    public init(report: Report, diagnostics: RunDiagnostics) {
        self.report = report
        self.diagnostics = diagnostics
    }

    public var body: some View {
        ZStack {
            state.theme.background.ignoresSafeArea()
            VStack(spacing: 0) {
                topBar
                Divider().overlay(state.theme.outline)
                GeometryReader { geo in
                    if usesTwoColumns(width: geo.size.width) {
                        twoColumnContent
                    } else {
                        singleColumnContent
                    }
                }
            }
        }
        .onDisappear {
            copyResetTask?.cancel()
            copyResetTask = nil
        }
    }

    // MARK: - Top Bar & Responsive Layout

    private var topBar: some View {
        HStack(spacing: 12) {
            Button { state.closeDocument() } label: {
                ArcaGlyph(.close, size: 18, color: state.theme.textPrimary)
                    .frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(text("common.close"))

            Text(isRussian ? "Результат проверки" : "Inspection result")
                .font(.headline).foregroundColor(state.theme.textPrimary).lineLimit(1)

            Spacer(minLength: 8)

            Text(report.format)
                .font(.caption.monospaced()).foregroundColor(state.theme.textSecondary)
                .padding(.horizontal, 8).padding(.vertical, 4)
                .background(state.theme.surfaceSecondary)
                .clipShape(RoundedRectangle(cornerRadius: 6))
                .accessibilityLabel(formatLabel(report.format))
        }
        .padding(.horizontal, 12).padding(.vertical, 4)
        .background(state.theme.surface)
    }

    private func usesTwoColumns(width: CGFloat) -> Bool {
        #if os(iOS)
        return horizontalSizeClass == .regular && width >= 760
        #else
        return width >= 760
        #endif
    }

    private var singleColumnContent: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) { summaryColumn; detailsColumn }
                .frame(maxWidth: 720, alignment: .leading).padding(.horizontal, 20).padding(.vertical, 16)
                .frame(maxWidth: .infinity)
        }
    }

    private var twoColumnContent: some View {
        HStack(alignment: .top, spacing: 0) {
            ScrollView { summaryColumn.padding(.horizontal, 24).padding(.vertical, 20) }.frame(width: 360)
            Divider().overlay(state.theme.outline)
            ScrollView {
                detailsColumn.frame(maxWidth: 720, alignment: .leading)
                    .padding(.horizontal, 24).padding(.vertical, 20)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: 1120).frame(maxWidth: .infinity)
    }

    // MARK: - Summary Column (Above the Fold)

    private var summaryColumn: some View {
        VStack(alignment: .leading, spacing: 14) {
            verdictBanner
            documentIdentity
            if report.needsPassword { passwordCard }
            actionButtons
        }
    }

    private var verdictBanner: some View {
        let info = verdictInfo(report.verdict)
        let bgAlpha = state.theme.isDark ? 0.14 : 0.08
        let borderAlpha = state.theme.isDark ? 0.30 : 0.22
        return VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .center, spacing: 10) {
                ArcaGlyph(info.glyph, size: 26, color: info.color).accessibilityHidden(true)
                Text(info.title).font(ArcaTheme.display(20)).foregroundColor(info.color)
                    .fixedSize(horizontal: false, vertical: true).accessibilityAddTraits(.isHeader)
            }
            Text(info.subtitle).font(.subheadline).foregroundColor(state.theme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            if report.verdict == .rejected && !report.rejection.isEmpty {
                Text(isRussian ? "Причина: \(report.rejection)" : "Reason: \(report.rejection)")
                    .font(.footnote).foregroundColor(state.theme.textSecondary)
                    .fixedSize(horizontal: false, vertical: true).padding(.top, 2)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 14).padding(.vertical, 12)
        .background(info.color.opacity(bgAlpha))
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(info.color.opacity(borderAlpha), lineWidth: 1))
    }

    private var documentIdentity: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(documentDisplayName)
                .font(.subheadline.weight(.semibold)).foregroundColor(state.theme.textPrimary)
                .lineLimit(1).truncationMode(.middle)
            Text(documentMetaLine)
                .font(.footnote).foregroundColor(state.theme.textSecondary).lineLimit(2)
            if diagnostics.unlock != 0 {
                Text(diagnostics.unlock == 1
                     ? (isRussian ? "Открыт с паролем" : "Opened with a password")
                     : (isRussian ? "Открыт без пароля" : "Opened without a password"))
                    .font(.footnote).foregroundColor(state.theme.textSecondary).padding(.top, 2)
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var passwordCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(text("scan.password_title"))
                .font(.subheadline.weight(.semibold)).foregroundColor(state.theme.textPrimary)
            Text(isRussian
                 ? "Часть содержимого защищена. Введите пароль, чтобы проверить документ полностью."
                 : "Part of the document is encrypted. Enter the password to inspect everything.")
                .font(.footnote).foregroundColor(state.theme.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
            actionButton(text("scan.password_unlock"), glyph: .lock, prominent: true) {
                state.isPasswordPromptVisible = true
                ArcaHaptics.selection()
            }
        }
        .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        .background(state.theme.surface)
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
    }

    private var actionButtons: some View {
        let rejected = report.verdict == .rejected
        let needsPw = report.needsPassword
        let canPreview = !rejected && Capabilities.canPreview(report.format)
        let canRender = !rejected && Capabilities.canRender(report.format)
        let canSanitize = !rejected && Capabilities.canSanitize(report.format)
        let pagesItem: (String, ArcaGlyphKind, () -> Void) = (text("verdict.open_pages"), .document, { state.openPages(report: report, diagnostics: diagnostics) })
        let textItem: (String, ArcaGlyphKind, () -> Void) = (text("verdict.read_text"), .eye, { state.proceedToViewer(report: report, diagnostics: diagnostics) })
        var items: [(String, ArcaGlyphKind, () -> Void)] = []
        if Capabilities.isPictureFormat(report.format) {
            if canPreview { items.append((text("verdict.view_picture"), .image, { state.inspectImage(imageId: 0) })) }
        } else if Capabilities.preferPages(report.format) {
            if canRender { items.append(pagesItem) }
            if canPreview { items.append(textItem) }
        } else {
            if canPreview { items.append(textItem) }
            if canRender { items.append(pagesItem) }
        }
        return VStack(spacing: 8) {
            if items.isEmpty && !needsPw { unavailableNote(rejected: rejected) }
            ForEach(Array(items.enumerated()), id: \.offset) { idx, item in
                actionButton(item.0, glyph: item.1, prominent: idx == 0 && !needsPw, action: item.2)
            }
            if canSanitize { sanitizeButton }
        }
    }

    private var sanitizeButton: some View {
        actionButton(text("verdict.sanitize"), glyph: .sanitize, prominent: false, loading: state.isSanitizeInProgress) {
            state.sanitizeCurrentDocument()
        }
        .disabled(state.isSanitizeInProgress)
        .opacity(state.isSanitizeInProgress ? 0.65 : 1)
    }

    private func actionButton(_ title: String, glyph: ArcaGlyphKind, prominent: Bool, loading: Bool = false, action: @escaping () -> Void) -> some View {
        let fg = prominent ? state.theme.onAccent : state.theme.textPrimary
        let bg = prominent ? state.theme.accent : state.theme.surface
        return Button(action: action) {
            HStack(spacing: 8) {
                if loading {
                    ProgressView().controlSize(.small).tint(fg).accessibilityHidden(true)
                } else {
                    ArcaGlyph(glyph, size: 18, color: fg).accessibilityHidden(true)
                }
                Text(title).font(.body.weight(prominent ? .semibold : .medium)).foregroundColor(fg)
            }
            .frame(maxWidth: .infinity, minHeight: 48).padding(.horizontal, 16)
            .background(bg)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(prominent ? Color.clear : state.theme.outline, lineWidth: 1))
            .contentShape(RoundedRectangle(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
    }

    private func unavailableNote(rejected: Bool) -> some View {
        Text(rejected
             ? (isRussian ? "Просмотр отключён: файл отклонён как опасный." : "Preview is disabled because the file was rejected as unsafe.")
             : (isRussian ? "Предпросмотр для этого формата недоступен." : "Preview is not available for this format."))
            .font(.footnote).foregroundColor(state.theme.textSecondary)
            .frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 4)
    }

    // MARK: - Details Column

    private var detailsColumn: some View {
        VStack(alignment: .leading, spacing: 20) {
            findingsSection
            if !report.macros.isEmpty { macrosSection }
            if !report.refs.isEmpty { externalLinksSection }
            if !report.meta.isEmpty { metadataSection }
            if !report.embedded.isEmpty { embeddedSection }
            technicalDetailsSection
        }
    }

    private var findingsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                sectionHeading(isRussian ? "Находки" : "Findings")
                if !report.findings.isEmpty {
                    Text("\(report.findings.count)").font(.footnote.monospacedDigit()).foregroundColor(state.theme.textSecondary)
                }
            }
            if report.active > 0 || report.trackers > 0 {
                Text(countersLine).font(.footnote.monospacedDigit()).foregroundColor(state.theme.textSecondary)
            }
            if report.findings.isEmpty {
                Text(isRussian ? "Угроз и подозрительных элементов не найдено." : "No threats or suspicious elements found.")
                    .font(.subheadline).foregroundColor(state.theme.textSecondary).padding(.vertical, 6)
            } else {
                groupedContainer {
                    ForEach(Array(report.findings.enumerated()), id: \.offset) { index, finding in
                        if index > 0 { rowDivider }
                        findingRow(finding)
                    }
                }
            }
        }
    }

    private var countersLine: String {
        var items: [String] = []
        if report.active > 0 { items.append(isRussian ? "Активное: \(report.active)" : "Active: \(report.active)") }
        if report.trackers > 0 { items.append(isRussian ? "Трекеры: \(report.trackers)" : "Trackers: \(report.trackers)") }
        return items.joined(separator: " · ")
    }

    private func findingRow(_ finding: Finding) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Circle().fill(severityColor(finding.severity)).frame(width: 8, height: 8).padding(.top, 6).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(findingTitle(finding.kind))
                        .font(.subheadline.weight(.semibold)).foregroundColor(state.theme.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    if finding.blocked {
                        Text(isRussian ? "Заблокировано" : "Blocked")
                            .font(.caption2.weight(.medium)).foregroundColor(state.theme.safeColor)
                            .padding(.horizontal, 6).padding(.vertical, 2)
                            .background(state.theme.safeColor.opacity(state.theme.isDark ? 0.16 : 0.10))
                            .clipShape(RoundedRectangle(cornerRadius: 4))
                    }
                }
                if !finding.detail.isEmpty {
                    Text(finding.detail).font(.caption.monospaced()).foregroundColor(state.theme.textSecondary)
                        .lineLimit(3).textSelection(.enabled)
                }
                if !finding.location.isEmpty {
                    Text(finding.location).font(.caption).foregroundColor(state.theme.textSecondary)
                        .lineLimit(1).truncationMode(.middle)
                }
            }
        }
        .padding(.horizontal, 14).padding(.vertical, 12)
    }

    private func listSection<Data, Content: View>(_ title: String, _ items: [Data], @ViewBuilder row: @escaping (Int, Data) -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            sectionHeading(title)
            groupedContainer {
                ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                    if index > 0 { rowDivider }
                    row(index, item)
                }
            }
        }
    }

    private var macrosSection: some View {
        listSection(isRussian ? "Макросы" : "Macros", report.macros) { _, macro in
            Button {
                state.inspectedMacro = macro
                ArcaHaptics.selection()
            } label: {
                HStack(spacing: 12) {
                    ArcaGlyph(.macro, size: 18, color: macroColor(macro.intent)).accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(macro.name).font(.subheadline.weight(.semibold)).foregroundColor(state.theme.textPrimary).lineLimit(1)
                        Text("\(macro.language) · \(isRussian ? "Посмотреть исходный текст" : "Inspect read-only source")")
                            .font(.caption).foregroundColor(state.theme.accent)
                    }
                    Spacer(minLength: 8)
                    ArcaGlyph(.chevronRight, size: 14, color: state.theme.textSecondary).accessibilityHidden(true)
                }
                .frame(minHeight: 48).padding(.horizontal, 14).padding(.vertical, 8).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(macro.name), \(macro.language)")
        }
    }

    private var externalLinksSection: some View {
        listSection(text("link.title"), report.refs) { index, ref in externalLinkRow(ref, index: index) }
    }

    private func externalLinkRow(_ ref: ExternalRef, index: Int) -> some View {
        let inspection = ExternalLink.inspect(ref.target)
        let copyKey = "ref-\(index)"
        let metaParts = [ref.kind, ref.isAuto ? (isRussian ? "Автозагрузка" : "Auto-loaded") : ""].filter { !$0.isEmpty }
        return HStack(alignment: .top, spacing: 10) {
            VStack(alignment: .leading, spacing: 4) {
                Text(ref.target).font(.caption.monospaced()).foregroundColor(state.theme.textPrimary)
                    .lineLimit(3).textSelection(.enabled)
                if inspection.isSuspicious {
                    HStack(alignment: .top, spacing: 6) {
                        ArcaGlyph(.warning, size: 14, color: state.theme.warnColor).padding(.top, 1).accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(text("link.warning_suspicious"))
                                .font(.caption).foregroundColor(state.theme.warnColor)
                                .fixedSize(horizontal: false, vertical: true)
                            let reasons = inspection.warnings.map(warningLabel).joined(separator: " · ")
                            if !reasons.isEmpty {
                                Text(reasons).font(.caption2).foregroundColor(state.theme.textSecondary)
                            }
                        }
                    }
                }
                if !metaParts.isEmpty {
                    Text(metaParts.joined(separator: " · ")).font(.caption2).foregroundColor(state.theme.textSecondary)
                }
            }
            Spacer(minLength: 4)
            copyButton(id: copyKey, value: ref.target, label: text(copiedId == copyKey ? "common.copied" : "link.copy"))
        }
        .padding(.leading, 14).padding(.trailing, 4).padding(.vertical, 10)
    }

    private var metadataSection: some View {
        listSection(isRussian ? "Метаданные" : "Metadata", report.meta) { _, meta in
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Text(meta.name.isEmpty ? meta.key : meta.name).font(.footnote).foregroundColor(state.theme.textSecondary)
                Spacer(minLength: 8)
                Text(meta.value).font(.footnote.weight(.medium)).foregroundColor(state.theme.textPrimary)
                    .multilineTextAlignment(.trailing).lineLimit(2).textSelection(.enabled)
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
        }
    }

    private var embeddedSection: some View {
        listSection(isRussian ? "Вложенные объекты" : "Embedded objects", report.embedded) { _, obj in
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(obj.file.isEmpty ? (obj.className.isEmpty ? obj.kind : obj.className) : obj.file)
                        .font(.subheadline.weight(.medium)).foregroundColor(state.theme.textPrimary)
                        .lineLimit(1).truncationMode(.middle)
                    Spacer(minLength: 8)
                    if obj.size > 0 {
                        Text(formattedBytes(obj.size)).font(.caption.monospacedDigit()).foregroundColor(state.theme.textSecondary)
                    }
                }
                if !obj.sha256.isEmpty {
                    Text("\(obj.sha256.prefix(16))…\(obj.sha256.suffix(8))")
                        .font(.caption2.monospaced()).foregroundColor(state.theme.textSecondary)
                }
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
        }
    }

    // MARK: - Technical Details (Collapsed by Default)

    private var technicalRows: [(String, String, Bool)] {
        var rows: [(String, String, Bool)] = [
            (isRussian ? "Формат" : "Format", "\(formatLabel(report.format)) (\(report.format))", true),
            (isRussian ? "Семейство" : "Family", report.family, false),
            (isRussian ? "Время проверки" : "Wall time", "\(diagnostics.wallMs) ms", true),
            (isRussian ? "Топливо" : "Fuel", "\(diagnostics.fuel) / \(diagnostics.fuelLimit)", true),
            (isRussian ? "Пик памяти" : "Peak memory", formattedBytes(diagnostics.peakMemory), true)
        ]
        if report.parts > 0 || report.xmlEvents > 0 {
            rows.append((isRussian ? "Части / XML / Вложенность" : "Parts / XML / Depth", "\(report.parts) / \(report.xmlEvents) / \(report.nesting)", true))
        }
        if report.inflated > 0 {
            rows.append((isRussian ? "Распаковано" : "Inflated size", formattedBytes(report.inflated), true))
        }
        return rows
    }

    private var technicalDetailsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Divider().overlay(state.theme.outline)
            Button {
                withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.2)) { showDetails.toggle() }
                ArcaHaptics.selection()
            } label: {
                HStack(spacing: 8) {
                    Text(text(showDetails ? "verdict.details_hide" : "verdict.details_show"))
                        .font(.subheadline.weight(.semibold)).foregroundColor(state.theme.textPrimary)
                    Spacer()
                    ArcaGlyph(showDetails ? .chevronUp : .chevronDown, size: 16, color: state.theme.textSecondary).accessibilityHidden(true)
                }
                .frame(maxWidth: .infinity, minHeight: 48).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(text(showDetails ? "verdict.details_hide" : "verdict.details_show"))
            .accessibilityValue(showDetails ? (isRussian ? "Развёрнуто" : "Expanded") : (isRussian ? "Свёрнуто" : "Collapsed"))

            if showDetails {
                groupedContainer {
                    sha256Row
                    ForEach(Array(technicalRows.enumerated()), id: \.offset) { _, row in
                        rowDivider
                        detailRow(row.0, row.1, mono: row.2)
                    }
                }
                .transition(reduceMotion ? .identity : .opacity)
            }
        }
    }

    private var sha256Row: some View {
        HStack(alignment: .center, spacing: 8) {
            VStack(alignment: .leading, spacing: 3) {
                Text("SHA-256").font(.caption).foregroundColor(state.theme.textSecondary)
                Text(report.sha256.isEmpty ? "—" : report.sha256)
                    .font(.caption.monospaced()).foregroundColor(state.theme.textPrimary).textSelection(.enabled)
            }
            Spacer(minLength: 4)
            if !report.sha256.isEmpty {
                copyButton(id: "sha256", value: report.sha256, label: text(copiedId == "sha256" ? "common.copied" : "common.copy"))
            }
        }
        .padding(.leading, 14).padding(.trailing, 4).padding(.vertical, 10)
    }

    private func detailRow(_ label: String, _ value: String, mono: Bool) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(label).font(.footnote).foregroundColor(state.theme.textSecondary)
            Spacer(minLength: 8)
            Text(value).font(mono ? .footnote.monospaced() : .footnote).foregroundColor(state.theme.textPrimary)
                .multilineTextAlignment(.trailing).textSelection(.enabled)
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
    }

    // MARK: - Reusable Components

    private func groupedContainer<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        VStack(spacing: 0, content: content)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(state.theme.surface)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
    }

    private var rowDivider: some View {
        Divider().overlay(state.theme.outline).padding(.leading, 14)
    }

    private func sectionHeading(_ title: String) -> some View {
        Text(title).font(.subheadline.weight(.semibold)).foregroundColor(state.theme.textPrimary)
            .accessibilityAddTraits(.isHeader)
    }

    private func copyButton(id: String, value: String, label: String) -> some View {
        let isCopied = copiedId == id
        return Button {
            SafeClipboard.copy(value)
            copiedId = id
            ArcaHaptics.selection()
            copyResetTask?.cancel()
            copyResetTask = Task { @MainActor in
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                if !Task.isCancelled && copiedId == id { copiedId = nil }
            }
        } label: {
            ArcaGlyph(isCopied ? .check : .copy, size: 17, color: isCopied ? state.theme.safeColor : state.theme.accent)
                .frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }

    // MARK: - Helpers

    private func text(_ key: String) -> String { ArcaStrings.text(key, language: state.appLanguage) }

    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.preferredLanguages.first?.hasPrefix("ru") ?? false
        }
    }

    private var documentDisplayName: String {
        if let titleMeta = report.meta.first(where: {
            let k = $0.key.lowercased(), n = $0.name.lowercased()
            return (k == "title" || n == "title" || n == "название") && !$0.value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }) {
            return titleMeta.value
        }
        return formatLabel(report.format)
    }

    private var documentMetaLine: String {
        var parts = [formatLabel(report.format)]
        if report.inflated > 0 { parts.append(formattedBytes(report.inflated)) }
        if report.parts > 0 { parts.append(isRussian ? "частей: \(report.parts)" : "\(report.parts) parts") }
        return parts.joined(separator: " · ")
    }

    private func verdictInfo(_ verdict: Verdict) -> (color: Color, glyph: ArcaGlyphKind, title: String, subtitle: String) {
        switch verdict {
        case .clean: return (state.theme.safeColor, .shieldCheck, text("verdict.clean"), isRussian ? "Проверено полностью, угроз и трекеров не найдено." : "Verified in full with no active content or trackers found.")
        case .hiddenTrackers: return (state.theme.warnColor, .shieldAlert, text("verdict.trackers"), isRussian ? "Найдены внешние связи или трекеры; загрузка из сети заблокирована." : "External references or trackers were found and kept offline.")
        case .activeNeutralized: return (state.theme.dangerColor, .shieldCross, text("verdict.active"), isRussian ? "Опасное содержимое обезврежено и не выполняется." : "Active content was neutralized and will not run.")
        case .rejected: return (state.theme.dangerColor, .shieldCross, text("verdict.rejected"), isRussian ? "Файл опасен или повреждён и не открывается для просмотра." : "The file is dangerous or malformed and cannot be previewed.")
        case .unverified: return (state.theme.unknownColor, .shieldAlert, text("verdict.unverified"), isRussian ? "Часть документа не удалось проверить полностью." : "Part of the document could not be verified completely.")
        }
    }

    private func severityColor(_ severity: String) -> Color {
        switch severity {
        case "Critical", "High": return state.theme.dangerColor
        case "Medium": return state.theme.warnColor
        case "Low": return state.theme.safeColor
        default: return state.theme.unknownColor
        }
    }

    private func macroColor(_ intent: String) -> Color {
        switch intent {
        case "Malicious": return state.theme.dangerColor
        case "Benign": return state.theme.unknownColor
        default: return state.theme.warnColor
        }
    }

    private func warningLabel(_ warning: ExternalLink.HostWarning) -> String {
        switch warning {
        case .punycodeIDN: return "Punycode / IDN"
        case .nonASCIIHost: return isRussian ? "Символы не ASCII" : "Non-ASCII host"
        case .mixedScripts: return isRussian ? "Смешанные алфавиты" : "Mixed scripts"
        case .userinfoTrick: return isRussian ? "Подмена через @" : "Userinfo (@) trick"
        case .backslashInAuthority: return isRussian ? "Обратная косая черта" : "Backslash in authority"
        case .nonWebScheme: return isRussian ? "Не веб-ссылка" : "Non-web scheme"
        case .emptyHost: return isRussian ? "Пустой адрес" : "Empty host"
        }
    }

    private func findingTitle(_ kind: String) -> String {
        let map: [String: (String, String)] = [
            "VbaMacro": ("Макрос VBA", "VBA macro"), "XlmMacro": ("Макрос Excel 4.0", "Excel 4.0 macro"),
            "ExternalImage": ("Внешнее изображение", "External image"), "ExternalTemplate": ("Внешний шаблон", "External template"),
            "ExternalLink": ("Внешняя ссылка", "External link"), "OleObject": ("Встроенный объект", "Embedded object"),
            "EncryptedDocument": ("Шифрование документа", "Document encryption"), "JavaScript": ("Сценарий JavaScript", "JavaScript code"),
            "UncPath": ("Сетевой путь", "Network path"), "DdeLink": ("Связь DDE", "DDE link"), "EquationEditor": ("Объект формулы", "Equation object")
        ]
        if let pair = map[kind] { return isRussian ? pair.0 : pair.1 }
        return kind.isEmpty ? (isRussian ? "Находка" : "Finding") : kind
    }

    private func formatLabel(_ format: String) -> String {
        switch format {
        case "Pdf": return "PDF"
        case "Svg": return "SVG"
        case "EncryptedOoxml": return isRussian ? "Зашифрованный Office" : "Encrypted Office"
        case "PlainText": return isRussian ? "Текст" : "Plain text"
        default: return format
        }
    }

    private func formattedBytes(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: max(0, bytes), countStyle: .binary)
    }
}
