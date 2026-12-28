// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer;

import android.content.Context;

/**
 * Legacy placeholder for the removed home-screen support reminder cards. Voluntary support remains
 * available calmly on the About screen; nothing is shown automatically or scheduled.
 */
public final class Reminders {
    /** Kept for source compatibility with legacy callers; {@link #due(Context)} always returns {@code null}. */
    public static final class Card {
        public final String title;
        public final String body;
        /** The privacy note printed under the message. */
        public final String privacy;

        Card(String title, String body, String privacy) {
            this.title = title;
            this.body = body;
            this.privacy = privacy;
        }
    }

    private Reminders() {}

    /** Always returns {@code null}: nagging home-screen donation cards are disabled. */
    public static synchronized Card due(Context context) {
        return null;
    }

    /** No-op: home-screen donation cards are disabled. */
    public static synchronized void dismiss(Context context) {
        // Nothing to dismiss.
    }
}
