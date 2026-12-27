// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.graphics.Typeface;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.util.DisplayMetrics;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.arca.viewer.Engine;
import org.arca.viewer.MainActivity;
import org.arca.viewer.Native;
import org.arca.viewer.R;
import org.arca.viewer.core.Breakpoints;
import org.arca.viewer.core.Fmt;
import org.arca.viewer.core.Model;

import java.util.Locale;

/**
 * Facts for a bug report: the engine and its pinned sandbox module, this device and window,
 * and a self-test that runs a built-in document through the whole sandbox. Nothing is sent
 * anywhere; the report is text that the person copies if they want to.
 */
public final class DiagnosticsScreen extends Screen {
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final int WIDE_ROW_DP = 520;
    private static final int LABEL_COL_DP = 180;
    private static final long COPY_FEEDBACK_MS = 1600L;

    // Survive rebuilds (rotation, folding) while the test runs on its own thread.
    private static boolean testRunning;
    private static Model.SelfTest lastTest;
    private static String lastTestError;
    private static DiagnosticsScreen visible;

    public DiagnosticsScreen(MainActivity act) {
        super(act);
        visible = this;
    }

    @Override
    public View build() {
        LinearLayout col = ui.vbox();
        col.addView(sectionHeading(R.string.diag_engine), ui.fillWidth());
        col.addView(engineSection(), ui.fillWidth());

        col.addView(ui.space(20));
        col.addView(sectionHeading(R.string.diag_device), ui.fillWidth());
        col.addView(deviceSection(), ui.fillWidth());

        col.addView(ui.space(20));
        col.addView(sectionHeading(R.string.diag_selftest), ui.fillWidth());
        col.addView(selfTestSection(), ui.fillWidth());

        col.addView(ui.space(20));
        final Button copyReport = ui.button(R.string.diag_copy_report, Ui.OUTLINE, R.drawable.ic_copy, null);
        copyReport.setContentDescription(ui.str(R.string.diag_copy_report));
        final Runnable resetReportLabel = new Runnable() {
            @Override
            public void run() {
                if (copyReport.isAttachedToWindow()) {
                    copyReport.setText(R.string.diag_copy_report);
                }
            }
        };
        copyReport.setOnClickListener(Ui.debounced(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                ui.copy("arca-diagnostics", report());
                v.announceForAccessibility(ui.str(R.string.copied));
                copyReport.removeCallbacks(resetReportLabel);
                copyReport.setText(R.string.copied);
                copyReport.postDelayed(resetReportLabel, COPY_FEEDBACK_MS);
            }
        }));
        col.addView(copyReport, ui.fillWidth());

        col.addView(ui.space(8));
        TextView privacy = ui.text(R.string.diag_privacy, Ui.CAPTION);
        privacy.setPadding(ui.dp(4), 0, ui.dp(4), 0);
        col.addView(privacy, ui.fillWidth());

        return page(header(ui.str(R.string.diagnostics_title), true), scrollColumn(col, 720, Adaptive.padding(act)));
    }

    // ---- sections ---------------------------------------------------------------------------

    private View engineSection() {
        LinearLayout group = sectionGroup();
        addRow(group, true, kvRow(ui.str(R.string.diag_app), appLine(), true, null));
        Engine.State state = Engine.state();
        if (state == Engine.State.READY) {
            Model.EngineInfo i = Engine.info();
            Model.ReleaseInfo r = Engine.release();
            addRow(group, false, kvRow(ui.str(R.string.diag_engine_version), engineVersionLine(i), true, null));
            addRow(group, false, kvRow(ui.str(R.string.diag_guest_hash), Fmt.grouped(i.guestSha256), true,
                copyHashButton(i.guestSha256)));
            addRow(group, false, kvRow(ui.str(R.string.diag_isolation), isolationLine(), false, null));
            addRow(group, false, kvRow(ui.str(R.string.diag_permissions), ui.str(R.string.diag_permissions_value), false, null));
            addRow(group, false, kvRow(ui.str(R.string.diag_limits),
                ui.str(R.string.diag_limits_value, Fmt.size(i.maxInputBytes), Fmt.size(i.maxMemoryBytes)), false, null));
            addRow(group, false, kvRow(ui.str(R.string.diag_build_kind),
                ui.str(r.ready ? R.string.diag_build_release : R.string.diag_build_dev), false, null));
        } else if (state == Engine.State.FAILED) {
            addRow(group, false, kvRow(ui.str(R.string.diag_permissions), ui.str(R.string.diag_permissions_value), false, null));
            LinearLayout box = ui.vbox();
            box.setPadding(ui.dp(16), ui.dp(14), ui.dp(16), ui.dp(14));
            TextView t = ui.text(R.string.home_engine_failed, Ui.BODY);
            t.setTextColor(ui.color(R.color.arca_danger));
            box.addView(t);
            String reason = Fmt.safe(Engine.failure());
            if (!reason.isEmpty()) {
                box.addView(ui.space(6));
                TextView detail = ui.text(reason, Ui.MONO);
                detail.setTextIsSelectable(true);
                detail.setLineSpacing(0f, 1.25f);
                box.addView(detail);
            }
            addRow(group, false, box);
        } else {
            addRow(group, false, kvRow(ui.str(R.string.diag_permissions), ui.str(R.string.diag_permissions_value), false, null));
            TextView t = ui.text(R.string.home_engine_starting, Ui.BODY);
            t.setTextColor(ui.color(R.color.arca_on_surface_variant));
            t.setPadding(ui.dp(16), ui.dp(14), ui.dp(16), ui.dp(14));
            addRow(group, false, t);
        }
        return group;
    }

    private View deviceSection() {
        LinearLayout group = sectionGroup();
        addRow(group, true, kvRow(ui.str(R.string.diag_android), androidLine(), false, null));
        addRow(group, false, kvRow(ui.str(R.string.diag_abis), abiLine(), true, null));
        addRow(group, false, kvRow(ui.str(R.string.diag_screen), screenLine(), false, null));
        addRow(group, false, kvRow(ui.str(R.string.diag_window), windowLine(), false, null));
        return group;
    }

    private View selfTestSection() {
        LinearLayout group = sectionGroup();
        LinearLayout top = ui.vbox();
        top.setPadding(ui.dp(16), ui.dp(14), ui.dp(16), ui.dp(14));
        top.addView(ui.text(R.string.diag_selftest_note, Ui.SMALL), ui.fillWidth());
        top.addView(ui.space(12));
        if (testRunning) {
            TextView running = ui.text(R.string.diag_selftest_running, Ui.BODY);
            running.setTextColor(ui.color(R.color.arca_on_surface_variant));
            running.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            top.addView(running, ui.fillWidth());
        } else {
            View run = ui.button(lastTest == null ? R.string.diag_selftest_run : R.string.diag_selftest_again,
                Ui.TONAL, 0, new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        runSelfTest();
                    }
                });
            run.setEnabled(Engine.state() == Engine.State.READY);
            top.addView(run, ui.fillWidth());
        }
        group.addView(top, ui.fillWidth());

        if (lastTestError != null) {
            TextView err = ui.text(Fmt.safe(lastTestError), Ui.MONO);
            err.setTextColor(ui.color(R.color.arca_danger));
            err.setTextIsSelectable(true);
            err.setLineSpacing(0f, 1.25f);
            err.setPadding(ui.dp(16), ui.dp(12), ui.dp(16), ui.dp(12));
            err.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            addRow(group, false, err);
        }

        if (lastTest != null) {
            int passed = 0;
            long totalMs = 0;
            for (Model.SelfTestStep s : lastTest.steps) {
                if (s.ok) {
                    passed++;
                }
                if (s.ms > 0) {
                    totalMs += s.ms;
                }
            }
            LinearLayout verdictRow = ui.hbox();
            verdictRow.setGravity(Gravity.CENTER_VERTICAL);
            verdictRow.setPadding(ui.dp(16), ui.dp(12), ui.dp(16), ui.dp(12));
            verdictRow.addView(ui.icon(lastTest.ok ? R.drawable.ic_verdict_clean : R.drawable.ic_verdict_danger,
                lastTest.ok ? R.color.arca_safe : R.color.arca_danger, 20));
            verdictRow.addView(ui.hspace(10));
            LinearLayout verdictCol = ui.vbox();
            TextView verdict = ui.heading(ui.str(lastTest.ok ? R.string.diag_selftest_ok : R.string.diag_selftest_failed),
                Ui.LABEL);
            verdict.setTextColor(ui.color(lastTest.ok ? R.color.arca_safe : R.color.arca_danger));
            verdict.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            verdictCol.addView(verdict, ui.fillWidth());
            TextView summary = ui.text(ui.str(R.string.diag_selftest_summary, passed, lastTest.steps.size(), totalMs),
                Ui.CAPTION);
            summary.setTextColor(ui.color(R.color.arca_on_surface_variant));
            verdictCol.addView(ui.space(2));
            verdictCol.addView(summary, ui.fillWidth());
            verdictRow.addView(verdictCol, ui.weight(1f));
            addRow(group, false, verdictRow);

            for (Model.SelfTestStep s : lastTest.steps) {
                addRow(group, false, selfTestStepRow(s));
            }
        }
        return group;
    }

    private View selfTestStepRow(Model.SelfTestStep s) {
        String title = stepTitle(s.name);
        String duration = ui.str(R.string.diag_step_ms, s.ms);
        LinearLayout row = ui.hbox();
        row.setGravity(Gravity.TOP);
        row.setPadding(ui.dp(16), ui.dp(10), ui.dp(16), ui.dp(10));
        row.setContentDescription(title + ", "
            + ui.str(s.ok ? R.string.diag_step_ok : R.string.diag_step_failed) + ", " + duration);

        ImageView icon = ui.icon(s.ok ? R.drawable.ic_verdict_clean : R.drawable.ic_verdict_danger,
            s.ok ? R.color.arca_safe : R.color.arca_danger, 18);
        LinearLayout.LayoutParams iconLp = Ui.lp(ui.dp(18), ui.dp(18));
        iconLp.topMargin = ui.dp(2);
        row.addView(icon, iconLp);

        LinearLayout mid = ui.vbox();
        TextView name = ui.text(title, Ui.SMALL);
        name.setTextColor(ui.color(s.ok ? R.color.arca_on_surface : R.color.arca_danger));
        mid.addView(name, ui.fillWidth());
        if (!s.detail.isEmpty()) {
            mid.addView(ui.space(2));
            TextView detail = ui.text(Fmt.clip(Fmt.safe(s.detail), 200), Ui.CAPTION);
            detail.setTextColor(ui.color(s.ok ? R.color.arca_on_surface_variant : R.color.arca_danger));
            detail.setTextIsSelectable(true);
            mid.addView(detail, ui.fillWidth());
        }
        LinearLayout.LayoutParams midLp = ui.weight(1f);
        midLp.leftMargin = ui.dp(12);
        midLp.rightMargin = ui.dp(12);
        row.addView(mid, midLp);

        TextView ms = ui.text(duration, Ui.MONO);
        ms.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f);
        ms.setTextColor(ui.color(R.color.arca_on_surface_variant));
        ms.setSingleLine(true);
        row.addView(ms, ui.wrapLp());
        return row;
    }

    private String stepTitle(String id) {
        String safe = Fmt.safe(id);
        switch (safe) {
            case "guest_integrity":
                return ui.str(R.string.diag_step_guest_integrity);
            case "ooxml_tracker_scan":
                return ui.str(R.string.diag_step_ooxml_tracker_scan);
            case "pdf_active_neutralize":
                return ui.str(R.string.diag_step_pdf_active_neutralize);
            case "disguised_exec_reject":
                return ui.str(R.string.diag_step_disguised_exec_reject);
            case "mms_media_inspect":
                return ui.str(R.string.diag_step_mms_media_inspect);
            case "preview_extract":
                return ui.str(R.string.diag_step_preview_extract);
            case "sanitize_verify":
                return ui.str(R.string.diag_step_sanitize_verify);
            case "isolation_cleanup":
                return ui.str(R.string.diag_step_isolation_cleanup);
            default:
                return Fmt.clip(safe, 48);
        }
    }

    // ---- layout primitives ------------------------------------------------------------------

    private TextView sectionHeading(int titleRes) {
        TextView t = ui.heading(ui.str(titleRes), Ui.LABEL);
        t.setTextColor(ui.color(R.color.arca_on_surface_variant));
        t.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        t.setPadding(ui.dp(4), 0, ui.dp(4), ui.dp(8));
        return t;
    }

    private LinearLayout sectionGroup() {
        LinearLayout l = ui.vbox();
        l.setBackground(ui.rounded(ui.color(R.color.arca_surface), ui.color(R.color.arca_outline), 12));
        return l;
    }

    private void addRow(LinearLayout group, boolean first, View row) {
        if (!first) {
            View div = new View(act);
            div.setBackgroundColor(ui.color(R.color.arca_outline));
            LinearLayout.LayoutParams lp = Ui.lp(ViewGroup.LayoutParams.MATCH_PARENT, Math.max(1, ui.dp(1)));
            lp.leftMargin = ui.dp(16);
            lp.rightMargin = ui.dp(16);
            group.addView(div, lp);
        }
        group.addView(row, ui.fillWidth());
    }

    private View kvRow(CharSequence label, CharSequence value, boolean mono, View trailing) {
        int widthDp = Adaptive.widthDp(act);
        boolean wide = widthDp >= WIDE_ROW_DP
            && (widthDp >= 720 || act.getResources().getConfiguration().fontScale < 1.6f);
        TextView k = ui.text(label, Ui.SMALL);
        k.setTextColor(ui.color(R.color.arca_on_surface_variant));
        k.setLetterSpacing(0f);

        TextView v = ui.text(value, mono ? Ui.MONO : Ui.BODY);
        v.setTextColor(ui.color(R.color.arca_on_surface));
        v.setTextIsSelectable(true);
        if (mono) {
            v.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f);
            v.setLineSpacing(0f, 1.25f);
        }

        LinearLayout outer = ui.hbox();
        outer.setGravity(wide ? Gravity.TOP : Gravity.CENTER_VERTICAL);
        int padEnd = trailing == null ? ui.dp(16) : ui.dp(4);
        outer.setPadding(ui.dp(16), ui.dp(trailing == null ? 12 : 8), padEnd, ui.dp(trailing == null ? 12 : 8));

        if (wide) {
            LinearLayout.LayoutParams kLp = Ui.lp(ui.dp(LABEL_COL_DP), ViewGroup.LayoutParams.WRAP_CONTENT);
            kLp.rightMargin = ui.dp(16);
            if (trailing != null) {
                kLp.topMargin = ui.dp(4);
            }
            outer.addView(k, kLp);

            LinearLayout.LayoutParams vLp = ui.weight(1f);
            if (trailing != null) {
                vLp.topMargin = ui.dp(4);
                vLp.rightMargin = ui.dp(4);
            }
            outer.addView(v, vLp);
        } else {
            LinearLayout pair = ui.vbox();
            pair.addView(k, ui.fillWidth());
            pair.addView(ui.space(3));
            pair.addView(v, ui.fillWidth());
            LinearLayout.LayoutParams pLp = ui.weight(1f);
            if (trailing != null) {
                pLp.rightMargin = ui.dp(4);
            }
            outer.addView(pair, pLp);
        }

        if (trailing != null) {
            outer.addView(trailing);
        }
        return outer;
    }

    private View copyHashButton(final String rawHash) {
        final ImageButton[] holder = new ImageButton[1];
        final Runnable reset = new Runnable() {
            @Override
            public void run() {
                ImageButton b = holder[0];
                if (b != null && b.isAttachedToWindow()) {
                    b.setBackground(ui.ripple(ui.rounded(0, 0, 24)));
                    b.setImageTintList(ColorStateList.valueOf(ui.color(R.color.arca_primary)));
                }
            }
        };
        ImageButton b = ui.iconButton(R.drawable.ic_copy, R.string.copy_hash, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                ui.copy("arca-guest-sha256", rawHash == null ? "" : rawHash);
                v.announceForAccessibility(ui.str(R.string.copied));
                v.removeCallbacks(reset);
                v.setBackground(ui.ripple(ui.rounded(ui.color(R.color.arca_primary_container), 0, 24)));
                ((ImageButton) v).setImageTintList(ColorStateList.valueOf(ui.color(R.color.arca_on_primary_container)));
                v.postDelayed(reset, COPY_FEEDBACK_MS);
            }
        });
        holder[0] = b;
        b.setImageTintList(ColorStateList.valueOf(ui.color(R.color.arca_primary)));
        return b;
    }

    // ---- self-test --------------------------------------------------------------------------

    private void runSelfTest() {
        if (testRunning || Engine.state() != Engine.State.READY) {
            return;
        }
        testRunning = true;
        lastTestError = null;
        act.refresh();
        Thread t = new Thread(new Runnable() {
            @Override
            public void run() {
                Model.SelfTest result = null;
                String error = null;
                try {
                    byte[] json = Native.selfTest();
                    if (json == null) {
                        error = "the self-test returned nothing";
                    } else {
                        result = Model.parseSelfTest(json);
                    }
                } catch (RuntimeException e) {
                    error = e.toString();
                }
                final Model.SelfTest r = result;
                final String err = error;
                MAIN.post(new Runnable() {
                    @Override
                    public void run() {
                        testRunning = false;
                        lastTest = r;
                        lastTestError = err;
                        if (visible != null) {
                            visible.onSessionChanged();
                        }
                    }
                });
            }
        }, "arca-selftest");
        t.start();
    }

    @Override
    public void onSessionChanged() {
        act.refresh();
    }

    @Override
    public void onLeave() {
        if (visible == this) {
            visible = null;
        }
    }

    // ---- the text report --------------------------------------------------------------------

    private String appLine() {
        return "Arca " + versionName() + " (" + versionCode() + ")";
    }

    @SuppressWarnings("deprecation")
    private String versionName() {
        try {
            PackageInfo pi = act.getPackageManager().getPackageInfo(act.getPackageName(), 0);
            return pi.versionName == null ? "?" : pi.versionName;
        } catch (PackageManager.NameNotFoundException | RuntimeException e) {
            return "?";
        }
    }

    @SuppressWarnings("deprecation")
    private long versionCode() {
        try {
            PackageInfo pi = act.getPackageManager().getPackageInfo(act.getPackageName(), 0);
            return pi.versionCode;
        } catch (PackageManager.NameNotFoundException | RuntimeException e) {
            return -1;
        }
    }

    private String androidLine() {
        return "Android " + Build.VERSION.RELEASE + " (API " + Build.VERSION.SDK_INT + "), "
            + Build.MANUFACTURER + " " + Build.MODEL;
    }

    private String abiLine() {
        StringBuilder sb = new StringBuilder();
        for (String abi : Build.SUPPORTED_ABIS) {
            if (sb.length() > 0) {
                sb.append(", ");
            }
            sb.append(abi);
        }
        String arch = Engine.state() == Engine.State.READY ? " | engine: " + Engine.info().arch : "";
        return sb + arch;
    }

    private String screenLine() {
        DisplayMetrics m = act.getResources().getDisplayMetrics();
        return String.format(Locale.ROOT, "%d × %d px, %.0f dpi (%.2f×)", m.widthPixels, m.heightPixels,
            m.densityDpi * 1f, m.density);
    }

    private String windowLine() {
        int w = Adaptive.widthDp(act);
        int h = Adaptive.heightDp(act);
        String cls;
        switch (Breakpoints.widthClass(w)) {
            case Breakpoints.COMPACT: cls = "compact"; break;
            case Breakpoints.MEDIUM: cls = "medium"; break;
            default: cls = "expanded"; break;
        }
        return w + " × " + h + " dp, " + cls + (Adaptive.isShort(act) ? ", short" : "")
            + (Adaptive.isLandscape(act) ? ", landscape" : ", portrait")
            + (Adaptive.twoPane(act) ? ", two-pane" : "") + "; " + Hinge.describe();
    }

    /** The level of isolation in force, named as it is; never the level the manifest merely asks for. */
    private String isolationLine() {
        switch (org.arca.viewer.Isolation.level()) {
            case PROCESS_ISOLATED:
                return ui.str(R.string.diag_isolation_process);
            case PROCESS_SEPARATE:
                return ui.str(R.string.diag_isolation_separate);
            case IN_PROCESS:
                String why = org.arca.viewer.Isolation.detail();
                return ui.str(R.string.diag_isolation_in_process) + (why.isEmpty() ? "" : " (" + Fmt.clip(Fmt.safe(why), 120) + ")");
            default:
                return ui.str(R.string.diag_isolation_unknown);
        }
    }

    private String engineVersionLine(Model.EngineInfo i) {
        String sandboxVer = Fmt.safe(i.sandboxVersion).trim();
        if (sandboxVer.isEmpty()) {
            return i.engine + " (ABI " + i.abi + ")";
        }
        return i.engine + " · sandbox " + sandboxVer + " (ABI " + i.abi + ")";
    }

    private String report() {
        StringBuilder sb = new StringBuilder();
        sb.append(appLine()).append('\n');
        sb.append(androidLine()).append('\n');
        sb.append("ABI: ").append(abiLine()).append('\n');
        sb.append("Screen: ").append(screenLine()).append('\n');
        sb.append("Window: ").append(windowLine()).append('\n');
        sb.append("Permissions: ").append(ui.str(R.string.diag_permissions_value)).append('\n');
        if (Engine.state() == Engine.State.READY) {
            Model.EngineInfo i = Engine.info();
            sb.append("Engine: ").append(engineVersionLine(i)).append('\n');
            sb.append("Guest SHA-256: ").append(i.guestSha256).append('\n');
            sb.append("Isolation: ").append(isolationLine()).append('\n');
            sb.append("Limits: ").append(Fmt.size(i.maxInputBytes)).append(" input, ")
                .append(Fmt.size(i.maxMemoryBytes)).append(" sandbox memory\n");
            sb.append("Release build: ").append(Engine.release().ready ? "yes" : "no").append('\n');
        } else {
            sb.append("Engine: ").append(Engine.state()).append(' ').append(Fmt.safe(Engine.failure())).append('\n');
        }
        if (lastTest != null) {
            int passed = 0;
            long totalMs = 0;
            for (Model.SelfTestStep s : lastTest.steps) {
                if (s.ok) {
                    passed++;
                }
                if (s.ms > 0) {
                    totalMs += s.ms;
                }
            }
            sb.append("Self-test: ").append(lastTest.ok ? "ok" : "FAILED")
                .append(" (").append(passed).append('/').append(lastTest.steps.size())
                .append(", ").append(totalMs).append(" ms)\n");
            for (Model.SelfTestStep s : lastTest.steps) {
                sb.append("  ").append(s.ok ? "ok   " : "FAIL ").append(s.name).append(' ').append(s.ms).append(" ms");
                if (!s.detail.isEmpty()) {
                    sb.append(" — ").append(Fmt.clip(Fmt.safe(s.detail), 200));
                }
                sb.append('\n');
            }
        }
        return sb.toString();
    }
}
