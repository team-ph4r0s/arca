// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.app.AlertDialog;
import android.content.DialogInterface;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import org.arca.viewer.MainActivity;
import org.arca.viewer.Prefs;
import org.arca.viewer.R;
import org.arca.viewer.Session;
import org.arca.viewer.core.Bookmarks;
import org.arca.viewer.core.DocOutline;
import org.arca.viewer.core.Fmt;
import org.arca.viewer.core.Model;
import org.arca.viewer.core.Zoom;

import java.util.List;

/**
 * Contents, bookmarks, sections, and zoom dialog for {@link PreviewScreen}.
 *
 * <p>Headings are collected lazily in the background once per preview. Bookmarks live in memory
 * only and are cleared when the document or preview changes.
 */
final class PreviewContents {
    /** Navigation and zoom callbacks into the owning {@link PreviewScreen}. */
    interface Callback {
        void onGoToPlace(int sec, long item);
        void onZoom(float zoom);
    }

    private static DocOutline outline;
    private static final Bookmarks BOOKMARKS = new Bookmarks();
    private static Runnable contentsRefresh;
    private static AlertDialog contentsDialog;

    private final MainActivity act;
    private final Ui ui;
    private final float scale;

    PreviewContents(MainActivity act, Ui ui, float scale) {
        this.act = act;
        this.ui = ui;
        this.scale = scale;
    }

    /** Clears outline, in-memory bookmarks, and closes any open dialog. */
    static void reset() {
        if (outline != null) {
            outline.cancel();
        }
        outline = null;
        BOOKMARKS.clear();
        dismiss();
    }

    /** Closes the contents dialog if it is currently showing. */
    static void dismiss() {
        contentsRefresh = null;
        AlertDialog d = contentsDialog;
        contentsDialog = null;
        if (d != null) {
            try {
                d.dismiss();
            } catch (IllegalArgumentException ignored) {
                // Window may already be detached during activity tear-down.
            }
        }
    }

    static Bookmarks bookmarks() {
        return BOOKMARKS;
    }

    /** Starts collecting headings once per preview. */
    void ensureOutline(Model.PreviewMeta meta, Session.PreviewState st) {
        if (outline != null || meta == null || st == null || !st.ready()) {
            return;
        }
        final Session s = Session.get();
        final long outcome = s.previewOutcome();
        if (outcome <= 0) {
            return;
        }
        outline = new DocOutline(sectionSizes(meta), new DocOutline.Loader() {
            @Override
            public List<Model.Item> load(int sec, long from, int count) {
                if (s.previewOutcome() != outcome) {
                    return null;
                }
                return s.loadItems(outcome, sec, from, count);
            }
        }, s.pageExecutor(), s.mainExecutor(), new DocOutline.Listener() {
            @Override
            public void onChanged() {
                Runnable refresh = contentsRefresh;
                if (refresh != null) {
                    refresh.run();
                }
            }
        });
        outline.start();
    }

    /** Shows the contents dialog with zoom controls, bookmarks, headings, and sections. */
    void show(final Model.PreviewMeta meta, Session.PreviewState st,
              final int currentSection, final int currentPos, final Callback cb) {
        if (meta == null) {
            return;
        }
        dismiss();
        ensureOutline(meta, st);

        final LinearLayout root = ui.vbox();
        int pad = ui.dp(16);
        root.setPadding(pad, ui.dp(8), pad, ui.dp(12));

        root.addView(buildZoomSection(cb), ui.fillWidth());
        root.addView(sectionRule());

        root.addView(ui.heading(ui.str(R.string.bookmarks_title), Ui.LABEL));
        root.addView(ui.space(6));
        root.addView(ui.button(R.string.bookmark_add, Ui.TONAL, 0, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                String label = bookmarkLabel(meta, currentSection, currentPos);
                if (!BOOKMARKS.add(currentSection, currentPos, label)) {
                    Toast.makeText(act, R.string.bookmark_full, Toast.LENGTH_SHORT).show();
                }
                if (contentsRefresh != null) {
                    contentsRefresh.run();
                }
            }
        }), ui.fillWidth());
        root.addView(ui.space(4));
        final LinearLayout marks = ui.vbox();
        root.addView(marks, ui.fillWidth());

        root.addView(sectionRule());
        root.addView(ui.heading(ui.str(R.string.headings_title), Ui.LABEL));
        root.addView(ui.space(4));
        final LinearLayout heads = ui.vbox();
        root.addView(heads, ui.fillWidth());

        if (meta.sections.size() > 1) {
            root.addView(sectionRule());
            root.addView(ui.heading(ui.str(R.string.section_body), Ui.LABEL));
            root.addView(ui.space(4));
            root.addView(buildSectionsList(meta, currentSection, cb), ui.fillWidth());
        }

        contentsRefresh = new Runnable() {
            @Override
            public void run() {
                populateBookmarks(marks, cb);
                populateHeadings(heads, cb);
            }
        };
        contentsRefresh.run();

        ScrollView sv = new ScrollView(act);
        sv.addView(root);
        AlertDialog dialog = new AlertDialog.Builder(act)
            .setTitle(R.string.contents_title)
            .setView(sv)
            .setNegativeButton(R.string.close, null)
            .create();
        Ui.harden(act, dialog);
        dialog.setOnDismissListener(new DialogInterface.OnDismissListener() {
            @Override
            public void onDismiss(DialogInterface d) {
                if (contentsDialog == d) {
                    contentsRefresh = null;
                    contentsDialog = null;
                }
            }
        });
        contentsDialog = dialog;
        dialog.show();
    }

    private View buildZoomSection(final Callback cb) {
        LinearLayout block = ui.vbox();
        block.addView(ui.heading(ui.str(R.string.zoom_label), Ui.LABEL));
        block.addView(ui.space(4));

        LinearLayout row = ui.hbox();
        row.setMinimumHeight(ui.dp(Ui.TOUCH));
        final TextView zoomValue = ui.text(ui.str(R.string.zoom_value, Zoom.percent(Prefs.zoom(act))), Ui.TITLE);
        zoomValue.setGravity(Gravity.CENTER);
        zoomValue.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        Compat.noTextClassifier(zoomValue);

        row.addView(ui.iconButton(R.drawable.ic_minus, R.string.zoom_out, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                applyZoom(Zoom.step(Prefs.zoom(act), -1), zoomValue, cb);
            }
        }));
        row.addView(zoomValue, new LinearLayout.LayoutParams(ui.dp(84), ViewGroup.LayoutParams.WRAP_CONTENT));
        row.addView(ui.iconButton(R.drawable.ic_plus, R.string.zoom_in, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                applyZoom(Zoom.step(Prefs.zoom(act), 1), zoomValue, cb);
            }
        }));
        row.addView(new View(act), new LinearLayout.LayoutParams(0, 1, 1f));
        row.addView(ui.button(R.string.zoom_reset, Ui.TEXT_ONLY, 0, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                applyZoom(Zoom.DEFAULT, zoomValue, cb);
            }
        }));
        block.addView(row, ui.fillWidth());
        return block;
    }

    private void applyZoom(float zoom, TextView label, Callback cb) {
        float clamped = Zoom.clamp(zoom);
        Prefs.setZoom(act, clamped);
        label.setText(ui.str(R.string.zoom_value, Zoom.percent(clamped)));
        if (cb != null) {
            cb.onZoom(clamped);
        }
    }

    private void populateBookmarks(LinearLayout target, final Callback cb) {
        target.removeAllViews();
        int count = BOOKMARKS.size();
        if (count == 0) {
            TextView empty = ui.text(R.string.bookmark_none, Ui.SMALL);
            empty.setPadding(0, ui.dp(6), 0, ui.dp(6));
            target.addView(empty, ui.fillWidth());
            return;
        }
        for (int i = 0; i < count; i++) {
            final int index = i;
            final Bookmarks.Mark m = BOOKMARKS.list().get(i);
            String label = Fmt.safe(m.label);
            target.addView(contentsRow(label, 0, false, new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    navigateTo(cb, m.section, m.item);
                }
            }, R.drawable.ic_close, ui.str(R.string.bookmark_remove) + ": " + label, new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    BOOKMARKS.remove(index);
                    if (contentsRefresh != null) {
                        contentsRefresh.run();
                    }
                }
            }), ui.fillWidth());
            if (i + 1 < count) {
                target.addView(ui.divider());
            }
        }
    }

    private void populateHeadings(LinearLayout target, final Callback cb) {
        target.removeAllViews();
        DocOutline o = outline;
        if (o == null || (o.entries().isEmpty() && !o.done())) {
            TextView scanning = ui.text(R.string.headings_scanning, Ui.SMALL);
            scanning.setPadding(0, ui.dp(6), 0, ui.dp(6));
            target.addView(scanning, ui.fillWidth());
            return;
        }
        if (o.entries().isEmpty()) {
            TextView none = ui.text(R.string.headings_none, Ui.SMALL);
            none.setPadding(0, ui.dp(6), 0, ui.dp(6));
            target.addView(none, ui.fillWidth());
            return;
        }
        List<DocOutline.Entry> entries = o.entries();
        for (int i = 0; i < entries.size(); i++) {
            final DocOutline.Entry e = entries.get(i);
            int indentDp = 12 * Math.max(0, e.level - 1);
            target.addView(contentsRow(Fmt.safe(e.text), indentDp, false, new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    navigateTo(cb, e.section, e.item);
                }
            }, 0, null, null), ui.fillWidth());
            if (i + 1 < entries.size()) {
                target.addView(ui.divider());
            }
        }
        if (!o.done()) {
            TextView scanning = ui.text(R.string.headings_scanning, Ui.SMALL);
            scanning.setPadding(0, ui.dp(6), 0, ui.dp(2));
            target.addView(scanning, ui.fillWidth());
        }
        if (o.capped()) {
            TextView capped = ui.text(ui.str(R.string.headings_capped, DocOutline.MAX_ENTRIES), Ui.SMALL);
            capped.setPadding(0, ui.dp(6), 0, ui.dp(2));
            target.addView(capped, ui.fillWidth());
        }
    }

    private View buildSectionsList(Model.PreviewMeta meta, int currentSection, final Callback cb) {
        LinearLayout list = ui.vbox();
        int count = meta.sections.size();
        for (int i = 0; i < count; i++) {
            final int index = i;
            String label = sectionName(i, meta.sections.get(i));
            list.addView(contentsRow(label, 0, i == currentSection, new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    navigateTo(cb, index, 0);
                }
            }, 0, null, null), ui.fillWidth());
            if (i + 1 < count) {
                list.addView(ui.divider());
            }
        }
        return list;
    }

    private View contentsRow(CharSequence text, int indentDp, boolean selected,
                             View.OnClickListener open, int trailingIcon,
                             CharSequence trailingDesc, View.OnClickListener trailing) {
        LinearLayout row = ui.hbox();
        row.setMinimumHeight(ui.dp(Ui.TOUCH));
        TextView t = ui.text(text, selected ? Ui.LABEL : Ui.BODY);
        if (selected) {
            t.setTextColor(ui.color(R.color.arca_primary));
        }
        Compat.noTextClassifier(t);
        t.setMinHeight(ui.dp(Ui.TOUCH));
        t.setMinimumHeight(ui.dp(Ui.TOUCH));
        t.setGravity(Gravity.CENTER_VERTICAL);
        t.setPadding(ui.dp(indentDp), ui.dp(10), ui.dp(8), ui.dp(10));
        t.setBackground(ui.ripple(ui.rounded(0, 0, 8)));
        t.setClickable(true);
        t.setFocusable(true);
        Compat.markSelected(t, selected);
        t.setOnClickListener(Ui.debounced(open));
        row.addView(t, ui.weight(1f));
        if (trailing != null) {
            View removeBtn = ui.iconButton(trailingIcon, R.string.bookmark_remove, trailing);
            if (trailingDesc != null) {
                removeBtn.setContentDescription(trailingDesc);
            }
            row.addView(removeBtn);
        }
        return row;
    }

    private View sectionRule() {
        LinearLayout wrap = ui.vbox();
        wrap.addView(ui.space(12));
        wrap.addView(ui.divider());
        wrap.addView(ui.space(12));
        return wrap;
    }

    private void navigateTo(Callback cb, int sec, long item) {
        dismiss();
        if (cb != null) {
            cb.onGoToPlace(sec, item);
        }
    }

    private String bookmarkLabel(Model.PreviewMeta meta, int sec, int item) {
        if (outline != null) {
            for (DocOutline.Entry e : outline.entries()) {
                if (e.section == sec && e.item == item) {
                    return Fmt.safe(e.text);
                }
            }
        }
        if (meta != null && sec >= 0 && sec < meta.sections.size()) {
            return ui.str(R.string.bookmark_place, sectionName(sec, meta.sections.get(sec)), item + 1L);
        }
        return ui.str(R.string.section_body);
    }

    private String sectionName(int index, Model.SectionInfo sec) {
        String base;
        if (sec.name != null && !sec.name.isEmpty()) {
            base = Fmt.clip(Fmt.safe(sec.name), 40);
        } else {
            int res;
            switch (sec.kind) {
                case "Sheet": res = R.string.section_sheet; break;
                case "Slide": res = R.string.section_slide; break;
                case "Page": res = R.string.section_page; break;
                case "Comments": res = R.string.section_comments; break;
                case "Notes": res = R.string.section_notes; break;
                case "Headers": res = R.string.section_headers; break;
                default: res = R.string.section_body; break;
            }
            base = ui.str(res, index + 1);
        }
        return sec.hidden ? ui.str(R.string.section_hidden, base) : base;
    }

    private static long[] sectionSizes(Model.PreviewMeta meta) {
        long[] sizes = new long[meta.sections.size()];
        for (int i = 0; i < sizes.length; i++) {
            sizes[i] = meta.sections.get(i).items;
        }
        return sizes;
    }
}
