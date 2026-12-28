// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// In-document search bar with debounced live matching, hit navigation, and match-only filtering.
struct DocumentSearchBar: View {
    @Binding var query: String
    let hitCount: Int
    let currentHitIndex: Int
    @Binding var onlyMatches: Bool
    let showOnlyMatches: Bool
    let onSubmit: () -> Void
    let onStep: (Int) -> Void
    let onClose: () -> Void

    @EnvironmentObject private var state: AppState
    @FocusState private var isInputFocused: Bool
    @State private var lastSubmittedQuery: String?

    private static let debounceNanoseconds: UInt64 = 220_000_000

    init(
        query: Binding<String>,
        hitCount: Int,
        currentHitIndex: Int,
        onlyMatches: Binding<Bool>,
        showOnlyMatches: Bool,
        onSubmit: @escaping () -> Void,
        onStep: @escaping (Int) -> Void,
        onClose: @escaping () -> Void
    ) {
        self._query = query
        self.hitCount = hitCount
        self.currentHitIndex = currentHitIndex
        self._onlyMatches = onlyMatches
        self.showOnlyMatches = showOnlyMatches
        self.onSubmit = onSubmit
        self.onStep = onStep
        self.onClose = onClose
    }

    var body: some View {
        VStack(spacing: 0) {
            VStack(spacing: 4) {
                inputRow
                controlsRow
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(state.theme.surface)

            Rectangle().fill(state.theme.outline).frame(height: 1).accessibilityHidden(true)
        }
        .onAppear { isInputFocused = true }
        .task(id: query) {
            let current = query
            if current.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                let hadQuery = lastSubmittedQuery.map { !$0.isEmpty } ?? false
                lastSubmittedQuery = ""
                if hadQuery { onSubmit() }
                return
            }
            guard lastSubmittedQuery != current else { return }
            do { try await Task.sleep(nanoseconds: Self.debounceNanoseconds) } catch { return }
            guard !Task.isCancelled else { return }
            lastSubmittedQuery = current
            onSubmit()
        }
    }

    // MARK: - Rows

    private var inputRow: some View {
        HStack(spacing: 6) {
            HStack(spacing: 8) {
                ArcaGlyph(.search, size: 16, color: state.theme.textSecondary).accessibilityHidden(true)
                TextField(text("preview.search_placeholder"), text: $query)
                    .textFieldStyle(.plain)
                    .font(.body)
                    .foregroundColor(state.theme.textPrimary)
                    .submitLabel(.search)
                    .autocorrectionDisabled(true)
                    .searchInputAutocapitalization()
                    .focused($isInputFocused)
                    .onSubmit(submitNow)
                    .accessibilityLabel(text("preview.search_placeholder"))

                if !query.isEmpty {
                    Button {
                        query = ""
                        ArcaHaptics.selection()
                    } label: {
                        ArcaGlyph(.close, size: 12, color: state.theme.textSecondary)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(isRussian ? "Очистить поиск" : "Clear search")
                }
            }
            .padding(.leading, 10)
            .padding(.trailing, query.isEmpty ? 10 : 0)
            .frame(minHeight: 44)
            .background(state.theme.surfaceSecondary)
            .clipShape(RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(
                isInputFocused ? state.theme.accent : state.theme.outline, lineWidth: 1))

            Button {
                ArcaHaptics.selection()
                onClose()
            } label: {
                ArcaGlyph(.close, size: 18, color: state.theme.textPrimary)
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(text("common.close"))
        }
    }

    private var controlsRow: some View {
        HStack(spacing: 6) {
            Text(hitCounterText)
                .font(.caption.monospacedDigit().weight(.medium))
                .foregroundColor(hitCount > 0 ? state.theme.textPrimary : state.theme.textSecondary)
                .lineLimit(1)
                .padding(.horizontal, 4)
                .accessibilityLabel(hitCounterAccessibilityLabel)
                .accessibilityAddTraits(.updatesFrequently)

            if showOnlyMatches || onlyMatches {
                onlyMatchesChip
            }

            Spacer(minLength: 4)
            stepButton(.chevronUp, delta: -1, label: isRussian ? "Предыдущее совпадение" : "Previous match")
            stepButton(.chevronDown, delta: 1, label: isRussian ? "Следующее совпадение" : "Next match")
        }
    }

    // MARK: - Subviews

    private var onlyMatchesChip: some View {
        let active = onlyMatches
        return Button {
            onlyMatches.toggle()
            ArcaHaptics.selection()
        } label: {
            Text(text("preview.only_matches"))
                .font(.caption.weight(active ? .semibold : .medium))
                .foregroundColor(active ? state.theme.accent : state.theme.textSecondary)
                .lineLimit(1)
                .padding(.horizontal, 12)
                .frame(minHeight: 34)
                .background(active ? state.theme.accent.opacity(state.theme.isDark ? 0.22 : 0.14) : state.theme.surfaceSecondary)
                .clipShape(Capsule())
                .overlay(Capsule().strokeBorder(active ? state.theme.accent : state.theme.outline, lineWidth: 1))
                .frame(minHeight: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(text("preview.only_matches"))
        .accessibilityAddTraits(active ? [.isButton, .isSelected] : [.isButton])
    }

    private func stepButton(_ glyph: ArcaGlyphKind, delta: Int, label: String) -> some View {
        let enabled = hitCount > 0
        return Button {
            guard enabled else { return }
            ArcaHaptics.selection()
            onStep(delta)
        } label: {
            ArcaGlyph(glyph, size: 16, color: enabled ? state.theme.textPrimary : state.theme.textSecondary.opacity(0.45))
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .accessibilityLabel(label)
    }

    // MARK: - Helpers

    private func submitNow() {
        lastSubmittedQuery = query
        onSubmit()
    }

    private var displayHitIndex: Int { min(max(currentHitIndex, 0), max(0, hitCount - 1)) + 1 }

    private var hitCounterText: String {
        hitCount > 0 ? "\(displayHitIndex) / \(hitCount)" : "0"
    }

    private var hitCounterAccessibilityLabel: String {
        guard hitCount > 0 else { return isRussian ? "Совпадений: 0" : "0 matches" }
        return isRussian ? "Совпадение \(displayHitIndex) из \(hitCount)" : "Match \(displayHitIndex) of \(hitCount)"
    }

    private func text(_ key: String) -> String { ArcaStrings.text(key, language: state.appLanguage) }

    private var isRussian: Bool {
        switch state.appLanguage {
        case .russian: return true
        case .english: return false
        case .system: return Locale.preferredLanguages.first?.hasPrefix("ru") ?? false
        }
    }
}

private extension View {
    @ViewBuilder
    func searchInputAutocapitalization() -> some View {
        #if os(iOS)
        self.textInputAutocapitalization(.never)
        #else
        self
        #endif
    }
}
