// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

import SwiftUI
#if canImport(UIKit)
import Combine
import UIKit
#endif

/// The scene of the Arca document viewer.
///
/// The app target (`app/App/ArcaAppMain.swift`) owns the `@main` entry point and shows this scene;
/// the entry point is not in this library so that it stays linkable into tests and other hosts.
@MainActor
public struct ArcaScene: Scene {
    @StateObject private var state = AppState()
    @Environment(\.scenePhase) private var scenePhase

    public init() {}

    public var body: some Scene {
        WindowGroup {
            ZStack {
                RootView()
                    .environmentObject(state)

                if scenePhase != .active && state.screenProtection {
                    privacyVeil
                }
            }
            .onOpenURL { url in
                // Handles "Open with Arca" from Files, Mail, AirDrop, Telegram
                state.openDocument(from: url)
            }
            .task {
                await state.preloadIfNeeded()
            }
            #if canImport(UIKit)
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
                state.trimMemory()
            }
            #endif
        }
    }

    private var privacyVeil: some View {
        ZStack {
            state.theme.background.ignoresSafeArea()
            ArcaGlyph(.lock, size: 40, color: state.theme.textSecondary)
        }
        .accessibilityElement(children: .ignore)
        .allowsHitTesting(true)
    }
}
