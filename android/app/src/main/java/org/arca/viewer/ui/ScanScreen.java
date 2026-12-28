// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.res.ColorStateList;
import android.os.Handler;
import android.os.Looper;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;

import org.arca.viewer.Engine;
import org.arca.viewer.MainActivity;
import org.arca.viewer.Native;
import org.arca.viewer.R;
import org.arca.viewer.Session;
import org.arca.viewer.core.Fmt;

/** Progress while the file is read and inspected in the sandbox; the error page if that failed. */
public final class ScanScreen extends Screen {
    private final Handler handler = new Handler(Looper.getMainLooper());

    public ScanScreen(MainActivity act) {
        super(act);
    }

    @Override
    public View build() {
        Session s = Session.get();
        switch (s.phase()) {
            case READY:
                // Defer: replacing the route from inside build() would re-enter the activity.
                handler.post(new Runnable() {
                    @Override
                    public void run() {
                        if (Session.get().phase() == Session.Phase.READY) {
                            act.replace(MainActivity.Route.RESULT);
                        }
                    }
                });
                return page(header(ui.str(R.string.scan_title), false), new View(act));
            case FAILED:
                return failed(s);
            case IDLE:
                handler.post(new Runnable() {
                    @Override
                    public void run() {
                        if (Session.get().phase() == Session.Phase.IDLE) {
                            act.home();
                        }
                    }
                });
                return new View(act);
            default:
                return working(s);
        }
    }

    private View working(Session s) {
        LinearLayout col = ui.vbox();
        col.setGravity(Gravity.CENTER_HORIZONTAL);
        int padH = Adaptive.padding(act);
        col.setPadding(ui.dp(padH), ui.dp(24), ui.dp(padH), ui.dp(24));

        String name = s.name().isEmpty() ? "…" : Fmt.safe(s.name());
        TextView file = ui.text(name, Ui.TITLE);
        file.setGravity(Gravity.CENTER);
        file.setSingleLine(true);
        file.setEllipsize(TextUtils.TruncateAt.MIDDLE);
        col.addView(file, ui.fillWidth());
        if (s.size() >= 0) {
            col.addView(ui.space(4));
            TextView size = ui.text(Fmt.size(s.size()), Ui.SMALL);
            size.setGravity(Gravity.CENTER);
            col.addView(size, ui.fillWidth());
        }

        col.addView(ui.space(24));
        col.addView(ui.divider());
        col.addView(ui.space(28));

        ProgressBar bar = new ProgressBar(act);
        bar.setIndeterminate(true);
        bar.setIndeterminateTintList(ColorStateList.valueOf(ui.color(R.color.arca_primary)));
        bar.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        col.addView(bar, Ui.lp(ui.dp(44), ui.dp(44)));
        col.addView(ui.space(20));

        boolean reading = s.phase() == Session.Phase.READING;
        TextView status = ui.text(reading ? R.string.scan_reading : R.string.scan_inspecting, Ui.BODY);
        status.setGravity(Gravity.CENTER);
        status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        col.addView(status, ui.fillWidth());
        col.addView(ui.space(8));

        TextView note = ui.text(R.string.scan_note, Ui.CAPTION);
        note.setGravity(Gravity.CENTER);
        note.setLineSpacing(0f, 1.25f);
        col.addView(note, ui.fillWidth());
        col.addView(ui.space(28));

        View cancel = ui.button(R.string.cancel, Ui.OUTLINE, R.drawable.ic_close, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                Session.get().cancel();
                act.home();
            }
        });
        col.addView(cancel, ui.wrapLp());

        ScrollView sv = new ScrollView(act);
        sv.setFillViewport(true);
        sv.setClipToPadding(false);
        FrameLayout center = new FrameLayout(act);
        Ui.MaxWidthFrame inner = new Ui.MaxWidthFrame(act, ui.dp(480));
        inner.addView(col, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT));
        center.addView(inner, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));
        sv.addView(center, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT));
        return page(header(ui.str(R.string.scan_title), false), sv);
    }

    private View failed(Session s) {
        Session.Failure f = s.failure();
        int status = f == null ? Native.FAILED : f.status;
        boolean soft = status == Native.ENCRYPTED || status == Native.UNSUPPORTED;
        boolean picture = s.isPicture();
        LinearLayout col = ui.vbox();

        LinearLayout banner = ui.banner(soft ? R.color.arca_unknown_container : R.color.arca_danger_container);
        LinearLayout head = ui.hbox();
        int fg = soft ? R.color.arca_unknown : R.color.arca_danger;
        head.addView(ui.icon(status == Native.ENCRYPTED ? R.drawable.ic_lock
            : status == Native.UNSUPPORTED ? R.drawable.ic_verdict_unknown : R.drawable.ic_verdict_danger, fg, 32));
        head.addView(ui.hspace(12));
        TextView title = ui.heading(ui.str(Errors.title(status, picture)), Ui.TITLE);
        title.setTextColor(ui.color(fg));
        title.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        head.addView(title, ui.weight(1f));
        banner.addView(head);
        banner.addView(ui.space(8));
        banner.addView(ui.text(Errors.text(status, picture), Ui.BODY));
        if (status == Native.TOO_LARGE) {
            banner.addView(ui.space(6));
            banner.addView(ui.text(ui.str(R.string.err_too_large_limit, Engine.maxInputMiB()), Ui.SMALL));
        }
        col.addView(banner, ui.fillWidth());

        if (!s.name().isEmpty()) {
            col.addView(ui.space(16));
            col.addView(fact(ui.str(R.string.file_label), Fmt.safe(s.name()), false));
            col.addView(ui.space(4));
            col.addView(ui.divider());
            col.addView(ui.space(4));
        } else {
            col.addView(ui.space(12));
        }
        String technical = Errors.code(status) + (f == null || f.technical.isEmpty() ? "" : ": " + Fmt.safe(f.technical));
        col.addView(fact(ui.str(R.string.technical_label), technical, true));
        col.addView(ui.space(24));
        col.addView(ui.button(R.string.back_home, Ui.PRIMARY, 0, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                act.home();
            }
        }), ui.fillWidth());
        return page(header(ui.str(R.string.scan_title), true), scrollColumn(col, 560, Adaptive.padding(act)));
    }

    @Override
    public void onSessionChanged() {
        act.refresh();
    }

    @Override
    public void onLeave() {
        handler.removeCallbacksAndMessages(null);
    }
}
