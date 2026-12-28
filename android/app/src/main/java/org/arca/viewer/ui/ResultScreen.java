// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.Intent;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.arca.viewer.MainActivity;
import org.arca.viewer.R;
import org.arca.viewer.Session;
import org.arca.viewer.core.Capabilities;
import org.arca.viewer.core.Fmt;
import org.arca.viewer.core.Model;

import java.lang.ref.WeakReference;

/**
 * Document-first result screen: compact verdict strip, password prompt when needed, primary view
 * action above the fold, hairline-separated findings, and collapsible technical details via
 * {@link ResultFindings}.
 */
public final class ResultScreen extends Screen {
    // State that survives the screen being rebuilt when the window changes shape.
    // Weak reference: a closed document's report must not be kept alive by this screen.
    private static WeakReference<Model.Report> lastReport = new WeakReference<>(null);
    private static boolean detailsExpanded;

    // Snapshot of the session state this instance rendered (for onSessionChanged).
    private Session.Phase lastPhase;
    private WeakReference<Model.Report> renderedReport = new WeakReference<>(null);
    private int lastUnlock;
    private boolean lastUnlocking;
    private boolean lastWrongPassword;
    private boolean lastPreviewRunning;
    private boolean lastPreviewReady;
    private boolean lastPreviewCancelled;
    private Session.Failure lastPreviewFailure;

    public ResultScreen(MainActivity act) {
        super(act);
    }

    @Override
    public View build() {
        Session s = Session.get();
        final Model.Report r = s.report();
        snapshotSession(s);
        if (r == null || s.phase() != Session.Phase.READY) {
            act.getWindow().getDecorView().post(new Runnable() {
                @Override
                public void run() {
                    act.home();
                }
            });
            return new View(act);
        }
        if (r != lastReport.get()) {
            lastReport = new WeakReference<>(r);
            detailsExpanded = false;
        }

        View share = ui.iconButton(R.drawable.ic_share, R.string.share_report, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                shareReport(r);
            }
        });
        View head = header(ui.str(R.string.result_title), true, share);

        int pad = Adaptive.padding(act);
        View body;
        if (Adaptive.twoPane(act)) {
            LinearLayout cols = ui.hbox();
            cols.setGravity(Gravity.TOP);
            LinearLayout.LayoutParams left = new LinearLayout.LayoutParams(
                ui.dp(Adaptive.leftPane(act) + pad * 2),
                ViewGroup.LayoutParams.MATCH_PARENT);
            cols.addView(scrollColumn(summary(r), Adaptive.leftPane(act) + pad * 2, pad), left);
            cols.addView(ui.divider(), new LinearLayout.LayoutParams(
                Math.max(1, ui.dp(1)), ViewGroup.LayoutParams.MATCH_PARENT));
            cols.addView(scrollColumn(details(r), 860, pad), new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.MATCH_PARENT, 1f));
            body = cols;
        } else {
            LinearLayout col = ui.vbox();
            col.addView(summary(r));
            col.addView(ui.space(16));
            col.addView(details(r));
            body = scrollColumn(col, Adaptive.readingWidth(act), pad);
        }
        return page(head, body);
    }

    // ---- summary: compact verdict, password (if needed), file line, actions ----------------

    private View summary(final Model.Report r) {
        LinearLayout col = ui.vbox();
        col.addView(verdictBanner(r));
        if (r.needsPassword()) {
            col.addView(ui.space(10));
            col.addView(passwordCard());
        }
        col.addView(ui.space(12));
        col.addView(fileMeta(r));
        int opened = Session.get().unlock();
        if (opened != 0) {
            col.addView(ui.space(6));
            col.addView(ui.text(opened == 1 ? R.string.unlock_password_note : R.string.unlock_nopassword_note, Ui.SMALL));
        }
        col.addView(ui.space(14));
        col.addView(actions(r));
        return col;
    }

    private View verdictBanner(Model.Report r) {
        int icon;
        int fg;
        int bg;
        int title;
        int text;
        switch (r.verdict) {
            case CLEAN:
                icon = R.drawable.ic_verdict_clean;
                fg = R.color.arca_safe;
                bg = R.color.arca_safe_container;
                title = R.string.verdict_clean_title;
                text = R.string.verdict_clean_text;
                break;
            case HIDDEN_TRACKERS:
                icon = R.drawable.ic_verdict_warn;
                fg = R.color.arca_warn;
                bg = R.color.arca_warn_container;
                title = R.string.verdict_trackers_title;
                text = R.string.verdict_trackers_text;
                break;
            case ACTIVE_NEUTRALIZED:
                icon = R.drawable.ic_verdict_danger;
                fg = R.color.arca_danger;
                bg = R.color.arca_danger_container;
                title = R.string.verdict_active_title;
                text = R.string.verdict_active_text;
                break;
            case REJECTED:
                icon = R.drawable.ic_verdict_danger;
                fg = R.color.arca_danger;
                bg = R.color.arca_danger_container;
                title = R.string.verdict_rejected_title;
                text = R.string.verdict_rejected_text;
                break;
            default:
                icon = R.drawable.ic_verdict_unknown;
                fg = R.color.arca_unknown;
                bg = R.color.arca_unknown_container;
                title = R.string.verdict_unverified_title;
                text = R.string.verdict_unverified_text;
                break;
        }
        LinearLayout banner = ui.banner(bg);
        banner.setPadding(ui.dp(14), ui.dp(12), ui.dp(14), ui.dp(12));
        LinearLayout head = ui.hbox();
        head.addView(ui.icon(icon, fg, 28));
        head.addView(ui.hspace(10));
        TextView t = ui.heading(ui.str(title), Ui.TITLE);
        t.setTextColor(ui.color(fg));
        head.addView(t, ui.weight(1f));
        banner.addView(head);
        banner.addView(ui.space(4));
        TextView sub = ui.text(text, Ui.SMALL);
        sub.setTextColor(ui.color(R.color.arca_on_surface));
        banner.addView(sub);
        if (r.verdict == Model.Verdict.REJECTED && !r.rejection.isEmpty()) {
            banner.addView(ui.space(6));
            TextView reason = ui.text(ui.str(R.string.verdict_rejected_reason, Fmt.safe(r.rejection)), Ui.SMALL);
            reason.setTextColor(ui.color(R.color.arca_on_surface));
            banner.addView(reason);
        }
        banner.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        return banner;
    }

    /** Calm file identity strip: name (middle-ellipsized), format label and size. */
    private View fileMeta(Model.Report r) {
        Session s = Session.get();
        LinearLayout box = ui.vbox();
        TextView name = ui.text(Fmt.safe(s.name().isEmpty() ? "?" : s.name()), Ui.LABEL);
        name.setTextSize(15);
        name.setSingleLine(true);
        name.setEllipsize(TextUtils.TruncateAt.MIDDLE);
        box.addView(name);
        box.addView(ui.space(2));
        String meta = Labels.format(act, r.format) + (s.size() >= 0 ? " · " + Fmt.size(s.size()) : "");
        TextView metaLine = ui.text(meta, Ui.SMALL);
        metaLine.setMaxLines(2);
        box.addView(metaLine);
        return box;
    }

    /** Password prompt for encrypted Office packages and password-protected PDFs. */
    private View passwordCard() {
        LinearLayout card = ui.card();
        card.setPadding(ui.dp(16), ui.dp(14), ui.dp(16), ui.dp(14));
        card.addView(ui.heading(ui.str(R.string.password_card_title), Ui.LABEL));
        card.addView(ui.space(4));
        card.addView(ui.text(R.string.password_card_text, Ui.SMALL));
        card.addView(ui.space(10));
        final boolean wrong = Session.get().wrongPassword();
        if (wrong) {
            TextView err = ui.text(R.string.password_wrong, Ui.SMALL);
            err.setTextColor(ui.color(R.color.arca_danger));
            err.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            card.addView(err);
            card.addView(ui.space(8));
        }
        if (Session.get().unlocking()) {
            TextView opening = ui.text(R.string.password_opening, Ui.BODY);
            opening.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            card.addView(opening);
            return card;
        }
        card.addView(ui.button(R.string.password_button, Ui.PRIMARY, R.drawable.ic_lock, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                ui.askPassword(act, wrong, new Ui.PasswordListener() {
                    @Override
                    public void onPassword(char[] password) {
                        Session.get().unlock(password);
                    }
                });
            }
        }), ui.fillWidth());
        return card;
    }

    private View actions(final Model.Report r) {
        LinearLayout col = ui.vbox();
        boolean rejected = r.verdict == Model.Verdict.REJECTED;
        boolean needsPw = r.needsPassword();
        boolean isPicture = Model.isPictureFormat(r.format);
        boolean canPreview = !rejected && Capabilities.canPreview(r.format);
        boolean canRender = !rejected && Capabilities.canRender(r.format);
        boolean canSanitize = !rejected && Capabilities.canSanitize(r.format);
        boolean preferPages = Capabilities.preferPages(r.format);
        int primaryKind = needsPw ? Ui.OUTLINE : Ui.PRIMARY;

        if (isPicture) {
            if (canPreview) {
                col.addView(navButton(R.string.image_show, primaryKind, R.drawable.ic_eye, MainActivity.Route.PREVIEW), ui.fillWidth());
            } else if (!needsPw) {
                col.addView(ui.text(rejected ? R.string.preview_blocked_rejected : R.string.preview_not_available, Ui.CAPTION));
            }
        } else if (preferPages) {
            if (canRender) {
                col.addView(navButton(pagesLabel(r.format), primaryKind, R.drawable.ic_file, MainActivity.Route.PAGES), ui.fillWidth());
                if (canPreview) {
                    col.addView(ui.space(8));
                    col.addView(navButton(R.string.action_preview, Ui.OUTLINE, R.drawable.ic_eye, MainActivity.Route.PREVIEW), ui.fillWidth());
                }
            } else if (canPreview) {
                col.addView(navButton(R.string.action_preview, primaryKind, R.drawable.ic_eye, MainActivity.Route.PREVIEW), ui.fillWidth());
            } else if (!needsPw) {
                col.addView(ui.text(rejected ? R.string.preview_blocked_rejected : R.string.preview_not_available, Ui.CAPTION));
            }
        } else {
            if (canPreview) {
                col.addView(navButton(R.string.action_preview, primaryKind, R.drawable.ic_eye, MainActivity.Route.PREVIEW), ui.fillWidth());
                if (canRender) {
                    col.addView(ui.space(8));
                    col.addView(navButton(pagesLabel(r.format), Ui.OUTLINE, R.drawable.ic_file, MainActivity.Route.PAGES), ui.fillWidth());
                }
            } else if (canRender) {
                col.addView(navButton(pagesLabel(r.format), primaryKind, R.drawable.ic_file, MainActivity.Route.PAGES), ui.fillWidth());
            } else if (!needsPw) {
                col.addView(ui.text(rejected ? R.string.preview_blocked_rejected : R.string.preview_not_available, Ui.CAPTION));
            }
        }

        if (canSanitize) {
            col.addView(ui.space(8));
            col.addView(navButton(R.string.action_sanitize, Ui.OUTLINE, R.drawable.ic_sanitize, MainActivity.Route.SANITIZE), ui.fillWidth());
        }

        col.addView(ui.space(4));
        final boolean canSterile = canSanitize;
        col.addView(ui.button(R.string.share_document, Ui.TEXT_ONLY, R.drawable.ic_share, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                Session s = Session.get();
                Share.original(act, s.uri(), s.mime(), r, canSterile ? new Runnable() {
                    @Override
                    public void run() {
                        act.push(MainActivity.Route.SANITIZE);
                    }
                } : null);
            }
        }), ui.fillWidth());
        return col;
    }

    private View navButton(int labelRes, int kind, int iconRes, final MainActivity.Route route) {
        return ui.button(labelRes, kind, iconRes, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                act.push(route);
            }
        });
    }

    private static int pagesLabel(String format) {
        return Capabilities.isPresentation(format) ? R.string.slides_open : R.string.pages_open;
    }

    // ---- findings + collapsible technical details ------------------------------------------

    private View details(Model.Report r) {
        LinearLayout col = ui.vbox();
        ResultFindings sections = new ResultFindings(act, ui);
        col.addView(sections.findingsSection(r));
        col.addView(ui.space(16));
        col.addView(technicalDetailsSection(sections, r));
        return col;
    }

    /** Collapsible technical details section (collapsed by default, lazily populated). */
    private View technicalDetailsSection(final ResultFindings sections, final Model.Report r) {
        LinearLayout root = ui.vbox();
        root.addView(ui.divider());

        final boolean[] populated = new boolean[] {false};
        final LinearLayout body = ui.vbox();
        body.setVisibility(detailsExpanded ? View.VISIBLE : View.GONE);

        final ImageView chevron = ui.icon(
            detailsExpanded ? R.drawable.ic_chevron_up : R.drawable.ic_chevron_down,
            R.color.arca_on_surface_variant, 24);

        final LinearLayout headerRow = ui.hbox();
        headerRow.setMinimumHeight(ui.dp(Ui.TOUCH));
        headerRow.setPadding(0, ui.dp(8), 0, ui.dp(8));
        headerRow.setBackground(ui.ripple(ui.rounded(0, 0, 8)));
        headerRow.setClickable(true);
        headerRow.setFocusable(true);
        headerRow.addView(ui.heading(ui.str(R.string.technical_label), Ui.TITLE), ui.weight(1f));
        headerRow.addView(ui.hspace(8));
        headerRow.addView(chevron);
        headerRow.setContentDescription(ui.str(R.string.technical_label));
        Ui.markExpandable(headerRow, detailsExpanded);

        if (detailsExpanded) {
            populateTechnicalDetails(body, sections, r);
            populated[0] = true;
        }
        headerRow.setOnClickListener(Ui.debounced(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                detailsExpanded = !detailsExpanded;
                if (detailsExpanded && !populated[0]) {
                    populateTechnicalDetails(body, sections, r);
                    populated[0] = true;
                }
                body.setVisibility(detailsExpanded ? View.VISIBLE : View.GONE);
                chevron.setImageDrawable(act.getDrawable(
                    detailsExpanded ? R.drawable.ic_chevron_up : R.drawable.ic_chevron_down));
                Ui.markExpandable(headerRow, detailsExpanded);
            }
        }));
        root.addView(headerRow, ui.fillWidth());
        root.addView(body, ui.fillWidth());
        return root;
    }

    private void populateTechnicalDetails(LinearLayout col, ResultFindings sections, final Model.Report r) {
        Session s = Session.get();
        col.addView(ui.space(4));

        LinearLayout hashRow = ui.hbox();
        LinearLayout hashCol = ui.vbox();
        hashCol.addView(ui.text(R.string.sha256_label, Ui.CAPTION));
        TextView hash = ui.text(Fmt.grouped(r.sha256), Ui.MONO);
        hash.setTextIsSelectable(true);
        hashCol.addView(hash);
        hashRow.addView(hashCol, ui.weight(1f));
        hashRow.addView(ui.iconButton(R.drawable.ic_copy, R.string.copy_hash, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                ui.copy("SHA-256", r.sha256);
            }
        }));
        col.addView(hashRow, ui.fillWidth());
        col.addView(ui.divider());

        LinearLayout formatRow = ui.vbox();
        formatRow.setPadding(0, ui.dp(5), 0, ui.dp(5));
        formatRow.addView(ui.text(R.string.format_label, Ui.CAPTION));
        formatRow.addView(ui.text(Labels.format(act, r.format), Ui.BODY));
        TextView fmtCode = ui.text(Fmt.safe(r.format), Ui.MONO);
        fmtCode.setTextIsSelectable(true);
        formatRow.addView(fmtCode);
        col.addView(formatRow);
        if (s.size() >= 0) {
            col.addView(sections.factRow(ui.str(R.string.emb_size), Fmt.size(s.size()) + " (" + s.size() + " B)", false));
        }
        col.addView(sections.factRow(ui.str(R.string.stat_parts), Long.toString(r.parts), false));
        col.addView(sections.factRow(ui.str(R.string.stat_xml), Long.toString(r.xmlEvents), false));
        col.addView(sections.factRow(ui.str(R.string.stat_inflated), Fmt.size(r.inflated), false));
        col.addView(sections.factRow(ui.str(R.string.stat_nesting), Long.toString(r.nesting), false));
        col.addView(ui.space(4));
        col.addView(ui.text(R.string.details_note, Ui.CAPTION));

        sections.appendDetailSections(col, r);
        col.addView(ui.space(8));
    }

    // ---- sharing ----------------------------------------------------------------------------

    private void shareReport(Model.Report r) {
        Session s = Session.get();
        StringBuilder sb = new StringBuilder();
        sb.append(ui.str(R.string.share_report_header)).append('\n');
        sb.append(ui.str(R.string.file_label)).append(": ").append(Fmt.safe(s.name())).append('\n');
        sb.append(ui.str(R.string.format_label)).append(": ").append(Labels.format(act, r.format)).append('\n');
        sb.append("SHA-256: ").append(r.sha256).append('\n');
        sb.append(ui.str(R.string.verdict_label)).append(": ").append(verdictName(r.verdict)).append('\n');
        sb.append(ui.str(R.string.stat_trackers)).append(": ").append(r.trackers).append('\n');
        sb.append(ui.str(R.string.stat_active)).append(": ").append(r.active).append('\n');
        sb.append(ui.str(R.string.stat_findings)).append(": ").append(r.findings.size()).append("\n\n");
        int n = 0;
        for (Model.Finding f : r.findings) {
            if (n++ >= 40) {
                sb.append("…\n");
                break;
            }
            sb.append("- [").append(Labels.severity(act, f.severity)).append("] ")
                .append(Labels.threatTitle(act, f.kind));
            if (!f.detail.isEmpty()) {
                sb.append(": ").append(Fmt.clip(Fmt.safe(f.detail), 200));
            }
            sb.append('\n');
        }
        sb.append('\n').append(ui.str(R.string.share_report_footer));
        Intent send = new Intent(Intent.ACTION_SEND);
        send.setType("text/plain");
        send.putExtra(Intent.EXTRA_SUBJECT, ui.str(R.string.share_report_subject));
        send.putExtra(Intent.EXTRA_TEXT, sb.toString());
        try {
            act.startActivity(Intent.createChooser(send, ui.str(R.string.share_report)));
        } catch (RuntimeException ignored) {
            // no app can take it; nothing to do
        }
    }

    private String verdictName(Model.Verdict v) {
        switch (v) {
            case CLEAN: return ui.str(R.string.verdict_clean_title);
            case HIDDEN_TRACKERS: return ui.str(R.string.verdict_trackers_title);
            case ACTIVE_NEUTRALIZED: return ui.str(R.string.verdict_active_title);
            case REJECTED: return ui.str(R.string.verdict_rejected_title);
            default: return ui.str(R.string.verdict_unverified_title);
        }
    }

    // ---- session change tracking (P0 unlock fix) -------------------------------------------

    private void snapshotSession(Session s) {
        lastPhase = s.phase();
        renderedReport = new WeakReference<>(s.report());
        lastUnlock = s.unlock();
        lastUnlocking = s.unlocking();
        lastWrongPassword = s.wrongPassword();
        Session.PreviewState p = s.preview();
        lastPreviewRunning = p.running;
        lastPreviewReady = p.ready();
        lastPreviewCancelled = p.cancelled;
        lastPreviewFailure = p.failure;
    }

    private boolean hasSnapshotChanged(Session s) {
        Session.PreviewState p = s.preview();
        return s.phase() != lastPhase
            || s.report() != renderedReport.get()
            || s.unlock() != lastUnlock
            || s.unlocking() != lastUnlocking
            || s.wrongPassword() != lastWrongPassword
            || p.running != lastPreviewRunning
            || p.ready() != lastPreviewReady
            || p.cancelled != lastPreviewCancelled
            || p.failure != lastPreviewFailure;
    }

    @Override
    public void onSessionChanged() {
        Session s = Session.get();
        if (s.phase() != Session.Phase.READY || hasSnapshotChanged(s)) {
            act.refresh();
        }
    }
}
