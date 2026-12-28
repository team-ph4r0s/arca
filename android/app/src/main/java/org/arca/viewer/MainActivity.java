// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer;

import android.app.Activity;
import android.content.ClipData;
import android.content.Context;
import android.content.Intent;
import android.content.res.Configuration;
import android.net.Uri;
import android.os.Bundle;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.widget.FrameLayout;
import android.widget.Toast;

import org.arca.viewer.core.Appearance;
import org.arca.viewer.core.FoldLayout;
import org.arca.viewer.ui.AboutScreen;
import org.arca.viewer.ui.Compat;
import org.arca.viewer.ui.DiagnosticsScreen;
import org.arca.viewer.ui.Hinge;
import org.arca.viewer.ui.HomeScreen;
import org.arca.viewer.ui.LicensesScreen;
import org.arca.viewer.ui.PagesScreen;
import org.arca.viewer.ui.PreviewScreen;
import org.arca.viewer.ui.ResultScreen;
import org.arca.viewer.ui.SanitizeScreen;
import org.arca.viewer.ui.ScanScreen;
import org.arca.viewer.ui.Screen;
import org.arca.viewer.ui.SettingsScreen;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/**
 * The only activity. It shows one {@link Screen} at a time from a back stack of {@link Route}s,
 * rebuilds the visible screen when the window changes shape (it handles rotation, folding and
 * resizing itself, so a scan is never interrupted by them), and receives files from other apps
 * ({@code VIEW}/{@code SEND}) and from the system file picker.
 */
public final class MainActivity extends Activity implements Session.Listener, Engine.Listener {
    /** The screens of the app. */
    public enum Route { HOME, SCAN, RESULT, PREVIEW, PAGES, SANITIZE, ABOUT, LICENSES, SETTINGS, DIAGNOSTICS }

    public static final String ACTION_SHOW_ABOUT = "org.arca.viewer.action.ABOUT";
    private static final int REQ_OPEN = 1;
    private static final int REQ_SAVE = 2;
    private static final String STATE_ROUTES = "routes";
    /** Predictable root container id outside framework (0x01xxxxxx) and aapt2 (0x7fxxxxxx) ranges. */
    private static final int ROOT_VIEW_ID = 0x00A8CA01;
    private static final String ROOT_TAG = "arca_root";
    /** Supported document types for {@code ACTION_OPEN_DOCUMENT} (base type stays {@code * / *}). Both camelCase and lowercase {@code macroenabled.12} are listed because DocumentsUI matches {@code EXTRA_MIME_TYPES} case-sensitively and Android 15 MediaStore emits lowercase. */
    private static final String[] SUPPORTED_MIME_TYPES = {
        "application/msword",
        "application/vnd.ms-word",
        "application/vnd.ms-word.document.macroEnabled.12",
        "application/vnd.ms-word.document.macroenabled.12",
        "application/vnd.ms-word.template.macroEnabled.12",
        "application/vnd.ms-word.template.macroenabled.12",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
        "application/vnd.ms-excel",
        "application/vnd.ms-excel.sheet.macroEnabled.12",
        "application/vnd.ms-excel.sheet.macroenabled.12",
        "application/vnd.ms-excel.template.macroEnabled.12",
        "application/vnd.ms-excel.template.macroenabled.12",
        "application/vnd.ms-excel.sheet.binary.macroEnabled.12",
        "application/vnd.ms-excel.sheet.binary.macroenabled.12",
        "application/vnd.ms-excel.addin.macroEnabled.12",
        "application/vnd.ms-excel.addin.macroenabled.12",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
        "application/vnd.ms-powerpoint",
        "application/vnd.ms-powerpoint.presentation.macroEnabled.12",
        "application/vnd.ms-powerpoint.presentation.macroenabled.12",
        "application/vnd.ms-powerpoint.slideshow.macroEnabled.12",
        "application/vnd.ms-powerpoint.slideshow.macroenabled.12",
        "application/vnd.ms-powerpoint.template.macroEnabled.12",
        "application/vnd.ms-powerpoint.template.macroenabled.12",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "application/vnd.openxmlformats-officedocument.presentationml.slideshow",
        "application/vnd.openxmlformats-officedocument.presentationml.template",
        "application/vnd.oasis.opendocument.text",
        "application/vnd.oasis.opendocument.spreadsheet",
        "application/vnd.oasis.opendocument.presentation",
        "application/vnd.ms-outlook",
        "application/vnd.visio",
        "application/vnd.ms-visio.drawing",
        "application/vnd.ms-visio.drawing.macroEnabled.12",
        "application/vnd.ms-visio.drawing.macroenabled.12",
        "application/vnd.ms-access",
        "application/x-msaccess",
        "application/rtf",
        "text/rtf",
        "application/pdf",
        "text/plain",
        "text/csv",
        "text/tab-separated-values",
        "text/markdown",
        "image/svg+xml",
        "image/webp",
        "image/tiff",
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/bmp",
        "image/heic",
        "image/heif",
        "image/avif",
        "audio/amr",
        "audio/mpeg",
        "audio/mp4",
        "audio/ogg",
        "audio/wav",
        "video/mp4",
        "video/3gpp",
        "video/webm",
        "text/vcard",
        "text/x-vcard",
        "text/calendar",
        "application/smil",
        "application/smil+xml",
        "application/vnd.wap.mms-message",
        "message/rfc822",
        "application/zip",
        "application/octet-stream",
    };

    /** Survives re-creation of the activity (theme or language change, system dark mode). */
    private static final List<Route> ROUTES = new ArrayList<>();

    private FrameLayout root;
    private Screen top;
    private Runnable pendingShow;
    private boolean building;
    private boolean rebuildRequested;
    private final Compat.Back back = new Compat.Back(this);
    private boolean started;
    /** The system asked for memory while the screen was out of sight: rebuild when it returns. */
    private boolean trimmed;
    /** The night-mode bits of the configuration last seen (a change recreates the activity). */
    private int lastNight;
    private long lastWheelZoom;

    @Override
    protected void attachBaseContext(Context base) {
        super.attachBaseContext(Prefs.wrap(base));
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        lastNight = getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        Compat.edgeToEdge(this, org.arca.viewer.ui.Theme.dark(this));
        Compat.setSecure(this, Prefs.secureScreen(this));
        Compat.noAutofill(this);

        root = new FrameLayout(this);
        root.setId(ROOT_VIEW_ID);
        root.setTag(ROOT_TAG);
        root.setContentDescription(getString(R.string.app_name));
        root.setBackgroundColor(org.arca.viewer.ui.Theme.color(this, R.color.arca_bg));
        pendingShow = new Runnable() {
            @Override
            public void run() {
                if (root != null && !isDestroyed()) {
                    show();
                }
            }
        };
        root.setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
            @Override
            public WindowInsets onApplyWindowInsets(View v, WindowInsets insets) {
                int[] i = Compat.insets(insets);
                boolean padded = v.getPaddingLeft() != i[0] || v.getPaddingTop() != i[1]
                    || v.getPaddingRight() != i[2] || v.getPaddingBottom() != i[3];
                v.setPadding(i[0], i[1], i[2], i[3]);
                // A hinge reported as a display cutout, or bars that moved the area around a fold:
                // lay the screen out again (once the insets pass is over).
                boolean hinge = Hinge.onInsets(insets);
                FoldLayout fold = Hinge.current();
                if ((hinge || (padded && fold != null && fold.split())) && pendingShow != null) {
                    v.removeCallbacks(pendingShow);
                    v.post(pendingShow);
                }
                return insets;
            }
        });
        setContentView(root);

        restoreRoutes(savedInstanceState);
        if (ROUTES.isEmpty()) {
            ROUTES.add(Route.HOME);
        }
        sanitizeRoutes();
        if (savedInstanceState == null) {
            handleIntent(getIntent());
        }
        show();
    }

    /** Restores a validated, deduplicated route stack after process recreation. */
    private void restoreRoutes(Bundle savedInstanceState) {
        if (savedInstanceState == null || !ROUTES.isEmpty()) {
            return;
        }
        int[] ids;
        try {
            ids = savedInstanceState.getIntArray(STATE_ROUTES);
        } catch (RuntimeException e) {
            ids = null;
        }
        if (ids == null || ids.length == 0) {
            ROUTES.add(Route.HOME);
            return;
        }
        Route[] values = Route.values();
        for (int id : ids) {
            if (id < 0 || id >= values.length) {
                continue;
            }
            Route route = values[id];
            if (!ROUTES.contains(route)) {
                ROUTES.add(route);
            }
        }
        if (ROUTES.isEmpty()) {
            ROUTES.add(Route.HOME);
        }
    }

    /** Drops invalid/duplicate routes and those that make no sense without their document. */
    private void sanitizeRoutes() {
        Session s = Session.get();
        boolean hasDoc = s.phase() != Session.Phase.IDLE;
        List<Route> keep = new ArrayList<>();
        keep.add(Route.HOME);
        for (Route r : ROUTES) {
            if (r == null || r == Route.HOME) {
                continue;
            }
            boolean needsDoc = r == Route.SCAN || r == Route.RESULT || r == Route.PREVIEW || r == Route.PAGES || r == Route.SANITIZE;
            if ((!needsDoc || hasDoc) && !keep.contains(r)) {
                keep.add(r);
            }
        }
        ROUTES.clear();
        ROUTES.addAll(keep);
        // A finished scan belongs on the result screen, not the progress screen.
        if (s.phase() == Session.Phase.READY && ROUTES.get(ROUTES.size() - 1) == Route.SCAN) {
            ROUTES.set(ROUTES.size() - 1, Route.RESULT);
        }
    }

    @Override
    protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        int[] ids = new int[ROUTES.size()];
        for (int i = 0; i < ids.length; i++) {
            Route r = ROUTES.get(i);
            ids[i] = r == null ? Route.HOME.ordinal() : r.ordinal();
        }
        out.putIntArray(STATE_ROUTES, ids);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handleIntent(intent);
        show();
    }

    @Override
    protected void onStart() {
        super.onStart();
        started = true;
        if (trimmed) {
            trimmed = false;
            show();
        }
        Hinge.start(this, new Runnable() {
            @Override
            public void run() {
                show();
            }
        });
        Session.get().addListener(this);
        Engine.addListener(this);
        // Anything that happened while stopped (a scan finishing in the background).
        onSessionChanged();
    }

    @Override
    protected void onStop() {
        started = false;
        Hinge.stop();
        Session.get().removeListener(this);
        Engine.removeListener(this);
        super.onStop();
    }

    @Override
    protected void onDestroy() {
        started = false;
        back.unregister();
        Hinge.stop();
        Session.get().removeListener(this);
        Engine.removeListener(this);
        org.arca.viewer.ui.ImageViewer.dismiss();
        if (isFinishing()) {
            leaveTop();
        } else {
            top = null;
        }
        if (root != null) {
            if (pendingShow != null) {
                root.removeCallbacks(pendingShow);
            }
            root.setOnApplyWindowInsetsListener(null);
            root.removeAllViews();
            root = null;
        }
        pendingShow = null;
        super.onDestroy();
    }

    @Override
    public void onConfigurationChanged(Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        // Rotation, folding, resizing, a cable to a monitor (Samsung DeX, desktop mode: density,
        // window size and the UI mode change at once): the window changed shape, the document did not.
        int night = newConfig.uiMode & Configuration.UI_MODE_NIGHT_MASK;
        int mode = Prefs.theme(this);
        boolean prevDark = Appearance.dark(mode, lastNight == Configuration.UI_MODE_NIGHT_YES);
        boolean nextDark = Appearance.dark(mode, night == Configuration.UI_MODE_NIGHT_YES);
        lastNight = night;
        if (nextDark != prevDark || (mode == Appearance.MODE_SYSTEM && nextDark != org.arca.viewer.ui.Theme.dark(this))) {
            // Light and dark need the other resources; recreate only when the resolved mode changes.
            recreate();
            return;
        }
        show();
    }

    // ---- memory -----------------------------------------------------------------------------

    @Override
    public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (level >= TRIM_MEMORY_UI_HIDDEN) {
            trim(false);
        }
    }

    @Override
    public void onLowMemory() {
        super.onLowMemory();
        trim(true);
    }

    /**
     * Drops what holds the content of the document in memory: the pages of the reading view, the
     * decoded pictures (their pixels are overwritten) and the picture viewer. The document itself
     * stays in the sandbox; the screen is built again when the person comes back.
     */
    private void trim(boolean visible) {
        org.arca.viewer.ui.ImageViewer.dismiss();
        if (top != null) {
            top.onTrim();
        }
        Session.get().trimMemory();
        if (visible && started) {
            show();
        } else {
            trimmed = true;
        }
    }

    // ---- hardware keyboard and mouse (Samsung DeX, Chromebooks, tablets) ---------------------

    @Override
    public boolean dispatchKeyEvent(KeyEvent e) {
        if (e.getKeyCode() == KeyEvent.KEYCODE_ESCAPE
                && !e.isCtrlPressed() && !e.isAltPressed() && !e.isMetaPressed()) {
            if (e.getAction() == KeyEvent.ACTION_UP && !e.isCanceled()) {
                if (super.dispatchKeyEvent(e)) {
                    return true;
                }
                if (getCurrentFocus() instanceof android.widget.EditText) {
                    return false;
                }
                return escape();
            }
            return super.dispatchKeyEvent(e);
        }
        if (e.getAction() == KeyEvent.ACTION_DOWN && shortcut(e)) {
            return true;
        }
        return super.dispatchKeyEvent(e);
    }

    private boolean shortcut(KeyEvent e) {
        int code = e.getKeyCode();
        boolean typing = getCurrentFocus() instanceof android.widget.EditText;
        if (e.isCtrlPressed()) {
            switch (code) {
                case KeyEvent.KEYCODE_F:
                    return e.getRepeatCount() == 0 && top != null && top.onFind();
                case KeyEvent.KEYCODE_O:
                    if (e.getRepeatCount() == 0) {
                        pickFile();
                    }
                    return true;
                case KeyEvent.KEYCODE_PLUS:
                case KeyEvent.KEYCODE_EQUALS:
                case KeyEvent.KEYCODE_NUMPAD_ADD:
                    return top != null && top.onZoom(1);
                case KeyEvent.KEYCODE_MINUS:
                case KeyEvent.KEYCODE_NUMPAD_SUBTRACT:
                    return top != null && top.onZoom(-1);
                default:
                    return false;
            }
        }
        if (e.isAltPressed() || e.isMetaPressed()) {
            return false;
        }
        switch (code) {
            case KeyEvent.KEYCODE_PAGE_UP:
                return !typing && top != null && top.onPage(-1);
            case KeyEvent.KEYCODE_PAGE_DOWN:
                return !typing && top != null && top.onPage(1);
            default:
                return false;
        }
    }

    /** Esc closes the picture, the search or the row card, else goes back one screen (never leaves from Home). */
    private boolean escape() {
        if (org.arca.viewer.ui.ImageViewer.dismiss()) {
            return true;
        }
        if (top != null && top.onBack()) {
            return true;
        }
        if (ROUTES.size() > 1) {
            back();
            return true;
        }
        return false;
    }

    @Override
    public boolean dispatchGenericMotionEvent(MotionEvent e) {
        // Ctrl + wheel zooms; the plain wheel (vertical and horizontal) is scrolled by the views.
        if (e.getActionMasked() == MotionEvent.ACTION_SCROLL && (e.getMetaState() & KeyEvent.META_CTRL_ON) != 0) {
            float v = e.getAxisValue(MotionEvent.AXIS_VSCROLL);
            if (v != 0f && top != null) {
                long now = android.os.SystemClock.uptimeMillis();
                if (now - lastWheelZoom < 80) {
                    return true; // a smooth wheel sends many small ticks
                }
                if (top.onZoom(v > 0f ? 1 : -1)) {
                    lastWheelZoom = now;
                    return true;
                }
            }
        }
        return super.dispatchGenericMotionEvent(e);
    }

    @Override
    public void onSessionChanged() {
        if (top != null && started) {
            top.onSessionChanged();
        }
    }

    @Override
    public void onEngineChanged() {
        onSessionChanged();
    }

    // ---- navigation -------------------------------------------------------------------------

    private Screen create(Route r) {
        switch (r) {
            case SCAN: return new ScanScreen(this);
            case RESULT: return new ResultScreen(this);
            case PREVIEW: return new PreviewScreen(this);
            case PAGES: return new PagesScreen(this);
            case SANITIZE: return new SanitizeScreen(this);
            case ABOUT: return new AboutScreen(this);
            case LICENSES: return new LicensesScreen(this);
            case SETTINGS: return new SettingsScreen(this);
            case DIAGNOSTICS: return new DiagnosticsScreen(this);
            default: return new HomeScreen(this);
        }
    }

    /** Stable, PII-free tag for the active route container (no filenames or document text). */
    private static String routeTag(Route r) {
        return "arca_route_" + r.name().toLowerCase(Locale.ROOT);
    }

    /** Shows the route on top of the stack, building a fresh screen for it. */
    public void show() {
        if (root == null) {
            return;
        }
        if (building) {
            // A screen changed state while building (it should not): redo once it returns.
            rebuildRequested = true;
            return;
        }
        building = true;
        try {
            do {
                rebuildRequested = false;
                if (ROUTES.isEmpty()) {
                    ROUTES.add(Route.HOME);
                }
                // Where the fold is, before any screen asks Adaptive how big the window is.
                Hinge.update(this);
                Route r = ROUTES.get(ROUTES.size() - 1);
                top = create(r);
                View view = top.build();
                view.setTag(routeTag(r));
                View dock = Hinge.hasDock() ? top.dock() : null;
                root.removeAllViews();
                // Across a fold the screen takes the document's part of the window, and the
                // controls it moved out (if any) the other part: book (left/right) or tabletop (upper/lower).
                root.addView(view, Hinge.layout(root));
                if (dock != null) {
                    root.addView(dock, Hinge.dockLayout(root));
                }
            } while (rebuildRequested);
        } finally {
            building = false;
        }
        updateBack();
    }

    /** Re-renders the visible screen (its state changed). */
    public void refresh() {
        show();
    }

    public void push(Route r) {
        leaveTop();
        ROUTES.add(r);
        show();
    }

    /** Replaces the top screen with {@code r}. */
    public void replace(Route r) {
        leaveTop();
        if (ROUTES.isEmpty()) {
            ROUTES.add(Route.HOME);
            if (r != Route.HOME) {
                ROUTES.add(r);
            }
        } else {
            ROUTES.set(ROUTES.size() - 1, r);
        }
        show();
    }

    /** Goes back to the home screen, closing the document (and everything derived from it). */
    public void home() {
        leaveTop();
        Session.get().close();
        ROUTES.clear();
        ROUTES.add(Route.HOME);
        show();
    }

    private void leaveTop() {
        if (top != null) {
            Screen leaving = top;
            top = null; // notifications during the transition are ignored
            leaving.onLeave();
        }
    }

    /** One step back; at the root the activity finishes. */
    public void back() {
        if (org.arca.viewer.ui.ImageViewer.dismiss()) {
            return;
        }
        if (top != null && top.onBack()) {
            return;
        }
        if (ROUTES.size() <= 1) {
            finish();
            return;
        }
        Route leaving = ROUTES.get(ROUTES.size() - 1);
        // Leaving the result screen (or the scan) means closing the document.
        if (leaving == Route.RESULT || leaving == Route.SCAN) {
            home();
            return;
        }
        leaveTop();
        ROUTES.remove(ROUTES.size() - 1);
        show();
    }

    @Override
    public void onBackPressed() {
        // Android 12 and older, and 13+ when no predictive-back callback is registered.
        if (ROUTES.size() <= 1 && !org.arca.viewer.ui.ImageViewer.dismiss() && !(top != null && top.onBack())) {
            super.onBackPressed();
            return;
        }
        back();
    }

    private void updateBack() {
        if (ROUTES.size() > 1) {
            back.register(new Runnable() {
                @Override
                public void run() {
                    back();
                }
            });
        } else {
            back.unregister();
        }
    }

    // ---- files ------------------------------------------------------------------------------

    /** Asks the system file picker for a document. */
    public void pickFile() {
        Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        i.addCategory(Intent.CATEGORY_OPENABLE);
        i.setType("*/*");
        i.putExtra(Intent.EXTRA_MIME_TYPES, SUPPORTED_MIME_TYPES);
        try {
            startActivityForResult(i, REQ_OPEN);
        } catch (RuntimeException e) {
            Toast.makeText(this, R.string.no_file_picker, Toast.LENGTH_LONG).show();
        }
    }

    /** Asks the system file picker where to save the sterile copy. */
    public void pickSaveLocation(String suggestedName, String mime) {
        Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        i.addCategory(Intent.CATEGORY_OPENABLE);
        i.setType(mime == null || mime.isEmpty() ? "application/octet-stream" : mime);
        i.putExtra(Intent.EXTRA_TITLE, suggestedName);
        try {
            startActivityForResult(i, REQ_SAVE);
        } catch (RuntimeException e) {
            Toast.makeText(this, R.string.no_file_picker, Toast.LENGTH_LONG).show();
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (resultCode != RESULT_OK || data == null || data.getData() == null) {
            return;
        }
        if (requestCode == REQ_OPEN) {
            openDocument(data.getData(), data.getType());
        } else if (requestCode == REQ_SAVE) {
            Session.get().saveSanitized(this, data.getData());
        }
    }

    /** Starts scanning {@code uri}: the stack becomes Home, Scan. */
    public void openDocument(Uri uri, String mime) {
        leaveTop();
        Session.get().open(this, uri, mime);
        ROUTES.clear();
        ROUTES.add(Route.HOME);
        ROUTES.add(Route.SCAN);
        show();
    }

    private void handleIntent(Intent intent) {
        if (intent == null) {
            return;
        }
        String action = intent.getAction();
        if (ACTION_SHOW_ABOUT.equals(action)) {
            setIntent(new Intent());
            if (ROUTES.isEmpty()) {
                ROUTES.add(Route.HOME);
            }
            if (ROUTES.get(ROUTES.size() - 1) != Route.ABOUT) {
                push(Route.ABOUT);
            }
            return;
        }
        Uri uri = null;
        try {
            if (Intent.ACTION_VIEW.equals(action)) {
                uri = intent.getData();
            } else if (Intent.ACTION_SEND.equals(action)) {
                // Any app can send this activity an intent: a hostile extra must not crash it. The
                // Class-typed overload (API 33+) refuses to unparcel anything but a Uri.
                uri = Compat.parcelableExtra(intent, Intent.EXTRA_STREAM, Uri.class);
                if (uri == null) {
                    ClipData clip = intent.getClipData();
                    if (clip != null && clip.getItemCount() > 0) {
                        ClipData.Item item = clip.getItemAt(0);
                        if (item != null) {
                            uri = item.getUri();
                        }
                    }
                }
                if (uri == null) {
                    Toast.makeText(this, R.string.share_without_file, Toast.LENGTH_LONG).show();
                }
            }
        } catch (RuntimeException e) {
            // BadParcelableException, ClassCastException, ...: treated as "nothing usable was sent".
            uri = null;
            Toast.makeText(this, R.string.unsupported_source, Toast.LENGTH_LONG).show();
        }
        if (uri == null) {
            return;
        }
        // Only content: addresses. The activity is exported, so any app can send it any address;
        // a file: path would be checked here and opened later (a window for swapping the file
        // behind it), and could point into Arca's own storage. A document from storage arrives
        // through the system picker or a document provider as content: anyway.
        if (!"content".equals(uri.getScheme())) {
            Toast.makeText(this, R.string.unsupported_source, Toast.LENGTH_LONG).show();
            return;
        }
        // The intent must not start the same scan again after a configuration-driven re-creation.
        setIntent(new Intent());
        openDocument(uri, intent.getType());
    }
}
