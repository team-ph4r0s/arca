// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.res.ColorStateList;
import android.graphics.drawable.RippleDrawable;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.widget.FrameLayout;
import android.widget.ImageButton;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import org.arca.viewer.MainActivity;
import org.arca.viewer.R;
import org.arca.viewer.Session;
import org.arca.viewer.core.Fmt;
import org.arca.viewer.core.ImageFacts;

import java.util.ArrayList;
import java.util.List;

/**
 * A picture of the document on the whole screen, with pinch zoom, and what is known about it.
 *
 * <p>The pixels are the ones the sandbox built ({@link Session#loadImage}); this view only paints
 * them and never recycles bitmaps (they are owned by {@link Session}'s LRU cache). It is a layer
 * on the activity's own window, so the protection of the screen against screenshots (the setting)
 * applies to it without anything extra.
 */
public final class ImageViewer {
    private static final int BG_OLED = 0xFF0E1215;
    private static final int TEXT_PRIMARY = 0xFFF1F5F7;
    private static final int TEXT_SECONDARY = 0xFF95A3AD;
    private static final int ACCENT_WARN = 0xFFFBBF24;
    private static final int DIVIDER = 0xFF242D35;
    private static final int RIPPLE_LIGHT = 0x33F1F5F7;

    private ImageViewer() {}

    /** The overlay on the screen, or {@code null}. */
    private static FrameLayout current;
    /** In-flight {@link Session#loadImage} request belonging to {@link #current}, if any. */
    private static int pendingId = -1;
    private static Session.ImageCallback pendingCb;

    /** Closes the viewer if it is open; {@code true} if it was (the back gesture is then used up). */
    public static boolean dismiss() {
        int id = pendingId;
        Session.ImageCallback cb = pendingCb;
        pendingId = -1;
        pendingCb = null;
        if (cb != null && id >= 0) {
            Session.get().cancelImage(id, cb);
        }
        FrameLayout c = current;
        current = null;
        if (c == null) {
            return false;
        }
        if (c.getParent() instanceof ViewGroup) {
            ((ViewGroup) c.getParent()).removeView(c);
        }
        return true;
    }

    /** Opens picture {@code id}, loading it first if it is not at hand. */
    static void show(final MainActivity act, final int id, final String title) {
        dismiss();
        org.arca.viewer.Stats.recordPicture(act); // a local counter, nothing about the picture
        final Ui ui = new Ui(act);
        final FrameLayout overlay = new FrameLayout(act);
        overlay.setBackgroundColor(BG_OLED);
        overlay.setClickable(true);
        overlay.setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
            @Override
            public WindowInsets onApplyWindowInsets(View v, WindowInsets insets) {
                int[] i = org.arca.viewer.ui.Compat.insets(insets);
                v.setPadding(i[0], i[1], i[2], i[3]);
                return insets;
            }
        });
        ViewGroup content = (ViewGroup) act.getWindow().getDecorView();
        content.addView(overlay, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        overlay.requestApplyInsets();
        current = overlay;
        final Session s = Session.get();
        final Session.ImageCallback cb = new Session.ImageCallback() {
            @Override
            public void onImage(int loaded, Session.ImageResult r) {
                if (pendingCb == this) {
                    pendingId = -1;
                    pendingCb = null;
                }
                if (current == overlay) {
                    fill(act, ui, overlay, title, r);
                }
            }
        };
        Session.ImageResult have = s.cachedImage(id);
        if (have != null) {
            fill(act, ui, overlay, title, have);
        } else {
            fill(act, ui, overlay, title, null);
            pendingId = id;
            pendingCb = cb;
            s.loadImage(id, cb);
        }
    }

    private static void fill(final MainActivity act, final Ui ui, FrameLayout root,
                             String title, Session.ImageResult r) {
        root.removeAllViews();
        LinearLayout col = ui.vbox();
        LinearLayout bar = ui.hbox();
        bar.setPadding(ui.dp(4), ui.dp(4), ui.dp(8), ui.dp(4));
        ImageButton close = ui.iconButton(R.drawable.ic_back, R.string.back, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                dismiss();
            }
        });
        close.setImageTintList(ColorStateList.valueOf(TEXT_PRIMARY));
        close.setBackground(new RippleDrawable(ColorStateList.valueOf(RIPPLE_LIGHT), ui.rounded(0, 0, 24), null));
        bar.addView(close);
        String safeTitle = title == null ? "" : Fmt.clip(Fmt.safe(title), 80);
        TextView head = ui.heading(safeTitle.isEmpty() ? ui.str(R.string.image_title) : safeTitle, Ui.TITLE);
        head.setTextColor(TEXT_PRIMARY);
        head.setSingleLine(true);
        head.setEllipsize(TextUtils.TruncateAt.END);
        bar.addView(head, ui.weight(1f));
        final ZoomImageView zoom = r != null && r.bitmap != null ? new ZoomImageView(act, r.bitmap) : null;
        if (zoom != null) {
            TextView reset = ui.text(R.string.zoom_reset, Ui.LABEL);
            reset.setTextColor(TEXT_PRIMARY);
            reset.setGravity(Gravity.CENTER);
            reset.setMinHeight(ui.dp(Ui.TOUCH));
            reset.setMinimumHeight(ui.dp(Ui.TOUCH));
            reset.setMinWidth(ui.dp(Ui.TOUCH));
            reset.setMinimumWidth(ui.dp(Ui.TOUCH));
            reset.setPadding(ui.dp(12), ui.dp(8), ui.dp(12), ui.dp(8));
            reset.setBackground(new RippleDrawable(ColorStateList.valueOf(RIPPLE_LIGHT), ui.rounded(0, 0, 24), null));
            reset.setClickable(true);
            reset.setFocusable(true);
            reset.setOnClickListener(Ui.debounced(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    zoom.resetZoom();
                }
            }));
            bar.addView(reset, ui.wrapLp());
        }
        col.addView(bar, ui.fillWidth());
        if (r == null) {
            TextView t = ui.text(R.string.image_loading, Ui.BODY);
            t.setTextColor(TEXT_PRIMARY);
            t.setGravity(Gravity.CENTER);
            t.setPadding(ui.dp(24), ui.dp(48), ui.dp(24), ui.dp(24));
            t.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            col.addView(t, ui.fillWidth());
        } else if (zoom == null) {
            int status = r.failure == null ? 0 : r.failure.status;
            TextView t = ui.text(ui.str(Errors.pictureText(status)), Ui.BODY);
            t.setTextColor(TEXT_PRIMARY);
            t.setPadding(ui.dp(24), ui.dp(32), ui.dp(24), ui.dp(8));
            t.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            col.addView(t, ui.fillWidth());
            TextView f = ui.text(R.string.image_failed, Ui.SMALL);
            f.setTextColor(TEXT_SECONDARY);
            f.setPadding(ui.dp(24), 0, ui.dp(24), ui.dp(24));
            col.addView(f, ui.fillWidth());
        } else {
            zoom.setContentDescription(safeTitle.isEmpty()
                ? ui.str(R.string.image_title)
                : ui.str(R.string.image_description, safeTitle));
            col.addView(zoom, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
            TextView hint = ui.text(R.string.image_zoom_hint, Ui.CAPTION);
            hint.setTextColor(TEXT_SECONDARY);
            hint.setGravity(Gravity.CENTER);
            hint.setPadding(ui.dp(12), ui.dp(4), ui.dp(12), ui.dp(4));
            col.addView(hint, ui.fillWidth());
            View hairline = new View(act);
            hairline.setBackgroundColor(DIVIDER);
            col.addView(hairline, Ui.lp(ViewGroup.LayoutParams.MATCH_PARENT, Math.max(1, ui.dp(1))));
            col.addView(infoPanel(ui, r.facts), ui.fillWidth());
        }
        root.addView(col, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
    }

    /** The lines about what was done to the picture and what the file carried, in a scroller of limited height. */
    private static View infoPanel(Ui ui, ImageFacts f) {
        LinearLayout lines = ui.vbox();
        lines.setPadding(ui.dp(16), ui.dp(8), ui.dp(16), ui.dp(12));
        for (String n : processing(ui, f)) {
            TextView t = ui.text(n, Ui.SMALL);
            t.setTextColor(TEXT_PRIMARY);
            lines.addView(t, ui.fillWidth());
        }
        List<String> hidden = hiddenParts(ui, f);
        if (!hidden.isEmpty()) {
            lines.addView(ui.space(6));
            TextView title = ui.heading(ui.str(R.string.image_info_hidden_title), Ui.LABEL);
            title.setTextColor(ACCENT_WARN);
            lines.addView(title, ui.fillWidth());
            for (String n : hidden) {
                TextView t = ui.text("• " + n, Ui.SMALL);
                t.setTextColor(TEXT_SECONDARY);
                lines.addView(t, ui.fillWidth());
            }
        }
        ScrollView sv = new ScrollView(ui.context) {
            @Override
            protected void onMeasure(int widthSpec, int heightSpec) {
                int cap = (int) (getResources().getDisplayMetrics().heightPixels * 0.33f);
                super.onMeasure(widthSpec, MeasureSpec.makeMeasureSpec(cap, MeasureSpec.AT_MOST));
            }
        };
        sv.setFocusable(true);
        sv.addView(lines);
        return sv;
    }

    /** What was done to the picture to show it. */
    static List<String> processing(Ui ui, ImageFacts f) {
        List<String> out = new ArrayList<>();
        out.add(ui.str(R.string.image_info_original, f.srcWidth, f.srcHeight));
        if (f.has(ImageFacts.DOWNSCALED)) {
            out.add(ui.str(R.string.image_info_reduced, f.width, f.height));
        }
        if (f.has(ImageFacts.ORIENTED)) {
            out.add(ui.str(R.string.image_info_upright));
        }
        if (f.has(ImageFacts.ANIMATED) && f.frames > 1) {
            out.add(ui.str(R.string.image_info_animation, f.frames));
        }
        if (f.has(ImageFacts.CMYK)) {
            out.add(ui.str(R.string.image_info_cmyk));
        }
        if (f.has(ImageFacts.DAMAGED)) {
            out.add(ui.str(R.string.image_info_damaged));
        }
        return out;
    }

    /** What the file carried that is neither shown nor kept. */
    static List<String> hiddenParts(Ui ui, ImageFacts f) {
        List<String> out = new ArrayList<>();
        ImageFacts.Exif e = f.exif;
        if (e != null) {
            if (e.gps) {
                out.add(ui.str(R.string.image_info_gps, e.position.isEmpty() ? "?" : Fmt.clip(Fmt.safe(e.position), 40)));
            }
            String camera = e.camera();
            if (!camera.isEmpty()) {
                out.add(ui.str(R.string.image_info_camera, Fmt.clip(Fmt.safe(camera), 120)));
            }
            if (e.serial) {
                out.add(ui.str(R.string.image_info_serial));
            }
            if (e.thumbnail) {
                out.add(ui.str(R.string.image_info_thumbnail));
            }
            if (e.freeText) {
                out.add(ui.str(R.string.image_info_free_text));
            }
        }
        if (f.metadataBytes > 0) {
            out.add(ui.str(R.string.image_info_metadata, Fmt.size(f.metadataBytes)));
        }
        if (f.trailing > 0) {
            out.add(ui.str(R.string.image_info_trailing, Fmt.size(f.trailing)));
        }
        if (f.unaccounted > 0) {
            out.add(ui.str(R.string.image_info_unaccounted, Fmt.size(f.unaccounted)));
        }
        return out;
    }
}
