// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.graphics.Paint;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.text.SpannableStringBuilder;
import android.text.Spanned;
import android.text.TextUtils;
import android.text.style.BackgroundColorSpan;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.AbsListView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.arca.viewer.MainActivity;
import org.arca.viewer.R;
import org.arca.viewer.core.DocSearch;
import org.arca.viewer.core.Fmt;
import org.arca.viewer.core.Model;

/**
 * Spreadsheet and database-table grid renderer for {@link PreviewScreen}.
 *
 * <p>Preserves exact column sizing, Access table column headers, cell alignment and styling
 * (numbers, dates, booleans, errors, formulas, calculated cells, links), search hit highlighting,
 * and the row detail card dialog. Cell heights, padding, and row-number gutter dimensions scale
 * dynamically up to 300% zoom (and above when combined with large text-size settings), and recycled
 * cells explicitly clear stale click and long-click handlers before rebinding.
 */
final class PreviewGrid {
    /** Spreadsheet columns shown at most (a sheet may declare thousands). */
    static final int MAX_GRID_COLS = 200;

    private static final String TAG_GRID_ROW = "grid";
    private static final String[] EMPTY_NAMES = new String[0];
    private static final float BASE_TEXT_SP = 13f;
    private static final float MIN_SCALE = 0.5f;
    private static final float MAX_SCALE = 4.5f;
    private static final float MAX_PAD_SCALE = 2.0f;
    private static final float LINE_SPACING_MULT = 1.1f;
    private static final int BASE_PAD_DP = 4;
    private static final int MIN_HEADER_DP = 36;
    private static final int MIN_COL_CHARS = 4;
    private static final int MAX_COL_CHARS = 40;
    private static final int MAX_HEADER_LINES = 2;
    private static final int MAX_CELL_LINES = 4;

    private final MainActivity act;
    private final Ui ui;
    private final float textSp;
    private final float charWidth;
    private final int padH;
    private final int padV;
    private final int headerMinHeightPx;
    private final int rowMinHeightPx;
    private final Typeface monoBold;
    private final int onSurfaceColor;
    private final int surfaceColor;
    private final int surfaceVariantColor;
    private final int outlineColor;
    private final int dangerColor;
    private final int linkColor;

    private int[] gridWidths;
    /** The column names of an Access table (its first row), for headers and row cards; empty otherwise. */
    private String[] gridNames = EMPTY_NAMES;
    private long totalRows = 1L;

    PreviewGrid(MainActivity act, Ui ui, float scale) {
        this.act = act;
        this.ui = ui;
        float safeScale = clampScale(scale);
        this.textSp = BASE_TEXT_SP * safeScale;

        Paint mono = new Paint();
        mono.setTypeface(Typeface.MONOSPACE);
        mono.setTextSize(TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_SP, textSp, act.getResources().getDisplayMetrics()));
        this.charWidth = Math.max(1f, mono.measureText("0"));

        float padScale = Math.min(safeScale, MAX_PAD_SCALE);
        int basePadPx = ui.dp(BASE_PAD_DP);
        this.padH = Math.max(basePadPx, Math.round(basePadPx * padScale));
        this.padV = Math.max(basePadPx, Math.round(basePadPx * padScale));

        Paint.FontMetrics fm = mono.getFontMetrics();
        int singleLinePx = Math.max(1, (int) Math.ceil((fm.descent - fm.ascent) * LINE_SPACING_MULT));
        this.headerMinHeightPx = Math.max(ui.dp(MIN_HEADER_DP), singleLinePx + padV * 2);
        this.rowMinHeightPx = Math.max(ui.dp(Ui.TOUCH), singleLinePx + padV * 2);

        this.monoBold = Typeface.create(Typeface.MONOSPACE, Typeface.BOLD);
        this.onSurfaceColor = ui.color(R.color.arca_on_surface);
        this.surfaceColor = ui.color(R.color.arca_surface);
        this.surfaceVariantColor = ui.color(R.color.arca_surface_variant);
        this.outlineColor = ui.color(R.color.arca_outline);
        this.dangerColor = ui.color(R.color.arca_danger);
        this.linkColor = ui.color(R.color.arca_link);
    }

    void resetForSheet(Model.GridHeader header, int[] widths, String[] names) {
        this.gridWidths = widths == null ? null : widths.clone();
        this.gridNames = names == null ? EMPTY_NAMES : names.clone();
        this.totalRows = header != null ? Math.max(1L, header.rows) : 1L;
    }

    int[] widths() {
        return gridWidths;
    }

    String[] names() {
        return gridNames;
    }

    boolean hasHeader() {
        return gridWidths != null;
    }

    /** The pinned header: real column names where the document provides them (Access), else letters. */
    View pinnedHeader(int cols) {
        int safeCols = Math.max(0, Math.min(cols, MAX_GRID_COLS));
        int rowHeaderW = rowHeaderPx(totalRows);
        int width = rowHeaderW + 1;
        for (int i = 0; i < safeCols; i++) {
            width += columnPx(i, gridWidths);
        }
        LinearLayout row = new LinearLayout(act);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setMinimumHeight(headerMinHeightPx);
        row.setContentDescription(ui.str(R.string.grid_header_desc));
        row.setLayoutParams(new LinearLayout.LayoutParams(width, ViewGroup.LayoutParams.WRAP_CONTENT));
        row.addView(gridCell(rowHeaderW, Gravity.CENTER, true, true));
        for (int i = 0; i < safeCols; i++) {
            TextView c = gridCell(columnPx(i, gridWidths), Gravity.CENTER, true, false);
            c.setText(headerLabel(i));
            c.setTypeface(monoBold);
            row.addView(c);
        }
        return row;
    }

    View gridHeader(Model.GridHeader h) {
        if (gridWidths != null) {
            // The header is pinned above the list; this row only keeps item numbering intact.
            View none = new View(act);
            none.setLayoutParams(new AbsListView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1));
            return none;
        }
        int[] w = h != null && h.widths != null ? h.widths : new int[0];
        long rows = h != null ? Math.max(1L, h.rows) : 1L;
        int cols = Math.min(w.length, MAX_GRID_COLS);
        LinearLayout row = new LinearLayout(act);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setMinimumHeight(headerMinHeightPx);
        row.setContentDescription(ui.str(R.string.grid_header_desc));
        row.setLayoutParams(new AbsListView.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        row.addView(gridCell(rowHeaderPx(rows), Gravity.CENTER, true, true));
        for (int i = 0; i < cols; i++) {
            TextView c = gridCell(columnPx(i, w), Gravity.CENTER, true, false);
            c.setText(columnName(i));
            c.setTypeface(monoBold);
            row.addView(c);
        }
        return row;
    }

    View gridRow(View reuse, Model.GridRow r, boolean currentHitRow, DocSearch search) {
        int cols = gridWidths == null ? 0 : Math.min(gridWidths.length, MAX_GRID_COLS);
        int rowHeaderW = rowHeaderPx(totalRows);
        LinearLayout row = obtainRow(reuse, cols, rowHeaderW);
        row.setMinimumHeight(rowMinHeightPx);

        if (r == null) {
            clearRow(row, cols, rowHeaderW);
            return row;
        }

        TextView label = (TextView) row.getChildAt(0);
        ensureWidth(label, rowHeaderW);
        long rowNum = r.index > 0 ? r.index : 1;
        label.setText(Long.toString(rowNum));
        label.setAlpha(r.hidden ? 0.5f : 1f);
        label.setMinHeight(rowMinHeightPx);
        label.setMinimumHeight(rowMinHeightPx);
        label.setContentDescription(ui.str(R.string.row_dialog_title, rowNum));
        label.setOnLongClickListener(null);
        label.setLongClickable(false);
        label.setFocusable(true);
        // Tapping the row number opens the full row card: long values and many columns read better
        // there than wrapped inside narrow cells.
        final Model.GridRow shownRow = r;
        label.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                showRowCard(shownRow);
            }
        });
        label.setClickable(true);

        // Always wipe every cell's state and listeners before populating row r so recycled rows
        // never leak stale click/long-click handlers, underlines, colors, or descriptions.
        for (int i = 0; i < cols; i++) {
            TextView c = (TextView) row.getChildAt(i + 1);
            ensureWidth(c, columnPx(i, gridWidths));
            resetDataCell(c, r.hidden);
        }

        if (r.cells == null) {
            return row;
        }
        for (Model.GridCell cell : r.cells) {
            if (cell == null || cell.col < 0 || cell.col >= cols) {
                continue;
            }
            String rawText = cell.text == null ? "" : cell.text;
            String safeText = Fmt.safe(rawText);
            String href = cell.href == null ? "" : cell.href;
            if (safeText.isEmpty() && href.isEmpty()) {
                continue;
            }
            TextView c = (TextView) row.getChildAt(cell.col + 1);
            bindCell(c, cell, rawText, safeText, href, currentHitRow, search);
        }
        return row;
    }

    /** The cells of {@code r} as "column: value" lines in a dialog. */
    void showRowCard(Model.GridRow r) {
        if (r == null) {
            return;
        }
        StringBuilder sb = new StringBuilder();
        if (r.cells != null) {
            for (Model.GridCell cell : r.cells) {
                if (cell == null || cell.text == null || cell.text.isEmpty()) {
                    continue;
                }
                String name = headerLabel(cell.col);
                if (sb.length() > 0) {
                    sb.append("\n\n");
                }
                sb.append(name).append('\n').append(Fmt.safe(cell.text));
            }
        }
        long rowNum = r.index > 0 ? r.index : 1;
        ui.showText(act, ui.str(R.string.row_dialog_title, rowNum), sb.length() == 0
            ? ui.str(R.string.row_dialog_empty) : sb.toString(), "row");
    }

    private LinearLayout obtainRow(View reuse, int cols, int rowHeaderW) {
        if (reuse instanceof LinearLayout
            && TAG_GRID_ROW.equals(reuse.getTag())
            && ((LinearLayout) reuse).getChildCount() == cols + 1) {
            return (LinearLayout) reuse;
        }
        LinearLayout row = new LinearLayout(act);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setTag(TAG_GRID_ROW);
        row.setMinimumHeight(rowMinHeightPx);
        row.setLayoutParams(new AbsListView.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        TextView gutter = gridCell(rowHeaderW, Gravity.CENTER, true, true);
        gutter.setBackground(ui.ripple(headerCellBackground()));
        row.addView(gutter);
        for (int i = 0; i < cols; i++) {
            row.addView(gridCell(columnPx(i, gridWidths), Gravity.START, false, false));
        }
        return row;
    }

    private void clearRow(LinearLayout row, int cols, int rowHeaderW) {
        TextView label = (TextView) row.getChildAt(0);
        ensureWidth(label, rowHeaderW);
        label.setText("");
        label.setContentDescription(null);
        label.setOnClickListener(null);
        label.setOnLongClickListener(null);
        label.setClickable(false);
        label.setLongClickable(false);
        label.setFocusable(false);
        for (int i = 0; i < cols; i++) {
            TextView c = (TextView) row.getChildAt(i + 1);
            ensureWidth(c, columnPx(i, gridWidths));
            resetDataCell(c, false);
        }
    }

    private void resetDataCell(TextView c, boolean hidden) {
        c.setText("");
        c.setContentDescription(null);
        c.setOnClickListener(null);
        c.setOnLongClickListener(null);
        c.setClickable(false);
        c.setLongClickable(false);
        c.setFocusable(false);
        c.setPaintFlags(c.getPaintFlags() & ~Paint.UNDERLINE_TEXT_FLAG);
        c.setAlpha(hidden ? 0.5f : 1f);
        c.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
        c.setTypeface(Typeface.MONOSPACE, Typeface.NORMAL);
        c.setTextColor(onSurfaceColor);
        c.setBackground(dataCellBackground());
        c.setMinHeight(rowMinHeightPx);
        c.setMinimumHeight(rowMinHeightPx);
    }

    private void bindCell(TextView c, Model.GridCell cell, String rawText, final String safeText,
                          final String href, boolean currentHitRow, DocSearch search) {
        c.setText(highlighted(safeText, currentHitRow, search));
        switch (cell.kind) {
            case Model.CELL_NUMBER:
            case Model.CELL_DATE:
                c.setGravity(Gravity.END | Gravity.CENTER_VERTICAL);
                break;
            case Model.CELL_BOOL:
                c.setGravity(Gravity.CENTER);
                break;
            case Model.CELL_ERROR:
                c.setGravity(Gravity.CENTER);
                c.setTextColor(dangerColor);
                break;
            case Model.CELL_FORMULA:
                c.setTypeface(Typeface.MONOSPACE, Typeface.ITALIC);
                c.setTextColor(linkColor);
                break;
            case Model.CELL_CALCULATED:
                // Calculated by Arca, not stored in the file: italic, and numbers stay on the right.
                c.setTypeface(Typeface.DEFAULT, Typeface.ITALIC);
                c.setTextColor(linkColor);
                if (Fmt.looksNumeric(rawText)) {
                    c.setGravity(Gravity.END | Gravity.CENTER_VERTICAL);
                }
                break;
            default:
                break;
        }
        if (!href.isEmpty()) {
            // A link of the document is only shown: the address, with a button to copy it.
            c.setTextColor(linkColor);
            c.setPaintFlags(c.getPaintFlags() | Paint.UNDERLINE_TEXT_FLAG);
            if (safeText.isEmpty()) {
                c.setContentDescription(ui.str(R.string.link_dialog_title));
            }
            c.setFocusable(true);
            c.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    ui.showAddress(act, ui.str(R.string.link_dialog_title), href);
                }
            });
            c.setClickable(true);
        }
        c.setOnLongClickListener(new View.OnLongClickListener() {
            @Override
            public boolean onLongClick(View v) {
                ui.showText(act, ui.str(R.string.cell_dialog_title), safeText, "cell");
                return true;
            }
        });
        c.setLongClickable(true);
    }

    private TextView gridCell(int widthPx, int gravity, boolean header, boolean gutter) {
        TextView t = new TextView(act);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, textSp);
        t.setTypeface(Typeface.MONOSPACE, Typeface.NORMAL);
        t.setTextColor(onSurfaceColor);
        t.setIncludeFontPadding(true);
        t.setLineSpacing(0f, LINE_SPACING_MULT);
        if (gutter) {
            t.setSingleLine(true);
            t.setMaxLines(1);
        } else {
            t.setSingleLine(false);
            t.setHorizontallyScrolling(false);
            t.setMaxLines(header ? MAX_HEADER_LINES : MAX_CELL_LINES);
        }
        t.setEllipsize(TextUtils.TruncateAt.END);
        t.setGravity(gravity | Gravity.CENTER_VERTICAL);
        t.setPadding(padH, padV, padH, padV);
        int minH = header ? headerMinHeightPx : rowMinHeightPx;
        t.setMinHeight(minH);
        t.setMinimumHeight(minH);
        t.setBackground(header ? headerCellBackground() : dataCellBackground());
        t.setLayoutParams(new LinearLayout.LayoutParams(widthPx, ViewGroup.LayoutParams.MATCH_PARENT));
        Compat.noTextClassifier(t);
        return t;
    }

    private CharSequence highlighted(CharSequence text, boolean currentHitRow, DocSearch search) {
        if (search == null || text == null || text.length() == 0) {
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

    private Drawable headerCellBackground() {
        return ui.rounded(surfaceVariantColor, outlineColor, 0);
    }

    private Drawable dataCellBackground() {
        return ui.rounded(surfaceColor, outlineColor, 0);
    }

    private String headerLabel(int col) {
        if (col >= 0 && col < gridNames.length && gridNames[col] != null && !gridNames[col].isEmpty()) {
            return gridNames[col];
        }
        return columnName(Math.max(0, col));
    }

    private int columnPx(int col, int[] widths) {
        int chars = widths != null && col >= 0 && col < widths.length ? widths[col] : MIN_COL_CHARS;
        return Math.round((Math.max(MIN_COL_CHARS, Math.min(MAX_COL_CHARS, chars)) + 2) * charWidth);
    }

    private int rowHeaderPx(long rows) {
        int digits = Long.toString(Math.max(1L, rows)).length() + 1;
        return Math.max(ui.dp(Ui.TOUCH), Math.round((digits + 1) * charWidth));
    }

    private static void ensureWidth(View v, int widthPx) {
        ViewGroup.LayoutParams lp = v.getLayoutParams();
        if (lp != null && lp.width != widthPx) {
            lp.width = widthPx;
            v.setLayoutParams(lp);
        }
    }

    private static float clampScale(float raw) {
        if (Float.isNaN(raw) || Float.isInfinite(raw) || raw <= 0f) {
            return 1.0f;
        }
        return Math.max(MIN_SCALE, Math.min(MAX_SCALE, raw));
    }

    private static String columnName(int index) {
        StringBuilder sb = new StringBuilder();
        int n = index;
        do {
            sb.insert(0, (char) ('A' + n % 26));
            n = n / 26 - 1;
        } while (n >= 0);
        return sb.toString();
    }
}
