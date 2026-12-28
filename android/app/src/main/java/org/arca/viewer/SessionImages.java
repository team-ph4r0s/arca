// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer;

import android.graphics.Bitmap;

import org.arca.viewer.core.ImageFacts;

import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Sandbox picture decoding, pending-request tracking, and a 64 MiB LRU bitmap cache for
 * {@link Session}.
 *
 * <p>LRU eviction during active browsing drops cache references without calling
 * {@link Bitmap#recycle()} so a live {@code ImageView} or {@code PageView} drawing an evicted
 * bitmap cannot crash. {@link #trimMemory()} and {@link #resetImages()} overwrite mutable
 * non-recycled pixels with {@link Bitmap#eraseColor(int)} (also without synchronous recycle,
 * because {@code PagesScreen} does not detach its views on {@code onTrimMemory}).
 */
final class SessionImages {
    /** Maximum combined pixel bytes kept in the access-ordered LRU cache (64 MiB). */
    static final long MAX_IMAGE_CACHE_BYTES = 64L << 20;
    /** Largest side of a picture the app accepts from the engine. */
    private static final int MAX_IMAGE_SIDE = 4096;

    /**
     * Most pictures that may wait for the sandbox at once (the one being decoded included).
     * Requests nobody waits for any more are dropped while queued ({@link #cancelImage}).
     */
    static final int MAX_IMAGE_PENDING = 256;

    /** A request for a picture that has not finished. Flags are guarded by {@link Session#lock}. */
    private static final class ImageTask {
        final int id;
        /** The worker has begun to decode it (it can then only be stopped through its job). */
        boolean started;
        /** Dropped while it was still queued: the worker skips it. */
        boolean cancelled;

        ImageTask(int id) {
            this.id = id;
        }
    }

    private final Session session;
    private final ExecutorService imager = Executors.newSingleThreadExecutor(Session.named("arca-images"));
    private final LinkedHashMap<Integer, Session.ImageResult> images =
        new LinkedHashMap<>(16, 0.75f, true);
    private long cachedBytes;
    private final Map<Integer, List<Session.ImageCallback>> imageWaiting = new HashMap<>();
    private final Set<Long> imageJobs = new HashSet<>();
    /** Requests that have not finished, oldest first (main thread). */
    private final LinkedHashMap<Integer, ImageTask> imageTasks = new LinkedHashMap<>();

    SessionImages(Session session) {
        this.session = session;
    }

    /** Bytes of pixels held by the cached pictures (main thread). */
    long cachedBytes() {
        return cachedBytes;
    }

    /**
     * The app went out of sight or memory is short: forgets decoded pictures and overwrites their
     * mutable pixels so document imagery does not linger in memory (main thread).
     */
    void trimMemory() {
        for (Session.ImageResult r : images.values()) {
            eraseBitmap(r.bitmap);
        }
        images.clear();
        cachedBytes = 0;
    }

    /** A picture that is already loaded, or {@code null} (main thread). */
    Session.ImageResult cachedImage(int id) {
        return images.get(id);
    }

    /** Whether picture {@code id} is being loaded right now (main thread). */
    boolean imageLoading(int id) {
        return imageWaiting.containsKey(id);
    }

    /**
     * Decodes picture {@code id} of the open document in the sandbox and reports back on the main
     * thread. The app's own image decoders never see document bytes: only validated sandbox pixels
     * become a mutable {@link Bitmap}.
     */
    void loadImage(final int id, Session.ImageCallback callback) {
        Session.ImageResult have = images.get(id);
        if (have != null) {
            callback.onImage(id, have);
            return;
        }
        List<Session.ImageCallback> waiting = imageWaiting.get(id);
        if (waiting != null) {
            waiting.add(callback);
            return;
        }
        if (!session.isReady()) {
            return;
        }
        if (imageTasks.size() >= MAX_IMAGE_PENDING && !imageTasks.containsKey(id)) {
            callback.onImage(id, new Session.ImageResult(null, null, new Session.Failure(Native.CANCELLED, "queue")));
            return;
        }
        waiting = new ArrayList<>();
        waiting.add(callback);
        imageWaiting.put(id, waiting);
        if (imageTasks.containsKey(id)) {
            // Asked for again while decoding: result will be delivered to the new waiter.
            return;
        }
        final ImageTask task = new ImageTask(id);
        imageTasks.put(id, task);
        final int ep = session.currentEpoch();
        final long d = session.docHandle();
        imager.execute(Session.guarded(new Runnable() {
            @Override
            public void run() {
                decodeTask(task, id, ep, d);
            }
        }, new Session.Recovery() {
            @Override
            public void recover(Throwable t) {
                final Session.ImageResult result =
                    new Session.ImageResult(null, null, new Session.Failure(Session.F_PARSE, t.toString()));
                session.post(new Runnable() {
                    @Override
                    public void run() {
                        finishTask(task, id, ep, result, true);
                    }
                });
            }
        }));
    }

    private void decodeTask(final ImageTask task, final int id, final int ep, final long d) {
        synchronized (session.lock) {
            if (task.cancelled) {
                return;
            }
            task.started = true;
        }
        long j = Core.jobNew();
        synchronized (session.lock) {
            if (ep == session.currentEpoch()) {
                imageJobs.add(j);
            }
        }
        long outcome = Core.run(j, d, Native.OP_IMAGE, id);
        synchronized (session.lock) {
            imageJobs.remove(j);
        }
        Core.jobFree(j);
        Session.Failure f = null;
        Bitmap bitmap = null;
        ImageFacts facts = null;
        if (outcome <= 0) {
            f = new Session.Failure((int) -outcome, "run");
        } else {
            int status = Core.outcomeStatus(outcome);
            if (status != Native.OK) {
                f = new Session.Failure(status, Session.describe(outcome));
            } else {
                try {
                    byte[] info = Core.imageInfo(outcome);
                    byte[] pixels = Core.imagePixels(outcome);
                    if (info == null || pixels == null) {
                        throw new IllegalStateException("no picture");
                    }
                    facts = ImageFacts.parse(info);
                    bitmap = toBitmap(facts, pixels);
                } catch (RuntimeException | OutOfMemoryError e) {
                    f = new Session.Failure(Session.F_PARSE, e.toString());
                }
            }
            Core.outcomeFree(outcome);
        }
        final Session.ImageResult result = new Session.ImageResult(bitmap, facts, f);
        session.post(new Runnable() {
            @Override
            public void run() {
                finishTask(task, id, ep, result, false);
            }
        });
    }

    private void finishTask(ImageTask task, int id, int ep, Session.ImageResult result, boolean fromRecovery) {
        if (!session.current(ep)) {
            eraseBitmap(result.bitmap);
            return;
        }
        if (imageTasks.get(id) == task) {
            imageTasks.remove(id);
        }
        List<Session.ImageCallback> callbacks = imageWaiting.remove(id);
        boolean cancelled = !fromRecovery && result.failure != null && result.failure.status == Native.CANCELLED;
        if (result.bitmap != null) {
            cacheImage(id, result);
        }
        if (callbacks != null && !cancelled) {
            for (Session.ImageCallback cb : callbacks) {
                cb.onImage(id, result);
            }
        }
    }

    /** Inserts into the access-ordered LRU cache, evicting oldest entries above 64 MiB. */
    private void cacheImage(int id, Session.ImageResult result) {
        long added = bitmapBytes(result.bitmap);
        Session.ImageResult prev = images.remove(id);
        if (prev != null) {
            cachedBytes -= bitmapBytes(prev.bitmap);
        }
        if (added > MAX_IMAGE_CACHE_BYTES) {
            // Single picture exceeds the whole budget: deliver it without retaining a cache ref.
            return;
        }
        while (!images.isEmpty() && cachedBytes + added > MAX_IMAGE_CACHE_BYTES) {
            Iterator<Map.Entry<Integer, Session.ImageResult>> it = images.entrySet().iterator();
            Map.Entry<Integer, Session.ImageResult> oldest = it.next();
            cachedBytes -= bitmapBytes(oldest.getValue().bitmap);
            it.remove();
        }
        images.put(id, result);
        cachedBytes += added;
    }

    /**
     * Builds a mutable ARGB_8888 bitmap from validated engine pixels. The engine is not trusted:
     * dimensions and buffer length must match exactly.
     */
    private static Bitmap toBitmap(ImageFacts facts, byte[] pixels) {
        int w = facts.width;
        int h = facts.height;
        if (w < 1 || h < 1 || w > MAX_IMAGE_SIDE || h > MAX_IMAGE_SIDE || (long) w * h * 4 != pixels.length) {
            throw new IllegalStateException("the picture does not match its size");
        }
        Bitmap bitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(pixels));
        return bitmap;
    }

    private static long bitmapBytes(Bitmap b) {
        return b != null && !b.isRecycled() ? b.getByteCount() : 0L;
    }

    private static void eraseBitmap(Bitmap b) {
        if (b != null && !b.isRecycled() && b.isMutable()) {
            b.eraseColor(0);
        }
    }

    /**
     * Withdraws a request made with {@link #loadImage}. A request nobody waits for any more is
     * dropped while queued; one already decoding finishes. Returns whether the callback waited.
     */
    boolean cancelImage(int id, Session.ImageCallback callback) {
        List<Session.ImageCallback> waiting = imageWaiting.get(id);
        if (waiting == null || !waiting.remove(callback)) {
            return false;
        }
        if (waiting.isEmpty()) {
            imageWaiting.remove(id);
            ImageTask t = imageTasks.get(id);
            if (t != null) {
                synchronized (session.lock) {
                    if (!t.started) {
                        t.cancelled = true;
                        imageTasks.remove(id);
                    }
                }
            }
        }
        return true;
    }

    /** Stops the pictures that are being loaded. */
    void cancelImages() {
        long[] running;
        synchronized (session.lock) {
            running = new long[imageJobs.size()];
            int i = 0;
            for (long j : imageJobs) {
                running[i++] = j;
            }
        }
        for (long j : running) {
            Core.jobCancel(j);
        }
    }

    /** Cancels pending/running decodes, overwrites cached mutable pixels, and clears state. */
    void resetImages() {
        synchronized (session.lock) {
            for (ImageTask t : imageTasks.values()) {
                if (!t.started) {
                    t.cancelled = true;
                }
            }
        }
        imageTasks.clear();
        cancelImages();
        trimMemory();
        imageWaiting.clear();
    }
}
