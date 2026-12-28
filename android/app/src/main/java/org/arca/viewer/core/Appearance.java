// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.core;

/**
 * Which of the four grounded themes is in force: the mode (System, Light, Dark) decides whether
 * the light or the dark group applies, and each group remembers its own choice, so the two steps
 * never disagree. Pure Java, tested on a desktop JVM.
 *
 * <p>The global theme index runs over the light group first, then the dark one: {@link #LIGHT} and
 * {@link #PAPER} are the light themes and {@link #DARK} and {@link #OLED} the dark ones, matching
 * the order of the rows of {@code ui.Theme}.
 */
public final class Appearance {
    private Appearance() {}

    public static final int MODE_SYSTEM = 0;
    public static final int MODE_LIGHT = 1;
    public static final int MODE_DARK = 2;

    /** Themes in each of the two groups (Light/Paper, Dark/OLED). */
    public static final int PER_GROUP = 2;
    /** Themes in all. */
    public static final int COUNT = 4;

    /** Global theme indices matching {@code ui.Theme}. */
    public static final int LIGHT = 0;
    public static final int PAPER = 1;
    public static final int DARK = 2;
    public static final int OLED = 3;

    /** Whether the dark group applies for {@code mode} when the system itself is (not) dark. */
    public static boolean dark(int mode, boolean systemDark) {
        switch (mode) {
            case MODE_LIGHT:
                return false;
            case MODE_DARK:
                return true;
            default:
                return systemDark;
        }
    }

    /** A choice within a group, brought into {@code 0 .. PER_GROUP - 1}. */
    public static int choice(int v) {
        return v < 0 ? 0 : (v >= PER_GROUP ? PER_GROUP - 1 : v);
    }

    /** The global theme index for the group in force and the choices remembered for each group. */
    public static int palette(boolean dark, int lightChoice, int darkChoice) {
        return dark ? PER_GROUP + choice(darkChoice) : choice(lightChoice);
    }

    /** Whether the global theme index {@code palette} is in the dark group. */
    public static boolean isDarkPalette(int palette) {
        return palette >= PER_GROUP;
    }

    /**
     * Maps legacy single-palette settings from Arca 0.5–0.8 safely into {@code {mode, light choice,
     * dark choice}}, where each group choice is in {@code 0 .. PER_GROUP - 1} ({@code 0 = Light},
     * {@code 1 = Paper}; {@code 0 = Dark}, {@code 1 = OLED}). Unknown or classic indices keep
     * {@code mode} intact and default both groups to {@code 0}.
     */
    public static int[] fromLegacy(int legacyPalette, int mode) {
        switch (legacyPalette) {
            case 1:
                return new int[] {MODE_LIGHT, 0, 0};
            case 2:
                return new int[] {MODE_DARK, 0, 1};
            case 3:
                return new int[] {MODE_LIGHT, 1, 0};
            case 4:
                return new int[] {MODE_LIGHT, 0, 0};
            case 5:
            case 6:
                return new int[] {MODE_DARK, 0, 0};
            default:
                return new int[] {mode, 0, 0};
        }
    }
}
