// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.graphics.drawable.Drawable;
import android.view.PointerIcon;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.arca.viewer.Engine;
import org.arca.viewer.MainActivity;
import org.arca.viewer.Native;
import org.arca.viewer.Prefs;
import org.arca.viewer.R;
import org.arca.viewer.core.ExtraSupport;
import org.arca.viewer.core.Fmt;
import org.arca.viewer.core.Model;

import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.List;

/**
 * "About &amp; Support": app identity, AGPLv3 section 7 attribution (always showing upstream
 * creators first with equal or higher prominence), support links with URLs visible before any
 * tap, legal notice, build verification hashes, and links to Licenses and Diagnostics.
 */
public final class AboutScreen extends Screen {
    private static final int MAX_WIDTH_DP = 600;
    private static final int MARK_SIZE_DP = 48;
    private static final float MARK_RADIUS_DP = 14f;
    private static final int NAV_ROW_MIN_HEIGHT_DP = 52;
    private static final int CARD_PAD_DP = 18;

    public AboutScreen(MainActivity act) {
        super(act);
    }

    @Override
    public View build() {
        LinearLayout col = ui.vbox();
        col.addView(identityHeader(), ui.fillWidth());
        col.addView(ui.space(20));

        Model.About about = loadAbout();
        if (about == null) {
            LinearLayout unavailable = ui.banner(R.color.arca_unknown_container);
            unavailable.addView(ui.text(R.string.about_unavailable, Ui.BODY));
            col.addView(unavailable, ui.fillWidth());
        } else {
            addAbout(col, about);
        }

        addExtraSupport(col);

        col.addView(ui.space(20));
        col.addView(navLinksCard(), ui.fillWidth());
        return page(header(ui.str(R.string.about_title), true),
            scrollColumn(col, MAX_WIDTH_DP, Adaptive.padding(act)));
    }

    private View identityHeader() {
        LinearLayout row = ui.hbox();
        FrameLayout logo = new FrameLayout(act);
        logo.setBackground(ui.rounded(ui.color(R.color.ic_launcher_background), 0, MARK_RADIUS_DP));
        ImageView mark = new ImageView(act);
        Drawable fg = act.getDrawable(R.drawable.ic_launcher_foreground);
        mark.setImageDrawable(fg);
        mark.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        logo.addView(mark, new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        row.addView(logo, Ui.lp(ui.dp(MARK_SIZE_DP), ui.dp(MARK_SIZE_DP)));
        row.addView(ui.hspace(16));

        LinearLayout names = ui.vbox();
        names.addView(ui.heading(ui.str(R.string.app_name), Ui.HEADLINE));
        names.addView(ui.text(ui.str(R.string.about_version, versionName()), Ui.CAPTION));
        row.addView(names, ui.weight(1f));
        return row;
    }

    private Model.About loadAbout() {
        if (Engine.state() != Engine.State.READY) {
            return null;
        }
        try {
            byte[] json = Native.about(Prefs.engineLang(act));
            return json == null ? null : Model.parseAbout(json);
        } catch (RuntimeException ignored) {
            return null;
        }
    }

    private void addAbout(LinearLayout col, Model.About about) {
        Model.ReleaseInfo release = Engine.release();
        if (release != null && !release.ready) {
            LinearLayout warn = ui.banner(R.color.arca_warn_container);
            TextView title = ui.heading(ui.str(R.string.about_not_release_title), Ui.LABEL);
            title.setTextColor(ui.color(R.color.arca_warn));
            warn.addView(title);
            warn.addView(ui.space(4));
            warn.addView(ui.text(R.string.about_not_release_text, Ui.SMALL));
            for (String b : release.blockers) {
                warn.addView(ui.space(2));
                warn.addView(ui.text("• " + Fmt.clip(Fmt.safe(b), 200), Ui.CAPTION));
            }
            col.addView(warn, ui.fillWidth());
            col.addView(ui.space(16));
        }

        List<Model.Card> cards = orderedCards(about.screen.cards);
        for (int i = 0; i < cards.size(); i++) {
            if (i > 0) {
                col.addView(ui.space(16));
            }
            col.addView(attributionCard(cards.get(i)), ui.fillWidth());
        }

        if (!about.screen.modified.isEmpty()) {
            col.addView(ui.space(16));
            LinearLayout mod = ui.card();
            TextView modText = ui.text(Fmt.safe(about.screen.modified), Ui.SMALL);
            modText.setTextIsSelectable(true);
            mod.addView(modText, ui.fillWidth());
            col.addView(mod, ui.fillWidth());
        }

        if (!about.screen.legal.isEmpty()) {
            col.addView(ui.space(16));
            TextView legal = ui.text(Fmt.safe(about.screen.legal), Ui.CAPTION);
            legal.setTextIsSelectable(true);
            col.addView(legal, ui.fillWidth());
        }

        String cert = signingCertificate();
        if (!about.fingerprint.isEmpty() || !cert.isEmpty()) {
            col.addView(ui.space(16));
            col.addView(ui.divider());
            col.addView(ui.space(12));
            if (!about.fingerprint.isEmpty()) {
                col.addView(fact(ui.str(R.string.about_fingerprint),
                    Fmt.grouped(about.fingerprint), true), ui.fillWidth());
            }
            if (!cert.isEmpty()) {
                if (!about.fingerprint.isEmpty()) {
                    col.addView(ui.space(8));
                }
                col.addView(fact(ui.str(R.string.about_signing_cert),
                    Fmt.grouped(cert), true), ui.fillWidth());
                TextView hint = ui.text(R.string.about_signing_cert_hint, Ui.CAPTION);
                hint.setTextIsSelectable(true);
                col.addView(hint, ui.fillWidth());
            }
        }
    }

    /**
     * Preserves upstream attribution cards first (AGPLv3 section 7), followed by any fork cards,
     * without mutating the source list.
     */
    private static List<Model.Card> orderedCards(List<Model.Card> source) {
        List<Model.Card> upstream = new ArrayList<>();
        List<Model.Card> others = new ArrayList<>();
        for (Model.Card c : source) {
            if (c.upstream) {
                upstream.add(c);
            } else {
                others.add(c);
            }
        }
        upstream.addAll(others);
        return upstream;
    }

    private View attributionCard(Model.Card c) {
        LinearLayout card = ui.card();
        if (!c.title.isEmpty()) {
            TextView title = ui.heading(Fmt.safe(c.title), Ui.LABEL);
            title.setTextColor(ui.color(c.upstream
                ? R.color.arca_primary : R.color.arca_on_surface_variant));
            card.addView(title, ui.fillWidth());
        }
        if (!c.project.isEmpty()) {
            card.addView(ui.space(2));
            card.addView(ui.heading(Fmt.safe(c.project), Ui.TITLE), ui.fillWidth());
        }
        if (!c.people.isEmpty()) {
            for (Model.Person p : c.people) {
                if (p.name.isEmpty() && p.url.isEmpty()) {
                    continue;
                }
                card.addView(ui.space(8));
                if (!p.name.isEmpty()) {
                    card.addView(ui.text(Fmt.safe(p.name), Ui.BODY), ui.fillWidth());
                }
                if (!p.url.isEmpty()) {
                    String safeUrl = Fmt.safe(p.url);
                    card.addView(ui.space(2));
                    card.addView(selectableUrl(safeUrl), ui.fillWidth());
                    card.addView(ui.space(8));
                    String dialogTitle = p.name.isEmpty() ? safeUrl : Fmt.safe(p.name);
                    card.addView(linkActions(dialogTitle, safeUrl, Ui.OUTLINE), ui.fillWidth());
                }
            }
        }
        if (!c.modifications.isEmpty()) {
            card.addView(ui.space(8));
            TextView mods = ui.text(Fmt.safe(c.modifications), Ui.SMALL);
            mods.setTextIsSelectable(true);
            card.addView(mods, ui.fillWidth());
        }

        if (hasSupportUrl(c.support)) {
            card.addView(ui.space(14));
            card.addView(ui.divider());
            card.addView(ui.space(14));
            if (!c.supportLabel.isEmpty()) {
                TextView supTitle = ui.heading(Fmt.safe(c.supportLabel), Ui.LABEL);
                supTitle.setTextColor(ui.color(c.upstream
                    ? R.color.arca_primary : R.color.arca_on_surface));
                card.addView(supTitle, ui.fillWidth());
                card.addView(ui.space(8));
            }
            int openKind = c.upstream ? Ui.TONAL : Ui.OUTLINE;
            boolean addedSupport = false;
            for (Model.Link l : c.support) {
                if (l.url.isEmpty()) {
                    continue;
                }
                if (addedSupport) {
                    card.addView(ui.space(12));
                }
                addedSupport = true;
                String safeUrl = Fmt.safe(l.url);
                String label = l.label.isEmpty() ? safeUrl : Fmt.safe(l.label);
                if (!l.label.isEmpty()) {
                    card.addView(ui.text(label, Ui.LABEL), ui.fillWidth());
                    card.addView(ui.space(2));
                }
                card.addView(selectableUrl(safeUrl), ui.fillWidth());
                card.addView(ui.space(8));
                card.addView(linkActions(label, safeUrl, openKind), ui.fillWidth());
            }
        }

        boolean hasHome = !c.homepage.isEmpty();
        boolean hasSource = !c.source.isEmpty();
        boolean sameRepo = hasHome && hasSource && c.homepage.equals(c.source);
        if (hasHome || hasSource) {
            card.addView(ui.space(14));
            card.addView(ui.divider());
            card.addView(ui.space(14));
            if (sameRepo) {
                addLabeledLink(card, ui.str(R.string.about_source), c.source);
            } else {
                if (hasHome) {
                    addLabeledLink(card, ui.str(R.string.about_homepage), c.homepage);
                }
                if (hasHome && hasSource) {
                    card.addView(ui.space(12));
                }
                if (hasSource) {
                    addLabeledLink(card, ui.str(R.string.about_source), c.source);
                }
            }
        }
        return card;
    }

    private void addLabeledLink(LinearLayout parent, String label, String url) {
        String safeUrl = Fmt.safe(url);
        parent.addView(ui.text(label, Ui.CAPTION), ui.fillWidth());
        parent.addView(ui.space(2));
        parent.addView(selectableUrl(safeUrl), ui.fillWidth());
        parent.addView(ui.space(8));
        parent.addView(linkActions(label, safeUrl, Ui.OUTLINE), ui.fillWidth());
    }

    /**
     * Extra support entries (wallets, Boosty) from the attribution crate. Ships empty and draws
     * nothing until configured. Every address or URL is displayed in full before any copy or open.
     */
    private void addExtraSupport(LinearLayout col) {
        List<ExtraSupport.Entry> items;
        try {
            items = ExtraSupport.parse(Native.extraSupport());
        } catch (RuntimeException | LinkageError e) {
            return;
        }
        if (items.isEmpty()) {
            return;
        }
        col.addView(ui.space(16));
        LinearLayout card = ui.card();
        TextView title = ui.heading(ui.str(R.string.about_extra_title), Ui.LABEL);
        title.setTextColor(ui.color(R.color.arca_primary));
        card.addView(title, ui.fillWidth());
        card.addView(ui.space(6));
        card.addView(ui.text(R.string.about_extra_hint, Ui.SMALL), ui.fillWidth());

        for (int i = 0; i < items.size(); i++) {
            final ExtraSupport.Entry e = items.get(i);
            card.addView(ui.space(12));
            card.addView(ui.divider());
            card.addView(ui.space(12));
            String safeLabel = Fmt.safe(e.label);
            card.addView(ui.text(safeLabel, Ui.LABEL), ui.fillWidth());
            if (e.isWallet()) {
                card.addView(ui.space(2));
                card.addView(ui.text(ui.str(R.string.about_extra_network,
                    Fmt.safe(e.network)), Ui.CAPTION), ui.fillWidth());
                if (!e.memo.isEmpty()) {
                    TextView memo = ui.text(ui.str(R.string.about_extra_memo,
                        Fmt.safe(e.memo)), Ui.CAPTION);
                    memo.setTextIsSelectable(true);
                    card.addView(memo, ui.fillWidth());
                }
                final String safeAddr = Fmt.safe(e.value);
                card.addView(ui.space(4));
                card.addView(selectableUrl(safeAddr), ui.fillWidth());
                card.addView(ui.space(8));
                View copyAddr = ui.button(R.string.copy, Ui.TONAL, R.drawable.ic_copy,
                    new View.OnClickListener() {
                        @Override
                        public void onClick(View v) {
                            ui.copy("address", safeAddr);
                        }
                    });
                copyAddr.setContentDescription(ui.str(R.string.copy) + ": " + safeLabel);
                card.addView(copyAddr, ui.fillWidth());
            } else {
                String safeUrl = Fmt.safe(e.value);
                card.addView(ui.space(4));
                card.addView(selectableUrl(safeUrl), ui.fillWidth());
                card.addView(ui.space(8));
                card.addView(linkActions(safeLabel, safeUrl, Ui.TONAL), ui.fillWidth());
            }
        }
        card.addView(ui.space(12));
        card.addView(ui.text(R.string.about_extra_cleared, Ui.CAPTION), ui.fillWidth());
        col.addView(card, ui.fillWidth());
    }

    private TextView selectableUrl(String safeUrl) {
        TextView tv = ui.text(safeUrl, Ui.MONO);
        tv.setTextColor(ui.color(R.color.arca_on_surface_variant));
        tv.setTextIsSelectable(true);
        return tv;
    }

    private View linkActions(final String label, final String safeUrl, int openKind) {
        if (!isHttpUrl(safeUrl)) {
            View copyOnly = ui.button(R.string.copy, Ui.OUTLINE, R.drawable.ic_copy,
                new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        ui.copy("link", safeUrl);
                    }
                });
            copyOnly.setContentDescription(ui.str(R.string.copy) + ": " + label);
            return copyOnly;
        }
        LinearLayout row = ui.hbox();
        row.addView(ui.button(R.string.open_in_browser, openKind, R.drawable.ic_link,
            new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    ui.showLink(act, label, safeUrl);
                }
            }), ui.weight(1f));
        row.addView(ui.hspace(8));
        ImageButton copyBtn = ui.iconButton(R.drawable.ic_copy, R.string.copy,
            new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    ui.copy("link", safeUrl);
                }
            });
        copyBtn.setContentDescription(ui.str(R.string.copy) + ": " + label);
        copyBtn.setBackground(ui.ripple(ui.rounded(ui.color(R.color.arca_surface),
            ui.color(R.color.arca_outline), 24)));
        row.addView(copyBtn);
        return row;
    }

    private View navLinksCard() {
        LinearLayout card = ui.card();
        card.setPadding(0, 0, 0, 0);
        card.setClipToOutline(true);
        card.addView(navRow(R.string.licenses_title, MainActivity.Route.LICENSES), ui.fillWidth());
        View sep = ui.divider();
        LinearLayout.LayoutParams sepLp = ui.fillWidth();
        sepLp.height = Math.max(1, ui.dp(1));
        sepLp.setMargins(ui.dp(CARD_PAD_DP), 0, ui.dp(CARD_PAD_DP), 0);
        card.addView(sep, sepLp);
        card.addView(navRow(R.string.diagnostics_title, MainActivity.Route.DIAGNOSTICS), ui.fillWidth());
        return card;
    }

    private View navRow(int labelRes, final MainActivity.Route route) {
        LinearLayout row = ui.hbox();
        row.setMinimumHeight(ui.dp(NAV_ROW_MIN_HEIGHT_DP));
        row.setPadding(ui.dp(CARD_PAD_DP), ui.dp(14), ui.dp(14), ui.dp(14));
        row.setBackground(ui.ripple(ui.rounded(ui.color(R.color.arca_surface), 0, 0)));
        row.setClickable(true);
        row.setFocusable(true);
        row.setPointerIcon(PointerIcon.getSystemIcon(act, PointerIcon.TYPE_HAND));
        row.addView(ui.text(labelRes, Ui.BODY), ui.weight(1f));
        row.addView(ui.hspace(12));
        row.addView(ui.icon(R.drawable.ic_chevron_right, R.color.arca_on_surface_variant, 20));
        row.setOnClickListener(Ui.debounced(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                act.push(route);
            }
        }));
        return row;
    }

    private static boolean hasSupportUrl(List<Model.Link> support) {
        for (Model.Link l : support) {
            if (!l.url.isEmpty()) {
                return true;
            }
        }
        return false;
    }

    private static boolean isHttpUrl(String safeUrl) {
        return safeUrl.startsWith("https://") || safeUrl.startsWith("http://");
    }

    /**
     * SHA-256 of the certificate this installed copy is signed with (lower-case hex), or "" when
     * the system does not say. Comparing it with the value published in the README tells an
     * official build from a repackaged one.
     */
    private String signingCertificate() {
        android.content.pm.Signature cert = Compat.signingCertificate(act);
        if (cert == null) {
            return "";
        }
        try {
            byte[] digest = MessageDigest.getInstance("SHA-256").digest(cert.toByteArray());
            StringBuilder sb = new StringBuilder(digest.length * 2);
            for (byte b : digest) {
                sb.append(Character.forDigit((b >> 4) & 0xF, 16))
                    .append(Character.forDigit(b & 0xF, 16));
            }
            return sb.toString();
        } catch (NoSuchAlgorithmException | RuntimeException e) {
            return "";
        }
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

    @Override
    public void onSessionChanged() {
        act.refresh();
    }
}
