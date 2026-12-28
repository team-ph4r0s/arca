// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.LayerDrawable;
import android.text.Layout;
import android.text.SpannableStringBuilder;
import android.text.Spanned;
import android.text.TextPaint;
import android.text.style.BackgroundColorSpan;
import android.text.style.ClickableSpan;
import android.text.style.ForegroundColorSpan;
import android.text.style.LeadingMarginSpan;
import android.text.style.QuoteSpan;
import android.text.style.RelativeSizeSpan;
import android.text.style.StrikethroughSpan;
import android.text.style.StyleSpan;
import android.text.style.SubscriptSpan;
import android.text.style.SuperscriptSpan;
import android.text.style.TypefaceSpan;
import android.text.style.UnderlineSpan;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.ViewGroup;
import android.widget.AbsListView;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.arca.viewer.MainActivity;
import org.arca.viewer.R;
import org.arca.viewer.core.Colors;
import org.arca.viewer.core.DocSearch;
import org.arca.viewer.core.Fmt;
import org.arca.viewer.core.Model;

/**
 * Row builders for text paragraphs, rules, placeholders and Word-style tables in {@link PreviewScreen}.
 *
 * <p>Document text is selectable via the platform's native selection handles while link spans stay
 * tappable through a lightweight touch listener that ignores drags and long presses. Document links
 * are always display-only via {@link Ui#showAddress}; nothing in a document is opened automatically.
 */
final class PreviewText {
    private static final int MIN_TABLE_COL_DP = 112;
    private static final int MAX_TABLE_COLS = 64;
    private static final int MAX_CELL_SPAN = 32;
    private static final int CELL_PAD_H_DP = 10;
    private static final int CELL_PAD_V_DP = 8;
    private static final int INK_DARK = 0xFF11181C;
    private static final int INK_LIGHT = 0xFFEDF2F4;

    private final MainActivity act;
    private final Ui ui;
    private final float scale;
    private final int touchSlop;
    private final long longPressMs;

    PreviewText(MainActivity act, Ui ui, float scale) {
        this.act = act;
        this.ui = ui;
        this.scale = scale;
        this.touchSlop = ViewConfiguration.get(act).getScaledTouchSlop();
        this.longPressMs = ViewConfiguration.getLongPressTimeout();
    }

    View pendingRow(View reuse) {
        if (reuse instanceof TextView && "pending".equals(reuse.getTag())) {
            return reuse;
        }
        TextView t = ui.text("…", Ui.SMALL);
        t.setTag("pending");
        t.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        t.setPadding(0, ui.dp(10), 0, ui.dp(10));
        t.setLayoutParams(new AbsListView.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ui.dp(40)));
        return t;
    }

    View ruleRow() {
        FrameLayout f = new FrameLayout(act);
        f.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        View line = ui.divider();
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, Math.max(1, ui.dp(1)));
        lp.topMargin = ui.dp(10);
        lp.bottomMargin = ui.dp(10);
        f.addView(line, lp);
        f.setLayoutParams(new AbsListView.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        return f;
    }

    View paragraphView(View reuse, Model.Para p, boolean currentHitRow, DocSearch search) {
        TextView t;
        if (reuse instanceof TextView && "para".equals(reuse.getTag())) {
            t = (TextView) reuse;
        } else {
            t = new TextView(act);
            t.setTag("para");
            t.setLayoutParams(new AbsListView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            enableSelectionWithLinks(t);
        }
        styleParagraph(t, p, ui.color(R.color.arca_bg), 0, currentHitRow, search);
        return t;
    }

    View tableRow(Model.TableRow row, boolean currentHitRow, DocSearch search) {
        LinearLayout line = new LinearLayout(act);
        line.setOrientation(LinearLayout.HORIZONTAL);
        line.setBaselineAligned(false);

        int spanSum = 0;
        for (Model.Cell cell : row.cells) {
            spanSum += Math.min(MAX_CELL_SPAN, Math.max(1, cell.span));
        }
        int totalCols = Math.max(1, Math.min(MAX_TABLE_COLS, Math.max(row.columns, spanSum)));
        int screenWidth = act.getResources().getDisplayMetrics().widthPixels;
        int minColPx = ui.dp(MIN_TABLE_COL_DP);
        int minTotalPx = totalCols * minColPx;
        boolean scrollable = row.cells.size() > 3 || totalCols > 3 || minTotalPx > screenWidth;
        int viewportPx = Math.max(minColPx, screenWidth - ui.dp(32));
        int outline = ui.color(R.color.arca_outline);
        int padH = ui.dp(CELL_PAD_H_DP);
        int padV = ui.dp(CELL_PAD_V_DP);

        for (int i = 0; i < row.cells.size(); i++) {
            Model.Cell cell = row.cells.get(i);
            int span = Math.min(MAX_CELL_SPAN, Math.max(1, cell.span));
            boolean hasFill = (cell.fill >>> 24) != 0;
            int fill = hasFill
                ? (cell.fill | 0xFF000000)
                : (cell.header ? ui.color(R.color.arca_surface_variant) : ui.color(R.color.arca_surface));
            int ink = hasFill ? readableInk(fill) : 0;
            boolean hideTop = cell.vmerge == 2;

            LinearLayout box = ui.vbox();
            box.setBackground(cellBackground(fill, outline, i == 0, hideTop, row.last));
            box.setPadding(padH, padV, padH, padV);

            if (cell.paras.isEmpty()) {
                box.addView(new View(act), new LinearLayout.LayoutParams(1, ui.dp(20)));
            }
            for (Model.Para p : cell.paras) {
                TextView t = new TextView(act);
                enableSelectionWithLinks(t);
                styleParagraph(t, p, fill, ink, currentHitRow, search);
                t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14 * scale);
                t.setPadding(0, ui.dp(2), 0, ui.dp(2));
                if (cell.header) {
                    t.setTypeface(Typeface.create("sans-serif-medium", Typeface.BOLD));
                }
                box.addView(t, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            }

            LinearLayout.LayoutParams cellLp;
            if (scrollable) {
                int proportional = (int) Math.round(viewportPx * (span / (double) totalCols));
                int widthPx = Math.max(span * minColPx, proportional);
                cellLp = new LinearLayout.LayoutParams(widthPx, ViewGroup.LayoutParams.MATCH_PARENT);
            } else {
                cellLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, span / (float) totalCols);
            }
            line.addView(box, cellLp);
        }

        if (!scrollable) {
            line.setLayoutParams(new AbsListView.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            return line;
        }

        HorizontalScrollView hsv = new HorizontalScrollView(act);
        hsv.setHorizontalScrollBarEnabled(true);
        hsv.setFillViewport(true);
        hsv.setOverScrollMode(View.OVER_SCROLL_IF_CONTENT_SCROLLS);
        hsv.setLayoutParams(new AbsListView.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        hsv.addView(line, new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        return hsv;
    }

    // ---- paragraphs -------------------------------------------------------------------------

    private void enableSelectionWithLinks(TextView t) {
        // Keep ArrowKeyMovementMethod installed by setTextIsSelectable(true) so handles work
        // reliably; LinkTapListener opens link dialogs on clean single taps only.
        t.setTextIsSelectable(true);
        Compat.noTextClassifier(t);
        t.setOnTouchListener(new LinkTapListener(touchSlop, longPressMs));
    }

    private void styleParagraph(TextView t, Model.Para p, int pageBg, int forcedInk,
                                boolean currentHitRow, DocSearch search) {
        String style = p.style != null ? p.style : "Body";
        float size = 16;
        Typeface face = Typeface.DEFAULT;
        int color = forcedInk != 0 ? forcedInk : ui.color(R.color.arca_on_surface);
        int top = 6;
        int bottom = 6;
        int left = p.level * 20;
        boolean italic = false;
        switch (style) {
            case "Title": size = 28; face = Typeface.create("sans-serif-medium", Typeface.NORMAL); top = 14; bottom = 10; break;
            case "Subtitle": size = 20; color = forcedInk != 0 ? forcedInk : ui.color(R.color.arca_on_surface_variant); bottom = 10; break;
            case "Heading1": size = 24; face = Typeface.create("sans-serif-medium", Typeface.NORMAL); top = 16; bottom = 8; break;
            case "Heading2": size = 21; face = Typeface.create("sans-serif-medium", Typeface.NORMAL); top = 14; bottom = 6; break;
            case "Heading3": size = 19; face = Typeface.create("sans-serif-medium", Typeface.NORMAL); top = 12; break;
            case "Heading4": size = 17.5f; face = Typeface.create("sans-serif-medium", Typeface.NORMAL); top = 10; break;
            case "Heading5": size = 16; face = Typeface.create("sans-serif-medium", Typeface.NORMAL); top = 10; break;
            case "Heading6": size = 15; face = Typeface.create("sans-serif-medium", Typeface.NORMAL); top = 10; break;
            case "Quote": italic = true; left += 16; color = forcedInk != 0 ? forcedInk : ui.color(R.color.arca_on_surface_variant); break;
            case "Code": size = 14; face = Typeface.MONOSPACE; break;
            case "Note":
            case "Comment":
            case "Footnote":
            case "HeaderFooter":
                size = 13; color = forcedInk != 0 ? forcedInk : ui.color(R.color.arca_on_surface_variant); break;
            default: break;
        }
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, size * scale);
        t.setTypeface(face, italic ? Typeface.ITALIC : Typeface.NORMAL);
        t.setTextColor(color);
        t.setTextDirection(View.TEXT_DIRECTION_FIRST_STRONG);
        float spacing = p.lineSpacing > 0 ? p.lineSpacing / 100f : 1f;
        t.setLineSpacing(0f, 1.18f * spacing);

        int padLeft = ui.dp(left + p.indentLeft * 0.5f);
        int padTop = ui.dp(top);
        int padRight = 0;
        int padBottom = ui.dp(bottom);
        if (p.border != 0 && p.boxed) {
            int boxPad = ui.dp(8);
            padLeft = Math.max(padLeft, boxPad);
            padRight = boxPad;
            int rim = Colors.readable(p.border, pageBg);
            t.setBackground(ui.rounded(0, rim != 0 ? rim : ui.color(R.color.arca_outline), 6));
        } else if ("Code".equals(style)) {
            int codePad = ui.dp(6);
            padLeft = Math.max(padLeft, codePad);
            padRight = codePad;
            t.setBackground(ui.rounded(ui.color(R.color.arca_code_bg), 0, 6));
        } else {
            t.setBackground(null);
        }
        t.setPadding(padLeft, padTop, padRight, padBottom);

        switch (p.align) {
            case 1: t.setGravity(Gravity.CENTER_HORIZONTAL); break;
            case 2: t.setGravity(Gravity.END); break;
            default: t.setGravity(Gravity.START); break;
        }
        t.setJustificationMode(p.align == 3
            ? Layout.JUSTIFICATION_MODE_INTER_WORD : Layout.JUSTIFICATION_MODE_NONE);
        t.setText(render(p, color, pageBg, currentHitRow, search), TextView.BufferType.SPANNABLE);
    }

    /** Builds the styled text of a paragraph; document links open a display-only copy dialog. */
    private CharSequence render(Model.Para p, int bodyColor, int pageBg,
                                boolean currentHitRow, DocSearch search) {
        SpannableStringBuilder sb = new SpannableStringBuilder();
        if (!p.marker.isEmpty()) {
            sb.append(Fmt.clip(Fmt.safe(p.marker), 16)).append(' ');
        }
        for (Model.Run r : p.runs) {
            int start = sb.length();
            sb.append(Fmt.safe(r.text));
            int end = sb.length();
            if (end == start) {
                continue;
            }
            int st = r.style;
            int ink = Colors.readable(r.fg, pageBg);
            if (ink != 0) {
                sb.setSpan(new ForegroundColorSpan(ink), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            int shade = Colors.highlight(r.bg, ink != 0 ? ink : bodyColor, pageBg);
            if (shade != 0) {
                sb.setSpan(new BackgroundColorSpan(shade), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if (r.scale > 0) {
                sb.setSpan(new RelativeSizeSpan(r.scale / 100f), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if ((st & Model.BOLD) != 0) {
                sb.setSpan(new StyleSpan(Typeface.BOLD), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if ((st & Model.ITALIC) != 0) {
                sb.setSpan(new StyleSpan(Typeface.ITALIC), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if ((st & Model.UNDERLINE) != 0) {
                sb.setSpan(new UnderlineSpan(), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if ((st & Model.STRIKE) != 0) {
                sb.setSpan(new StrikethroughSpan(), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if ((st & Model.MONO) != 0) {
                sb.setSpan(new TypefaceSpan("monospace"), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                sb.setSpan(new BackgroundColorSpan(ui.color(R.color.arca_code_bg)), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if ((st & Model.SUPER) != 0) {
                sb.setSpan(new SuperscriptSpan(), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                sb.setSpan(new RelativeSizeSpan(0.75f), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if ((st & Model.SUB) != 0) {
                sb.setSpan(new SubscriptSpan(), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                sb.setSpan(new RelativeSizeSpan(0.75f), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if ((st & Model.HIDDEN) != 0) {
                sb.setSpan(new ForegroundColorSpan(ui.color(R.color.arca_hidden_text)), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                sb.setSpan(new StyleSpan(Typeface.ITALIC), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if ((st & Model.SYNTHETIC) != 0) {
                sb.setSpan(new ForegroundColorSpan(ui.color(R.color.arca_on_surface_variant)), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                sb.setSpan(new StyleSpan(Typeface.ITALIC), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if ((st & Model.DELETED) != 0) {
                sb.setSpan(new ForegroundColorSpan(ui.color(R.color.arca_deleted)), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                sb.setSpan(new StrikethroughSpan(), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if ((st & Model.INSERTED) != 0) {
                sb.setSpan(new ForegroundColorSpan(ui.color(R.color.arca_inserted)), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                sb.setSpan(new UnderlineSpan(), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            if (!r.href.isEmpty()) {
                final String href = r.href;
                sb.setSpan(new ForegroundColorSpan(ui.color(R.color.arca_link)), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                sb.setSpan(new UnderlineSpan(), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                sb.setSpan(new ClickableSpan() {
                    @Override
                    public void onClick(View widget) {
                        // Document links are never opened automatically: show address and copy option.
                        ui.showAddress(act, ui.str(R.string.link_dialog_title), href);
                    }

                    @Override
                    public void updateDrawState(TextPaint ds) {
                        // Keep the span colours applied above.
                    }
                }, start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
        }
        if (sb.length() > 0) {
            if (p.border != 0 && !p.boxed) {
                int rule = Colors.readable(p.border, pageBg);
                sb.setSpan(new QuoteSpan(rule != 0 ? rule : ui.color(R.color.arca_outline)),
                    0, sb.length(), Spanned.SPAN_INCLUSIVE_INCLUSIVE);
            }
            if (p.indentFirst != 0) {
                int first = ui.dp(p.indentFirst * 0.5f);
                sb.setSpan(new LeadingMarginSpan.Standard(Math.max(0, first), 0),
                    0, sb.length(), Spanned.SPAN_INCLUSIVE_INCLUSIVE);
            }
        }
        return highlighted(sb, currentHitRow, search);
    }

    private CharSequence highlighted(CharSequence text, boolean currentHitRow, DocSearch search) {
        if (search == null || text.length() == 0) {
            return text;
        }
        String needle = search.needle();
        if (needle == null || needle.isEmpty()) {
            return text;
        }
        int[] at = DocSearch.occurrences(text.toString(), needle);
        if (at.length == 0) {
            return text;
        }
        SpannableStringBuilder sb = text instanceof SpannableStringBuilder
            ? (SpannableStringBuilder) text : new SpannableStringBuilder(text);
        int color = ui.color(currentHitRow ? R.color.arca_search_current : R.color.arca_search_hit);
        int len = needle.length();
        for (int start : at) {
            sb.setSpan(new BackgroundColorSpan(color), start, Math.min(sb.length(), start + len),
                Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        }
        return sb;
    }

    // ---- table helpers ----------------------------------------------------------------------

    private int readableInk(int fillArgb) {
        return Colors.contrast(INK_DARK, fillArgb) >= Colors.contrast(INK_LIGHT, fillArgb)
            ? INK_DARK : INK_LIGHT;
    }

    private Drawable cellBackground(int fill, int stroke, boolean firstCell,
                                    boolean hideTop, boolean drawBottom) {
        int line = Math.max(1, ui.dp(1));
        LayerDrawable ld = new LayerDrawable(new Drawable[] {
            new ColorDrawable(stroke),
            new ColorDrawable(fill)
        });
        ld.setLayerInset(1, firstCell ? line : 0, hideTop ? 0 : line, line, drawBottom ? line : 0);
        return ld;
    }

    // ---- link tap listener ------------------------------------------------------------------

    /**
     * Dispatches {@link ClickableSpan} taps on {@code ACTION_UP} without replacing
     * {@code ArrowKeyMovementMethod}, so native text selection handles keep working.
     */
    private static final class LinkTapListener implements View.OnTouchListener {
        private final int touchSlop;
        private final long longPressMs;
        private float downX;
        private float downY;
        private long downTime;
        private boolean moved;
        private boolean tracking;

        LinkTapListener(int touchSlop, long longPressMs) {
            this.touchSlop = touchSlop;
            this.longPressMs = longPressMs;
        }

        @Override
        public boolean onTouch(View v, MotionEvent event) {
            if (!(v instanceof TextView)) {
                return false;
            }
            TextView tv = (TextView) v;
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    downX = event.getX();
                    downY = event.getY();
                    downTime = event.getEventTime();
                    moved = false;
                    tracking = true;
                    return false;
                case MotionEvent.ACTION_MOVE:
                    if (tracking && !moved) {
                        float dx = event.getX() - downX;
                        float dy = event.getY() - downY;
                        if (dx * dx + dy * dy > touchSlop * touchSlop) {
                            moved = true;
                        }
                    }
                    return false;
                case MotionEvent.ACTION_CANCEL:
                    tracking = false;
                    moved = false;
                    return false;
                case MotionEvent.ACTION_UP:
                    boolean cleanTap = tracking && !moved
                        && (event.getEventTime() - downTime) < longPressMs
                        && !tv.hasSelection();
                    tracking = false;
                    moved = false;
                    if (!cleanTap) {
                        return false;
                    }
                    return dispatchLink(tv, event);
                default:
                    return false;
            }
        }

        private static boolean dispatchLink(TextView tv, MotionEvent event) {
            CharSequence cs = tv.getText();
            if (!(cs instanceof Spanned)) {
                return false;
            }
            Layout layout = tv.getLayout();
            if (layout == null) {
                return false;
            }
            int x = (int) event.getX() - tv.getTotalPaddingLeft() + tv.getScrollX();
            int y = (int) event.getY() - tv.getTotalPaddingTop() + tv.getScrollY();
            if (x < 0 || y < 0 || y > layout.getHeight()) {
                return false;
            }
            int line = layout.getLineForVertical(y);
            if (x < layout.getLineLeft(line) || x > layout.getLineRight(line)) {
                return false;
            }
            int off = layout.getOffsetForHorizontal(line, x);
            ClickableSpan[] links = ((Spanned) cs).getSpans(off, off, ClickableSpan.class);
            if (links.length == 0) {
                return false;
            }
            links[0].onClick(tv);
            return true;
        }
    }
}
