// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.text.TextUtils;
import android.view.View;
import android.view.ViewGroup;
import android.widget.AbsListView;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.arca.viewer.MainActivity;
import org.arca.viewer.Native;
import org.arca.viewer.Prefs;
import org.arca.viewer.R;
import org.arca.viewer.Session;
import org.arca.viewer.core.Fmt;
import org.arca.viewer.core.Model;

import java.lang.ref.WeakReference;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * Renders inline picture rows inside {@link PreviewScreen}: placeholder cards, async sandbox
 * decoding via {@link Session#loadImage}, detached-view cancellation, and decoded picture views
 * with captions and fold controls.
 */
final class PreviewImages {
    /** Pictures the reader folded away, so that "show pictures at once" does not bring them back. */
    private static final Set<Integer> FOLDED = new HashSet<>();

    /** Maximum rendered height for an inline picture, in dp. */
    private static final int MAX_INLINE_HEIGHT_DP = 460;

    /** Conversion factor from document points to inline dp max width. */
    private static final float PT_TO_DP_MAX_WIDTH = 1.6f;

    /** Maximum caption length shown below an inline picture. */
    private static final int MAX_CAPTION_LEN = 200;

    /** Maximum alt-text length shown on a placeholder card. */
    private static final int MAX_ALT_LEN = 200;

    /** Maximum alt-text length passed to accessibility descriptions. */
    private static final int MAX_DESC_LEN = 80;

    /** Maximum media-type length displayed in a placeholder card title. */
    private static final int MAX_MEDIA_LEN = 16;

    // Placeholder card states.
    private static final int STATE_BLOCKED = -1;
    private static final int STATE_READY = 0;
    private static final int STATE_LOADING = 1;
    private static final int STATE_FAILED = 2;

    /** Tracks the active async request on a holder view to guard against stale callbacks. */
    private static final class RowState {
        final int imageId;
        Session.ImageCallback callback;
        View.OnAttachStateChangeListener detach;

        RowState(int imageId) {
            this.imageId = imageId;
        }
    }

    private final MainActivity act;
    private final Ui ui;

    PreviewImages(MainActivity act, Ui ui) {
        this.act = act;
        this.ui = ui;
    }

    /** Clears per-document folded state so it never leaks to another document. */
    static void resetForDocument() {
        FOLDED.clear();
    }

    /** Releases any cached transient references cleanly. */
    static void onTrim() {
        // No static bitmaps or view references are retained here; Session.trimMemory() clears pixels.
    }

    /** Builds a row container for an inline document image item. */
    View imageRow(Model.ImageItem img, Model.PreviewMeta meta) {
        FrameLayout holder = new FrameLayout(act);
        holder.setLayoutParams(new AbsListView.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        Model.PreviewMeta effective = meta != null ? meta : Session.get().preview().meta;
        fillImageRow(act, ui, holder, img, effective);
        return holder;
    }

    /**
     * Populates {@code holder} for an image item: nothing is decoded until the reader asks for it
     * (or enables auto-images, or opens a picture file directly). Pixels always come from the sandbox.
     */
    private static void fillImageRow(MainActivity act, Ui ui, FrameLayout holder,
                                     Model.ImageItem img, Model.PreviewMeta meta) {
        cancelHolder(holder);
        Session s = Session.get();
        boolean isPictureFile = meta != null && Model.isPictureFormat(meta.format);
        boolean canDecode = img.id >= 0 && !img.external;
        boolean folded = FOLDED.contains(img.id);
        Session.ImageResult have = canDecode ? s.cachedImage(img.id) : null;
        holder.removeAllViews();
        if (have != null && have.bitmap != null && !folded) {
            holder.addView(pictureView(act, ui, holder, img, meta, have), wrapMatchLp());
            return;
        }
        boolean auto = canDecode && !folded && (isPictureFile || Prefs.autoImages(act));
        if (canDecode && (s.imageLoading(img.id) || auto)) {
            startImage(act, ui, holder, img, meta);
            return;
        }
        int state = canDecode ? STATE_READY : STATE_BLOCKED;
        holder.addView(imageCard(act, ui, holder, img, meta, state, 0), wrapMatchLp());
    }

    /** Cancels and detaches any in-flight request previously associated with {@code holder}. */
    private static void cancelHolder(FrameLayout holder) {
        Object tag = holder.getTag();
        holder.setTag(null);
        if (tag instanceof RowState) {
            RowState prev = (RowState) tag;
            if (prev.detach != null) {
                holder.removeOnAttachStateChangeListener(prev.detach);
                prev.detach = null;
            }
            if (prev.callback != null) {
                Session.get().cancelImage(prev.imageId, prev.callback);
                prev.callback = null;
            }
        }
    }

    /** Asks the sandbox for the picture and replaces {@code holder} contents when it arrives. */
    private static void startImage(MainActivity act, Ui ui, FrameLayout holder,
                                   final Model.ImageItem img, final Model.PreviewMeta meta) {
        if (!alive(act)) {
            return;
        }
        cancelHolder(holder);
        FOLDED.remove(img.id);
        final RowState state = new RowState(img.id);
        holder.setTag(state);
        holder.removeAllViews();
        holder.addView(imageCard(act, ui, holder, img, meta, STATE_LOADING, 0), wrapMatchLp());

        // Static method + WeakReferences ensure callbacks never retain a destroyed Activity or detached row.
        final WeakReference<MainActivity> actRef = new WeakReference<>(act);
        final WeakReference<FrameLayout> holderRef = new WeakReference<>(holder);
        final Session.ImageCallback callback = new Session.ImageCallback() {
            @Override
            public void onImage(int id, Session.ImageResult r) {
                FrameLayout h = holderRef.get();
                if (h == null || h.getTag() != state) {
                    return;
                }
                h.setTag(null);
                if (state.detach != null) {
                    h.removeOnAttachStateChangeListener(state.detach);
                    state.detach = null;
                }
                state.callback = null;
                MainActivity a = actRef.get();
                if (!alive(a)) {
                    return;
                }
                Ui u = new Ui(a);
                h.removeAllViews();
                if (r != null && r.bitmap != null) {
                    h.addView(pictureView(a, u, h, img, meta, r), wrapMatchLp());
                } else if (r != null && r.failure != null && r.failure.status == Native.CANCELLED) {
                    // Dropped from a full queue: the reader may ask again.
                    h.addView(imageCard(a, u, h, img, meta, STATE_READY, 0), wrapMatchLp());
                } else {
                    int status = (r == null || r.failure == null) ? 0 : r.failure.status;
                    h.addView(imageCard(a, u, h, img, meta, STATE_FAILED, status), wrapMatchLp());
                }
            }
        };
        // A row that scrolls away (or is rebuilt) withdraws its request so fast scrolling
        // does not leave a queue of pictures nobody looks at.
        final View.OnAttachStateChangeListener detach = new View.OnAttachStateChangeListener() {
            @Override
            public void onViewAttachedToWindow(View v) {}

            @Override
            public void onViewDetachedFromWindow(View v) {
                FrameLayout h = holderRef.get();
                if (h == null) {
                    return;
                }
                h.removeOnAttachStateChangeListener(this);
                if (h.getTag() != state) {
                    return;
                }
                h.setTag(null);
                state.detach = null;
                Session.ImageCallback cb = state.callback;
                state.callback = null;
                if (cb != null) {
                    Session.get().cancelImage(img.id, cb);
                    MainActivity a = actRef.get();
                    if (alive(a)) {
                        Ui u = new Ui(a);
                        h.removeAllViews();
                        h.addView(imageCard(a, u, h, img, meta, STATE_READY, 0), wrapMatchLp());
                    }
                }
            }
        };
        state.callback = callback;
        state.detach = detach;
        holder.addOnAttachStateChangeListener(detach);
        Session.get().loadImage(img.id, callback);
    }

    /**
     * Hairline placeholder card for a picture. {@code state}: {@link #STATE_BLOCKED} cannot be
     * opened inline, {@link #STATE_READY} waits for tap, {@link #STATE_LOADING} is decoding in the
     * sandbox, {@link #STATE_FAILED} could not be shown (with {@code status}).
     */
    private static View imageCard(MainActivity act, Ui ui, FrameLayout holder,
                                  final Model.ImageItem img, final Model.PreviewMeta meta,
                                  int state, int status) {
        LinearLayout card = ui.card();
        card.setPadding(ui.dp(12), ui.dp(10), ui.dp(12), ui.dp(10));
        card.setMinimumHeight(ui.dp(Ui.TOUCH));

        LinearLayout row = ui.hbox();
        row.addView(ui.icon(R.drawable.ic_file, R.color.arca_on_surface_variant, 24));
        row.addView(ui.hspace(10));

        LinearLayout text = ui.vbox();
        String media = Fmt.safe(img.media);
        String kind = media.isEmpty()
            ? ""
            : " (" + Fmt.clip(media, MAX_MEDIA_LEN) + (img.bytes > 0 ? ", " + Fmt.size(img.bytes) : "") + ")";
        int titleRes = state == STATE_BLOCKED ? R.string.image_placeholder : R.string.image_title;
        text.addView(ui.text(ui.str(titleRes) + kind, Ui.SMALL));

        String alt = Fmt.safe(img.alt);
        if (!alt.isEmpty()) {
            text.addView(ui.text(Fmt.clip(alt, MAX_ALT_LEN), Ui.BODY));
        }
        if (img.external) {
            text.addView(ui.space(4));
            text.addView(ui.pill(ui.str(R.string.image_remote), R.color.arca_warn, R.color.arca_warn_container));
        } else if (state == STATE_BLOCKED) {
            text.addView(ui.space(4));
            text.addView(ui.text(R.string.image_unsupported, Ui.SMALL));
        }
        if (state == STATE_LOADING) {
            text.addView(ui.space(4));
            text.addView(ui.text(R.string.image_loading, Ui.SMALL));
        } else if (state == STATE_FAILED) {
            text.addView(ui.space(4));
            text.addView(ui.text(ui.str(Errors.pictureText(status)), Ui.SMALL));
        }
        row.addView(text, ui.weight(1f));
        card.addView(row, ui.fillWidth());

        if (state == STATE_READY || state == STATE_FAILED) {
            final WeakReference<MainActivity> actRef = new WeakReference<>(act);
            final WeakReference<FrameLayout> holderRef = new WeakReference<>(holder);
            card.addView(ui.space(6));
            card.addView(ui.button(R.string.image_show, Ui.TONAL, 0, new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    MainActivity a = actRef.get();
                    FrameLayout h = holderRef.get();
                    if (alive(a) && h != null) {
                        startImage(a, new Ui(a), h, img, meta);
                    }
                }
            }), ui.wrapLp());
        }

        FrameLayout frame = new FrameLayout(act);
        FrameLayout.LayoutParams lp = wrapMatchLp();
        lp.topMargin = ui.dp(6);
        lp.bottomMargin = ui.dp(6);
        frame.addView(card, lp);
        return frame;
    }

    /** Decoded inline picture; a tap opens full-screen {@link ImageViewer}, button folds it away. */
    private static View pictureView(MainActivity act, Ui ui, FrameLayout holder,
                                    final Model.ImageItem img, final Model.PreviewMeta meta,
                                    Session.ImageResult r) {
        LinearLayout col = ui.vbox();
        col.setPadding(0, ui.dp(6), 0, ui.dp(6));

        ImageView iv = new ImageView(act);
        iv.setImageBitmap(r.bitmap);
        iv.setAdjustViewBounds(true);
        iv.setScaleType(ImageView.ScaleType.FIT_CENTER);
        iv.setMaxHeight(ui.dp(MAX_INLINE_HEIGHT_DP));
        iv.setMinimumWidth(ui.dp(Ui.TOUCH));
        iv.setMinimumHeight(ui.dp(Ui.TOUCH));
        if (img.width > 0) {
            // Never larger than the document drew it (a 60 pt logo is not stretched to the column).
            iv.setMaxWidth(ui.dp(img.width * PT_TO_DP_MAX_WIDTH));
        }
        String descAlt = Fmt.safe(img.alt);
        iv.setContentDescription(descAlt.isEmpty()
            ? ui.str(R.string.image_title)
            : ui.str(R.string.image_description, Fmt.clip(descAlt, MAX_DESC_LEN)));
        iv.setFocusable(true);

        final WeakReference<MainActivity> actRef = new WeakReference<>(act);
        final WeakReference<FrameLayout> holderRef = new WeakReference<>(holder);
        iv.setOnClickListener(Ui.debounced(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                MainActivity a = actRef.get();
                if (alive(a)) {
                    // Matches ImageViewer.show(MainActivity, int, String).
                    ImageViewer.show(a, img.id, img.alt);
                }
            }
        }));
        // At its own size when small, scaled down to the column width when large.
        col.addView(iv, ui.wrapLp());

        LinearLayout bar = ui.hbox();
        if (r.facts != null) {
            List<String> lines = ImageViewer.processing(ui, r.facts);
            if (!lines.isEmpty()) {
                TextView caption = ui.text(Fmt.clip(TextUtils.join(" · ", lines), MAX_CAPTION_LEN), Ui.CAPTION);
                bar.addView(caption, ui.weight(1f));
            } else {
                bar.addView(ui.space(1), ui.weight(1f));
            }
        } else {
            bar.addView(ui.space(1), ui.weight(1f));
        }
        bar.addView(ui.button(R.string.image_hide, Ui.TEXT_ONLY, 0, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                MainActivity a = actRef.get();
                FrameLayout h = holderRef.get();
                if (alive(a) && h != null) {
                    FOLDED.add(img.id);
                    fillImageRow(a, new Ui(a), h, img, meta);
                }
            }
        }), ui.wrapLp());
        col.addView(bar, ui.fillWidth());

        if (r.facts != null && r.facts.hasHiddenParts()) {
            col.addView(ui.pill(ui.str(R.string.image_info_hidden_title),
                R.color.arca_warn, R.color.arca_warn_container));
        }
        return col;
    }

    private static boolean alive(MainActivity act) {
        return act != null && !act.isFinishing() && !act.isDestroyed();
    }

    private static FrameLayout.LayoutParams wrapMatchLp() {
        return new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
    }
}
