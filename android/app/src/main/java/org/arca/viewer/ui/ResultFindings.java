// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.text.TextUtils;
import android.view.View;
import android.widget.Button;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.arca.viewer.MainActivity;
import org.arca.viewer.R;
import org.arca.viewer.core.Fmt;
import org.arca.viewer.core.Model;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * Hairline-separated findings list and technical detail lists (macros, external references,
 * metadata, embedded objects) rendered inside {@link ResultScreen}.
 */
final class ResultFindings {
    /** Rows added at a time in long lists. */
    private static final int CHUNK = 60;
    /** Longest macro source shown in full, in characters. */
    private static final int MAX_SOURCE = 12_000;

    private static final String[] CATEGORY_ORDER = {
        "ActiveContent", "RemoteContent", "Concealment", "Structural", "Encryption", "PrivacyLeak"};

    private final MainActivity act;
    private final Ui ui;

    ResultFindings(MainActivity act, Ui ui) {
        this.act = act;
        this.ui = ui;
    }

    // ---- findings (visible below primary CTAs) ----------------------------------------------

    View findingsSection(Model.Report r) {
        LinearLayout col = ui.vbox();
        if (r.findings.isEmpty()) {
            col.addView(ui.text(R.string.nothing_found, Ui.SMALL));
            return col;
        }
        col.addView(sectionHeading(ui.str(R.string.tab_findings) + " · " + r.findings.size()));
        String counts = summaryCounts(r);
        if (!counts.isEmpty()) {
            TextView summary = ui.text(counts, Ui.SMALL);
            summary.setPadding(0, 0, 0, ui.dp(8));
            col.addView(summary);
        }

        List<View> rows = new ArrayList<>();
        Set<Integer> placed = new HashSet<>();
        for (String cat : CATEGORY_ORDER) {
            List<Integer> idx = new ArrayList<>();
            for (int i = 0; i < r.findings.size(); i++) {
                if (r.findings.get(i).category.equals(cat)) {
                    idx.add(i);
                }
            }
            if (!idx.isEmpty()) {
                appendCategory(rows, r, cat, Labels.category(act, cat), idx, placed);
            }
        }
        List<Integer> other = new ArrayList<>();
        for (int i = 0; i < r.findings.size(); i++) {
            if (!placed.contains(i)) {
                other.add(i);
            }
        }
        if (!other.isEmpty()) {
            appendCategory(rows, r, "", ui.str(R.string.category_other), other, null);
        }
        appendChunked(col, rows);
        return col;
    }

    private void appendCategory(List<View> rows, Model.Report r, String cat, String label,
                                List<Integer> idx, Set<Integer> placed) {
        rows.add(groupHeader(label + " · " + idx.size()));
        rows.add(categoryNote(cat));
        for (int i = 0; i < idx.size(); i++) {
            int pos = idx.get(i);
            rows.add(findingRow(r, r.findings.get(pos), i > 0));
            if (placed != null) {
                placed.add(pos);
            }
        }
    }

    private String summaryCounts(Model.Report r) {
        StringBuilder sb = new StringBuilder();
        if (r.active > 0) {
            sb.append(ui.str(R.string.stat_active)).append(": ").append(r.active);
        }
        if (r.trackers > 0) {
            if (sb.length() > 0) {
                sb.append(" · ");
            }
            sb.append(ui.str(R.string.stat_trackers)).append(": ").append(r.trackers);
        }
        return sb.toString();
    }

    private View findingRow(Model.Report report, Model.Finding f, boolean dividerAbove) {
        LinearLayout[] pair = dividedRow(dividerAbove, 12);
        LinearLayout inner = pair[1];

        LinearLayout head = ui.hbox();
        head.addView(ui.pill(Labels.severity(act, f.severity), Labels.severityColor(f.severity), R.color.arca_surface_variant));
        head.addView(ui.hspace(8));
        TextView title = ui.text(Labels.threatTitle(act, f.kind), Ui.LABEL);
        title.setTextSize(15);
        head.addView(title, ui.weight(1f));
        inner.addView(head);

        if (f.blocked) {
            inner.addView(ui.space(6));
            inner.addView(ui.pill(ui.str(R.string.blocked), R.color.arca_safe, R.color.arca_safe_container), ui.wrapLp());
        }
        inner.addView(ui.space(6));
        inner.addView(ui.text(Labels.threatText(act, f.kind), Ui.BODY));
        addMacroIntent(inner, report, f);
        inner.addView(ui.space(6));
        inner.addView(ui.text(R.string.finding_done, Ui.LABEL));
        inner.addView(ui.text(f.blocked ? R.string.finding_done_blocked : R.string.finding_done_shown, Ui.SMALL));
        if (!f.detail.isEmpty()) {
            inner.addView(ui.space(6));
            inner.addView(ui.text(R.string.finding_evidence, Ui.CAPTION));
            inner.addView(selectableText(Fmt.clip(Fmt.safe(f.detail), 600), Ui.MONO));
        }
        if (!f.location.isEmpty()) {
            inner.addView(ui.space(4));
            inner.addView(ui.text(R.string.finding_location, Ui.CAPTION));
            inner.addView(selectableText(Fmt.clip(Fmt.safe(f.location), 300), Ui.CAPTION));
        }
        return pair[0];
    }

    private static boolean isMacroKind(String kind) {
        return "VbaMacros".equals(kind) || "MacroAutoExec".equals(kind) || "StarBasicMacros".equals(kind)
            || "PdfJavaScript".equals(kind) || "EmbeddedScript".equals(kind) || "XlmMacroSheet".equals(kind);
    }

    private void addMacroIntent(LinearLayout container, Model.Report report, Model.Finding f) {
        if (report == null || !isMacroKind(f.kind)) {
            return;
        }
        Model.MacroModule worst = null;
        for (Model.MacroModule m : report.macros) {
            boolean here = m.location.equals(f.location) || f.location.isEmpty();
            if (here && (worst == null || m.intentRank() > worst.intentRank())) {
                worst = m;
            }
        }
        if (worst == null) {
            return;
        }
        container.addView(ui.space(6));
        container.addView(ui.pill(Labels.macroIntent(act, worst.intent),
            intentColor(worst.intent), intentContainer(worst.intent)), ui.wrapLp());
        container.addView(ui.space(4));
        container.addView(ui.text(Labels.macroIntentText(act, worst.intent), Ui.SMALL));
        if (!worst.behaviors.isEmpty()) {
            Model.Behavior b = worst.behaviors.get(0);
            String where = b.proc.isEmpty() ? Fmt.clip(Fmt.safe(worst.name), 80)
                : ui.str(R.string.macro_where_function, Fmt.clip(Fmt.safe(worst.name), 80), Fmt.clip(Fmt.safe(b.proc), 80));
            container.addView(ui.text(Labels.behavior(act, b.kind) + " · " + where, Ui.CAPTION));
        }
    }

    private View categoryNote(String category) {
        LinearLayout note = ui.banner(R.color.arca_surface_variant);
        note.setPadding(ui.dp(12), ui.dp(10), ui.dp(12), ui.dp(10));
        note.addView(ui.text(R.string.finding_danger, Ui.LABEL));
        note.addView(ui.text(dangerOf(category), Ui.SMALL));
        note.addView(ui.space(6));
        note.addView(ui.text(R.string.finding_advice, Ui.LABEL));
        note.addView(ui.text(adviceOf(category), Ui.SMALL));
        LinearLayout.LayoutParams lp = ui.fillWidth();
        lp.bottomMargin = ui.dp(4);
        note.setLayoutParams(lp);
        return note;
    }

    // ---- detail subsections (inside collapsible Technical details) --------------------------

    void appendDetailSections(LinearLayout col, Model.Report r) {
        if (!r.macros.isEmpty()) {
            col.addView(ui.space(16));
            col.addView(macrosSection(r));
        }
        if (!r.refs.isEmpty()) {
            col.addView(ui.space(16));
            col.addView(linksSection(r));
        }
        if (!r.meta.isEmpty()) {
            col.addView(ui.space(16));
            col.addView(metaSection(r));
        }
        if (!r.embedded.isEmpty()) {
            col.addView(ui.space(16));
            col.addView(embeddedSection(r));
        }
    }

    private View macrosSection(Model.Report r) {
        LinearLayout col = sectionHeader(R.string.tab_macros, r.macros.size(), R.string.macros_note);
        List<View> rows = new ArrayList<>();
        for (int i = 0; i < r.macros.size(); i++) {
            rows.add(macroRow(r.macros.get(i), i > 0));
        }
        appendChunked(col, rows);
        return col;
    }

    private View macroRow(final Model.MacroModule m, boolean dividerAbove) {
        LinearLayout[] pair = dividedRow(dividerAbove, 10);
        LinearLayout body = pair[1];
        body.addView(ui.text(Fmt.clip(Fmt.safe(m.name.isEmpty() ? "(unnamed)" : m.name), 120), Ui.LABEL));
        body.addView(ui.text(Labels.macroLang(act, m.language) + " · " + Fmt.clip(Fmt.safe(m.location), 160), Ui.CAPTION));
        addIntent(body, m);
        addExplain(body, m);
        if (!m.autoExec.isEmpty()) {
            body.addView(ui.space(6));
            body.addView(ui.text(R.string.macro_autoexec, Ui.LABEL));
            body.addView(pills(m.autoExec, R.color.arca_danger, R.color.arca_danger_container));
        }
        if (!m.suspicious.isEmpty()) {
            body.addView(ui.space(6));
            body.addView(ui.text(R.string.macro_suspicious, Ui.LABEL));
            body.addView(pills(m.suspicious, R.color.arca_warn, R.color.arca_warn_container));
        }
        if (!m.iocs.isEmpty()) {
            body.addView(ui.space(6));
            body.addView(ui.text(R.string.macro_iocs, Ui.LABEL));
            for (String ioc : m.iocs) {
                body.addView(selectableText(Fmt.clip(Fmt.safe(ioc), 300), Ui.MONO));
            }
        }
        if (!m.source.isEmpty()) {
            body.addView(ui.space(8));
            body.addView(ui.text(R.string.macro_source, Ui.LABEL));
            String shown = m.source.length() > MAX_SOURCE ? m.source.substring(0, MAX_SOURCE) : m.source;
            TextView code = selectableText(Fmt.safe(shown), Ui.MONO);
            code.setBackground(ui.rounded(ui.color(R.color.arca_code_bg), 0, 8));
            code.setPadding(ui.dp(10), ui.dp(8), ui.dp(10), ui.dp(8));
            HorizontalScrollView hs = new HorizontalScrollView(act);
            hs.setFocusable(true);
            hs.addView(code);
            body.addView(hs, ui.fillWidth());
            if (m.truncated || m.source.length() > MAX_SOURCE) {
                body.addView(ui.text(R.string.macro_truncated, Ui.CAPTION));
            }
            final String full = Fmt.safe(m.source);
            body.addView(ui.space(4));
            body.addView(ui.button(R.string.copy_source, Ui.TEXT_ONLY, R.drawable.ic_copy, new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    ui.copy("macro", full);
                }
            }));
        }
        return pair[0];
    }

    private void addIntent(LinearLayout container, Model.MacroModule m) {
        container.addView(ui.space(6));
        container.addView(ui.pill(Labels.macroIntent(act, m.intent),
            intentColor(m.intent), intentContainer(m.intent)), ui.wrapLp());
        container.addView(ui.space(4));
        container.addView(ui.text(Labels.macroIntentText(act, m.intent), Ui.SMALL));
        if (!m.behaviors.isEmpty()) {
            container.addView(ui.space(8));
            container.addView(ui.text(R.string.macro_what, Ui.LABEL));
            for (Model.Behavior b : m.behaviors) {
                LinearLayout row = ui.vbox();
                row.setPadding(0, ui.dp(4), 0, 0);
                row.addView(ui.text("• " + Labels.behavior(act, b.kind), Ui.BODY));
                String where = b.proc.isEmpty()
                    ? ui.str(R.string.macro_where_module, Fmt.clip(Fmt.safe(m.name), 80))
                    : ui.str(R.string.macro_where_function, Fmt.clip(Fmt.safe(m.name), 80), Fmt.clip(Fmt.safe(b.proc), 80));
                row.addView(ui.text(where, Ui.CAPTION));
                if (!b.detail.isEmpty()) {
                    row.addView(selectableText(Fmt.clip(Fmt.safe(b.detail), 240), Ui.MONO));
                }
                container.addView(row);
            }
        }
        if (!m.procs.isEmpty()) {
            container.addView(ui.space(6));
            container.addView(ui.text(ui.str(R.string.macro_procedures, Fmt.clip(Fmt.safe(joinNames(m.procs)), 300)), Ui.CAPTION));
        }
        container.addView(ui.space(6));
        container.addView(ui.text(R.string.macro_safe_here, Ui.SMALL));
        container.addView(ui.text(R.string.macro_reading_note, Ui.CAPTION));
    }

    private void addExplain(LinearLayout container, Model.MacroModule m) {
        final Model.Explain e = m.explain;
        if (e == null) {
            return;
        }
        final boolean ru = "ru".equals(act.getResources().getConfiguration().getLocales().get(0).getLanguage());
        final LinearLayout body = ui.vbox();
        body.setVisibility(View.GONE);
        body.addView(ui.space(6));
        body.addView(ui.text(R.string.explain_part1, Ui.LABEL));
        int fg = "Hostile".equals(e.verdict) ? R.color.arca_danger : "Harmless".equals(e.verdict) ? R.color.arca_unknown : R.color.arca_warn;
        int bg = "Hostile".equals(e.verdict) ? R.color.arca_danger_container : "Harmless".equals(e.verdict) ? R.color.arca_unknown_container : R.color.arca_warn_container;
        body.addView(ui.pill(Fmt.clip(Fmt.safe(e.title.of(ru)), 120), fg, bg), ui.wrapLp());
        body.addView(ui.space(4));
        body.addView(selectableText(Fmt.clip(Fmt.safe(e.summary.of(ru)), 600), Ui.BODY));
        body.addView(ui.space(8));
        body.addView(ui.text(R.string.explain_part2, Ui.LABEL));
        for (int n = 0; n < e.steps.size(); n++) {
            body.addView(selectableText((n + 1) + ". " + Fmt.clip(Fmt.safe(e.steps.get(n).of(ru)), 400), Ui.SMALL));
        }
        if (!e.iocs.isEmpty()) {
            body.addView(ui.space(8));
            body.addView(ui.text(R.string.explain_part3, Ui.LABEL));
            for (String[] ioc : e.iocs) {
                body.addView(selectableText(Fmt.clip(Fmt.safe(ioc[0] + ": " + ioc[1]), 300), Ui.MONO));
            }
        }
        body.addView(ui.space(8));
        body.addView(ui.text(R.string.explain_part4, Ui.LABEL));
        container.addView(ui.space(6));
        final Button[] toggle = new Button[1];
        toggle[0] = ui.button(R.string.explain_more, Ui.OUTLINE, 0, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                boolean show = body.getVisibility() != View.VISIBLE;
                body.setVisibility(show ? View.VISIBLE : View.GONE);
                toggle[0].setText(show ? R.string.explain_less : R.string.explain_more);
                Ui.markExpandable(toggle[0], show);
            }
        });
        Ui.markExpandable(toggle[0], false);
        container.addView(toggle[0]);
        container.addView(body);
    }

    private View linksSection(Model.Report r) {
        LinearLayout col = sectionHeader(R.string.tab_links, r.refs.size(), R.string.links_note);
        List<View> rows = new ArrayList<>();
        for (int i = 0; i < r.refs.size(); i++) {
            final Model.Ref ref = r.refs.get(i);
            LinearLayout[] pair = dividedRow(i > 0, 10);
            LinearLayout item = pair[1];
            item.setMinimumHeight(ui.dp(Ui.TOUCH));
            item.setBackground(ui.ripple(ui.rounded(0, 0, 8)));
            item.addView(ui.text(Fmt.clip(Fmt.safe(ref.target), 240), Ui.MONO));
            item.addView(ui.space(4));
            LinearLayout tags = ui.hbox();
            tags.addView(ui.pill(Labels.refClass(act, ref.cls), R.color.arca_on_surface, R.color.arca_surface_variant));
            tags.addView(ui.hspace(6));
            tags.addView(ui.pill(Labels.refKind(act, ref.kind), R.color.arca_on_surface, R.color.arca_surface_variant));
            if (ref.auto) {
                tags.addView(ui.hspace(6));
                tags.addView(ui.pill(ui.str(R.string.ref_auto), R.color.arca_danger, R.color.arca_danger_container));
            }
            item.addView(tags);
            if (!ref.location.isEmpty()) {
                item.addView(ui.space(2));
                item.addView(singleMiddle(Fmt.clip(Fmt.safe(ref.location), 200)));
            }
            item.setClickable(true);
            item.setFocusable(true);
            item.setOnClickListener(Ui.debounced(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    ui.showAddress(act, ui.str(R.string.link_dialog_title), ref.target);
                }
            }));
            rows.add(pair[0]);
        }
        appendChunked(col, rows);
        return col;
    }

    private View metaSection(Model.Report r) {
        LinearLayout col = sectionHeader(R.string.tab_meta, r.meta.size(), R.string.meta_note);
        List<View> rows = new ArrayList<>();
        for (int i = 0; i < r.meta.size(); i++) {
            Model.Meta m = r.meta.get(i);
            LinearLayout[] pair = dividedRow(i > 0, 8);
            LinearLayout item = pair[1];
            String label = Labels.metaKey(act, m.key);
            if (!m.name.isEmpty()) {
                label = label + ": " + Fmt.clip(Fmt.safe(m.name), 80);
            }
            item.addView(ui.text(label, Ui.CAPTION));
            item.addView(selectableText(Fmt.clip(Fmt.safe(m.value), 800), Ui.BODY));
            if (!m.source.isEmpty()) {
                item.addView(singleMiddle(Fmt.clip(Fmt.safe(m.source), 160)));
            }
            rows.add(pair[0]);
        }
        appendChunked(col, rows);
        return col;
    }

    private View embeddedSection(Model.Report r) {
        LinearLayout col = sectionHeader(R.string.tab_embedded, r.embedded.size(), R.string.embedded_note);
        List<View> rows = new ArrayList<>();
        for (int i = 0; i < r.embedded.size(); i++) {
            final Model.Embedded e = r.embedded.get(i);
            LinearLayout[] pair = dividedRow(i > 0, 10);
            LinearLayout item = pair[1];
            item.addView(ui.text(Labels.embeddedKind(act, e.kind), Ui.LABEL));
            if (!e.file.isEmpty()) {
                item.addView(factRow(ui.str(R.string.emb_file), Fmt.clip(Fmt.safe(e.file), 160), true));
            }
            if (!e.className.isEmpty()) {
                item.addView(factRow(ui.str(R.string.emb_class), Fmt.clip(Fmt.safe(e.className), 120), true));
            }
            if (!e.clsid.isEmpty()) {
                item.addView(factRow("CLSID", Fmt.safe(e.clsid), true));
            }
            item.addView(factRow(ui.str(R.string.emb_size), Fmt.size(e.size), false));
            item.addView(factRow(ui.str(R.string.emb_location), Fmt.clip(Fmt.safe(e.location), 200), true));
            if (!e.sha256.isEmpty()) {
                LinearLayout row = ui.hbox();
                row.addView(factRow(ui.str(R.string.sha256_label), Fmt.grouped(e.sha256), true), ui.weight(1f));
                row.addView(ui.iconButton(R.drawable.ic_copy, R.string.copy_hash, new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        ui.copy("SHA-256", e.sha256);
                    }
                }));
                item.addView(row, ui.fillWidth());
            }
            rows.add(pair[0]);
        }
        appendChunked(col, rows);
        return col;
    }

    // ---- shared helpers ---------------------------------------------------------------------

    View factRow(CharSequence label, CharSequence value, boolean mono) {
        LinearLayout l = ui.vbox();
        l.setPadding(0, ui.dp(5), 0, ui.dp(5));
        l.addView(ui.text(label, Ui.CAPTION));
        l.addView(selectableText(value, mono ? Ui.MONO : Ui.BODY));
        return l;
    }

    private LinearLayout[] dividedRow(boolean dividerAbove, int padVerticalDp) {
        LinearLayout wrap = ui.vbox();
        if (dividerAbove) {
            wrap.addView(ui.divider());
        }
        LinearLayout inner = ui.vbox();
        inner.setPadding(0, ui.dp(padVerticalDp), 0, ui.dp(padVerticalDp));
        wrap.addView(inner, ui.fillWidth());
        return new LinearLayout[] {wrap, inner};
    }

    private LinearLayout sectionHeader(int titleRes, int count, int noteRes) {
        LinearLayout col = ui.vbox();
        col.addView(sectionHeading(ui.str(titleRes) + " · " + count));
        col.addView(ui.text(noteRes, Ui.SMALL));
        col.addView(ui.space(6));
        return col;
    }

    private TextView selectableText(CharSequence s, int style) {
        TextView t = ui.text(s, style);
        t.setTextIsSelectable(true);
        return t;
    }

    private TextView singleMiddle(String s) {
        TextView t = ui.text(s, Ui.CAPTION);
        t.setEllipsize(TextUtils.TruncateAt.MIDDLE);
        t.setMaxLines(1);
        return t;
    }

    private void appendChunked(final LinearLayout col, final List<View> rows) {
        int shown = 0;
        for (; shown < rows.size() && shown < CHUNK; shown++) {
            col.addView(rows.get(shown));
        }
        if (shown < rows.size()) {
            addMore(col, rows, shown);
        }
    }

    private void addMore(final LinearLayout col, final List<View> rows, final int from) {
        final View[] more = new View[1];
        more[0] = ui.button(ui.str(R.string.show_more, rows.size() - from), Ui.OUTLINE, 0, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                col.removeView(more[0]);
                int end = Math.min(rows.size(), from + CHUNK);
                for (int i = from; i < end; i++) {
                    col.addView(rows.get(i));
                }
                if (end < rows.size()) {
                    addMore(col, rows, end);
                }
            }
        });
        col.addView(more[0], ui.fillWidth());
    }

    private View sectionHeading(String text) {
        TextView t = ui.heading(text, Ui.TITLE);
        t.setPadding(0, ui.dp(4), 0, ui.dp(6));
        return t;
    }

    private View groupHeader(String text) {
        TextView t = ui.heading(text, Ui.LABEL);
        t.setPadding(0, ui.dp(10), 0, ui.dp(6));
        return t;
    }

    private View pills(List<String> items, int fg, int bg) {
        LinearLayout wrap = ui.vbox();
        LinearLayout line = ui.hbox();
        int width = 0;
        int pad = Adaptive.padding(act);
        int availDp = Adaptive.twoPane(act)
            ? Math.min(Adaptive.widthDp(act) - (Adaptive.leftPane(act) + pad * 2) - 1, 860) - pad * 2 - 24
            : Math.min(Adaptive.widthDp(act), Adaptive.readingWidth(act)) - pad * 2 - 24;
        int limit = ui.dp(Math.max(200, availDp));
        for (String s : items) {
            TextView p = ui.pill(Fmt.clip(Fmt.safe(s), 40), fg, bg);
            p.measure(View.MeasureSpec.UNSPECIFIED, View.MeasureSpec.UNSPECIFIED);
            int w = p.getMeasuredWidth() + ui.dp(6);
            if (width + w > limit && line.getChildCount() > 0) {
                wrap.addView(line);
                line = ui.hbox();
                width = 0;
            }
            LinearLayout.LayoutParams lp = ui.wrapLp();
            lp.topMargin = ui.dp(4);
            lp.rightMargin = ui.dp(6);
            line.addView(p, lp);
            width += w;
        }
        wrap.addView(line);
        return wrap;
    }

    private static String joinNames(List<String> names) {
        StringBuilder sb = new StringBuilder();
        for (String n : names) {
            if (sb.length() > 0) {
                sb.append(", ");
            }
            sb.append(n);
        }
        return sb.toString();
    }

    private static int intentColor(String intent) {
        int rank = Model.intentRank(intent);
        return rank == 2 ? R.color.arca_danger : rank == 0 ? R.color.arca_unknown : R.color.arca_warn;
    }

    private static int intentContainer(String intent) {
        int rank = Model.intentRank(intent);
        return rank == 2 ? R.color.arca_danger_container : rank == 0 ? R.color.arca_unknown_container : R.color.arca_warn_container;
    }

    private static int dangerOf(String c) {
        switch (c) {
            case "ActiveContent": return R.string.danger_active_content;
            case "RemoteContent": return R.string.danger_remote_content;
            case "Concealment": return R.string.danger_concealment;
            case "Structural": return R.string.danger_structural;
            case "Encryption": return R.string.danger_encryption;
            case "PrivacyLeak": return R.string.danger_privacy_leak;
            default: return R.string.danger_other;
        }
    }

    private static int adviceOf(String c) {
        switch (c) {
            case "ActiveContent": return R.string.advice_active_content;
            case "RemoteContent": return R.string.advice_remote_content;
            case "Concealment": return R.string.advice_concealment;
            case "Structural": return R.string.advice_structural;
            case "Encryption": return R.string.advice_encryption;
            case "PrivacyLeak": return R.string.advice_privacy_leak;
            default: return R.string.advice_other;
        }
    }
}
