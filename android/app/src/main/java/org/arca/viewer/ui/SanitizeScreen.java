// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.res.ColorStateList;
import android.net.Uri;
import android.view.Gravity;
import android.view.PointerIcon;
import android.view.View;
import android.widget.CheckBox;
import android.widget.CompoundButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;

import org.arca.viewer.MainActivity;
import org.arca.viewer.Native;
import org.arca.viewer.R;
import org.arca.viewer.Session;
import org.arca.viewer.core.Capabilities;
import org.arca.viewer.core.Fmt;
import org.arca.viewer.core.Model;

import java.lang.ref.WeakReference;

/**
 * Builds a sterile copy of a document: rebuilt without macros, embedded objects, external
 * references or other active content, then scanned again before it is offered. The original file
 * is never touched; the copy is written only where the person chooses with the system picker.
 */
public final class SanitizeScreen extends Screen {
    /** Shown at most this many changes before "and N more". */
    private static final int MAX_ACTIONS = 100;
    private static final float DISABLED_ALPHA = 0.45f;
    private static final int SECTION_GAP_DP = 16;
    private static final int ROW_PAD_V_DP = 10;

    // Option choices survive rotation or fold changes while the app lives.
    private static int selected = Native.SANITIZE_STRIP_METADATA | Native.SANITIZE_REMOVE_CUSTOM_XML;

    // Per-document transient state tied to the current report instance and SHA-256 so consent
    // never carries over to another document or across unlock/session changes.
    private static WeakReference<Model.Report> lastReport = new WeakReference<>(null);
    private static String lastSha256;
    private static int lastUnlock;
    /**
     * The reader agreed that the sterile copy of a document opened with a password is written
     * without encryption (the engine refuses such a copy without this consent).
     */
    private static boolean decryptedAgreed;
    private static boolean actionsOpen;

    public SanitizeScreen(MainActivity act) {
        super(act);
    }

    /** Clears per-document consent and disclosure state when the document or lock changes. */
    private static void syncDocumentState(Session s) {
        if (s == null || s.phase() != Session.Phase.READY) {
            resetTransientState();
            return;
        }
        Model.Report report = s.report();
        String sha = report == null ? null : report.sha256;
        int unlock = s.unlock();
        boolean sameDoc = report != null
            && report == lastReport.get()
            && sha != null
            && !sha.isEmpty()
            && sha.equals(lastSha256);
        if (!sameDoc || unlock != lastUnlock) {
            decryptedAgreed = false;
            actionsOpen = false;
            lastReport = new WeakReference<>(report);
            lastSha256 = sha;
            lastUnlock = unlock;
        }
        if (unlock == 0) {
            decryptedAgreed = false;
        }
    }

    private static void resetTransientState() {
        decryptedAgreed = false;
        actionsOpen = false;
        lastReport = new WeakReference<>(null);
        lastSha256 = null;
        lastUnlock = 0;
    }

    @Override
    public View build() {
        final Session s = Session.get();
        syncDocumentState(s);
        if (s.phase() != Session.Phase.READY) {
            act.getWindow().getDecorView().post(new Runnable() {
                @Override
                public void run() {
                    act.home();
                }
            });
            return new View(act);
        }
        Session.SanitizeState st = s.sanitize();
        if (st.running) {
            return working();
        }
        if (st.failure != null) {
            return failureView(ui.str(R.string.sanitize_title), st.failure, new Runnable() {
                @Override
                public void run() {
                    Session cur = Session.get();
                    cur.startSanitize(flagsFor(cur));
                }
            });
        }
        if (st.ready()) {
            return result(s, st);
        }
        return options(s);
    }

    /** The options to send: the size of a copy only means something for a picture. */
    private static int flagsFor(Session s) {
        syncDocumentState(s);
        String format = s.report() == null ? "" : s.report().format;
        int flags = Capabilities.isPicture(format) ? selected : selected & ~Native.SANITIZE_FULL_SIZE;
        // Only a ready document opened with a password needs (and gets) the explicit consent.
        return s.phase() == Session.Phase.READY && s.unlock() != 0 && decryptedAgreed
            ? flags | Native.SANITIZE_ALLOW_DECRYPTED_COPY
            : flags;
    }

    /**
     * For a document opened with a password: the warning that the copy will open without one, and
     * the reader's explicit agreement, without which the copy cannot be made.
     */
    private View decryptedConsent(final Session s, final View start) {
        LinearLayout warn = ui.vbox();
        warn.setBackground(ui.rounded(ui.color(R.color.arca_warn_container), ui.color(R.color.arca_warn), 12));
        int p = ui.dp(16);
        warn.setPadding(p, p, p, ui.dp(8));

        LinearLayout head = ui.hbox();
        head.addView(ui.icon(R.drawable.ic_lock, R.color.arca_warn, 20));
        head.addView(ui.hspace(10));
        TextView t = ui.heading(ui.str(R.string.sanitize_decrypted_warning_title), Ui.LABEL);
        t.setTextColor(ui.color(R.color.arca_warn));
        head.addView(t, ui.weight(1f));
        warn.addView(head, ui.fillWidth());

        warn.addView(ui.space(6));
        TextView body = ui.text(R.string.sanitize_decrypted_warning_text, Ui.BODY);
        body.setLineSpacing(0f, 1.2f);
        warn.addView(body, ui.fillWidth());
        warn.addView(ui.space(10));
        warn.addView(ui.divider());

        final LinearLayout agreeRow = ui.hbox();
        agreeRow.setMinimumHeight(ui.dp(Ui.TOUCH));
        agreeRow.setPadding(0, ui.dp(6), 0, ui.dp(6));
        agreeRow.setBackground(ui.ripple(ui.rounded(0, 0, 8)));

        TextView agreeLabel = ui.text(R.string.sanitize_decrypted_agree, Ui.LABEL);
        agreeLabel.setTextColor(ui.color(R.color.arca_on_surface));
        agreeRow.addView(agreeLabel, ui.weight(1f));
        agreeRow.addView(ui.hspace(12));

        final CheckBox agree = new CheckBox(act);
        agree.setMinWidth(ui.dp(Ui.TOUCH));
        agree.setMinHeight(ui.dp(Ui.TOUCH));
        agree.setGravity(Gravity.CENTER);
        agree.setClickable(false);
        agree.setFocusable(false);
        agree.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        agree.setButtonTintList(ColorStateList.valueOf(ui.color(R.color.arca_warn)));
        agree.setChecked(decryptedAgreed);
        agree.setOnCheckedChangeListener(new CompoundButton.OnCheckedChangeListener() {
            @Override
            public void onCheckedChanged(CompoundButton b, boolean checked) {
                syncDocumentState(s);
                boolean allowed = checked && s.phase() == Session.Phase.READY && s.unlock() != 0;
                decryptedAgreed = allowed;
                Ui.markCheckable(agreeRow, allowed);
                applyStartState(start, allowed);
            }
        });
        agreeRow.addView(agree, ui.wrapLp());

        agreeRow.setContentDescription(ui.str(R.string.sanitize_decrypted_agree));
        Ui.markCheckable(agreeRow, decryptedAgreed);
        agreeRow.setClickable(true);
        agreeRow.setFocusable(true);
        agreeRow.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                agree.toggle();
            }
        });
        agreeRow.setPointerIcon(PointerIcon.getSystemIcon(act, PointerIcon.TYPE_HAND));
        warn.addView(agreeRow, ui.fillWidth());

        applyStartState(start, decryptedAgreed);
        return warn;
    }

    private static void applyStartState(View start, boolean enabled) {
        start.setEnabled(enabled);
        start.setAlpha(enabled ? 1f : DISABLED_ALPHA);
    }

    // ---- options ----------------------------------------------------------------------------

    private View options(final Session s) {
        LinearLayout col = ui.vbox();
        TextView intro = ui.text(R.string.sanitize_intro, Ui.BODY);
        intro.setLineSpacing(0f, 1.2f);
        col.addView(intro, ui.fillWidth());
        col.addView(ui.space(SECTION_GAP_DP));

        String format = s.report() == null ? "" : s.report().format;
        boolean picture = Capabilities.isPicture(format);
        boolean pdf = "Pdf".equals(format);
        boolean odf = format.startsWith("Od");
        boolean legacy = "Doc".equals(format) || "Xls".equals(format) || "Ppt".equals(format) || "Rtf".equals(format);

        // Flat tinted summary of what is always stripped (no bordered box nesting).
        LinearLayout always = ui.banner(R.color.arca_surface_variant);
        always.addView(ui.heading(ui.str(R.string.sanitize_always_title), Ui.LABEL));
        always.addView(ui.space(4));
        TextView alwaysText = ui.text(picture ? R.string.sanitize_always_text_picture : R.string.sanitize_always_text, Ui.SMALL);
        alwaysText.setLineSpacing(0f, 1.2f);
        always.addView(alwaysText, ui.fillWidth());
        col.addView(always, ui.fillWidth());

        if (pdf || odf || legacy || picture) {
            int note = picture ? R.string.sanitize_note_picture
                : pdf ? R.string.sanitize_note_pdf
                : legacy ? R.string.sanitize_note_legacy
                : R.string.sanitize_note_odf;
            col.addView(ui.space(12));
            TextView noteView = ui.text(note, Ui.SMALL);
            noteView.setLineSpacing(0f, 1.2f);
            col.addView(noteView, ui.fillWidth());
        }

        col.addView(ui.space(20));
        col.addView(ui.heading(ui.str(picture ? R.string.sanitize_size_title : R.string.sanitize_options_title), Ui.TITLE));
        col.addView(ui.space(8));
        col.addView(ui.divider());

        if (picture) {
            col.addView(optionRow(R.string.opt_full_size, R.string.opt_full_size_desc, Native.SANITIZE_FULL_SIZE), ui.fillWidth());
        } else {
            col.addView(optionRow(R.string.opt_metadata, R.string.opt_metadata_desc, Native.SANITIZE_STRIP_METADATA), ui.fillWidth());
            if (!pdf && !odf && !legacy) {
                col.addView(ui.divider());
                col.addView(optionRow(R.string.opt_custom_xml, R.string.opt_custom_xml_desc, Native.SANITIZE_REMOVE_CUSTOM_XML), ui.fillWidth());
            }
            col.addView(ui.divider());
            col.addView(optionRow(R.string.opt_comments, R.string.opt_comments_desc, Native.SANITIZE_REMOVE_COMMENTS), ui.fillWidth());
            if (!pdf) {
                col.addView(ui.divider());
                col.addView(optionRow(R.string.opt_revisions, R.string.opt_revisions_desc, Native.SANITIZE_ACCEPT_REVISIONS), ui.fillWidth());
            }
        }
        col.addView(ui.divider());

        col.addView(ui.space(12));
        TextView untouched = ui.text(R.string.sanitize_original_untouched, Ui.CAPTION);
        untouched.setLineSpacing(0f, 1.2f);
        col.addView(untouched, ui.fillWidth());
        col.addView(ui.space(SECTION_GAP_DP));

        View start = ui.button(R.string.sanitize_start, Ui.PRIMARY, R.drawable.ic_sanitize, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                syncDocumentState(s);
                if (s.phase() != Session.Phase.READY) {
                    return;
                }
                if (s.unlock() != 0 && !decryptedAgreed) {
                    return;
                }
                s.startSanitize(flagsFor(s));
            }
        });
        LinearLayout footer = ui.vbox();
        ui.bar(footer, true);
        int hPad = ui.dp(Adaptive.padding(act));
        footer.setPadding(hPad, ui.dp(12), hPad, ui.dp(14));
        if (s.unlock() != 0) {
            footer.addView(decryptedConsent(s, start), ui.fillWidth());
            footer.addView(ui.space(12));
        } else {
            applyStartState(start, true);
        }
        footer.addView(start, ui.fillWidth());
        LinearLayout body = ui.vbox();
        body.addView(scrollColumn(col, 640, Adaptive.padding(act)),
            new LinearLayout.LayoutParams(android.view.ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        body.addView(footer, ui.fillWidth());
        return page(header(ui.str(R.string.sanitize_title), true), body);
    }

    private View optionRow(int titleRes, int descRes, final int flag) {
        final LinearLayout row = ui.hbox();
        row.setMinimumHeight(ui.dp(Ui.TOUCH));
        row.setPadding(ui.dp(4), ui.dp(ROW_PAD_V_DP), ui.dp(4), ui.dp(ROW_PAD_V_DP));
        row.setBackground(ui.ripple(ui.rounded(0, 0, 8)));

        LinearLayout labels = ui.vbox();
        labels.addView(ui.text(titleRes, Ui.BODY), ui.fillWidth());
        labels.addView(ui.space(2));
        TextView desc = ui.text(descRes, Ui.CAPTION);
        desc.setLineSpacing(0f, 1.2f);
        labels.addView(desc, ui.fillWidth());
        row.addView(labels, ui.weight(1f));
        row.addView(ui.hspace(16));

        final CheckBox cb = new CheckBox(act);
        cb.setMinWidth(ui.dp(Ui.TOUCH));
        cb.setMinHeight(ui.dp(Ui.TOUCH));
        cb.setGravity(Gravity.CENTER);
        cb.setClickable(false);
        cb.setFocusable(false);
        cb.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        cb.setButtonTintList(ColorStateList.valueOf(ui.color(R.color.arca_primary)));
        boolean isChecked = (selected & flag) != 0;
        cb.setChecked(isChecked);
        cb.setOnCheckedChangeListener(new CompoundButton.OnCheckedChangeListener() {
            @Override
            public void onCheckedChanged(CompoundButton b, boolean checked) {
                selected = checked ? selected | flag : selected & ~flag;
                Ui.markCheckable(row, checked);
            }
        });
        row.addView(cb, ui.wrapLp());

        row.setContentDescription(ui.str(titleRes) + ". " + ui.str(descRes));
        Ui.markCheckable(row, isChecked);
        row.setClickable(true);
        row.setFocusable(true);
        row.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                cb.toggle();
            }
        });
        row.setPointerIcon(PointerIcon.getSystemIcon(act, PointerIcon.TYPE_HAND));
        return row;
    }

    // ---- working ----------------------------------------------------------------------------

    private View working() {
        LinearLayout col = ui.vbox();
        col.setGravity(Gravity.CENTER_HORIZONTAL);
        col.setPadding(ui.dp(24), ui.dp(24), ui.dp(24), ui.dp(24));
        col.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);

        ProgressBar bar = new ProgressBar(act);
        bar.setIndeterminate(true);
        bar.setIndeterminateTintList(ColorStateList.valueOf(ui.color(R.color.arca_primary)));
        bar.setContentDescription(ui.str(R.string.sanitize_building));
        col.addView(bar, new LinearLayout.LayoutParams(ui.dp(48), ui.dp(48)));

        col.addView(ui.space(16));
        TextView t = ui.heading(ui.str(R.string.sanitize_building), Ui.TITLE);
        t.setGravity(Gravity.CENTER);
        col.addView(t, ui.fillWidth());

        col.addView(ui.space(6));
        TextView note = ui.text(R.string.sanitize_building_note, Ui.CAPTION);
        note.setGravity(Gravity.CENTER);
        note.setLineSpacing(0f, 1.2f);
        col.addView(note, ui.fillWidth());

        col.addView(ui.space(24));
        col.addView(ui.button(R.string.cancel, Ui.OUTLINE, R.drawable.ic_close, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                Session.get().cancel();
            }
        }));
        return page(header(ui.str(R.string.sanitize_title), true), centered(col, 480));
    }

    // ---- result -----------------------------------------------------------------------------

    private View result(final Session s, final Session.SanitizeState st) {
        final Model.SanitizedInfo info = st.info;
        boolean clean = info.verdict == Model.Verdict.CLEAN;
        int fg = clean ? R.color.arca_safe : R.color.arca_unknown;
        int bg = clean ? R.color.arca_safe_container : R.color.arca_unknown_container;

        LinearLayout col = ui.vbox();
        LinearLayout banner = ui.banner(bg);
        banner.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        LinearLayout head = ui.hbox();
        head.addView(ui.icon(clean ? R.drawable.ic_verdict_clean : R.drawable.ic_verdict_unknown, fg, 28));
        head.addView(ui.hspace(12));
        TextView title = ui.heading(ui.str(clean ? R.string.sanitize_done_clean_title : R.string.sanitize_done_unverified_title), Ui.TITLE);
        title.setTextColor(ui.color(fg));
        head.addView(title, ui.weight(1f));
        banner.addView(head, ui.fillWidth());
        banner.addView(ui.space(8));
        TextView bannerText = ui.text(clean ? R.string.sanitize_done_clean_text : R.string.sanitize_done_unverified_text, Ui.BODY);
        bannerText.setLineSpacing(0f, 1.2f);
        banner.addView(bannerText, ui.fillWidth());
        col.addView(banner, ui.fillWidth());

        col.addView(ui.space(SECTION_GAP_DP));
        col.addView(fact(ui.str(R.string.format_label), Labels.format(act, info.format), false), ui.fillWidth());
        col.addView(ui.divider());
        col.addView(fact(ui.str(R.string.sanitize_size), Fmt.size(info.size), false), ui.fillWidth());
        if (!info.sha256.isEmpty()) {
            col.addView(ui.divider());
            col.addView(fact(ui.str(R.string.sha256_label), Fmt.grouped(info.sha256), true), ui.fillWidth());
        }

        col.addView(ui.space(12));
        col.addView(actionsSection(info), ui.fillWidth());
        col.addView(ui.space(SECTION_GAP_DP));

        if (st.saving) {
            LinearLayout row = ui.hbox();
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setMinimumHeight(ui.dp(Ui.TOUCH));
            row.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            ProgressBar bar = new ProgressBar(act);
            bar.setIndeterminate(true);
            bar.setIndeterminateTintList(ColorStateList.valueOf(ui.color(R.color.arca_primary)));
            bar.setContentDescription(ui.str(R.string.sanitize_saving));
            row.addView(bar, new LinearLayout.LayoutParams(ui.dp(24), ui.dp(24)));
            row.addView(ui.hspace(12));
            row.addView(ui.text(R.string.sanitize_saving, Ui.BODY), ui.weight(1f));
            col.addView(row, ui.fillWidth());
        } else {
            if (st.saved) {
                LinearLayout ok = ui.banner(R.color.arca_safe_container);
                ok.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
                TextView savedText = ui.text(ui.str(R.string.sanitize_saved, Fmt.size(st.savedBytes)), Ui.BODY);
                savedText.setTextColor(ui.color(R.color.arca_safe));
                ok.addView(savedText, ui.fillWidth());
                if (s.unlock() != 0) {
                    ok.addView(ui.space(4));
                    TextView dec = ui.text(R.string.sanitize_decrypted_done, Ui.SMALL);
                    dec.setTextColor(ui.color(R.color.arca_on_surface));
                    ok.addView(dec, ui.fillWidth());
                }
                col.addView(ok, ui.fillWidth());
                col.addView(ui.space(12));
                if (st.savedUri != null) {
                    final Uri copy = st.savedUri;
                    final String mime = Fmt.mimeOf(info.format);
                    col.addView(ui.button(R.string.share_sterile, Ui.PRIMARY, R.drawable.ic_share, new View.OnClickListener() {
                        @Override
                        public void onClick(View v) {
                            Share.send(act, copy, mime, R.string.share_sterile);
                        }
                    }), ui.fillWidth());
                    col.addView(ui.space(8));
                }
            } else if (st.saveFailure != null) {
                LinearLayout bad = ui.banner(R.color.arca_danger_container);
                bad.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
                TextView t = ui.heading(ui.str(R.string.sanitize_save_failed), Ui.LABEL);
                t.setTextColor(ui.color(R.color.arca_danger));
                bad.addView(t, ui.fillWidth());
                bad.addView(ui.space(4));
                bad.addView(ui.text(Errors.text(st.saveFailure.status, s.isPicture()), Ui.BODY), ui.fillWidth());
                bad.addView(ui.space(4));
                String tech = Errors.code(st.saveFailure.status)
                    + (st.saveFailure.technical.isEmpty() ? "" : ": " + Fmt.safe(st.saveFailure.technical));
                TextView mono = ui.text(tech, Ui.MONO);
                mono.setTextIsSelectable(true);
                bad.addView(mono, ui.fillWidth());
                col.addView(bad, ui.fillWidth());
                col.addView(ui.space(12));
            }
            col.addView(ui.button(
                st.saved ? R.string.sanitize_save_again : R.string.sanitize_save,
                st.saved ? Ui.OUTLINE : Ui.PRIMARY,
                R.drawable.ic_save,
                new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        String ext = Fmt.extensionOf(info.format);
                        act.pickSaveLocation(Fmt.sterileName(s.name(), ext), Fmt.mimeOf(info.format));
                    }
                }), ui.fillWidth());
        }

        col.addView(ui.space(8));
        col.addView(ui.button(R.string.sanitize_change_options, Ui.TEXT_ONLY, 0, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                Session.get().closeSanitize();
                act.refresh();
            }
        }), ui.fillWidth());
        col.addView(ui.space(8));
        TextView untouched = ui.text(R.string.sanitize_original_untouched, Ui.CAPTION);
        untouched.setLineSpacing(0f, 1.2f);
        col.addView(untouched, ui.fillWidth());
        return page(header(ui.str(R.string.sanitize_title), true), scrollColumn(col, 640, Adaptive.padding(act)));
    }

    private View actionsSection(Model.SanitizedInfo info) {
        LinearLayout section = ui.vbox();
        section.addView(ui.divider());

        int n = info.actions.size();
        String summaryText = ui.str(R.string.sanitize_actions_title, n);
        TextView summary = ui.heading(summaryText, Ui.LABEL);
        final ImageView chevron = ui.icon(
            actionsOpen ? R.drawable.ic_chevron_up : R.drawable.ic_chevron_down,
            R.color.arca_on_surface_variant,
            24);

        final LinearLayout head = ui.hbox();
        head.setMinimumHeight(ui.dp(Ui.TOUCH));
        head.setPadding(ui.dp(4), ui.dp(8), ui.dp(4), ui.dp(8));
        head.setBackground(ui.ripple(ui.rounded(0, 0, 8)));
        head.addView(summary, ui.weight(1f));
        head.addView(ui.hspace(8));
        head.addView(chevron);
        head.setContentDescription(summaryText);
        Ui.markExpandable(head, actionsOpen);
        section.addView(head, ui.fillWidth());

        final LinearLayout body = ui.vbox();
        body.setPadding(ui.dp(4), 0, ui.dp(4), ui.dp(10));
        if (n == 0) {
            body.addView(ui.text(R.string.sanitize_no_actions, Ui.SMALL), ui.fillWidth());
        } else {
            int shown = Math.min(n, MAX_ACTIONS);
            for (int i = 0; i < shown; i++) {
                Model.SanitizeAction a = info.actions.get(i);
                LinearLayout entry = ui.vbox();
                entry.setPadding(0, ui.dp(4), 0, ui.dp(4));
                entry.addView(ui.text(Labels.sanitizeAction(act, a.kind), Ui.SMALL), ui.fillWidth());
                if (!a.target.isEmpty()) {
                    entry.addView(ui.text(Fmt.middle(Fmt.safe(a.target), 72), Ui.CAPTION), ui.fillWidth());
                }
                body.addView(entry, ui.fillWidth());
            }
            if (n > shown) {
                body.addView(ui.space(4));
                body.addView(ui.text(ui.str(R.string.sanitize_more_actions, n - shown), Ui.CAPTION), ui.fillWidth());
            }
        }
        body.setVisibility(actionsOpen ? View.VISIBLE : View.GONE);
        section.addView(body, ui.fillWidth());
        section.addView(ui.divider());

        head.setClickable(true);
        head.setFocusable(true);
        head.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                actionsOpen = !actionsOpen;
                body.setVisibility(actionsOpen ? View.VISIBLE : View.GONE);
                chevron.setImageDrawable(act.getDrawable(
                    actionsOpen ? R.drawable.ic_chevron_up : R.drawable.ic_chevron_down));
                Ui.markExpandable(head, actionsOpen);
            }
        });
        head.setPointerIcon(PointerIcon.getSystemIcon(act, PointerIcon.TYPE_HAND));
        return section;
    }

    @Override
    public void onSessionChanged() {
        syncDocumentState(Session.get());
        act.refresh();
    }

    @Override
    public void onLeave() {
        resetTransientState();
        Session.get().closeSanitize();
    }
}
