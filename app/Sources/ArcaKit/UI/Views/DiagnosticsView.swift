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
            (
                text("diagnostics.app_version", fallback: isRussian ? "Версия приложения" : "App version"),
                appVersionLine(fallbackName: f.appName),
                true,
                false
            ),
            (
                text("diagnostics.sandbox_version", fallback: isRussian ? "Движок и песочница" : "Engine and sandbox"),
                engineVersionLine(f),
                true,
                false
            ),
            (isRussian ? "Платформа" : "Platform", "\(f.os) / \(f.arch)", true, false),
            (isRussian ? "Контрольная сумма модуля" : "Module checksum", f.guestSha256.isEmpty ? "—" : f.guestSha256, true, true),
            (
                text("diagnostics.isolation", fallback: isRussian ? "Изоляция" : "Isolation"),
                text("diagnostics.isolation_value", fallback: "W^X zero-import Wasm interpreter"),
                false,
                false
            ),
            (
                text("diagnostics.permissions", fallback: isRussian ? "Сеть и разрешения" : "Network permissions"),
                text("diagnostics.permissions_value", fallback: isRussian ? "0 сетевых API" : "0 network APIs"),
                false,
                false
            ),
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
            let stats = selfTestStats(report)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 10) {
                    ArcaGlyph(
                        report.isOk ? .check : .error,
                        size: 16,
                        color: report.isOk ? state.theme.safeColor : state.theme.dangerColor
                    )
                    .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(text(report.isOk ? "diagnostics.self_test_ok" : "diagnostics.self_test_failed"))
                            .font(.subheadline.weight(.semibold))
                            .foregroundColor(report.isOk ? state.theme.safeColor : state.theme.dangerColor)
                        Text(selfTestSummaryText(passed: stats.passed, total: stats.total, totalMs: stats.totalMs))
                            .font(.caption.monospacedDigit())
                            .foregroundColor(state.theme.textSecondary)
                    }
                    Spacer()
                }
            }
            .padding(16)
            .accessibilityElement(children: .combine)
        }
    }

    private func selfTestStepRow(_ step: SelfTestStep) -> some View {
        let color = step.isOk ? state.theme.safeColor : state.theme.dangerColor
        let title = selfTestStepTitle(step.name)
        let statusLabel = step.isOk ? (isRussian ? "Пройдено" : "Passed") : (isRussian ? "Ошибка" : "Failed")
        let timingLabel = isRussian ? "\(step.durationMs) мс" : "\(step.durationMs) ms"

        return VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 10) {
                ArcaGlyph(step.isOk ? .check : .error, size: 14, color: color)
                    .padding(.top, 2)
                    .accessibilityHidden(true)
                Text(title)
                    .font(.subheadline.weight(.medium))
                    .foregroundColor(step.isOk ? state.theme.textPrimary : state.theme.dangerColor)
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
                    .foregroundColor(step.isOk ? state.theme.textSecondary : state.theme.dangerColor)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.leading, 24)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .accessibilityElement(children: .combine)
    }

    private func selfTestStepTitle(_ id: String) -> String {
        switch id {
        case "guest_integrity",
             "ooxml_tracker_scan",
             "pdf_active_neutralize",
             "disguised_exec_reject",
             "mms_media_inspect",
             "preview_extract",
             "sanitize_verify",
             "isolation_cleanup":
            return text("diagnostics.step.\(id)", fallback: id)
        default:
            return id
        }
    }

    private func selfTestStats(_ report: SelfTestReport) -> (passed: Int, total: Int, totalMs: Int64) {
        var passed = 0
        var totalMs: Int64 = 0
        for step in report.steps {
            if step.isOk { passed += 1 }
            if step.durationMs > 0 { totalMs += step.durationMs }
        }
        return (passed, report.steps.count, totalMs)
    }

    private func selfTestSummaryText(passed: Int, total: Int, totalMs: Int64) -> String {
        let key = "diagnostics.selftest_summary"
        if ArcaStrings.text(key, language: state.appLanguage) != key {
            return ArcaStrings.format(
                key,
                language: state.appLanguage,
                Int32(clamping: passed),
                Int32(clamping: total),
                Int32(clamping: totalMs)
            )
        }
        return isRussian
            ? "\(passed) / \(total) · \(totalMs) мс"
            : "\(passed) / \(total) · \(totalMs) ms"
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
        let isolation = text("diagnostics.isolation_value", fallback: "W^X zero-import Wasm interpreter")
        let permissions = text("diagnostics.permissions_value", fallback: "0 network APIs")
        if let f = engineFacts {
            lines += [
                "App: \(appVersionLine(fallbackName: f.appName))",
                "Engine: \(engineVersionLine(f))",
                "Sandbox: \(f.sandboxVersion.isEmpty ? "—" : f.sandboxVersion)",
                "ABI: \(f.abi)",
                "Platform: \(f.os) / \(f.arch)",
                "Module SHA-256: \(f.guestSha256)",
                "Isolation: \(isolation)",
                "Permissions: \(permissions)",
                "Input limit: \(formatMiB(f.maxInputBytes))",
                "Memory limit: \(formatMiB(f.maxMemoryBytes))"
            ]
        } else {
            lines += [
                "App: \(appVersionLine(fallbackName: "Arca"))",
                "Isolation: \(isolation)",
                "Permissions: \(permissions)"
            ]
        }
        if let r = selfTestReport {
            let stats = selfTestStats(r)
            lines.append("Self-test: \(r.isOk ? "PASSED" : "FAILED") (\(stats.passed)/\(stats.total), \(stats.totalMs) ms)")
            if !r.guestSha256.isEmpty { lines.append("Tested module SHA-256: \(r.guestSha256)") }
            for step in r.steps {
                let detail = step.detail.isEmpty ? "" : " - \(step.detail)"
                lines.append("[\(step.isOk ? "PASS" : "FAIL")] \(step.name) (\(step.durationMs) ms)\(detail)")
            }
        }
        return lines.joined(separator: "\n")
    }

    private func appVersionLine(fallbackName: String) -> String {
        let short = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String
        let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String
        let baseName = fallbackName.isEmpty ? "Arca" : fallbackName
        switch (short, build) {
        case let (s?, b?) where !s.isEmpty && !b.isEmpty:
            return "\(baseName) \(s) (\(b))"
        case let (s?, _) where !s.isEmpty:
            return "\(baseName) \(s)"
        case let (_, b?) where !b.isEmpty:
            return "\(baseName) (\(b))"
        default:
            return baseName
        }
    }

    private func engineVersionLine(_ f: EngineFacts) -> String {
        let sandbox = f.sandboxVersion.trimmingCharacters(in: .whitespacesAndNewlines)
        if sandbox.isEmpty {
            return "\(f.engine) (ABI \(f.abi))"
        }
        return "\(f.engine) · sandbox \(sandbox) (ABI \(f.abi))"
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

    private func text(_ key: String, fallback: String) -> String {
        let resolved = ArcaStrings.text(key, language: state.appLanguage)
        return resolved == key ? fallback : resolved
    }

    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.current.language.languageCode?.identifier == "ru"
        }
    }
}
