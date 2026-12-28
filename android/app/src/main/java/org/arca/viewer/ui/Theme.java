// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.Context;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.os.Build;

import org.arca.viewer.Prefs;
import org.arca.viewer.core.Appearance;
import org.arca.viewer.core.Colors;

import java.util.HashMap;
import java.util.Map;

/**
 * The four grounded themes of the app: two light ({@code Light}, {@code Paper}) and two dark
 * ({@code Dark}, {@code OLED}), in the order of {@link Appearance}. The mode (System, Light, Dark)
 * picks the group, and the choice made inside the group picks the theme; a theme replaces the
 * surface, text and brand colours of whichever of {@code values/colors.xml} and
 * {@code values-night/colors.xml} matches its lightness and leaves the verdict and severity colours
 * to it (they are tuned for light and for dark surfaces already).
 *
 * <p>Colours are looked up by the name of the resource, so every screen keeps asking for a colour
 * resource through {@link Ui#color(int)}.
 */
public final class Theme {
    private Theme() {}

    /** Number of themes: two light ones, then two dark ones. */
    public static final int COUNT = Appearance.COUNT;
    /** True black for OLED screens; the sheet of a drawn page is inverted. */
    public static final int OLED = Appearance.OLED;

    /** The resource names a theme overrides, in the order of the rows of {@link #PALETTES}. */
    private static final String[] KEYS = {
        "arca_bg", "arca_surface", "arca_surface_variant", "arca_on_surface", "arca_on_surface_variant",
        "arca_outline", "arca_primary", "arca_on_primary", "arca_primary_container",
        "arca_on_primary_container", "arca_code_bg", "arca_hidden_text", "arca_link",
        "arca_search_hit", "arca_search_current", "arca_scrim",
    };

    private static final int[][] PALETTES = {
        // Light
        {0xFFF7F8F9, 0xFFFFFFFF, 0xFFEEF1F3, 0xFF11181C, 0xFF4C5962, 0xFFDCE2E6, 0xFF0B6B63, 0xFFFFFFFF,
            0xFFD6EFEA, 0xFF062E2A, 0xFFEEF1F3, 0xFF5A6772, 0xFF0B6B63, 0xFFFFE9A8, 0xFFFFB347, 0x66000000},
        // Paper
        {0xFFF5F0E6, 0xFFFBF8F1, 0xFFEDE5D6, 0xFF1F1D1A, 0xFF575047, 0xFFDDD4C3, 0xFF0B5D56, 0xFFFFFFFF,
            0xFFDCECE7, 0xFF072B27, 0xFFEDE5D6, 0xFF635B50, 0xFF0B5D56, 0xFFF6DC93, 0xFFF2A94A, 0x66000000},
        // Dark
        {0xFF111518, 0xFF191F24, 0xFF222A30, 0xFFEDF2F4, 0xFF9BA8B2, 0xFF2D3740, 0xFF4FD1C5, 0xFF072624,
            0xFF113E3A, 0xFFCFF5F0, 0xFF1E262C, 0xFF8A98A3, 0xFF4FD1C5, 0xFF5A4A12, 0xFF8A5C0C, 0x99000000},
        // OLED
        {0xFF000000, 0xFF0E1215, 0xFF171D22, 0xFFF1F5F7, 0xFF95A3AD, 0xFF242D35, 0xFF4FD1C5, 0xFF062220,
            0xFF0D3532, 0xFFCFF5F0, 0xFF12171B, 0xFF8A97A1, 0xFF4FD1C5, 0xFF5A4A12, 0xFF8A5C0C, 0xB3000000},
    };

    /** Whether each theme is dark, in the order of {@link #PALETTES}. */
    private static final boolean[] DARK = {false, false, true, true};

    /** Resource id to palette column, filled on first use ({@code -1}: not overridden). */
    private static final Map<Integer, Integer> COLUMN = new HashMap<>();

    private static int column(Context c, int res) {
        Integer known = COLUMN.get(res);
        if (known != null) {
            return known;
        }
        int found = -1;
        try {
            String name = c.getResources().getResourceEntryName(res);
            for (int i = 0; i < KEYS.length; i++) {
                if (KEYS[i].equals(name)) {
                    found = i;
                    break;
                }
            }
        } catch (RuntimeException e) {
            found = -1;
        }
        COLUMN.put(res, found);
        return found;
    }

    /** Whether the window is in night mode: the mode chosen in Settings, or the system's. */
    public static boolean dark(Context c) {
        return (c.getResources().getConfiguration().uiMode & android.content.res.Configuration.UI_MODE_NIGHT_MASK)
            == android.content.res.Configuration.UI_MODE_NIGHT_YES;
    }

    /** The index of the theme in force: the group the mode picks, and the choice made within it. */
    public static int active(Context c) {
        return Appearance.palette(dark(c), Prefs.paletteLight(c), Prefs.paletteDark(c));
    }

    /** Whether theme index {@code idx} belongs to the dark group. */
    public static boolean isDark(int idx) {
        return idx >= 0 && idx < DARK.length && DARK[idx];
    }

    /** Whether the OS supports Material You dynamic accent colours (Android 12+ / API 31+). */
    public static boolean supportsDynamicAccent() {
        return Build.VERSION.SDK_INT >= 31;
    }

    private static int sysColor(Context c, String name, int fallback) {
        if (!supportsDynamicAccent()) {
            return fallback;
        }
        try {
            int id = c.getResources().getIdentifier(name, "color", "android");
            return id != 0 ? c.getColor(id) : fallback;
        } catch (RuntimeException e) {
            return fallback;
        }
    }

    private static int dynamicColor(Context c, int idx, int col, int fallback) {
        boolean dark = isDark(idx);
        int surface = PALETTES[idx][1];
        switch (col) {
            case 6: // arca_primary
            case 12: { // arca_link
                String first = dark ? "system_accent1_200" : "system_accent1_700";
                String second = dark ? "system_accent1_100" : "system_accent1_800";
                int candidate = sysColor(c, first, fallback);
                if (Colors.contrast(candidate, surface) >= 4.5) {
                    return candidate;
                }
                int stronger = sysColor(c, second, fallback);
                return Colors.contrast(stronger, surface) >= 4.5 ? stronger : fallback;
            }
            case 7: { // arca_on_primary
                int primary = dynamicColor(c, idx, 6, PALETTES[idx][6]);
                if (dark) {
                    int candidate = sysColor(c, "system_accent1_900", fallback);
                    return Colors.contrast(candidate, primary) >= 4.5 ? candidate : 0xFF062220;
                }
                return Colors.contrast(0xFFFFFFFF, primary) >= 4.5 ? 0xFFFFFFFF : 0xFF11181C;
            }
            case 8: // arca_primary_container
                return sysColor(c, dark ? "system_accent1_800" : "system_accent1_100", fallback);
            case 9: { // arca_on_primary_container
                int container = dynamicColor(c, idx, 8, PALETTES[idx][8]);
                int candidate = sysColor(c, dark ? "system_accent1_100" : "system_accent1_900", fallback);
                return Colors.contrast(candidate, container) >= 4.5 ? candidate : fallback;
            }
            default:
                return fallback;
        }
    }

    /** The colour for resource {@code res} under the theme in force. */
    public static int color(Context c, int res) {
        int col = column(c, res);
        if (col >= 0) {
            int idx = active(c);
            int base = PALETTES[idx][col];
            if ((col == 6 || col == 7 || col == 8 || col == 9 || col == 12)
                && supportsDynamicAccent() && Prefs.dynamicAccent(c)) {
                return dynamicColor(c, idx, col, base);
            }
            return base;
        }
        return c.getColor(res);
    }

    /** Whether the sheet of a drawn page is turned dark with its colours kept in hue (OLED). */
    public static boolean invertSheet(Context c) {
        return active(c) == OLED;
    }

    /** Builds a crisp solid rounded surface with a subtle {@code 1dp} hairline border. */
    public static GradientDrawable surfaceDrawable(Context c, int fillColor, int borderColor, float radiusPx) {
        GradientDrawable g = new GradientDrawable();
        g.setColor(fillColor);
        g.setCornerRadius(radiusPx);
        if (borderColor != 0) {
            int strokePx = Math.max(1, Math.round(c.getResources().getDisplayMetrics().density));
            g.setStroke(strokePx, borderColor);
        }
        return g;
    }

    /**
     * Turns the lightness of {@code argb} around and keeps hue and saturation: white becomes black,
     * a light yellow a dark yellow, a mid red stays red. Alpha is kept.
     */
    public static int invertTone(int argb) {
        float r = ((argb >> 16) & 0xFF) / 255f;
        float g = ((argb >> 8) & 0xFF) / 255f;
        float b = (argb & 0xFF) / 255f;
        float max = Math.max(r, Math.max(g, b));
        float min = Math.min(r, Math.min(g, b));
        float l = (max + min) / 2f;
        float h = 0f;
        float s = 0f;
        float d = max - min;
        if (d > 1e-6f) {
            s = d / (1f - Math.abs(2f * l - 1f));
            if (max == r) {
                h = ((g - b) / d) % 6f;
            } else if (max == g) {
                h = (b - r) / d + 2f;
            } else {
                h = (r - g) / d + 4f;
            }
            h *= 60f;
            if (h < 0f) {
                h += 360f;
            }
        }
        float l2 = 1f - l;
        float cc = (1f - Math.abs(2f * l2 - 1f)) * Math.min(1f, s);
        float x = cc * (1f - Math.abs((h / 60f) % 2f - 1f));
        float m = l2 - cc / 2f;
        float r1;
        float g1;
        float b1;
        if (h < 60f) {
            r1 = cc; g1 = x; b1 = 0f;
        } else if (h < 120f) {
            r1 = x; g1 = cc; b1 = 0f;
        } else if (h < 180f) {
            r1 = 0f; g1 = cc; b1 = x;
        } else if (h < 240f) {
            r1 = 0f; g1 = x; b1 = cc;
        } else if (h < 300f) {
            r1 = x; g1 = 0f; b1 = cc;
        } else {
            r1 = cc; g1 = 0f; b1 = x;
        }
        int ri = Math.round(Math.max(0f, Math.min(1f, r1 + m)) * 255f);
        int gi = Math.round(Math.max(0f, Math.min(1f, g1 + m)) * 255f);
        int bi = Math.round(Math.max(0f, Math.min(1f, b1 + m)) * 255f);
        return (argb & 0xFF000000) | (ri << 16) | (gi << 8) | bi;
    }

    /** {@code argb} with its alpha replaced. */
    public static int withAlpha(int argb, int alpha) {
        return (argb & 0x00FFFFFF) | ((alpha & 0xFF) << 24);
    }
}
