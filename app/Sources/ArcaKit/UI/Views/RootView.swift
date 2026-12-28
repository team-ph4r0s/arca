// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI

/// Root navigation coordinator of the Arca viewer.
public struct RootView: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var lastScreenWasViewer = false
    @State private var pagesOpenedFromViewer = false

    public init() {}

    public var body: some View {
        ZStack {
            state.theme.background.ignoresSafeArea()
            screenContent
        }
        .animation(reduceMotion ? nil : .arcaSpring, value: state.currentScreen)
        .onAppear {
            state.updateSystemColorScheme(colorScheme)
            if case .viewer = state.currentScreen { lastScreenWasViewer = true }
        }
        .onChange(of: colorScheme) { next in
            state.updateSystemColorScheme(next)
        }
        .onChange(of: state.currentScreen) { next in
            switch next {
            case .viewer:
                lastScreenWasViewer = true
            case .pages:
                pagesOpenedFromViewer = lastScreenWasViewer
            case .idle, .scanning, .report:
                lastScreenWasViewer = false
                pagesOpenedFromViewer = false
            case .settings, .diagnostics, .licenses, .about:
                break
            }
        }
        .preferredColorScheme(state.preferredColorScheme)
        .tint(state.theme.accent)
        .alert(
            text(state.passwordWasWrong ? "scan.password_wrong" : "scan.password_title"),
            isPresented: $state.isPasswordPromptVisible
        ) {
            SecureField(text("scan.password_hint"), text: $state.passwordInput)
            Button(text("scan.password_unlock")) { state.submitPassword() }
            Button(text("common.cancel"), role: .cancel) { state.closeDocument() }
        } message: {
            Text(text("scan.note"))
        }
        .alert(text("scan.decrypted_title"), isPresented: $state.isDecryptedCopyConsentVisible) {
            Button(text("scan.decrypted_confirm"), role: .destructive) {
                state.sanitizeCurrentDocument(allowDecryptedCopy: true)
            }
            Button(text("common.cancel"), role: .cancel) {}
        } message: {
            Text(text("scan.decrypted_body"))
        }
        .alert(
            text("scan.error_title"),
            isPresented: Binding(get: { state.activeError != nil }, set: { if !$0 { state.activeError = nil } })
        ) {
            Button(text("common.ok"), role: .cancel) {}
        } message: {
            Text(state.activeError?.errorDescription ?? "")
        }
        .sheet(item: $state.inspectedMacro) { macro in
            MacroViewer(macro: macro).environmentObject(state)
        }
        .sheet(item: Binding(
            get: { state.sanitizedDocument.map(IdentifiableSanitized.init) },
            set: { state.sanitizedDocument = $0?.doc }
        )) { wrapper in
            SanitizeSheet(sanitized: wrapper.doc).environmentObject(state)
        }
        .modifier(ImageViewerPresentation(image: $state.inspectedImage, state: state))
    }

    @ViewBuilder
    private var screenContent: some View {
        switch state.currentScreen {
        case .idle:
            DropZoneView().environmentObject(state).transition(fadeTransition)
        case .scanning(let fileName):
            ScanningView(fileName: fileName).environmentObject(state).transition(fadeTransition)
        case .report(let report, let diagnostics):
            XRayReportView(report: report, diagnostics: diagnostics).environmentObject(state).transition(pushTransition)
        case .viewer(let report, let meta, let diagnostics):
            DocumentViewer(report: report, meta: meta, diagnostics: diagnostics)
                .environmentObject(state)
                .transition(pushTransition)
        case .pages(let report, let diagnostics):
            PagesScreenView(
                report: report,
                diagnostics: diagnostics,
                openedFromViewer: pagesOpenedFromViewer
            )
            .environmentObject(state)
            .transition(pushTransition)
        case .about:
            AboutPassportView().environmentObject(state).transition(modalTransition)
        case .settings:
            SettingsView()
                .environmentObject(state)
                .transition(modalTransition)
        case .diagnostics:
            DiagnosticsView()
                .environmentObject(state)
                .transition(modalTransition)
        case .licenses:
            LicensesView()
                .environmentObject(state)
                .transition(modalTransition)
        }
    }

    private func text(_ key: String) -> String {
        ArcaStrings.text(key, language: state.appLanguage)
    }

    private var fadeTransition: AnyTransition {
        reduceMotion ? .identity : .opacity
    }

    private var pushTransition: AnyTransition {
        reduceMotion ? .identity : .asymmetric(insertion: .move(edge: .trailing), removal: .move(edge: .leading))
    }

    private var modalTransition: AnyTransition {
        reduceMotion ? .identity : .move(edge: .bottom)
    }
}

private struct ScanningView: View {
    let fileName: String
    @EnvironmentObject private var state: AppState

    var body: some View {
        VStack(spacing: 20) {
            ProgressView().controlSize(.large).tint(state.theme.accent).accessibilityHidden(true)
            VStack(spacing: 8) {
                Text(ArcaStrings.text("scan.title", language: state.appLanguage))
                    .font(ArcaTheme.display(22))
                    .foregroundColor(state.theme.textPrimary)
                    .multilineTextAlignment(.center)
                    .accessibilityAddTraits(.isHeader)
                Text(fileName)
                    .font(.callout.monospaced())
                    .foregroundColor(state.theme.textPrimary)
                    .lineLimit(2)
                    .truncationMode(.middle)
                    .multilineTextAlignment(.center)
                Text(ArcaStrings.text("scan.note", language: state.appLanguage))
                    .font(.footnote)
                    .foregroundColor(state.theme.textSecondary)
                    .multilineTextAlignment(.center)
                    .padding(.top, 4)
            }
            Button(role: .cancel) { state.closeDocument() } label: {
                Text(ArcaStrings.text("scan.cancel", language: state.appLanguage))
                    .font(.body.weight(.medium))
                    .foregroundColor(state.theme.textPrimary)
                    .frame(minWidth: 120, minHeight: 44)
                    .padding(.horizontal, 16)
                    .background(state.theme.surface)
                    .clipShape(RoundedRectangle(cornerRadius: 12))
                    .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(state.theme.outline, lineWidth: 1))
                    .contentShape(RoundedRectangle(cornerRadius: 12))
            }
            .buttonStyle(.plain)
            .padding(.top, 8)
            .accessibilityLabel(ArcaStrings.text("scan.cancel", language: state.appLanguage))
        }
        .frame(maxWidth: 420)
        .padding(.horizontal, 28)
    }
}

private struct PagesScreenView: View {
    let report: Report
    let diagnostics: RunDiagnostics
    let openedFromViewer: Bool
    @EnvironmentObject private var state: AppState

    private var isSlides: Bool { Capabilities.isPresentation(report.format) }

    var body: some View {
        VStack(spacing: 0) {
            ScreenHeader(
                title: ArcaStrings.text(isSlides ? "pages.slides_title" : "pages.title", language: state.appLanguage)
            ) {
                if openedFromViewer {
                    state.backToViewer(report: report, diagnostics: diagnostics)
                } else {
                    state.currentScreen = .report(report: report, diagnostics: diagnostics)
                    ArcaHaptics.selection()
                }
            }
            PageCanvasView(
                onBackToText: {
                    state.backToViewer(report: report, diagnostics: diagnostics)
                },
                isSlides: isSlides
            )
            .environmentObject(state)
        }
    }
}

private struct ScreenHeader: View {
    let title: String
    let backAction: () -> Void
    @EnvironmentObject private var state: AppState

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Button(action: backAction) {
                    HStack(spacing: 6) {
                        ArcaGlyph(.arrowLeft, size: 16, color: state.theme.accent)
                            .accessibilityHidden(true)
                        Text(ArcaStrings.text("common.back", language: state.appLanguage))
                            .font(.body.weight(.medium))
                            .foregroundColor(state.theme.accent)
                    }
                    .frame(minWidth: 44, minHeight: 44, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(ArcaStrings.text("common.back", language: state.appLanguage))
                Spacer(minLength: 8)
                Text(title)
                    .font(.headline)
                    .foregroundColor(state.theme.textPrimary)
                    .lineLimit(1)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 8)
                Color.clear.frame(width: 44, height: 44).accessibilityHidden(true)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 6)
            .background(state.theme.surface)
            state.theme.outline.frame(height: 1)
        }
    }
}

private struct ImageViewerPresentation: ViewModifier {
    @Binding var image: DecodedImage?
    let state: AppState

    func body(content: Content) -> some View {
        let binding = Binding<IdentifiableImage?>(
            get: { image.map(IdentifiableImage.init) },
            set: { image = $0?.image }
        )
        #if os(iOS) || os(tvOS) || os(watchOS)
        content.fullScreenCover(item: binding) { wrapper in
            ImageViewer(image: wrapper.image).environmentObject(state)
        }
        #else
        content.sheet(item: binding) { wrapper in
            ImageViewer(image: wrapper.image).environmentObject(state)
        }
        #endif
    }
}

private struct IdentifiableImage: Identifiable {
    var id: String { image.facts.format + "\(image.facts.width)x\(image.facts.height)" }
    let image: DecodedImage
}

private struct IdentifiableSanitized: Identifiable {
    var id: String { doc.info.verification.sha256 }
    let doc: SanitizedDocument
}
