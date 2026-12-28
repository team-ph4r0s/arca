// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.ClipData;
import android.graphics.drawable.Drawable;
import android.net.Uri;
import android.view.DragEvent;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.arca.viewer.MainActivity;
import org.arca.viewer.R;
import org.arca.viewer.Stats;
import org.arca.viewer.core.StatsView;

/** The start screen: calm, document-first entry point with optional local totals. */
public final class HomeScreen extends Screen {
    private static final int MAX_WIDTH_PHONE_DP = 520;
    private static final int MAX_WIDTH_TABLET_DP = 960;
    private static final int MARK_SIZE_DP = 56;
    private static final int MARK_RADIUS_DP = 16;

    public HomeScreen(MainActivity act) {
        super(act);
    }

    @Override
    public View build() {
        boolean wide = Adaptive.twoPane(act);
        int pad = Adaptive.padding(act);

        View infoButton = ui.iconButton(R.drawable.ic_info, R.string.about_title, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                act.push(MainActivity.Route.ABOUT);
            }
        });
        View settingsButton = ui.iconButton(R.drawable.ic_settings, R.string.settings, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                act.push(MainActivity.Route.SETTINGS);
            }
        });

        View hero = hero();
        View open = openCard();
        View privacy = privacyCaption();
        View statistics = statsCard();

        View body;
        if (wide && statistics != null) {
            LinearLayout cols = ui.hbox();
            cols.setGravity(Gravity.TOP);
            cols.setBaselineAligned(false);

            LinearLayout left = ui.vbox();
            left.addView(hero);
            left.addView(ui.space(24));
            left.addView(open);
            left.addView(ui.space(12));
            left.addView(privacy, ui.fillWidth());

            LinearLayout right = ui.vbox();
            right.addView(statistics);

            cols.addView(left, ui.weight(1f));
            cols.addView(ui.hspace(24));
            cols.addView(right, ui.weight(1f));
            body = scrollColumn(cols, MAX_WIDTH_TABLET_DP, pad);
        } else {
            LinearLayout col = ui.vbox();
            col.addView(hero);
            col.addView(ui.space(24));
            col.addView(open);
            col.addView(ui.space(12));
            col.addView(privacy, ui.fillWidth());
            if (statistics != null) {
                col.addView(ui.space(24));
                col.addView(statistics);
            }
            body = scrollColumn(col, MAX_WIDTH_PHONE_DP, pad);
        }

        View page = page(header("", false, infoButton, settingsButton), body);
        installDrop(page);
        return page;
    }

    private View hero() {
        LinearLayout row = ui.hbox();
        FrameLayout logo = new FrameLayout(act);
        logo.setBackground(ui.rounded(ui.color(R.color.ic_launcher_background), 0, MARK_RADIUS_DP));
        ImageView mark = new ImageView(act);
        Drawable fg = act.getDrawable(R.drawable.ic_launcher_foreground);
        mark.setImageDrawable(fg);
        mark.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        logo.addView(mark, new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        row.addView(logo, new LinearLayout.LayoutParams(ui.dp(MARK_SIZE_DP), ui.dp(MARK_SIZE_DP)));
        row.addView(ui.hspace(16));

        LinearLayout names = ui.vbox();
        names.addView(ui.heading(ui.str(R.string.app_name), Ui.HEADLINE));
        names.addView(ui.space(2));
        names.addView(ui.text(R.string.home_tagline, Ui.SMALL));
        row.addView(names, ui.weight(1f));
        return row;
    }

    private View openCard() {
        LinearLayout card = ui.card();
        card.addView(ui.text(R.string.home_blurb, Ui.BODY));
        card.addView(ui.space(16));
        View open = ui.button(R.string.home_open, Ui.PRIMARY, R.drawable.ic_open, new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                act.pickFile();
            }
        });
        card.addView(open, ui.fillWidth());
        card.addView(ui.space(10));
        TextView hint = ui.text(R.string.home_drop_hint, Ui.CAPTION);
        hint.setGravity(Gravity.CENTER);
        card.addView(hint, ui.fillWidth());
        return card;
    }

    private View privacyCaption() {
        TextView privacy = ui.text(R.string.home_no_network, Ui.CAPTION);
        privacy.setGravity(Gravity.CENTER);
        return privacy;
    }

    /**
     * Opt-in local counter (off by default, so the card does not exist until the person turns it
     * on in Settings). Totals are counted by the Rust core and kept only on this device.
     */
    private View statsCard() {
        if (!Stats.enabled(act)) {
            return null;
        }
        LinearLayout card = ui.card();
        card.addView(ui.heading(ui.str(R.string.stats_title), Ui.TITLE));
        card.addView(ui.space(8));
        StatsView.Totals t = Stats.summary(act).all;
        if (t.isZero()) {
            card.addView(ui.text(R.string.stats_empty, Ui.SMALL));
        } else {
            addTiles(card, t);
        }
        card.addView(ui.space(12));
        card.addView(ui.text(R.string.stats_local_note, Ui.CAPTION));
        return card;
    }

    /** Two columns of counters; zero counters other than the first three are omitted to stay concise. */
    private void addTiles(LinearLayout card, StatsView.Totals t) {
        int[] labels = {R.string.stats_opened, R.string.stats_threats, R.string.stats_trackers,
            R.string.stats_rejected, R.string.stats_unverified, R.string.stats_sterile, R.string.stats_pictures};
        long[] values = {t.opened, t.active, t.trackers, t.rejected, t.unverified, t.sterile, t.pictures};
        float fontScale = act.getResources().getConfiguration().fontScale;
        int columns = fontScale >= 1.5f || (Adaptive.widthDp(act) < 360 && fontScale >= 1.3f) ? 1 : 2;
        LinearLayout row = null;
        int inRow = 0;
        for (int i = 0; i < labels.length; i++) {
            if (i > 0 && values[i] == 0 && i != 1 && i != 2) {
                continue; // rejected / unverified / sterile / pictures appear when there is something to say
            }
            if (columns == 1) {
                if (inRow > 0) {
                    card.addView(ui.space(10));
                }
                card.addView(tile(values[i], labels[i]), ui.fillWidth());
                inRow++;
                continue;
            }
            if (row == null || inRow == 2) {
                if (row != null) {
                    card.addView(ui.space(10));
                }
                row = ui.hbox();
                row.setGravity(Gravity.TOP);
                row.setBaselineAligned(false);
                card.addView(row, ui.fillWidth());
                inRow = 0;
            }
            if (inRow == 1) {
                row.addView(ui.hspace(12));
            }
            row.addView(tile(values[i], labels[i]), ui.weight(1f));
            inRow++;
        }
        if (columns == 2 && inRow == 1 && row != null) {
            row.addView(ui.hspace(12));
            row.addView(new View(act), ui.weight(1f));
        }
    }

    private View tile(long value, int labelRes) {
        LinearLayout l = ui.vbox();
        String number = StatsView.count(value);
        String label = ui.str(labelRes);
        l.addView(ui.text(number, Ui.TITLE));
        l.addView(ui.text(label, Ui.CAPTION));
        // One spoken item per counter ("Documents opened: 12"), not two loose texts.
        l.setFocusable(true);
        l.setContentDescription(ui.str(R.string.stats_item_description, label, number));
        for (int i = 0; i < l.getChildCount(); i++) {
            l.getChildAt(i).setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        }
        return l;
    }

    /** Accepts files dropped onto the screen (tablets, desktop modes, Chromebooks). */
    private void installDrop(View target) {
        target.setOnDragListener(new View.OnDragListener() {
            @Override
            public boolean onDrag(View v, DragEvent event) {
                switch (event.getAction()) {
                    case DragEvent.ACTION_DRAG_STARTED:
                        return event.getClipDescription() != null;
                    case DragEvent.ACTION_DROP:
                        ClipData clip = event.getClipData();
                        if (clip == null || clip.getItemCount() == 0) {
                            return false;
                        }
                        Uri uri = clip.getItemAt(0).getUri();
                        // Only a document handed over by another app (content://); a dragged web
                        // address or anything else is not a file and is never fetched.
                        if (uri == null || !"content".equals(uri.getScheme())) {
                            return false;
                        }
                        act.requestDragAndDropPermissions(event);
                        String type = clip.getDescription() != null && clip.getDescription().getMimeTypeCount() > 0
                            ? clip.getDescription().getMimeType(0) : null;
                        act.openDocument(uri, type);
                        return true;
                    default:
                        return true;
                }
            }
        });
    }

    @Override
    public void onSessionChanged() {
        // Refresh optional local totals once the engine finishes starting.
        if (Stats.enabled(act)) {
            act.refresh();
        }
    }
}
