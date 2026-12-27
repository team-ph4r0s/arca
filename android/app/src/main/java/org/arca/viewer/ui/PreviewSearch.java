// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.arca.viewer.MainActivity;
import org.arca.viewer.R;
import org.arca.viewer.Session;
import org.arca.viewer.core.DocSearch;
import org.arca.viewer.core.Model;

import java.util.List;

/**
 * Search bar and live background search state for {@link PreviewScreen}.
 *
 * <p>Survives screen rebuilds when the window shape changes or when jumping to a match in another
 * section. Uses a debounced {@link Handler} for live filtering and never lets the system text
 * classifier, autofill, or keyboard learning inspect the query.
 */
final class PreviewSearch {
    /** Callbacks into the owning {@link PreviewScreen}. */
    interface Host {
        int section();
        int savedPosition();
        void goToMatch(int sec, int itemPos);
        void onFilterChanged();
        void onSearchUiChanged();
        Model.PreviewMeta meta();
        Session.PreviewState state();
    }

    private static final long DEBOUNCE_MS = 220L;

    // Shared across rebuilds for the open preview document.
    private static boolean searchOpen;
    private static boolean filterRows;
    private static boolean focusSearch;
    private static String searchQuery = "";
    private static DocSearch search;
    private static int hitIndex = -1;
    private static PreviewSearch live;

    private final MainActivity act;
    private final Ui ui;
    private final Host host;
    private final Handler debounceHandler = new Handler(Looper.getMainLooper());
    private Runnable debounceTask;
    private TextView countView;
    private LinearLayout metaRow;
    private boolean metaHasChip;

    PreviewSearch(MainActivity act, Ui ui, Host host) {
        this.act = act;
        this.ui = ui;
        this.host = host;
    }

    /** Forgets the search (new document, rebuilt preview, or bar closed). */
    static void reset() {
        PreviewSearch now = live;
        if (now != null) {
            now.cancelDebounce();
        }
        if (search != null) {
            search.cancel();
        }
        search = null;
        searchOpen = false;
        filterRows = false;
        focusSearch = false;
        searchQuery = "";
        hitIndex = -1;
    }

    static boolean isOpen() {
        return searchOpen;
    }

    static boolean isFilterRows() {
        return filterRows;
    }

    static DocSearch current() {
        return search;
    }

    static int hitIndex() {
        return hitIndex;
    }

    static String query() {
        return searchQuery;
    }

    static void openWithFocus() {
        searchOpen = true;
        focusSearch = true;
    }

    void attachLive() {
        live = this;
    }

    void detachLive() {
        cancelDebounce();
        if (live == this) {
            live = null;
        }
    }

    /** Builds the live debounced search bar with a hairline bottom border. */
    View buildBar() {
        LinearLayout bar = ui.vbox();
        bar.setBackgroundColor(ui.color(R.color.arca_surface));

        int pad = ui.dp(Adaptive.padding(act));
        LinearLayout top = ui.hbox();
        top.setPadding(pad, ui.dp(6), ui.dp(4), ui.dp(4));

        final EditText edit = buildInput();
        top.addView(edit, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        top.addView(ui.hspace(4));
        top.addView(ui.iconButton(R.drawable.ic_chevron_up, R.string.search_prev, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                stepHit(-1);
            }
        }));
        top.addView(ui.iconButton(R.drawable.ic_chevron_down, R.string.search_next, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                stepHit(1);
            }
        }));
        top.addView(ui.iconButton(R.drawable.ic_close, R.string.search_close, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                closeSearch();
            }
        }));
        bar.addView(top, ui.fillWidth());

        metaRow = ui.hbox();
        metaRow.setPadding(pad, ui.dp(2), pad, ui.dp(6));
        metaHasChip = isSheetSection(host.meta(), host.section()) || filterRows;
        if (metaHasChip) {
            final TextView only = ui.chip(ui.str(R.string.search_filter), filterRows, null);
            only.setMinHeight(ui.dp(Ui.TOUCH));
            only.setMinimumHeight(ui.dp(Ui.TOUCH));
            only.setMinWidth(ui.dp(Ui.TOUCH));
            only.setMinimumWidth(ui.dp(Ui.TOUCH));
            only.setContentDescription(ui.str(R.string.search_filter_desc));
            only.setOnClickListener(Ui.debounced(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    filterRows = !filterRows;
                    styleFilterChip(only, filterRows);
                    host.onFilterChanged();
                }
            }));
            metaRow.addView(only, ui.wrapLp());
            metaRow.addView(ui.hspace(8));
        }

        countView = ui.text("", Ui.SMALL);
        countView.setGravity((metaHasChip ? Gravity.END : Gravity.START) | Gravity.CENTER_VERTICAL);
        countView.setPadding(ui.dp(4), 0, ui.dp(4), 0);
        countView.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        metaRow.addView(countView, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        bar.addView(metaRow, ui.fillWidth());
        bar.addView(ui.divider());

        updateCount();
        if (focusSearch) {
            focusSearch = false;
            edit.post(new Runnable() {
                @Override
                public void run() {
                    edit.requestFocus();
                    InputMethodManager imm = (InputMethodManager) act.getSystemService(Context.INPUT_METHOD_SERVICE);
                    if (imm != null) {
                        imm.showSoftInput(edit, InputMethodManager.SHOW_IMPLICIT);
                    }
                }
            });
        }
        return bar;
    }

    private EditText buildInput() {
        final EditText edit = new EditText(act);
        edit.setSingleLine(true);
        edit.setHint(R.string.search_hint);
        edit.setHintTextColor(ui.color(R.color.arca_on_surface_variant));
        edit.setTextColor(ui.color(R.color.arca_on_surface));
        edit.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        edit.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        // What is searched for is nobody else's business: no learning, no autofill, no classifier.
        edit.setImeOptions(EditorInfo.IME_ACTION_SEARCH | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
            | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        edit.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        edit.setFilters(new InputFilter[] {new InputFilter.LengthFilter(DocSearch.MAX_QUERY)});
        edit.setBackground(ui.rounded(ui.color(R.color.arca_surface_variant), 0, 22));
        edit.setPadding(ui.dp(16), ui.dp(8), ui.dp(16), ui.dp(8));
        edit.setMinHeight(ui.dp(Ui.TOUCH));
        edit.setMinimumHeight(ui.dp(Ui.TOUCH));
        Compat.noTextClassifier(edit);
        // Restore text before attaching the watcher so rebuilding the bar does not restart a scan.
        edit.setText(searchQuery);
        edit.setSelection(edit.getText().length());
        edit.addTextChangedListener(new TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence c, int a, int b, int d) {}

            @Override
            public void onTextChanged(CharSequence c, int a, int b, int d) {}

            @Override
            public void afterTextChanged(Editable e) {
                scheduleLiveSearch(e.toString());
            }
        });
        edit.setOnEditorActionListener(new TextView.OnEditorActionListener() {
            @Override
            public boolean onEditorAction(TextView v, int action, KeyEvent event) {
                boolean enter = event != null && event.getKeyCode() == KeyEvent.KEYCODE_ENTER
                    && event.getAction() == KeyEvent.ACTION_DOWN;
                if (action == EditorInfo.IME_ACTION_SEARCH || enter) {
                    cancelDebounce();
                    String raw = v.getText().toString();
                    String folded = DocSearch.fold(raw.trim());
                    if (search != null && search.done() && !search.failed() && search.hitCount() > 0
                        && folded.equals(search.needle())) {
                        stepHit(1);
                    } else {
                        runSearch(raw);
                    }
                    hideKeyboard(v);
                    return true;
                }
                return false;
            }
        });
        return edit;
    }

    private void scheduleLiveSearch(final String raw) {
        searchQuery = raw;
        cancelDebounce();
        if (raw.trim().isEmpty()) {
            runSearch(raw);
            return;
        }
        debounceTask = new Runnable() {
            @Override
            public void run() {
                debounceTask = null;
                if (live == PreviewSearch.this && searchOpen) {
                    runSearch(raw);
                }
            }
        };
        debounceHandler.postDelayed(debounceTask, DEBOUNCE_MS);
    }

    private void cancelDebounce() {
        if (debounceTask != null) {
            debounceHandler.removeCallbacks(debounceTask);
            debounceTask = null;
        }
    }

    private void styleFilterChip(TextView chip, boolean selected) {
        if (selected) {
            chip.setTextColor(ui.color(R.color.arca_on_primary_container));
            chip.setBackground(ui.ripple(ui.rounded(
                ui.color(R.color.arca_primary_container), ui.color(R.color.arca_primary), 20)));
        } else {
            chip.setTextColor(ui.color(R.color.arca_on_surface));
            chip.setBackground(ui.ripple(ui.rounded(ui.color(R.color.arca_surface_variant), 0, 20)));
        }
        Compat.markSelected(chip, selected);
    }

    private static boolean isSheetSection(Model.PreviewMeta meta, int section) {
        if (meta == null || section < 0 || section >= meta.sections.size()) {
            return false;
        }
        return "Sheet".equals(meta.sections.get(section).kind);
    }

    private void hideKeyboard(View v) {
        if (v == null || v.getWindowToken() == null) {
            return;
        }
        InputMethodManager imm = (InputMethodManager) act.getSystemService(Context.INPUT_METHOD_SERVICE);
        if (imm != null) {
            imm.hideSoftInputFromWindow(v.getWindowToken(), 0);
        }
    }

    /** Looks for {@code raw} in every section in the background. */
    void runSearch(String raw) {
        cancelDebounce();
        searchQuery = raw == null ? "" : raw;
        if (search != null) {
            search.cancel();
            search = null;
        }
        hitIndex = -1;
        String q = searchQuery.trim();
        Model.PreviewMeta meta = host.meta();
        Session.PreviewState st = host.state();
        if (DocSearch.usable(q) && meta != null && st != null && st.ready()) {
            final Session s = Session.get();
            final long outcome = s.previewOutcome();
            if (outcome > 0) {
                long[] sizes = new long[meta.sections.size()];
                for (int i = 0; i < sizes.length; i++) {
                    sizes[i] = meta.sections.get(i).items;
                }
                search = new DocSearch(q, sizes, new DocSearch.Loader() {
                    @Override
                    public List<Model.Item> load(int sec, long from, int count) {
                        if (s.previewOutcome() != outcome) {
                            return null;
                        }
                        return s.loadItems(outcome, sec, from, count);
                    }
                }, s.pageExecutor(), s.mainExecutor(), new DocSearch.Listener() {
                    @Override
                    public void onChanged() {
                        PreviewSearch now = live;
                        if (now != null) {
                            now.onSearchChanged();
                        }
                    }
                });
                search.start();
            }
        }
        updateCount();
        host.onSearchUiChanged();
    }

    private void onSearchChanged() {
        if (search == null) {
            return;
        }
        if (hitIndex < 0 && search.hitCount() > 0) {
            int first = search.firstAtOrAfter(host.section(), host.savedPosition());
            goTo(first < 0 ? 0 : first);
            return;
        }
        updateCount();
        host.onSearchUiChanged();
    }

    /** Jumps to match {@code index} (wrapping round). */
    void goTo(int index) {
        if (search == null || search.hitCount() == 0) {
            return;
        }
        int n = search.hitCount();
        hitIndex = ((index % n) + n) % n;
        int sec = search.hitSection(hitIndex);
        long item = search.hitItem(hitIndex);
        int itemPos = (int) Math.min(item, Integer.MAX_VALUE);
        host.goToMatch(sec, itemPos);
        if (live == this) {
            updateCount();
            host.onSearchUiChanged();
        }
    }

    void stepHit(int delta) {
        if (search == null || search.hitCount() == 0) {
            return;
        }
        if (hitIndex < 0) {
            goTo(delta >= 0 ? 0 : search.hitCount() - 1);
        } else {
            goTo(hitIndex + delta);
        }
    }

    boolean isCurrentHit(int sec, long item) {
        return search != null && hitIndex >= 0 && search.isHit(hitIndex, sec, item);
    }

    void closeSearch() {
        hideKeyboard(act.getCurrentFocus());
        reset();
        act.refresh();
    }

    void updateCount() {
        if (countView == null) {
            return;
        }
        String text = "";
        if (search != null) {
            int n = search.hitCount();
            if (n > 0) {
                text = ui.str(search.capped() ? R.string.search_count_capped : R.string.search_count,
                    hitIndex + 1, n);
                if (!search.done()) {
                    text += " …";
                }
            } else if (!search.done()) {
                long total = Math.max(1, search.total());
                text = ui.str(R.string.search_progress, (int) Math.min(100, search.scanned() * 100 / total));
            } else if (!search.failed()) {
                text = ui.str(R.string.search_none);
            }
            if (search.done() && search.failed()) {
                text = (text.isEmpty() ? "" : text + "\n") + ui.str(R.string.search_incomplete);
            }
        }
        countView.setText(text);
        if (metaRow != null) {
            metaRow.setVisibility(metaHasChip || !text.isEmpty() ? View.VISIBLE : View.GONE);
        }
    }
}
