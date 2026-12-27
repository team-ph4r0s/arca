// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.app.AlertDialog;
import android.content.DialogInterface;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.Typeface;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.PointerIcon;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewTreeObserver;
import android.widget.CompoundButton;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.Switch;
import android.widget.TextView;
import android.widget.Toast;

import org.arca.viewer.MainActivity;
import org.arca.viewer.Prefs;
import org.arca.viewer.R;
import org.arca.viewer.Stats;

/** Appearance, privacy and navigation preferences. Nothing here leaves the device. */
public final class SettingsScreen extends Screen {
    private static final int[] MODE_LABELS = {R.string.theme_system, R.string.theme_light, R.string.theme_dark};
    private static final int[] LANG_LABELS = {R.string.lang_system, R.string.lang_ru, R.string.lang_en};
    private static final int[] SIZE_LABELS = {
        R.string.size_small, R.string.size_normal, R.string.size_large, R.string.size_huge
    };

    /** Palette names in the order of {@code ui.Theme}. */
    private static final int[] LIGHT_NAMES = {R.string.palette_light, R.string.palette_paper};
    private static final int[] DARK_NAMES = {R.string.palette_dark, R.string.palette_oled};

    /** Mirror of {@code Theme.PALETTES} (background, accent, outline) for circular swatches. */
    private static final int[] LIGHT_SWATCH_BG = {0xFFF7F8F9, 0xFFF5F0E6};
    private static final int[] LIGHT_SWATCH_ACCENT = {0xFF0B6B63, 0xFF0B5D56};
    private static final int[] LIGHT_SWATCH_BORDER = {0xFFDCE2E6, 0xFFDDD4C3};
    private static final int[] DARK_SWATCH_BG = {0xFF111518, 0xFF000000};
    private static final int[] DARK_SWATCH_ACCENT = {0xFF4FD1C5, 0xFF4FD1C5};
    private static final int[] DARK_SWATCH_BORDER = {0xFF2D3740, 0xFF242D35};

    private static final int SECTION_GAP_DP = 24;
    private static final int GROUP_GAP_DP = 16;
    private static final int ROW_PAD_V_DP = 12;

    // Preserve scroll position across in-place theme/language/size rebuilds and activity recreation.
    private static int savedScrollY;
    private static boolean preserveScroll;
    private ScrollView scroller;

    public SettingsScreen(MainActivity act) {
        super(act);
    }

    private void recreateKeepingScroll() {
        saveScroll();
        preserveScroll = true;
        act.recreate();
    }

    private void refreshKeepingScroll() {
        saveScroll();
        preserveScroll = true;
        act.refresh();
    }

    private void saveScroll() {
        if (scroller != null) {
            savedScrollY = scroller.getScrollY();
        }
    }

    @Override
    public void onLeave() {
        if (preserveScroll) {
            saveScroll();
        } else {
            savedScrollY = 0;
        }
    }

    @Override
    public boolean onBack() {
        preserveScroll = false;
        savedScrollY = 0;
        return false;
    }

    @Override
    public View build() {
        LinearLayout col = ui.vbox();
        addAppearanceSection(col);
        addSectionBreak(col, SECTION_GAP_DP);
        addPrivacySection(col);
        addSectionBreak(col, 12);
        addNavigationSection(col);
        final ScrollView sv = (ScrollView) scrollColumn(col, 640, Adaptive.padding(act));
        scroller = sv;
        sv.setOnScrollChangeListener(new View.OnScrollChangeListener() {
            @Override
            public void onScrollChange(View v, int scrollX, int scrollY, int oldScrollX, int oldScrollY) {
                savedScrollY = scrollY;
            }
        });
        if (preserveScroll && savedScrollY > 0) {
            final int targetY = savedScrollY;
            preserveScroll = false;
            sv.getViewTreeObserver().addOnGlobalLayoutListener(new ViewTreeObserver.OnGlobalLayoutListener() {
                @Override
                public void onGlobalLayout() {
                    if (sv.getViewTreeObserver().isAlive()) {
                        sv.getViewTreeObserver().removeOnGlobalLayoutListener(this);
                    }
                    sv.scrollTo(0, targetY);
                }
            });
        } else {
            preserveScroll = false;
        }
        return page(header(ui.str(R.string.settings), true), sv);
    }

    private void addAppearanceSection(LinearLayout col) {
        final int mode = Prefs.theme(act);
        float fontScale = act.getResources().getConfiguration().fontScale;
        boolean stackThree = fontScale >= 1.6f && Adaptive.widthDp(act) < 520;

        col.addView(sectionHeading(R.string.settings_appearance));
        col.addView(ui.space(12));

        col.addView(ui.text(R.string.settings_theme, Ui.SMALL));
        col.addView(ui.space(6));
        col.addView(segmented(MODE_LABELS, mode, false, stackThree, new Choice() {
            @Override
            public void chosen(int index) {
                if (index != Prefs.theme(act)) {
                    Prefs.setTheme(act, index);
                    recreateKeepingScroll(); // day / night resources are resolved when the activity is created
                }
            }
        }), ui.fillWidth());

        col.addView(ui.space(GROUP_GAP_DP));
        col.addView(paletteSection(mode), ui.fillWidth());

        if (Theme.supportsDynamicAccent()) {
            col.addView(ui.space(GROUP_GAP_DP));
            col.addView(toggleRow(R.string.settings_dynamic_accent, R.string.settings_dynamic_accent_desc,
                Prefs.dynamicAccent(act), new CompoundButton.OnCheckedChangeListener() {
                    @Override
                    public void onCheckedChanged(CompoundButton b, boolean on) {
                        if (on != Prefs.dynamicAccent(act)) {
                            Prefs.setDynamicAccent(act, on);
                            recreateKeepingScroll();
                        }
                    }
                }), ui.fillWidth());
        } else {
            // Keep string references live across all API levels for resource parity checks.
            String unusedDynamic = ui.str(R.string.settings_dynamic_accent) + ui.str(R.string.settings_dynamic_accent_desc);
            if (unusedDynamic.isEmpty()) {
                col.addView(ui.space(0));
            }
        }

        col.addView(ui.space(GROUP_GAP_DP));
        col.addView(ui.text(R.string.settings_language, Ui.SMALL));
        col.addView(ui.space(6));
        col.addView(segmented(LANG_LABELS, Prefs.lang(act), false, stackThree, new Choice() {
            @Override
            public void chosen(int index) {
                if (index != Prefs.lang(act)) {
                    Prefs.setLang(act, index);
                    recreateKeepingScroll();
                }
            }
        }), ui.fillWidth());

        col.addView(ui.space(GROUP_GAP_DP));
        col.addView(ui.text(R.string.settings_text_size, Ui.SMALL));
        col.addView(ui.space(6));
        col.addView(segmented(SIZE_LABELS, Prefs.textSize(act), Adaptive.widthDp(act) < 480 || fontScale >= 1.5f,
            false, new Choice() {
            @Override
            public void chosen(int index) {
                if (index != Prefs.textSize(act)) {
                    Prefs.setTextSize(act, index);
                    refreshKeepingScroll();
                }
            }
        }), ui.fillWidth());

        col.addView(ui.space(8));
        col.addView(textSample(), ui.fillWidth());
    }

    private void addPrivacySection(LinearLayout col) {
        col.addView(sectionHeading(R.string.settings_privacy));
        col.addView(ui.space(8));

        col.addView(toggleRow(R.string.settings_secure, R.string.settings_secure_desc, Prefs.secureScreen(act),
            new CompoundButton.OnCheckedChangeListener() {
                @Override
                public void onCheckedChanged(CompoundButton b, boolean on) {
                    Prefs.setSecureScreen(act, on);
                    Compat.setSecure(act, on);
                }
            }), ui.fillWidth());
        col.addView(ui.divider());

        col.addView(toggleRow(R.string.settings_reveal, R.string.settings_reveal_desc, Prefs.revealHidden(act),
            new CompoundButton.OnCheckedChangeListener() {
                @Override
                public void onCheckedChanged(CompoundButton b, boolean on) {
                    Prefs.setRevealHidden(act, on);
                }
            }), ui.fillWidth());
        col.addView(ui.divider());

        col.addView(toggleRow(R.string.settings_images, R.string.settings_images_desc, Prefs.autoImages(act),
            new CompoundButton.OnCheckedChangeListener() {
                @Override
                public void onCheckedChanged(CompoundButton b, boolean on) {
                    Prefs.setAutoImages(act, on);
                }
            }), ui.fillWidth());
        col.addView(ui.divider());

        col.addView(ui.space(GROUP_GAP_DP));
        col.addView(ui.heading(ui.str(R.string.settings_stats_title), Ui.LABEL));
        col.addView(toggleRow(R.string.settings_stats, R.string.settings_stats_desc, Stats.enabled(act),
            new CompoundButton.OnCheckedChangeListener() {
                @Override
                public void onCheckedChanged(CompoundButton b, boolean on) {
                    if (on != Stats.enabled(act)) {
                        // Turning off erases all counted totals immediately.
                        Stats.setEnabled(act, on);
                    }
                }
            }), ui.fillWidth());
        col.addView(ui.space(8));
        col.addView(ui.button(R.string.settings_stats_reset, Ui.OUTLINE, 0, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                confirmReset();
            }
        }), ui.fillWidth());

        col.addView(ui.space(12));
        TextView net = ui.text(R.string.home_no_network, Ui.CAPTION);
        net.setLineSpacing(0f, 1.2f);
        col.addView(net, ui.fillWidth());
    }

    private void addNavigationSection(LinearLayout col) {
        col.addView(navRow(R.string.diagnostics_title, MainActivity.Route.DIAGNOSTICS), ui.fillWidth());
        col.addView(ui.divider());
        col.addView(navRow(R.string.about_title, MainActivity.Route.ABOUT), ui.fillWidth());
        col.addView(ui.space(8));
    }

    private void addSectionBreak(LinearLayout col, int bottomGapDp) {
        col.addView(ui.space(SECTION_GAP_DP));
        col.addView(ui.divider());
        col.addView(ui.space(bottomGapDp));
    }

    private TextView sectionHeading(int resId) {
        return ui.heading(ui.str(resId), Ui.TITLE);
    }

    private View paletteSection(final int mode) {
        LinearLayout wrap = ui.vbox();
        if (mode == Prefs.THEME_SYSTEM) {
            TextView note = ui.text(R.string.settings_palette_system_note, Ui.CAPTION);
            note.setLineSpacing(0f, 1.2f);
            wrap.addView(note, ui.fillWidth());
            return wrap;
        }
        if (mode == Prefs.THEME_LIGHT) {
            View lightGroup = swatchGroup(R.string.settings_palette_light, LIGHT_NAMES,
                LIGHT_SWATCH_BG, LIGHT_SWATCH_ACCENT, LIGHT_SWATCH_BORDER, Prefs.paletteLight(act), new Choice() {
                    @Override
                    public void chosen(int index) {
                        if (index != Prefs.paletteLight(act)) {
                            Prefs.setPaletteLight(act, index);
                            recreateKeepingScroll();
                        }
                    }
                });
            wrap.addView(lightGroup, ui.fillWidth());
            return wrap;
        }
        View darkGroup = swatchGroup(R.string.settings_palette_dark, DARK_NAMES,
            DARK_SWATCH_BG, DARK_SWATCH_ACCENT, DARK_SWATCH_BORDER, Prefs.paletteDark(act), new Choice() {
                @Override
                public void chosen(int index) {
                    if (index != Prefs.paletteDark(act)) {
                        Prefs.setPaletteDark(act, index);
                        recreateKeepingScroll();
                    }
                }
            });
        wrap.addView(darkGroup, ui.fillWidth());
        return wrap;
    }

    private View swatchGroup(int labelRes, int[] names, int[] bgs, int[] accents, int[] borders,
            int selected, final Choice choice) {
        LinearLayout group = ui.vbox();
        group.addView(ui.text(labelRes, Ui.SMALL));
        group.addView(ui.space(6));
        LinearLayout row = ui.hbox();
        for (int i = 0; i < names.length; i++) {
            if (i > 0) {
                row.addView(ui.hspace(8));
            }
            final int index = i;
            boolean isSelected = i == selected;
            row.addView(swatchItem(labelRes, names[i], bgs[i], accents[i], borders[i], isSelected,
                new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        choice.chosen(index);
                    }
                }), ui.weight(1f));
        }
        group.addView(row, ui.fillWidth());
        return group;
    }

    private View swatchItem(int groupLabelRes, int nameRes, int bg, int accent, int border, boolean selected,
            View.OnClickListener l) {
        LinearLayout item = ui.vbox();
        item.setGravity(Gravity.CENTER_HORIZONTAL);
        item.setMinimumHeight(ui.dp(Ui.TOUCH));
        item.setMinimumWidth(ui.dp(Ui.TOUCH));
        item.setPadding(ui.dp(8), ui.dp(10), ui.dp(8), ui.dp(8));
        item.setBackground(ui.ripple(selected
            ? Theme.surfaceDrawable(act, ui.color(R.color.arca_surface_variant), ui.color(R.color.arca_outline), ui.dp(12))
            : ui.rounded(0, 0, 12)));

        SwatchView disc = new SwatchView(bg, accent, border, selected);
        disc.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        item.addView(disc, Ui.lp(ui.dp(48), ui.dp(48)));
        item.addView(ui.space(4));

        TextView label = ui.text(nameRes, selected ? Ui.LABEL : Ui.SMALL);
        label.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f);
        label.setTextColor(ui.color(selected ? R.color.arca_on_surface : R.color.arca_on_surface_variant));
        label.setGravity(Gravity.CENTER);
        label.setMaxLines(3);
        label.setEllipsize(TextUtils.TruncateAt.END);
        label.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        item.addView(label, ui.fillWidth());

        item.setContentDescription(ui.str(groupLabelRes) + ": " + ui.str(nameRes));
        Compat.markSelected(item, selected);
        item.setClickable(true);
        item.setFocusable(true);
        item.setOnClickListener(Ui.debounced(l));
        item.setPointerIcon(PointerIcon.getSystemIcon(act, PointerIcon.TYPE_HAND));
        return item;
    }

    private View textSample() {
        LinearLayout box = ui.hbox();
        box.setBaselineAligned(false);
        box.setPadding(0, ui.dp(6), 0, ui.dp(2));
        View accentBar = new View(act);
        accentBar.setBackgroundColor(ui.color(R.color.arca_primary));
        box.addView(accentBar, Ui.lp(ui.dp(2), ViewGroup.LayoutParams.MATCH_PARENT));
        box.addView(ui.hspace(12));
        TextView sample = ui.text(R.string.settings_text_sample, Ui.BODY);
        sample.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f * Prefs.textScale(act));
        sample.setTextColor(ui.color(R.color.arca_on_surface_variant));
        box.addView(sample, ui.weight(1f));
        return box;
    }

    /** Asks before deleting the statistics; nothing happens on Cancel. */
    private void confirmReset() {
        Ui.showHardened(act, new AlertDialog.Builder(act)
            .setTitle(R.string.settings_stats_reset_title)
            .setMessage(R.string.settings_stats_reset_message)
            .setPositiveButton(R.string.settings_stats_reset_confirm, new DialogInterface.OnClickListener() {
                @Override
                public void onClick(DialogInterface d, int w) {
                    Stats.reset(act);
                    Toast.makeText(act, R.string.settings_stats_reset_done, Toast.LENGTH_SHORT).show();
                }
            })
            .setNegativeButton(R.string.cancel, null));
    }

    private interface Choice {
        void chosen(int index);
    }

    private View segmented(int[] labels, int selected, boolean twoByTwo, boolean vertical, final Choice choice) {
        LinearLayout container = twoByTwo || vertical ? ui.vbox() : ui.hbox();
        container.setBackground(Theme.surfaceDrawable(act, ui.color(R.color.arca_surface_variant),
            ui.color(R.color.arca_outline), ui.dp(12)));
        int pad = ui.dp(3);
        container.setPadding(pad, pad, pad, pad);

        if (vertical) {
            for (int i = 0; i < labels.length; i++) {
                if (i > 0) {
                    container.addView(ui.space(3));
                }
                container.addView(segmentCell(labels[i], i, i == selected, choice), ui.fillWidth());
            }
            return container;
        }

        if (twoByTwo) {
            for (int rowStart = 0; rowStart < labels.length; rowStart += 2) {
                if (rowStart > 0) {
                    container.addView(ui.space(3));
                }
                LinearLayout row = ui.hbox();
                int rowEnd = Math.min(labels.length, rowStart + 2);
                for (int i = rowStart; i < rowEnd; i++) {
                    if (i > rowStart) {
                        row.addView(ui.hspace(3));
                    }
                    row.addView(segmentCell(labels[i], i, i == selected, choice), ui.weight(1f));
                }
                container.addView(row, ui.fillWidth());
            }
            return container;
        }

        for (int i = 0; i < labels.length; i++) {
            if (i > 0) {
                container.addView(ui.hspace(3));
            }
            container.addView(segmentCell(labels[i], i, i == selected, choice), ui.weight(1f));
        }
        return container;
    }

    private TextView segmentCell(int labelRes, final int index, boolean selected, final Choice choice) {
        TextView t = ui.text(labelRes, Ui.LABEL);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f);
        t.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        t.setGravity(Gravity.CENTER);
        t.setMinHeight(ui.dp(Ui.TOUCH));
        t.setPadding(ui.dp(8), ui.dp(8), ui.dp(8), ui.dp(8));
        t.setMaxLines(3);
        t.setEllipsize(TextUtils.TruncateAt.END);
        if (selected) {
            t.setTextColor(ui.color(R.color.arca_on_primary_container));
            t.setBackground(ui.ripple(Theme.surfaceDrawable(act, ui.color(R.color.arca_primary_container),
                ui.color(R.color.arca_primary), ui.dp(9))));
        } else {
            t.setTextColor(ui.color(R.color.arca_on_surface_variant));
            t.setBackground(ui.ripple(ui.rounded(0, 0, 9)));
        }
        t.setClickable(true);
        t.setFocusable(true);
        Compat.markSelected(t, selected);
        t.setOnClickListener(Ui.debounced(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                choice.chosen(index);
            }
        }));
        t.setPointerIcon(PointerIcon.getSystemIcon(act, PointerIcon.TYPE_HAND));
        return t;
    }

    private View toggleRow(int titleRes, int descRes, boolean on, CompoundButton.OnCheckedChangeListener listener) {
        LinearLayout row = ui.hbox();
        row.setMinimumHeight(ui.dp(Ui.TOUCH));
        row.setPadding(ui.dp(4), ui.dp(ROW_PAD_V_DP), ui.dp(4), ui.dp(ROW_PAD_V_DP));
        row.setBackground(ui.ripple(ui.rounded(0, 0, 8)));

        LinearLayout labels = ui.vbox();
        labels.addView(ui.text(titleRes, Ui.BODY), ui.fillWidth());
        labels.addView(ui.space(2));
        TextView desc = ui.text(descRes, Ui.CAPTION);
        desc.setLineSpacing(0f, 1.2f);
        labels.addView(desc, ui.fillWidth());
        // Expose one semantic switch node to TalkBack and keyboard traversal; tapping the row still toggles it.
        labels.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        row.addView(labels, ui.weight(1f));
        row.addView(ui.hspace(16));

        final Switch sw = new Switch(act);
        sw.setMinWidth(ui.dp(Ui.TOUCH));
        sw.setMinHeight(ui.dp(Ui.TOUCH));
        sw.setGravity(Gravity.CENTER);
        sw.setContentDescription(ui.str(titleRes) + ". " + ui.str(descRes));
        sw.setChecked(on);
        sw.setOnCheckedChangeListener(listener);
        row.addView(sw, ui.wrapLp());

        row.setOnClickListener(Ui.debounced(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                sw.toggle();
            }
        }));
        row.setFocusable(false);
        row.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        row.setPointerIcon(PointerIcon.getSystemIcon(act, PointerIcon.TYPE_HAND));
        return row;
    }

    private View navRow(int titleRes, final MainActivity.Route route) {
        LinearLayout row = ui.hbox();
        row.setMinimumHeight(ui.dp(52));
        row.setPadding(ui.dp(4), ui.dp(ROW_PAD_V_DP), ui.dp(4), ui.dp(ROW_PAD_V_DP));
        row.setBackground(ui.ripple(ui.rounded(0, 0, 8)));
        row.addView(ui.text(titleRes, Ui.BODY), ui.weight(1f));
        row.addView(ui.hspace(12));
        row.addView(ui.icon(R.drawable.ic_chevron_right, R.color.arca_on_surface_variant, 20));
        row.setClickable(true);
        row.setFocusable(true);
        row.setOnClickListener(Ui.debounced(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                act.push(route);
            }
        }));
        row.setPointerIcon(PointerIcon.getSystemIcon(act, PointerIcon.TYPE_HAND));
        return row;
    }

    /** Crisp circular preview showing a theme's background, accent ring and selection state. */
    private final class SwatchView extends View {
        private final int bg;
        private final int accent;
        private final int border;
        private final boolean selected;
        private final Paint fillPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint ringPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint checkPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path checkPath = new Path();

        SwatchView(int bg, int accent, int border, boolean selected) {
            super(act);
            this.bg = bg;
            this.accent = accent;
            this.border = border;
            this.selected = selected;
            fillPaint.setStyle(Paint.Style.FILL);
            ringPaint.setStyle(Paint.Style.STROKE);
            checkPaint.setStyle(Paint.Style.STROKE);
            checkPaint.setStrokeCap(Paint.Cap.ROUND);
            checkPaint.setStrokeJoin(Paint.Join.ROUND);
        }

        @Override
        protected void onDraw(Canvas canvas) {
            super.onDraw(canvas);
            float cx = getWidth() / 2f;
            float cy = getHeight() / 2f;
            float discR = Math.min(cx, cy) - ui.dp(4);

            fillPaint.setColor(bg);
            canvas.drawCircle(cx, cy, discR, fillPaint);

            float ringStroke = selected ? ui.dp(3) : Math.max(1.5f, ui.dp(1.5f));
            ringPaint.setStrokeWidth(ringStroke);
            ringPaint.setColor(selected ? accent : border);
            canvas.drawCircle(cx, cy, discR - ringStroke / 2f, ringPaint);

            if (selected) {
                float s = discR * 0.42f;
                checkPath.reset();
                checkPath.moveTo(cx - s, cy + s * 0.05f);
                checkPath.lineTo(cx - s * 0.25f, cy + s * 0.78f);
                checkPath.lineTo(cx + s, cy - s * 0.65f);
                checkPaint.setStrokeWidth(Math.max(2f, ui.dp(2.4f)));
                checkPaint.setColor(accent);
                canvas.drawPath(checkPath, checkPaint);
            }
        }
    }
}
