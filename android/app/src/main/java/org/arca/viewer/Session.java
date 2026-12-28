// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer;

import android.content.ContentResolver;
import android.content.Context;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.os.SystemClock;
import android.provider.OpenableColumns;

import org.arca.viewer.core.Fmt;
import org.arca.viewer.core.ImageFacts;
import org.arca.viewer.core.Model;
import org.arca.viewer.core.PageDrawing;

import java.io.FileNotFoundException;
import java.io.IOException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.ThreadFactory;

/**
 * The document the user is looking at, and everything done with it.
 *
 * <p>Outlives the activity, owns every native handle, and is the only place that calls the
 * long-running natives. All public methods and listener callbacks run on the main thread; blocking
 * natives run on a single worker thread, while preview item pagination runs on a second thread.
 * Preview/page drawing, image decoding, and sanitization live in {@link SessionPreview},
 * {@link SessionImages}, and {@link SessionSanitize}.
 */
public final class Session {
    /** What the session is doing with the document. */
    public enum Phase { IDLE, READING, SCANNING, READY, FAILED }

    // Failure codes beyond the engine's own statuses (see Native).
    public static final int F_OPEN = 100;
    public static final int F_EMPTY = 101;
    public static final int F_ENGINE = 102;
    public static final int F_PARSE = 103;

    /** Why something failed: an engine status (or an {@code F_*} code) plus technical detail. */
    public static final class Failure {
        public final int status;
        public final String technical;

        Failure(int status, String technical) {
            this.status = status;
            this.technical = technical == null ? "" : technical;
        }
    }

    /** Told on the main thread whenever anything changed. */
    public interface Listener {
        void onSessionChanged();
    }

    /** State of the preview of the current document. */
    public static final class PreviewState {
        public boolean running;
        public boolean reveal;
        public boolean cancelled;
        long outcome;
        public Model.PreviewMeta meta;
        public Failure failure;

        public boolean ready() { return meta != null && outcome > 0; }
    }

    /** State of the page being drawn (the page view of a document). */
    public static final class PageState {
        public boolean running;
        public int index;
        public PageDrawing drawing;
        public Failure failure;
        public int pages;
    }

    /** State of the sterile copy of the current document. */
    public static final class SanitizeState {
        public boolean running;
        public int flags;
        public boolean cancelled;
        long outcome;
        public Model.SanitizedInfo info;
        public Failure failure;
        public boolean saving;
        public boolean saved;
        public long savedBytes;
        public Uri savedUri;
        public Failure saveFailure;

        public boolean ready() { return info != null && outcome > 0; }
    }

    /** A picture that was loaded, or the reason it was not. */
    public static final class ImageResult {
        public final Bitmap bitmap;
        public final ImageFacts facts;
        public final Failure failure;

        ImageResult(Bitmap bitmap, ImageFacts facts, Failure failure) {
            this.bitmap = bitmap;
            this.facts = facts;
            this.failure = failure;
        }
    }

    /** Told on the main thread when a requested picture has been loaded, or has failed. */
    public interface ImageCallback {
        void onImage(int id, ImageResult result);
    }

    static final int MAX_IMAGE_PENDING = SessionImages.MAX_IMAGE_PENDING;
    private static final Session INSTANCE = new Session();

    public static Session get() { return INSTANCE; }

    private final Handler main = new Handler(Looper.getMainLooper());
    private final List<Listener> listeners = new ArrayList<>();
    final ExecutorService worker = Executors.newSingleThreadExecutor(named("arca-engine"));
    final ExecutorService pager = Executors.newSingleThreadExecutor(named("arca-pages"));

    /** Guards {@link #epoch}, {@link #doc}, {@link #job}, and image task/job state. */
    final Object lock = new Object();
    private volatile int epoch;
    private Phase phase = Phase.IDLE;
    private String name = "";
    private String mime = "";
    private long size = -1;
    private long startedAt;
    private Uri uri;
    private Failure failure;
    private Model.Report report;
    private int unlock;
    private boolean wrongPassword;
    private boolean unlocking;
    private long doc;
    private long job;

    private final SessionPreview previews = new SessionPreview(this);
    private final SessionImages images = new SessionImages(this);
    private final SessionSanitize sanitizer = new SessionSanitize(this);

    private Session() {}

    static ThreadFactory named(final String name) {
        return new ThreadFactory() {
            @Override
            public Thread newThread(Runnable r) {
                Thread t = new Thread(r, name);
                t.setDaemon(true);
                return t;
            }
        };
    }

    /** What to do when a background task dies with anything at all (OutOfMemoryError included). */
    interface Recovery {
        void recover(Throwable t);
    }

    static Runnable guarded(final Runnable body, final Recovery recovery) {
        return new Runnable() {
            @Override
            public void run() {
                try {
                    body.run();
                } catch (Throwable t) {
                    try { recovery.recover(t); } catch (Throwable ignored) { /* nothing more */ }
                }
            }
        };
    }

    // ---- observation ------------------------------------------------------------------------

    public void addListener(Listener l) { if (!listeners.contains(l)) { listeners.add(l); } }
    public void removeListener(Listener l) { listeners.remove(l); }

    void changed() {
        for (Listener l : new ArrayList<>(listeners)) { l.onSessionChanged(); }
    }

    void post(final Runnable r) { main.post(r); }

    public Phase phase() { return phase; }
    /** Display name of the document (untrusted: pass through {@link Fmt#safe}). */
    public String name() { return name; }
    public String mime() { return mime; }
    public long size() { return size; }
    public long startedAt() { return startedAt; }
    public Uri uri() { return uri; }
    public Failure failure() { return failure; }
    /** 0: not encrypted; 1: opened with the reader's password; 2: needed none. */
    public int unlock() { return unlock; }
    public boolean unlocking() { return unlocking; }
    public boolean wrongPassword() { return wrongPassword; }
    public boolean isPicture() { return report != null && Model.isPictureFormat(report.format); }
    public Model.Report report() { return report; }
    public PageState page() { return previews.page; }
    public PreviewState preview() { return previews.preview; }
    public SanitizeState sanitize() { return sanitizer.sanitize; }
    public Executor pageExecutor() { return pager; }

    public Executor mainExecutor() {
        return new Executor() {
            @Override
            public void execute(Runnable r) { main.post(r); }
        };
    }

    boolean current(int ep) { return ep == epoch; }
    int currentEpoch() { return epoch; }
    boolean isReady() { return phase == Phase.READY; }
    long docHandle() { synchronized (lock) { return doc; } }

    // ---- opening ----------------------------------------------------------------------------

    /** Starts reading and scanning {@code uri}; whatever was open before is released first. */
    public void open(Context context, final Uri source, String mimeType) {
        final Context app = context.getApplicationContext();
        close();
        final int ep;
        synchronized (lock) { ep = ++epoch; }
        phase = Phase.READING;
        startedAt = SystemClock.elapsedRealtime();
        uri = source;
        mime = mimeType == null ? "" : mimeType;
        name = "";
        size = -1;
        failure = null;
        report = null;
        unlock = 0;
        wrongPassword = false;
        unlocking = false;
        changed();
        worker.execute(new Runnable() {
            @Override
            public void run() {
                try { load(app, source, ep); } catch (Throwable t) { fail(ep, F_PARSE, t.toString()); }
            }
        });
    }

    private void fail(final int ep, final int status, final String technical) {
        post(new Runnable() {
            @Override
            public void run() {
                if (!current(ep)) { return; }
                unlocking = false;
                if (status == Native.CANCELLED) {
                    phase = Phase.IDLE;
                } else {
                    phase = Phase.FAILED;
                    failure = new Failure(status, technical);
                }
                changed();
            }
        });
    }

    private void load(Context app, Uri source, final int ep) {
        ContentResolver cr = app.getContentResolver();
        final String[] meta = queryMeta(cr, source);
        final long declared = parseLong(meta[1]);
        post(new Runnable() {
            @Override
            public void run() {
                if (current(ep)) { name = meta[0]; size = declared; changed(); }
            }
        });
        if (Engine.await(20_000) != Engine.State.READY) {
            fail(ep, F_ENGINE, Engine.failure());
            return;
        }
        long limit = Engine.info().maxInputBytes > 0 ? Engine.info().maxInputBytes : 256L << 20;
        if (declared > limit) {
            fail(ep, Native.TOO_LARGE, "declared size " + declared + " exceeds " + limit);
            return;
        }
        long handle = readRegularDoc(cr, source, limit, ep);
        if (handle <= 0) { return; }
        final long length = lastReadLength;
        final long jobHandle = Core.jobNew();
        boolean stale;
        synchronized (lock) {
            stale = !current(ep);
            if (!stale) { doc = handle; job = jobHandle; }
        }
        if (stale) { Core.jobFree(jobHandle); Core.docFree(handle); return; }
        post(new Runnable() {
            @Override
            public void run() {
                if (current(ep)) { size = length; phase = Phase.SCANNING; changed(); }
            }
        });
        long outcome = Core.run(jobHandle, handle, Native.OP_SCAN, 0);
        clearJob(ep, jobHandle);
        Core.jobFree(jobHandle);
        final ScanResult result = finishScanOutcome(outcome, ep, false);
        if (result == null) { return; }
        recordStats(app, result.report);
        post(new Runnable() {
            @Override
            public void run() {
                if (!current(ep)) { return; }
                report = result.report;
                unlock = result.unlock;
                phase = Phase.READY;
                changed();
            }
        });
    }

    // Written and read solely on the single engine worker thread.
    private long lastReadLength;

    private long readRegularDoc(ContentResolver cr, Uri source, long limit, int ep) {
        ParcelFileDescriptor pfd;
        try {
            pfd = cr.openFileDescriptor(source, "r");
        } catch (FileNotFoundException | SecurityException | IllegalArgumentException e) {
            fail(ep, F_OPEN, e.toString());
            return 0;
        } catch (RuntimeException e) {
            fail(ep, F_OPEN, e.toString());
            return 0;
        }
        if (pfd == null) { fail(ep, F_OPEN, "the provider returned no descriptor"); return 0; }
        // Only regular files are read; pipes/sockets have no size and could block indefinitely.
        if (pfd.getStatSize() < 0) { closeQuietly(pfd); fail(ep, F_OPEN, "not a regular file"); return 0; }
        long handle = Core.docNew(limit);
        if (handle <= 0) { closeQuietly(pfd); fail(ep, (int) -handle, "docNew"); return 0; }
        // Native side takes ownership of the descriptor and closes it.
        long read = Core.docReadFd(handle, pfd.detachFd());
        if (read < 0) { Core.docFree(handle); fail(ep, (int) -read, "docReadFd"); return 0; }
        if (read == 0) { Core.docFree(handle); fail(ep, F_EMPTY, "empty file"); return 0; }
        lastReadLength = read;
        return handle;
    }

    private static final class ScanResult {
        final Model.Report report;
        final int unlock;
        ScanResult(Model.Report report, int unlock) { this.report = report; this.unlock = unlock; }
    }

    private ScanResult finishScanOutcome(long outcome, int ep, boolean allowWrongPassword) {
        if (outcome <= 0) { fail(ep, (int) -outcome, "run"); return null; }
        int status = Core.outcomeStatus(outcome);
        if (allowWrongPassword && status == Native.WRONG_PASSWORD) {
            Core.outcomeFree(outcome);
            return null;
        }
        if (status != Native.OK) {
            String message = describe(outcome);
            Core.outcomeFree(outcome);
            fail(ep, status, message);
            return null;
        }
        int unlockLevel = unlockOf(outcome);
        try {
            byte[] json = Core.report(outcome);
            if (json == null) { fail(ep, F_PARSE, "no report"); return null; }
            return new ScanResult(Model.parseReport(json), unlockLevel);
        } catch (RuntimeException | OutOfMemoryError e) {
            fail(ep, F_PARSE, e.toString());
            return null;
        } finally {
            Core.outcomeFree(outcome);
        }
    }

    private static void closeQuietly(ParcelFileDescriptor pfd) {
        try { pfd.close(); } catch (IOException ignored) { /* nothing to do */ }
    }

    /**
     * Opens the encrypted document with the password the reader typed (the engine decrypts it in
     * the sandbox and re-runs the X-ray). A wrong password leaves the session unchanged and sets
     * {@link #wrongPassword()}. The array is wiped.
     */
    public void unlock(final char[] password) {
        final byte[] bytes = Fmt.utf8(password);
        Arrays.fill(password, '\0');
        if (phase != Phase.READY) { Arrays.fill(bytes, (byte) 0); return; }
        final int ep = epoch;
        final long d = docHandle();
        unlocking = true;
        wrongPassword = false;
        changed();
        worker.execute(guarded(new Runnable() {
            @Override
            public void run() { runUnlock(d, bytes, ep); }
        }, new Recovery() {
            @Override
            public void recover(Throwable t) { fail(ep, F_PARSE, t.toString()); }
        }));
    }

    private void runUnlock(long d, byte[] bytes, final int ep) {
        int st;
        try { st = Core.docSetPassword(d, bytes, 0, bytes.length); } finally { Arrays.fill(bytes, (byte) 0); }
        if (st != Native.OK) { fail(ep, st, "docSetPassword"); return; }
        long j = Core.jobNew();
        setJob(ep, j);
        long outcome = Core.run(j, d, Native.OP_SCAN, 0);
        clearJob(ep, j);
        Core.jobFree(j);
        boolean wrongPw = outcome > 0 && Core.outcomeStatus(outcome) == Native.WRONG_PASSWORD;
        final ScanResult result = finishScanOutcome(outcome, ep, true);
        if (wrongPw) {
            Core.docSetPassword(d, new byte[0], 0, 0);
            post(new Runnable() {
                @Override
                public void run() {
                    if (current(ep)) { wrongPassword = true; unlocking = false; changed(); }
                }
            });
            return;
        }
        if (result == null) { return; }
        post(new Runnable() {
            @Override
            public void run() {
                if (!current(ep)) { return; }
                long po = previews.takeOutcomeAndReset();
                long so = sanitizer.takeOutcomeAndReset();
                freeOutcomesAsync(po, so);
                report = result.report;
                unlock = result.unlock;
                wrongPassword = false;
                unlocking = false;
                changed();
            }
        });
    }

    private static int unlockOf(long outcome) {
        try {
            byte[] json = Core.outcomeInfo(outcome);
            return json == null ? 0 : Model.parseRunInfo(json).unlock;
        } catch (RuntimeException | OutOfMemoryError e) { return 0; }
    }

    private void recordStats(Context app, Model.Report r) {
        try { Stats.recordScan(app, r); } catch (RuntimeException ignored) { /* courtesy */ }
    }

    static String describe(long outcome) {
        try {
            byte[] json = Core.outcomeInfo(outcome);
            return json == null ? "" : Model.parseRunInfo(json).message;
        } catch (RuntimeException | OutOfMemoryError e) { return ""; }
    }

    private static String[] queryMeta(ContentResolver cr, Uri uri) {
        String name = "";
        String size = "-1";
        Cursor c = null;
        try {
            c = cr.query(uri, new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE}, null, null, null);
            if (c != null && c.moveToFirst()) {
                int n = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                int s = c.getColumnIndex(OpenableColumns.SIZE);
                if (n >= 0 && !c.isNull(n)) { name = c.getString(n); }
                if (s >= 0 && !c.isNull(s)) { size = Long.toString(c.getLong(s)); }
            }
        } catch (RuntimeException ignored) { /* some providers refuse queries */ }
        finally { if (c != null) { c.close(); } }
        if (name == null || name.isEmpty()) {
            String last = uri.getLastPathSegment();
            name = last == null ? "" : last;
        }
        return new String[] {name, size};
    }

    private static long parseLong(String s) {
        try { return Long.parseLong(s); } catch (NumberFormatException e) { return -1; }
    }

    // ---- cancelling and closing -------------------------------------------------------------

    /** Asks the running operation to stop (the engine stops at its next check). */
    public void cancel() {
        long j;
        synchronized (lock) { j = job; }
        if (j > 0) { Core.jobCancel(j); }
    }

    /** Releases the document and every result; the session goes back to {@link Phase#IDLE}. */
    public void close() {
        cancel();
        final long d;
        final long j;
        synchronized (lock) {
            epoch++;
            d = doc;
            j = job;
            doc = 0;
            job = 0;
        }
        phase = Phase.IDLE;
        name = "";
        size = -1;
        uri = null;
        failure = null;
        report = null;
        final long po = previews.takeOutcomeAndReset();
        final long so = sanitizer.takeOutcomeAndReset();
        images.resetImages();
        if (d != 0 || j != 0 || po != 0 || so != 0) {
            worker.execute(new Runnable() {
                @Override
                public void run() {
                    if (po > 0) { Core.outcomeFree(po); }
                    if (so > 0) { Core.outcomeFree(so); }
                    if (j > 0) { Core.jobFree(j); }
                    if (d > 0) { Core.docFree(d); }
                }
            });
        }
        changed();
    }

    void freeOutcomeAsync(final long outcome) {
        if (outcome <= 0) { return; }
        worker.execute(new Runnable() {
            @Override
            public void run() { Core.outcomeFree(outcome); }
        });
    }

    private void freeOutcomesAsync(final long po, final long so) {
        if (po <= 0 && so <= 0) { return; }
        worker.execute(new Runnable() {
            @Override
            public void run() {
                if (po > 0) { Core.outcomeFree(po); }
                if (so > 0) { Core.outcomeFree(so); }
            }
        });
    }

    // ---- preview, pictures, and sanitize delegates ------------------------------------------

    public void startPreview(final boolean reveal) { previews.startPreview(reveal); }
    public void closePage() { previews.closePage(); }
    public PageDrawing cachedPage(int index) { return previews.cachedPage(index); }
    public Failure pageFailure(int index) { return previews.pageFailure(index); }
    public void retryPage(int index) { previews.retryPage(index); }
    public void renderPage(int index) { previews.renderPage(index); }
    public void requestPages(int[] order) { previews.requestPages(order); }
    public List<Model.Item> loadItems(long outcome, int section, long from, int count) {
        return previews.loadItems(outcome, section, from, count);
    }
    public long previewOutcome() { return previews.previewOutcome(); }
    public void closePreview() { previews.closePreview(); }

    public void trimMemory() { images.trimMemory(); }
    public ImageResult cachedImage(int id) { return images.cachedImage(id); }
    public boolean imageLoading(int id) { return images.imageLoading(id); }
    public void loadImage(final int id, ImageCallback callback) { images.loadImage(id, callback); }
    public boolean cancelImage(int id, ImageCallback callback) { return images.cancelImage(id, callback); }
    public void cancelImages() { images.cancelImages(); }

    public void startSanitize(final int flags) { sanitizer.startSanitize(flags); }
    public void saveSanitized(Context context, final Uri dest) { sanitizer.saveSanitized(context, dest); }
    public void closeSanitize() { sanitizer.closeSanitize(); }

    // ---- job bookkeeping --------------------------------------------------------------------

    void setJob(int ep, long j) {
        synchronized (lock) { if (ep == epoch) { job = j; } }
    }

    void clearJob(int ep, long j) {
        synchronized (lock) { if (job == j) { job = 0; } }
    }
}
