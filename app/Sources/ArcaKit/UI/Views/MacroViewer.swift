// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// Safe read-only viewer for inspected macro source code and static behavior notes.
public struct MacroViewer: View {
    public let macro: MacroModule
    @EnvironmentObject private var state: AppState
    @Environment(\.dismiss) private var dismiss

    @State private var didCopySource = false
    @State private var copyResetTask: Task<Void, Never>?

    public init(macro: MacroModule) {
        self.macro = macro
    }

    public var body: some View {
        ZStack {
            state.theme.background.ignoresSafeArea()
            VStack(spacing: 0) {
                header
                ScrollView(.vertical, showsIndicators: true) {
                    VStack(alignment: .leading, spacing: 16) {
                        if let explain = macro.explain {
                            explanationSections(explain)
                        } else {
                            intentSection
                        }
                        if !macro.autoExec.isEmpty || !macro.suspicious.isEmpty {
                            indicatorsSection
                        }
                        sourceSection
                    }
                    .padding(20)
                }
            }
        }
        .onDisappear {
            copyResetTask?.cancel()
            copyResetTask = nil
        }
    }

    // MARK: - Header

    private var header: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text(macro.name.isEmpty ? label("Макрос", "Macro") : macro.name)
                    .font(.headline.weight(.semibold))
                    .foregroundColor(state.theme.textPrimary)
                    .lineLimit(2)
                    .accessibilityAddTraits(.isHeader)
                Text(subtitleText)
                    .font(.footnote)
                    .foregroundColor(state.theme.textSecondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            Button {
                dismiss()
            } label: {
                ArcaGlyph(.close, size: 18, color: state.theme.textSecondary)
                    .frame(minWidth: 44, minHeight: 44)
                    .background(state.theme.surfaceSecondary)
                    .clipShape(Circle())
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(ArcaStrings.text("common.close", language: state.appLanguage))
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 12)
        .background(state.theme.surface)
        .overlay(alignment: .bottom) {
            Rectangle().fill(state.theme.outline).frame(height: 1)
        }
    }

    private var subtitleText: String {
        let base = label("Изолированный исходный код", "Isolated source code")
        return macro.language.isEmpty ? base : "\(base) · \(macro.language)"
    }

    // MARK: - Static Explanation

    private func explanationSections(_ explain: MacroExplain) -> some View {
        let tone = explainColor(explain.verdict)
        return VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 10) {
                sectionTitle(label("Что это и к чему может привести", "What it is and what it may do"))
                StatusChip(text: localized(explain.title), color: tone, monospaced: false)
                Text(localized(explain.summary)).font(.subheadline).foregroundColor(state.theme.textPrimary).fixedSize(horizontal: false, vertical: true)
                Text(MacroBehaviorText.safeHere).font(.footnote).foregroundColor(state.theme.textSecondary).fixedSize(horizontal: false, vertical: true)
            }
            .card(state.theme)

            if !explain.steps.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    sectionTitle(label("Пошаговый разбор (без запуска)", "Step-by-step trace (without running)"))
                    ForEach(Array(explain.steps.enumerated()), id: \.offset) { index, step in
                        HStack(alignment: .top, spacing: 8) {
                            Text("\(index + 1).").font(.footnote.weight(.semibold).monospacedDigit()).foregroundColor(state.theme.accent).frame(minWidth: 20, alignment: .leading)
                            Text(localized(step)).font(.footnote).foregroundColor(state.theme.textPrimary).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
                .card(state.theme)
            }

            if !explain.iocs.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    sectionTitle(label("Адреса, пути и вызовы", "Addresses, paths and calls"))
                    ForEach(explain.iocs) { ioc in
                        HStack(alignment: .top, spacing: 8) {
                            StatusChip(text: iocLabel(ioc.kind), color: tone, monospaced: false)
                            Text(ioc.value).font(.system(size: 12, weight: .regular, design: .monospaced)).foregroundColor(state.theme.textPrimary).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
                .card(state.theme)
            }
        }
    }

    // MARK: - Behavior Breakdown Fallback

    private var intentSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            StatusChip(text: MacroBehaviorText.title(intent: macro.intent), color: intentColor(macro.intent), monospaced: false)
            Text(MacroBehaviorText.summary(intent: macro.intent))
                .font(.subheadline)
                .foregroundColor(state.theme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)

            if !macro.behaviors.isEmpty {
                Divider().background(state.theme.outline).padding(.vertical, 2)
                sectionTitle(label("Что он делает", "What it does"))
                ForEach(macro.behaviors) { behavior in
                    VStack(alignment: .leading, spacing: 3) {
                        Text(MacroBehaviorText.text(kind: behavior.kind))
                            .font(.subheadline.weight(.medium))
                            .foregroundColor(state.theme.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(MacroBehaviorText.place(module: macro.name, procedure: behavior.proc))
                            .font(.caption)
                            .foregroundColor(state.theme.textSecondary)
                        if !behavior.detail.isEmpty {
                            Text(behavior.detail)
                                .font(.system(size: 12, weight: .regular, design: .monospaced))
                                .foregroundColor(state.theme.textPrimary)
                                .padding(.top, 2)
                                .fixedSize(horizontal: false, vertical: true)
                                .textSelection(.enabled)
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
            }

            Divider().background(state.theme.outline).padding(.vertical, 2)
            Text(MacroBehaviorText.safeHere)
                .font(.footnote)
                .foregroundColor(state.theme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            Text(MacroBehaviorText.readingNote)
                .font(.caption)
                .foregroundColor(state.theme.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .card(state.theme)
    }

    // MARK: - Indicators

    private var indicatorsSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            if !macro.autoExec.isEmpty {
                indicatorGroup(title: label("Точки автозапуска", "Auto-run entry points"), items: macro.autoExec, color: state.theme.dangerColor)
            }
            if !macro.suspicious.isEmpty {
                indicatorGroup(title: label("Подозрительные вызовы", "Suspicious calls"), items: macro.suspicious, color: state.theme.warnColor)
            }
        }
        .card(state.theme)
    }

    private func indicatorGroup(title: String, items: [String], color: Color) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            sectionTitle(title, color: color)
            FlowLayout(spacing: 6) {
                ForEach(items, id: \.self) { item in
                    StatusChip(text: item, color: color, monospaced: true)
                }
            }
        }
    }

    // MARK: - Source Code

    private var sourceSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                sectionTitle(label("Исходный код", "Source code"))
                Spacer(minLength: 8)
                if !macro.source.isEmpty {
                    copySourceButton
                }
            }

            if macro.truncated {
                HStack(alignment: .top, spacing: 8) {
                    ArcaGlyph(.warning, size: 15, color: state.theme.warnColor)
                        .accessibilityHidden(true)
                    Text(label(
                        "Исходный код обрезан по лимиту безопасности; показана только прочитанная часть.",
                        "Source code exceeded the safety limit; only the portion read is shown."
                    ))
                    .font(.caption)
                    .foregroundColor(state.theme.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(state.theme.surfaceSecondary)
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .accessibilityElement(children: .combine)
            }

            if macro.source.isEmpty {
                Text(label("Исходный код пуст.", "Source code is empty."))
                    .font(.footnote)
                    .foregroundColor(state.theme.textSecondary)
                    .card(state.theme)
            } else {
                ScrollView([.horizontal, .vertical], showsIndicators: true) {
                    Text(macro.source)
                        .font(.system(size: 12, weight: .regular, design: .monospaced))
                        .foregroundColor(state.theme.textPrimary)
                        .lineSpacing(3)
                        .fixedSize(horizontal: true, vertical: true)
                        .textSelection(.enabled)
                        .padding(14)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(minHeight: 160, maxHeight: 460)
                .background(state.theme.surface)
                .clipShape(RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
                .accessibilityLabel(label("Текст исходного кода макроса", "Macro source code text"))
            }
        }
    }

    private var copySourceButton: some View {
        let title = ArcaStrings.text(didCopySource ? "common.copied" : "common.copy", language: state.appLanguage)
        let color = didCopySource ? state.theme.safeColor : state.theme.accent
        return Button {
            SafeClipboard.copy(macro.source)
            ArcaHaptics.selection()
            didCopySource = true
            copyResetTask?.cancel()
            copyResetTask = Task { @MainActor in
                try? await Task.sleep(nanoseconds: 1_500_000_000)
                guard !Task.isCancelled else { return }
                didCopySource = false
            }
        } label: {
            HStack(spacing: 6) {
                ArcaGlyph(didCopySource ? .check : .copy, size: 15, color: color).accessibilityHidden(true)
                Text(title).font(.footnote.weight(.semibold)).foregroundColor(color)
            }
            .padding(.horizontal, 12)
            .frame(minWidth: 44, minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(didCopySource ? title : label("Копировать исходный код", "Copy source code"))
    }

    // MARK: - Helpers

    private func sectionTitle(_ text: String, color: Color? = nil) -> some View {
        Text(text)
            .font(.footnote.weight(.semibold))
            .foregroundColor(color ?? state.theme.textSecondary)
            .accessibilityAddTraits(.isHeader)
    }

    private func explainColor(_ verdict: String) -> Color {
        switch verdict {
        case "Harmless": return state.theme.unknownColor
        case "Hostile": return state.theme.dangerColor
        default: return state.theme.warnColor
        }
    }

    private func intentColor(_ intent: String) -> Color {
        switch intent {
        case "Benign": return state.theme.unknownColor
        case "Malicious": return state.theme.dangerColor
        default: return state.theme.warnColor
        }
    }

    private func iocLabel(_ kind: String) -> String {
        switch kind {
        case "Url": return "URL"
        case "Unc": return "UNC"
        case "Call": return "API"
        default: return "IOC"
        }
    }

    private func localized(_ value: LocalText) -> String {
        let primary = isRussian ? value.ru : value.en
        return primary.isEmpty ? (isRussian ? value.en : value.ru) : primary
    }

    private func label(_ ru: String, _ en: String) -> String { isRussian ? ru : en }

    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.current.language.languageCode?.identifier == "ru"
        }
    }
}

private struct StatusChip: View {
    let text: String
    let color: Color
    let monospaced: Bool

    var body: some View {
        Text(text)
            .font(monospaced ? .system(size: 12, weight: .medium, design: .monospaced) : .caption.weight(.semibold))
            .foregroundColor(color)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(color.opacity(0.12))
            .clipShape(RoundedRectangle(cornerRadius: 6))
    }
}

private struct FlowLayout: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 0
        var (x, y, rowH): (CGFloat, CGFloat, CGFloat) = (0, 0, 0)
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x + size.width > width && x > 0 { x = 0; y += rowH + spacing; rowH = 0 }
            rowH = max(rowH, size.height)
            x += size.width + spacing
        }
        return CGSize(width: width, height: y + rowH)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var (x, y, rowH): (CGFloat, CGFloat, CGFloat) = (bounds.minX, bounds.minY, 0)
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x + size.width > bounds.maxX && x > bounds.minX { x = bounds.minX; y += rowH + spacing; rowH = 0 }
            subview.place(at: CGPoint(x: x, y: y), proposal: .unspecified)
            rowH = max(rowH, size.height)
            x += size.width + spacing
        }
    }
}

private extension View {
    func card(_ theme: ArcaTheme) -> some View {
        self.padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(theme.surface)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(theme.outline, lineWidth: 1))
    }
}
