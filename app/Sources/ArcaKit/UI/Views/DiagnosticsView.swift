// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// Technical diagnostics view displaying engine facts and running the built-in self-test.
public struct DiagnosticsView: View {
    @EnvironmentObject private var state: AppState
    @State private var engineFacts: EngineFacts?
    @State private var isLoadingInfo = false
    @State private var infoError: String?
    @State private var selfTestReport: SelfTestReport?
    @State private var isRunningSelfTest = false
    @State private var selfTestError: String?
    @State private var didCopyReport = false
    @State private var selfTestTask: Task<Void, Never>?
    @State private var copyFeedbackTask: Task<Void, Never>?

    private static let maxContentWidth: CGFloat = 720

    public init() {}

    public var body: some View {
        VStack(spacing: 0) {
            topBar
            ScrollView(.vertical, showsIndicators: true) {
                VStack(alignment: .leading, spacing: 24) {
                    engineInfoSection
                    selfTestSection
                    copyReportButton
                }
                .frame(maxWidth: Self.maxContentWidth, alignment: .leading)
                .padding(20)
                .frame(maxWidth: .infinity)
            }
        }
        .background(state.theme.background.ignoresSafeArea())
        .task { await loadEngineInfo() }
        .onDisappear {
            selfTestTask?.cancel()
            copyFeedbackTask?.cancel()
        }
    }

    // MARK: - Top Bar

    private var topBar: some View {
        HStack(spacing: 8) {
            Button {
                state.currentScreen = .idle
                ArcaHaptics.selection()
            } label: {
                HStack(spacing: 6) {
                    ArcaGlyph(.arrowLeft, size: 16, color: state.theme.accent)
                    Text(text("common.back")).font(.body.weight(.medium)).foregroundColor(state.theme.accent)
                }
                .frame(minWidth: 44, minHeight: 44, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(text("common.back"))

            Spacer(minLength: 8)
            Text(text("diagnostics.title"))
                .font(ArcaTheme.display(18))
                .foregroundColor(state.theme.textPrimary)
                .lineLimit(1)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 8)
            Color.clear.frame(width: 44, height: 44).accessibilityHidden(true)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 6)
        .background(state.theme.surface)
        .overlay(alignment: .bottom) { rowDivider }
    }

    // MARK: - Engine Info

    private var engineInfoSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            sectionHeading(isRussian ? "Сведения о движке" : "Engine details")
            cardContainer {
                if isLoadingInfo && engineFacts == nil {
                    statusMessageRow(isRussian ? "Загрузка сведений…" : "Loading details…", loading: true)
                } else if let error = infoError, engineFacts == nil {
                    statusMessageRow(error, color: state.theme.dangerColor, glyph: .error)
                } else if let f = engineFacts {
                    ForEach(Array(engineRows(for: f).enumerated()), id: \.offset) { index, row in
                        if index > 0 { rowDivider }
                        keyValueRow(row.0, row.1, mono: row.2, selectable: row.3)
                    }
                }
            }
        }
    }

    private func engineRows(for f: EngineFacts) -> [(String, String, Bool, Bool)] {
        [
            (isRussian ? "Приложение" : "Application", f.appName, false, false),
            (isRussian ? "Версия движка" : "Engine version", f.engine, true, false),
            ("ABI", String(f.abi), true, false),
            (isRussian ? "Платформа" : "Platform", "\(f.os) / \(f.arch)", true, false),
            (isRussian ? "Контрольная сумма модуля" : "Module checksum", f.guestSha256.isEmpty ? "—" : f.guestSha256, true, true),
            (isRussian ? "Макс. размер файла" : "Input limit", formatMiB(f.maxInputBytes), false, false),
            (isRussian ? "Лимит памяти" : "Memory limit", formatMiB(f.maxMemoryBytes), false, false)
        ]
    }

    // MARK: - Self-Test

    private var selfTestSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            sectionHeading(isRussian ? "Самопроверка" : "Self-test")
            Button(action: startSelfTest) {
                HStack(spacing: 10) {
                    if isRunningSelfTest { ProgressView().tint(state.theme.onAccent).accessibilityHidden(true) }
                    Text(text(isRunningSelfTest ? "diagnostics.self_test_running" : "diagnostics.self_test"))
                        .font(.body.weight(.semibold)).foregroundColor(state.theme.onAccent)
                }
                .frame(maxWidth: .infinity, minHeight: 48)
                .padding(.horizontal, 16)
                .background(isRunningSelfTest ? state.theme.accent.opacity(0.7) : state.theme.accent)
                .clipShape(RoundedRectangle(cornerRadius: 12))
            }
            .buttonStyle(.plain)
            .disabled(isRunningSelfTest)
            .accessibilityLabel(text(isRunningSelfTest ? "diagnostics.self_test_running" : "diagnostics.self_test"))

            if isRunningSelfTest || selfTestReport != nil || selfTestError != nil {
                cardContainer {
                    selfTestStatusRow
                    if let report = selfTestReport {
                        ForEach(report.steps) { step in
                            rowDivider
                            selfTestStepRow(step)
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var selfTestStatusRow: some View {
        if isRunningSelfTest {
            statusMessageRow(text("diagnostics.self_test_running"), loading: true)
        } else if let error = selfTestError {
            statusMessageRow(error, color: state.theme.dangerColor, glyph: .error)
        } else if let report = selfTestReport {
            statusMessageRow(
                text(report.isOk ? "diagnostics.self_test_ok" : "diagnostics.self_test_failed"),
                color: report.isOk ? state.theme.safeColor : state.theme.dangerColor,
                glyph: report.isOk ? .check : .error,
                bold: true
            )
        }
    }

    private func selfTestStepRow(_ step: SelfTestStep) -> some View {
        let color = step.isOk ? state.theme.safeColor : state.theme.dangerColor
        let statusLabel = step.isOk ? (isRussian ? "Пройдено" : "Passed") : (isRussian ? "Ошибка" : "Failed")
        let timingLabel = isRussian ? "\(step.durationMs) мс" : "\(step.durationMs) ms"

        return VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 10) {
                ArcaGlyph(step.isOk ? .check : .error, size: 14, color: color)
                    .padding(.top, 2)
                    .accessibilityHidden(true)
                Text(step.name)
                    .font(.subheadline.weight(.medium))
                    .foregroundColor(state.theme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                VStack(alignment: .trailing, spacing: 2) {
                    Text(statusLabel).font(.caption.weight(.semibold)).foregroundColor(color)
                    Text(timingLabel).font(.caption.monospaced()).foregroundColor(state.theme.textSecondary)
                }
                .fixedSize()
            }
            if !step.detail.isEmpty {
                Text(step.detail)
                    .font(.footnote)
                    .foregroundColor(state.theme.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.leading, 24)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .accessibilityElement(children: .combine)
    }

    // MARK: - Copy Report

    private var copyReportButton: some View {
        let canCopy = engineFacts != nil || selfTestReport != nil
        return Button(action: copyDiagnosticReport) {
            HStack(spacing: 8) {
                ArcaGlyph(didCopyReport ? .check : .copy, size: 16, color: state.theme.textPrimary).accessibilityHidden(true)
                Text(text(didCopyReport ? "common.copied" : "diagnostics.copy_report")).font(.body.weight(.medium)).foregroundColor(state.theme.textPrimary)
            }
            .frame(maxWidth: .infinity, minHeight: 44).padding(.horizontal, 16)
            .background(state.theme.surface).clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
        }
        .buttonStyle(.plain).disabled(!canCopy).opacity(canCopy ? 1.0 : 0.5)
        .accessibilityLabel(text(didCopyReport ? "common.copied" : "diagnostics.copy_report"))
    }

    private func cardContainer<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        VStack(spacing: 0, content: content)
            .background(state.theme.surface).clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
    }

    private func sectionHeading(_ title: String) -> some View {
        Text(title).font(.subheadline.weight(.semibold)).foregroundColor(state.theme.textSecondary).accessibilityAddTraits(.isHeader)
    }

    private func statusMessageRow(
        _ message: String,
        color: Color? = nil,
        glyph: ArcaGlyphKind? = nil,
        loading: Bool = false,
        bold: Bool = false
    ) -> some View {
        HStack(spacing: 10) {
            if loading {
                ProgressView().tint(state.theme.accent).accessibilityHidden(true)
            } else if let glyph {
                ArcaGlyph(glyph, size: 16, color: color ?? state.theme.textSecondary).accessibilityHidden(true)
            }
            Text(message)
                .font(.subheadline.weight(bold ? .semibold : .regular))
                .foregroundColor(color ?? state.theme.textSecondary)
            Spacer()
        }
        .padding(16)
        .accessibilityElement(children: .combine)
    }

    private func keyValueRow(_ key: String, _ value: String, mono: Bool = false, selectable: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(key).font(.caption).foregroundColor(state.theme.textSecondary)
            let label = Text(value)
                .font(mono ? .callout.monospaced() : .subheadline)
                .foregroundColor(state.theme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            if selectable { label.textSelection(.enabled) } else { label }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16).padding(.vertical, 12)
        .accessibilityElement(children: .combine)
    }

    private var rowDivider: some View { Rectangle().fill(state.theme.outline).frame(height: 1) }

    // MARK: - Actions

    private func loadEngineInfo() async {
        isLoadingInfo = true; infoError = nil
        let engine = state.engine
        do {
            let info = try await Task.detached(priority: .userInitiated) { try await engine.engineInfo() }.value
            guard !Task.isCancelled else { return }
            engineFacts = info
        } catch is CancellationError { return }
        catch let error as ArcaError {
            guard !Task.isCancelled else { return }
            infoError = error.errorDescription ?? fallbackLoadError
        } catch {
            guard !Task.isCancelled else { return }
            infoError = fallbackLoadError
        }
        isLoadingInfo = false
    }

    private func startSelfTest() {
        guard !isRunningSelfTest else { return }
        selfTestTask?.cancel()
        isRunningSelfTest = true; selfTestError = nil; selfTestReport = nil
        ArcaHaptics.selection()
        let engine = state.engine
        selfTestTask = Task {
            do {
                let report = try await Task.detached(priority: .userInitiated) { try await engine.selfTest() }.value
                guard !Task.isCancelled else { return }
                selfTestReport = report
            } catch is CancellationError { return }
            catch let error as ArcaError {
                guard !Task.isCancelled else { return }
                selfTestError = error.errorDescription ?? text("diagnostics.self_test_failed")
            } catch {
                guard !Task.isCancelled else { return }
                selfTestError = text("diagnostics.self_test_failed")
            }
            isRunningSelfTest = false
        }
    }

    private func copyDiagnosticReport() {
        SafeClipboard.copy(buildReportText())
        didCopyReport = true
        ArcaHaptics.selection()
        copyFeedbackTask?.cancel()
        copyFeedbackTask = Task {
            try? await Task.sleep(nanoseconds: 2_000_000_000)
            guard !Task.isCancelled else { return }
            didCopyReport = false
        }
    }

    private func buildReportText() -> String {
        var lines = ["Arca Diagnostics"]
        if let f = engineFacts {
            lines += [
                "App: \(f.appName)",
                "Engine: \(f.engine)",
                "ABI: \(f.abi)",
                "Platform: \(f.os) / \(f.arch)",
                "Module SHA-256: \(f.guestSha256)",
                "Input limit: \(formatMiB(f.maxInputBytes))",
                "Memory limit: \(formatMiB(f.maxMemoryBytes))"
            ]
        }
        if let r = selfTestReport {
            lines.append("Self-test: \(r.isOk ? "PASSED" : "FAILED")")
            if !r.guestSha256.isEmpty { lines.append("Tested module SHA-256: \(r.guestSha256)") }
            for step in r.steps {
                let detail = step.detail.isEmpty ? "" : " - \(step.detail)"
                lines.append("[\(step.isOk ? "PASS" : "FAIL")] \(step.name) (\(step.durationMs) ms)\(detail)")
            }
        }
        return lines.joined(separator: "\n")
    }

    private func formatMiB(_ bytes: Int64) -> String {
        guard bytes > 0 else { return "—" }
        let mib = Double(bytes) / Double(1 << 20)
        return isRussian ? String(format: "%.0f МиБ", mib) : String(format: "%.0f MiB", mib)
    }

    private var fallbackLoadError: String {
        isRussian ? "Не удалось получить сведения." : "Could not load engine details."
    }

    private func text(_ key: String) -> String { ArcaStrings.text(key, language: state.appLanguage) }

    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.current.language.languageCode?.identifier == "ru"
        }
    }
}
