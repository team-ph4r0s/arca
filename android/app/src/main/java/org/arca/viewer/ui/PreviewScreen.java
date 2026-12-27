// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.res.ColorStateList;
import android.graphics.Paint;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.*;

import org.arca.viewer.MainActivity;
import org.arca.viewer.Prefs;
import org.arca.viewer.R;
import org.arca.viewer.Session;
import org.arca.viewer.core.*;

import java.util.Arrays;
import java.util.List;

/**
 * Safe preview coordinator wiring {@link PreviewText}, {@link PreviewGrid},
 * {@link PreviewImages}, {@link PreviewSearch} and {@link PreviewContents}.
 */
public final class PreviewScreen extends Screen implements PreviewSearch.Host {
    private static final int TYPE_PARA = 0, TYPE_ROW = 1, TYPE_GRID_HEAD = 2, TYPE_GRID_ROW = 3;
    private static final int TYPE_IMAGE = 4, TYPE_RULE = 5, TYPE_PENDING = 6, TYPES = 7;

    // Survive layout rebuilds and non-destructive round trips to Pages/Slides.
    private static long shownOutcomeKey;
    private static int section, savedPosition;
    private static boolean noticesOpen, fullscreen;
    private static PreviewScreen live;

    private final float scale;
    private final PreviewText text;
    private final PreviewGrid grid;
    private final PreviewImages images;
    private final PreviewSearch searchUi;
    private final PreviewContents contents;
    private Model.PreviewMeta metaShown;
    private Session.PreviewState stateShown;
    private boolean searchBarVisible, goingToPages, readDragging;
    private PageCache cache;
    private ItemAdapter adapter;
    private ListView list;
    private View dockView;
    private SeekBar readSlider;
    private TextView readLabel;
    private TextView syntheticLegend;
    private float charWidth;

    public PreviewScreen(MainActivity act) {
        super(act);
        this.scale = Prefs.textScale(act) * Prefs.zoom(act);
        this.text = new PreviewText(act, ui, scale);
        this.grid = new PreviewGrid(act, ui, scale);
        this.images = new PreviewImages(act, ui);
        this.contents = new PreviewContents(act, ui, scale);
        this.searchUi = new PreviewSearch(act, ui, this);
    }

    @Override public View dock() { return dockView; }

    @Override public View build() {
        final Session s = Session.get();
        final Session.PreviewState st = s.preview();
        if (s.phase() != Session.Phase.READY) {
            post(new Runnable() { @Override public void run() { act.home(); } });
            return new View(act);
        }
        if (st.cancelled) {
            post(new Runnable() { @Override public void run() { act.back(); } });
            return new View(act);
        }
        if (st.running) return working();
        if (st.failure != null) {
            return failureView(ui.str(R.string.preview_title), st.failure,
                new Runnable() { @Override public void run() { Session.get().startPreview(Prefs.revealHidden(act)); } });
        }
        if (!st.ready()) {
            post(new Runnable() {
                @Override public void run() {
                    Session.PreviewState now = Session.get().preview();
                    if (!now.running && !now.ready() && now.failure == null && !now.cancelled) {
                        Session.get().startPreview(Prefs.revealHidden(act));
                    }
                }
            });
            return working();
        }
        return content(s, st);
    }

    private void post(Runnable r) { act.getWindow().getDecorView().post(r); }
    private PreviewScreen current() { return live != null ? live : this; }
    private View iconBtn(int icon, int desc, final Runnable r) {
        return ui.iconButton(icon, desc, new View.OnClickListener() { @Override public void onClick(View v) { r.run(); } });
    }
    private View textBtn(int label, int kind, int icon, final Runnable r) {
        return ui.button(label, kind, icon, new View.OnClickListener() { @Override public void onClick(View v) { r.run(); } });
    }
    private static void resetDocumentState() {
        PreviewSearch.reset(); PreviewContents.reset(); PreviewImages.resetForDocument();
    }
    private TextView centeredMessage(int textRes) {
        TextView t = ui.text(textRes, Ui.BODY);
        t.setGravity(Gravity.CENTER);
        t.setPadding(ui.dp(24), ui.dp(48), ui.dp(24), ui.dp(24));
        return t;
    }

    private View working() {
        dockView = null;
        LinearLayout col = ui.vbox();
        col.setGravity(Gravity.CENTER_HORIZONTAL);
        col.setPadding(ui.dp(24), ui.dp(24), ui.dp(24), ui.dp(24));
        ProgressBar bar = new ProgressBar(act);
        bar.setIndeterminate(true);
        bar.setIndeterminateTintList(ColorStateList.valueOf(ui.color(R.color.arca_primary)));
        col.addView(bar, new LinearLayout.LayoutParams(ui.dp(56), ui.dp(56)));
        col.addView(ui.space(16));
        TextView t = ui.heading(ui.str(R.string.preview_building), Ui.TITLE);
        t.setGravity(Gravity.CENTER);
        col.addView(t, ui.fillWidth());
        col.addView(ui.space(6));
        TextView note = ui.text(R.string.scan_note, Ui.CAPTION);
        note.setGravity(Gravity.CENTER);
        col.addView(note, ui.fillWidth());
        col.addView(ui.space(20));
        col.addView(textBtn(R.string.cancel, Ui.OUTLINE, R.drawable.ic_close,
            new Runnable() { @Override public void run() { Session.get().cancel(); act.back(); } }));
        return page(header(ui.str(R.string.preview_title), true), centered(col, 480));
    }

    private View content(final Session s, final Session.PreviewState st) {
        final Model.PreviewMeta meta = st.meta;
        final long outcome = s.previewOutcome();
        if (shownOutcomeKey != outcome) {
            shownOutcomeKey = outcome; section = 0; savedPosition = 0;
            fullscreen = false; noticesOpen = false;
            resetDocumentState();
        }
        metaShown = meta; stateShown = st; live = this; dockView = null;
        searchUi.attachLive();
        if (section >= meta.sections.size()) section = 0;

        // Single eye button in header strictly toggles hidden content (pictures live in readingBar).
        View reveal = iconBtn(st.reveal ? R.drawable.ic_eye_off : R.drawable.ic_eye,
            st.reveal ? R.string.hide_hidden : R.string.show_hidden,
            new Runnable() { @Override public void run() { resetDocumentState(); s.startPreview(!st.reveal); } });
        String title = Fmt.clip(Fmt.safe(s.name().isEmpty() ? ui.str(R.string.preview_title) : s.name()), 60);
        View find = iconBtn(R.drawable.ic_search, R.string.search_open,
            new Runnable() { @Override public void run() { PreviewSearch.openWithFocus(); act.refresh(); } });
        View contentsBtn = iconBtn(R.drawable.ic_list, R.string.contents_open,
            new Runnable() { @Override public void run() { showContents(); } });
        View head = meta.sections.isEmpty() ? header(title, true, reveal) : header(title, true, find, contentsBtn, reveal);

        LinearLayout body = ui.vbox();
        if (meta.sections.isEmpty()) {
            fullscreen = false; searchBarVisible = false;
            View n = notices(meta);
            if (n != null) body.addView(n, ui.fillWidth());
            body.addView(centeredMessage(R.string.preview_nothing), ui.fillWidth());
            return page(head, body);
        }

        searchBarVisible = !fullscreen && PreviewSearch.isOpen();
        if (searchBarVisible) body.addView(searchUi.buildBar(), ui.fillWidth());
        if (!fullscreen) {
            View n = notices(meta);
            if (n != null) body.addView(n, ui.fillWidth());
            TextView legend = ui.text(R.string.preview_synthetic_legend, Ui.CAPTION);
            int lpad = ui.dp(Adaptive.padding(act));
            legend.setPadding(lpad, ui.dp(4), lpad, ui.dp(4));
            legend.setVisibility(View.GONE);
            syntheticLegend = legend;
            body.addView(legend, ui.fillWidth());
        } else {
            syntheticLegend = null;
        }

        boolean multi = meta.sections.size() > 1;
        boolean docked = !fullscreen && Hinge.hasDock() && multi;
        boolean rail = !fullscreen && Adaptive.twoPane(act) && multi && !docked;
        LinearLayout main = ui.hbox();
        main.setGravity(Gravity.TOP);
        if (docked) {
            dockView = dockPane(sectionPicker(meta, true));
        } else if (!fullscreen && multi) {
            if (rail) {
                ScrollView sv = new ScrollView(act);
                sv.addView(sectionPicker(meta, true));
                main.addView(sv, new LinearLayout.LayoutParams(ui.dp(240), ViewGroup.LayoutParams.MATCH_PARENT));
                main.addView(ui.divider(), new LinearLayout.LayoutParams(Math.max(1, ui.dp(1)), ViewGroup.LayoutParams.MATCH_PARENT));
            } else {
                HorizontalScrollView hs = new HorizontalScrollView(act);
                hs.setHorizontalScrollBarEnabled(false);
                hs.addView(sectionPicker(meta, false));
                body.addView(hs, ui.fillWidth());
            }
        }
        main.addView(sectionContent(s, meta, outcome), new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1f));
        body.addView(main, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        if (fullscreen) return wrapFullscreen(body);
        if (meta.sections.get(section).items > 0) body.addView(readingBar(meta), ui.fillWidth());
        return page(head, body);
    }

    private View wrapFullscreen(View content) {
        FrameLayout frame = new FrameLayout(act);
        frame.addView(content, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        View exit = iconBtn(R.drawable.ic_fullscreen_exit, R.string.fullscreen_exit,
            new Runnable() { @Override public void run() { fullscreen = false; act.refresh(); } });
        exit.setFocusable(true);
        exit.setBackground(ui.ripple(ui.rounded(ui.color(R.color.arca_surface), ui.color(R.color.arca_outline), 24)));
        exit.setElevation(ui.dp(2));
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(ui.dp(Ui.TOUCH), ui.dp(Ui.TOUCH), Gravity.TOP | Gravity.END);
        int m = ui.dp(12);
        lp.setMargins(m, m, m, m);
        frame.addView(exit, lp);
        return frame;
    }

    private View readingBar(final Model.PreviewMeta meta) {
        final int count = adapter != null ? adapter.getCount() : (int) Math.min(meta.sections.get(section).items, Integer.MAX_VALUE);
        final int max = Math.max(0, count - 1);
        LinearLayout bar = ui.vbox();
        ui.bar(bar, true);

        LinearLayout inner = ui.vbox();
        inner.setPadding(ui.dp(12), ui.dp(4), ui.dp(12), ui.dp(6));

        boolean stackProgress = act.getResources().getConfiguration().fontScale >= 1.3f
            || Adaptive.widthDp(act) < 360;
        readLabel = ui.text("", Ui.SMALL);
        readLabel.setSingleLine(true);
        readLabel.setEllipsize(TextUtils.TruncateAt.END);
        readSlider = new SeekBar(act);
        readSlider.setMax(max); readSlider.setEnabled(max > 0);
        readSlider.setMinimumHeight(ui.dp(Ui.TOUCH));
        readSlider.setFocusable(true);
        int initial = initialSliderPosition(max);
        readSlider.setProgress(initial);
        readSlider.setContentDescription(ui.str(R.string.reading_slider));
        readSlider.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar b, int p, boolean user) {
                if (user) {
                    setReadingLabel(meta, p, b.getMax());
                    if (!readDragging) {
                        savedPosition = adapter != null ? adapter.itemAt(p) : p;
                        if (list != null) list.setSelectionFromTop(p, ui.dp(24));
                    }
                }
            }
            @Override public void onStartTrackingTouch(SeekBar b) { readDragging = true; }
            @Override public void onStopTrackingTouch(SeekBar b) {
                readDragging = false;
                int idx = b.getProgress();
                savedPosition = adapter != null ? adapter.itemAt(idx) : idx;
                if (list != null) list.setSelectionFromTop(idx, ui.dp(24));
            }
        });
        if (stackProgress) {
            readLabel.setPadding(ui.dp(4), ui.dp(2), ui.dp(4), 0);
            inner.addView(readLabel, ui.fillWidth());
            inner.addView(readSlider, ui.fillWidth());
        } else {
            LinearLayout top = ui.hbox();
            top.addView(readSlider, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            top.addView(ui.hspace(8)); top.addView(readLabel);
            inner.addView(top, ui.fillWidth());
        }
        setReadingLabel(meta, initial, max);

        // HorizontalScrollView guards 360dp phones against clipping zoom, Pages, Fullscreen or Pictures.
        HorizontalScrollView scroll = new HorizontalScrollView(act);
        scroll.setHorizontalScrollBarEnabled(false); scroll.setFillViewport(true);
        LinearLayout row = ui.hbox();
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.addView(iconBtn(R.drawable.ic_minus, R.string.zoom_out, new Runnable() { @Override public void run() { onZoom(-1); } }));
        int zoomPct = Zoom.percent(Prefs.zoom(act));
        TextView zoom = ui.text(ui.str(R.string.zoom_value, zoomPct), Ui.LABEL);
        zoom.setGravity(Gravity.CENTER);
        zoom.setMinWidth(ui.dp(Ui.TOUCH)); zoom.setMinimumWidth(ui.dp(Ui.TOUCH));
        zoom.setMinHeight(ui.dp(Ui.TOUCH)); zoom.setMinimumHeight(ui.dp(Ui.TOUCH));
        zoom.setContentDescription(ui.str(R.string.zoom_value, zoomPct) + ", " + ui.str(R.string.zoom_reset));
        zoom.setBackground(ui.ripple(ui.rounded(0, 0, 20))); zoom.setClickable(true); zoom.setFocusable(true);
        zoom.setOnClickListener(Ui.debounced(new View.OnClickListener() {
            @Override public void onClick(View v) { Prefs.setZoom(act, Zoom.DEFAULT); act.refresh(); }
        }));
        row.addView(zoom, ui.wrapLp());
        row.addView(iconBtn(R.drawable.ic_plus, R.string.zoom_in, new Runnable() { @Override public void run() { onZoom(1); } }));
        row.addView(new View(act), new LinearLayout.LayoutParams(0, 1, 1f));
        if (meta.format != null && Capabilities.canRender(meta.format)) {
            int label = Capabilities.isPresentation(meta.format) ? R.string.slides_title : R.string.pages_bar_pages;
            row.addView(textBtn(label, Ui.TONAL, R.drawable.ic_file,
                new Runnable() { @Override public void run() { goingToPages = true; act.push(MainActivity.Route.PAGES); } }));
        }
        row.addView(iconBtn(R.drawable.ic_fullscreen, R.string.fullscreen_enter,
            new Runnable() { @Override public void run() { fullscreen = true; act.refresh(); } }));
        final boolean pictures = Prefs.autoImages(act);
        row.addView(textBtn(pictures ? R.string.pictures_hide : R.string.pictures_show, Ui.TEXT_ONLY, 0,
            new Runnable() { @Override public void run() { Prefs.setAutoImages(act, !pictures); act.refresh(); } }));
        scroll.addView(row, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        inner.addView(scroll, ui.fillWidth());

        int maxW = Adaptive.twoPane(act) ? 860 : Adaptive.readingWidth(act);
        bar.addView(ui.column(inner, maxW), ui.fillWidth());
        return bar;
    }

    private int initialSliderPosition(int max) {
        if (adapter != null && adapter.filtered() != null) {
            int idx = Arrays.binarySearch(adapter.filtered(), savedPosition);
            return idx >= 0 ? Math.min(idx, max) : 0;
        }
        return Math.min(Math.max(0, savedPosition), max);
    }

    private void setReadingLabel(Model.PreviewMeta meta, int position, int max) {
        if (readLabel == null) return;
        int percent = max <= 0 ? 100 : (int) Math.round(100.0 * position / max);
        readLabel.setText(ui.str(R.string.reading_progress, section + 1, meta.sections.size(), percent));
    }

    private void syncReadingBar(int firstVisible) {
        if (readSlider == null || metaShown == null || readDragging || section >= metaShown.sections.size()) return;
        int max = readSlider.getMax();
        int p = Math.max(0, Math.min(firstVisible, max));
        if (readSlider.getProgress() != p) readSlider.setProgress(p);
        setReadingLabel(metaShown, p, max);
    }

    private void showContents() {
        if (metaShown == null || stateShown == null) return;
        contents.ensureOutline(metaShown, stateShown);
        contents.show(metaShown, stateShown, section, savedPosition, new PreviewContents.Callback() {
            @Override public void onGoToPlace(int sec, long item) {
                current().goToMatch(sec, (int) Math.max(0, Math.min(item, Integer.MAX_VALUE)));
            }
            @Override public void onZoom(float zoom) {
                PreviewScreen me = current(); Prefs.setZoom(me.act, zoom); me.act.refresh();
            }
        });
    }

    private void scrollToItem(int itemPos, int offsetPx) {
        if (list == null) return;
        int at = itemPos;
        if (adapter != null && adapter.filtered() != null) {
            int idx = Arrays.binarySearch(adapter.filtered(), itemPos);
            at = idx >= 0 ? idx : 0;
        }
        list.setSelectionFromTop(at, offsetPx);
    }

    private View notices(Model.PreviewMeta meta) {
        if (meta.notices.isEmpty() && !meta.truncated) return null;
        final boolean[] open = {noticesOpen || meta.sections.isEmpty()};
        LinearLayout box = ui.vbox();
        box.setBackground(ui.rounded(ui.color(R.color.arca_unknown_container), 0, 12));
        LinearLayout.LayoutParams lp = ui.fillWidth();
        lp.setMargins(ui.dp(Adaptive.padding(act)), ui.dp(4), ui.dp(Adaptive.padding(act)), ui.dp(4));
        box.setLayoutParams(lp);
        final LinearLayout head = ui.hbox();
        head.setMinimumHeight(ui.dp(Ui.TOUCH));
        head.setPadding(ui.dp(12), ui.dp(8), ui.dp(12), ui.dp(8));
        head.setBackground(ui.ripple(ui.rounded(0, 0, 12)));
        final String summaryText = ui.str(R.string.notices_summary, meta.notices.size() + (meta.truncated ? 1 : 0));
        TextView summary = ui.text(summaryText, Ui.LABEL);
        summary.setTextColor(ui.color(R.color.arca_unknown));
        summary.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        final ImageView chevron = ui.icon(open[0] ? R.drawable.ic_chevron_up : R.drawable.ic_chevron_down, R.color.arca_unknown, 24);
        head.addView(summary, ui.weight(1f)); head.addView(chevron);
        head.setClickable(true); head.setFocusable(true);
        head.setContentDescription(summaryText + ", " + ui.str(open[0] ? R.string.notices_collapse : R.string.notices_expand));
        box.addView(head);
        final LinearLayout items = ui.vbox();
        items.setPadding(ui.dp(12), 0, ui.dp(12), ui.dp(10));
        for (Model.Notice n : meta.notices) items.addView(ui.text("• " + Labels.noticeText(act, n.kind, n.count, n.detail), Ui.SMALL));
        if (meta.truncated) items.addView(ui.text("• " + ui.str(R.string.notice_truncated_preview), Ui.SMALL));
        items.setVisibility(open[0] ? View.VISIBLE : View.GONE);
        box.addView(items);
        head.setOnClickListener(Ui.debounced(new View.OnClickListener() {
            @Override public void onClick(View v) {
                noticesOpen = open[0] = !open[0];
                items.setVisibility(open[0] ? View.VISIBLE : View.GONE);
                chevron.setImageDrawable(act.getDrawable(open[0] ? R.drawable.ic_chevron_up : R.drawable.ic_chevron_down));
                head.setContentDescription(summaryText + ", " + ui.str(open[0] ? R.string.notices_collapse : R.string.notices_expand));
            }
        }));
        return box;
    }

    private String sectionName(int index, Model.SectionInfo sec) {
        String base;
        if (!sec.name.isEmpty()) {
            base = Fmt.clip(Fmt.safe(sec.name), 40);
        } else {
            int res = R.string.section_body;
            if ("Sheet".equals(sec.kind)) res = R.string.section_sheet;
            else if ("Slide".equals(sec.kind)) res = R.string.section_slide;
            else if ("Page".equals(sec.kind)) res = R.string.section_page;
            else if ("Comments".equals(sec.kind)) res = R.string.section_comments;
            else if ("Notes".equals(sec.kind)) res = R.string.section_notes;
            else if ("Headers".equals(sec.kind)) res = R.string.section_headers;
            base = ui.str(res, index + 1);
        }
        return sec.hidden ? ui.str(R.string.section_hidden, base) : base;
    }

    private LinearLayout sectionPicker(Model.PreviewMeta meta, boolean vertical) {
        LinearLayout box = vertical ? ui.vbox() : ui.hbox();
        int pad = ui.dp(vertical ? 12 : Adaptive.padding(act));
        box.setPadding(pad, ui.dp(vertical ? 8 : 4), pad, ui.dp(8));
        for (int i = 0; i < meta.sections.size(); i++) {
            final int index = i;
            TextView c = ui.chip(sectionName(i, meta.sections.get(i)), i == section, new View.OnClickListener() {
                @Override public void onClick(View v) { section = index; savedPosition = 0; act.refresh(); }
            });
            c.setMinHeight(ui.dp(Ui.TOUCH));
            c.setMinimumHeight(ui.dp(Ui.TOUCH));
            c.setMinWidth(ui.dp(Ui.TOUCH));
            c.setMinimumWidth(ui.dp(Ui.TOUCH));
            if (vertical) {
                c.setGravity(Gravity.CENTER_VERTICAL);
                LinearLayout.LayoutParams lp = ui.fillWidth(); lp.bottomMargin = ui.dp(6);
                box.addView(c, lp);
            } else { box.addView(c); box.addView(ui.hspace(8)); }
        }
        return box;
    }

    private View sectionContent(final Session s, Model.PreviewMeta meta, final long outcome) {
        Model.SectionInfo sec = meta.sections.get(section);
        if (sec.items == 0) return centeredMessage(R.string.section_empty);
        final int sectionIndex = section;
        final long total = sec.items;
        Paint mono = new Paint();
        mono.setTypeface(Typeface.MONOSPACE);
        mono.setTextSize(TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, 13 * scale, act.getResources().getDisplayMetrics()));
        charWidth = mono.measureText("0");

        initSheetHeader(s, meta, outcome, sectionIndex);
        cache = new PageCache(new PageCache.Loader() {
            @Override public List<Model.Item> load(int sec2, long from, int count) { return s.loadItems(outcome, sec2, from, count); }
        }, s.pageExecutor(), s.mainExecutor(), new PageCache.Listener() {
            @Override public void onChanged() { if (adapter != null) adapter.notifyDataSetChanged(); }
            @Override public void onFailed(Exception e) {}
        });
        adapter = new ItemAdapter(sectionIndex, total);

        list = new ListView(act);
        list.setDivider(null); list.setDividerHeight(0); list.setSelector(new ColorDrawable(0));
        list.setCacheColorHint(0); list.setClipToPadding(false);
        list.setScrollBarStyle(View.SCROLLBARS_OUTSIDE_OVERLAY); list.setAdapter(adapter);
        restoreSelection();
        list.setOnScrollListener(new AbsListView.OnScrollListener() {
            @Override public void onScrollStateChanged(AbsListView v, int state) {}
            @Override public void onScroll(AbsListView v, int first, int visible, int count) {
                if (visible > 0) { savedPosition = adapter != null ? adapter.itemAt(first) : first; syncReadingBar(first); }
            }
        });

        int[] widths = grid.widths();
        if (grid.hasHeader() && widths != null) {
            int cols = Math.min(widths.length, PreviewGrid.MAX_GRID_COLS);
            View pinned = grid.pinnedHeader(cols);
            pinned.measure(View.MeasureSpec.UNSPECIFIED, View.MeasureSpec.UNSPECIFIED);
            int width = Math.max(sheetWidthPx(widths, cols, total), pinned.getMeasuredWidth());
            HorizontalScrollView hs = new HorizontalScrollView(act);
            hs.setFillViewport(true);
            LinearLayout stack = ui.vbox();
            stack.addView(pinned, new LinearLayout.LayoutParams(width, ViewGroup.LayoutParams.WRAP_CONTENT));
            stack.addView(list, new LinearLayout.LayoutParams(width, 0, 1f));
            hs.addView(stack, new FrameLayout.LayoutParams(width, ViewGroup.LayoutParams.MATCH_PARENT));
            return pinchable(hs);
        }
        int pad = ui.dp(Adaptive.padding(act));
        list.setPadding(pad, ui.dp(8), pad, ui.dp(32));
        Ui.MaxWidthFrame frame = new Ui.MaxWidthFrame(act, ui.dp(Adaptive.twoPane(act) ? 860 : Adaptive.readingWidth(act)));
        frame.addView(list, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        FrameLayout outer = new FrameLayout(act);
        outer.addView(frame, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.CENTER_HORIZONTAL));
        return pinchable(outer);
    }

    private void initSheetHeader(Session s, Model.PreviewMeta meta, long outcome, int sectionIndex) {
        Model.GridHeader header = null; int[] widths = null; String[] names = new String[0];
        try {
            List<Model.Item> first = s.loadItems(outcome, sectionIndex, 0, 2);
            if (!first.isEmpty() && first.get(0) instanceof Model.GridHeader) {
                header = (Model.GridHeader) first.get(0); widths = header.widths;
                if (meta.format != null && meta.format.startsWith("Access") && first.size() > 1 && first.get(1) instanceof Model.GridRow) {
                    names = new String[Math.min(widths.length, PreviewGrid.MAX_GRID_COLS)];
                    for (Model.GridCell cell : ((Model.GridRow) first.get(1)).cells) {
                        if (cell.col >= 0 && cell.col < names.length) names[cell.col] = Fmt.safe(cell.text);
                    }
                }
            }
        } catch (RuntimeException e) { header = null; widths = null; names = new String[0]; }
        grid.resetForSheet(header, widths, names);
    }

    private int sheetWidthPx(int[] widths, int cols, long total) {
        int width = Math.round((Long.toString(Math.max(1, total)).length() + 2) * charWidth) + 1;
        for (int i = 0; i < cols; i++) {
            width += Math.round((Math.max(4, Math.min(40, i < widths.length ? widths[i] : 4)) + 2) * charWidth);
        }
        return width;
    }

    private void restoreSelection() {
        if (savedPosition <= 0 || list == null || adapter == null) return;
        int[] f = adapter.filtered();
        if (f != null) {
            int idx = Arrays.binarySearch(f, savedPosition);
            if (idx >= 0) list.setSelectionFromTop(idx, ui.dp(24));
        } else if (savedPosition < adapter.getCount()) { list.setSelectionFromTop(savedPosition, 0); }
    }

    private View pinchable(View content) {
        PinchFrame frame = new PinchFrame(act, Prefs.zoom(act), new PinchFrame.Listener() {
            @Override public void onPinch(float factor) { Prefs.setZoom(act, Zoom.pinch(Prefs.zoom(act), factor)); act.refresh(); }
        });
        frame.addView(content, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        return frame;
    }

    @Override public int section() { return section; }
    @Override public int savedPosition() { return savedPosition; }
    @Override public Model.PreviewMeta meta() { return metaShown; }
    @Override public Session.PreviewState state() { return stateShown; }

    @Override public void goToMatch(int sec, int itemPos) {
        if (sec != section) { section = sec; savedPosition = itemPos; act.refresh(); return; }
        scrollToItem(itemPos, ui.dp(24)); if (adapter != null) adapter.notifyDataSetChanged();
    }
    @Override public void onFilterChanged() {
        savedPosition = 0; if (adapter != null) adapter.invalidateFilter(); act.refresh();
    }
    @Override public void onSearchUiChanged() {
        if (searchBarVisible != PreviewSearch.isOpen()) { act.refresh(); return; }
        if (adapter != null) adapter.notifyDataSetChanged();
        if (readSlider != null && adapter != null) {
            int max = Math.max(0, adapter.getCount() - 1);
            readSlider.setMax(max); readSlider.setEnabled(max > 0);
        }
    }

    private final class ItemAdapter extends BaseAdapter {
        private final int sectionIndex;
        private final long total;
        private int[] matchedPositions;
        private int rowsFor = -1;
        private DocSearch rowsSearch;
        private boolean rowsForHeader;
        ItemAdapter(int sectionIndex, long total) { this.sectionIndex = sectionIndex; this.total = total; }
        void invalidateFilter() { matchedPositions = null; rowsFor = -1; rowsSearch = null; }

        int[] filtered() {
            DocSearch sr = PreviewSearch.current();
            if (!PreviewSearch.isFilterRows() || sr == null) return null;
            int n = sr.hitCount(); boolean keepHeader = grid.hasHeader();
            if (matchedPositions == null || rowsFor != n || rowsSearch != sr || rowsForHeader != keepHeader) {
                int[] tmp = new int[n + (keepHeader ? 1 : 0)];
                int k = 0; if (keepHeader) tmp[k++] = 0;
                for (int i = 0; i < n; i++) {
                    if (sr.hitSection(i) != sectionIndex) continue;
                    long raw = sr.hitItem(i);
                    if (raw >= 0 && raw <= Integer.MAX_VALUE && (!keepHeader || raw != 0)) tmp[k++] = (int) raw;
                }
                Arrays.sort(tmp, 0, k);
                int unique = 0;
                for (int i = 0; i < k; i++) if (unique == 0 || tmp[i] != tmp[unique - 1]) tmp[unique++] = tmp[i];
                matchedPositions = Arrays.copyOf(tmp, unique);
                rowsFor = n; rowsSearch = sr; rowsForHeader = keepHeader;
            }
            return matchedPositions;
        }

        int itemAt(int pos) {
            int[] f = filtered();
            return f == null ? pos : (pos >= 0 && pos < f.length ? f[pos] : pos);
        }

        @Override public int getCount() { return filtered() != null ? filtered().length : (int) Math.min(total, Integer.MAX_VALUE); }
        @Override public Object getItem(int pos) { return cache.get(sectionIndex, itemAt(pos), total); }
        @Override public long getItemId(int pos) { return pos; }
        @Override public boolean isEnabled(int pos) { return false; }
        @Override public int getViewTypeCount() { return TYPES; }
        @Override public int getItemViewType(int pos) { return viewTypeOf((Model.Item) getItem(pos)); }

        private int viewTypeOf(Model.Item item) {
            if (item instanceof Model.ParaItem) return TYPE_PARA;
            if (item instanceof Model.TableRow) return TYPE_ROW;
            if (item instanceof Model.GridHeader) return TYPE_GRID_HEAD;
            if (item instanceof Model.GridRow) return TYPE_GRID_ROW;
            if (item instanceof Model.ImageItem) return TYPE_IMAGE;
            if (item instanceof Model.RuleItem) return TYPE_RULE;
            return TYPE_PENDING;
        }

        @Override public View getView(int position, View convertView, ViewGroup parent) {
            int itemPos = itemAt(position);
            boolean currentHit = searchUi.isCurrentHit(sectionIndex, itemPos);
            DocSearch sr = PreviewSearch.current();
            Model.Item item = (Model.Item) getItem(position);
            switch (viewTypeOf(item)) {
                case TYPE_PARA: {
                    Model.Para para = ((Model.ParaItem) item).para;
                    if (para.hasSynthetic()) showSyntheticLegend();
                    return text.paragraphView(convertView, para, currentHit, sr);
                }
                case TYPE_ROW: {
                    Model.TableRow row = (Model.TableRow) item;
                    for (Model.Cell cell : row.cells) {
                        for (Model.Para p : cell.paras) {
                            if (p.hasSynthetic()) { showSyntheticLegend(); break; }
                        }
                    }
                    return text.tableRow(row, currentHit, sr);
                }
                case TYPE_GRID_HEAD: return grid.gridHeader((Model.GridHeader) item);
                case TYPE_GRID_ROW: return grid.gridRow(convertView, (Model.GridRow) item, currentHit, sr);
                case TYPE_IMAGE: return images.imageRow((Model.ImageItem) item, metaShown);
                case TYPE_RULE: return text.ruleRow();
                default: return text.pendingRow(convertView);
            }
        }
    }

    private void showSyntheticLegend() {
        if (syntheticLegend != null && syntheticLegend.getVisibility() != View.VISIBLE) {
            syntheticLegend.setVisibility(View.VISIBLE);
        }
    }

    @Override public void onSessionChanged() { act.refresh(); }
    @Override public boolean onBack() {
        if (fullscreen) { fullscreen = false; act.refresh(); return true; }
        if (PreviewSearch.isOpen()) { searchUi.closeSearch(); if (live == this) act.refresh(); return true; }
        return false;
    }
    @Override public boolean onFind() {
        if (metaShown == null || metaShown.sections.isEmpty()) return false;
        fullscreen = false; PreviewSearch.openWithFocus(); act.refresh(); return true;
    }
    @Override public boolean onZoom(int steps) { Prefs.setZoom(act, Zoom.step(Prefs.zoom(act), steps)); act.refresh(); return true; }
    @Override public boolean onPage(int delta) {
        if (list == null) return false;
        list.smoothScrollBy((delta > 0 ? 1 : -1) * list.getHeight() * 9 / 10, 150);
        return true;
    }
    @Override public void onTrim() { if (cache != null) cache.clear(); PreviewImages.onTrim(); }
    @Override public void onLeave() {
        searchUi.detachLive(); PreviewContents.dismiss();
        if (live == this) live = null;
        if (!goingToPages) {
            resetDocumentState(); Session.get().closePreview();
            shownOutcomeKey = 0; fullscreen = false; noticesOpen = false;
        }
        goingToPages = false;
    }
}
