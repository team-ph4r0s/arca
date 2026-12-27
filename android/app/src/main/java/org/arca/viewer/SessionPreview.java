// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer;

import org.arca.viewer.core.Model;
import org.arca.viewer.core.PageDrawing;

import java.util.ArrayDeque;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Preview building, item pagination, and drawn-page queueing/cache for {@link Session}.
 *
 * <p>All public-facing calls and state mutations run on the main thread; blocking native calls run
 * on {@link Session#worker} (or {@link Session#pager} for {@link #loadItems}).
 */
final class SessionPreview {
    /** Drawn pages kept for going back and forth (least recently used go first). */
    private static final int PAGE_CACHE = 12;

    private final Session session;
    final Session.PreviewState preview = new Session.PreviewState();
    final Session.PageState page = new Session.PageState();

    // Bumped whenever the preview or page view is reset, so a late run is dropped (main thread).
    private int previewEpoch;
    private final LinkedHashMap<Integer, PageDrawing> pageCache =
        new LinkedHashMap<>(16, 0.75f, true);
    /** Pages that could not be drawn, so they are not asked for again and again. */
    private final Map<Integer, Session.Failure> pageFailures = new HashMap<>();
    /** Pages waiting to be drawn, the most wanted first. */
    private final ArrayDeque<Integer> pageQueue = new ArrayDeque<>();

    SessionPreview(Session session) {
        this.session = session;
    }

    /** Clears preview and page state, returning the previous native outcome handle to free. */
    long takeOutcomeAndReset() {
        long oldOutcome = preview.outcome;
        resetPreview();
        return oldOutcome;
    }

    void resetPreview() {
        previewEpoch++;
        resetPage();
        preview.running = false;
        preview.cancelled = false;
        preview.outcome = 0;
        preview.meta = null;
        preview.failure = null;
    }

    /** Forgets every drawn page (another document, or the preview was reset). */
    void resetPage() {
        page.running = false;
        page.drawing = null;
        page.failure = null;
        page.pages = 0;
        pageQueue.clear();
        pageCache.clear();
        pageFailures.clear();
    }

    /** Runs the preview in the sandbox (again, if hidden content is toggled). */
    void startPreview(final boolean reveal) {
        if (!session.isReady() || preview.running) {
            return;
        }
        final int ep = session.currentEpoch();
        final long d = session.docHandle();
        final long oldOutcome = takeOutcomeAndReset();
        final int pep = previewEpoch;
        preview.running = true;
        preview.reveal = reveal;
        session.changed();
        session.worker.execute(Session.guarded(new Runnable() {
            @Override
            public void run() {
                if (oldOutcome > 0) {
                    Core.outcomeFree(oldOutcome);
                }
                long j = Core.jobNew();
                session.setJob(ep, j);
                long outcome = Core.run(j, d, Native.OP_PREVIEW, reveal ? Native.PREVIEW_REVEAL_HIDDEN : 0);
                session.clearJob(ep, j);
                Core.jobFree(j);
                Session.Failure f = null;
                Model.PreviewMeta meta = null;
                if (outcome <= 0) {
                    f = new Session.Failure((int) -outcome, "run");
                    outcome = 0;
                } else {
                    int status = Core.outcomeStatus(outcome);
                    if (status != Native.OK) {
                        f = new Session.Failure(status, Session.describe(outcome));
                        Core.outcomeFree(outcome);
                        outcome = 0;
                    } else {
                        try {
                            byte[] json = Core.previewMeta(outcome);
                            if (json == null) {
                                throw new IllegalStateException("no preview");
                            }
                            meta = Model.parsePreviewMeta(json);
                        } catch (RuntimeException | OutOfMemoryError e) {
                            f = new Session.Failure(Session.F_PARSE, e.toString());
                            Core.outcomeFree(outcome);
                            outcome = 0;
                        }
                    }
                }
                final long out = outcome;
                final Session.Failure failed = f;
                final Model.PreviewMeta parsed = meta;
                session.post(new Runnable() {
                    @Override
                    public void run() {
                        if (!session.current(ep) || pep != previewEpoch) {
                            if (out > 0) {
                                session.freeOutcomeAsync(out);
                            }
                            return;
                        }
                        preview.running = false;
                        preview.outcome = out;
                        preview.meta = parsed;
                        preview.cancelled = failed != null && failed.status == Native.CANCELLED;
                        preview.failure = preview.cancelled ? null : failed;
                        session.changed();
                    }
                });
            }
        }, new Session.Recovery() {
            @Override
            public void recover(final Throwable t) {
                session.post(new Runnable() {
                    @Override
                    public void run() {
                        if (session.current(ep) && pep == previewEpoch) {
                            preview.running = false;
                            preview.failure = new Session.Failure(Session.F_PARSE, t.toString());
                            session.changed();
                        }
                    }
                });
            }
        }));
    }

    /**
     * Stops drawing (when the page view is left). The pages drawn so far stay in the small cache,
     * so coming back to the page view shows them at once.
     */
    void closePage() {
        if (page.running) {
            session.cancel();
        }
        previewEpoch++;
        page.running = false;
        page.failure = null;
        pageQueue.clear();
        pageFailures.clear();
    }

    /** Page {@code index} if it has been drawn and is still kept, else {@code null}. */
    PageDrawing cachedPage(int index) {
        return pageCache.get(index);
    }

    /** Why page {@code index} could not be drawn, or {@code null}. */
    Session.Failure pageFailure(int index) {
        return pageFailures.get(index);
    }

    /** Asks for page {@code index} again after it failed. */
    void retryPage(int index) {
        pageFailures.remove(index);
        renderPage(index);
    }

    /**
     * Draws page {@code index} (zero-based) and then the one after it, so that turning the page is
     * quick. A page asked for while another is being drawn is not lost: it is drawn next.
     */
    void renderPage(int index) {
        int next = index + 1;
        requestPages(page.pages > 0 && next >= page.pages ? new int[] {index} : new int[] {index, next});
    }

    /**
     * Asks for the pages in {@code order} (the most wanted first), replacing what was asked for
     * before; pages already drawn, or that failed, are skipped. One page is drawn at a time.
     */
    void requestPages(int[] order) {
        pageQueue.clear();
        for (int i : order) {
            boolean known = page.pages == 0 || i < page.pages;
            if (i >= 0 && known && !pageCache.containsKey(i) && !pageFailures.containsKey(i)
                && !(page.running && page.index == i) && !pageQueue.contains(i)) {
                pageQueue.add(i);
            }
        }
        drawNextPage();
    }

    private void drawNextPage() {
        if (!session.isReady() || page.running || pageQueue.isEmpty()) {
            return;
        }
        final int index = pageQueue.poll();
        final int ep = session.currentEpoch();
        final long d = session.docHandle();
        final int pep = ++previewEpoch;
        page.running = true;
        page.index = index;
        page.failure = null;
        session.changed();
        session.worker.execute(Session.guarded(new Runnable() {
            @Override
            public void run() {
                long j = Core.jobNew();
                session.setJob(ep, j);
                long outcome = Core.run(j, d, Native.OP_RENDER, index);
                session.clearJob(ep, j);
                Core.jobFree(j);
                Session.Failure f = null;
                PageDrawing drawing = null;
                if (outcome <= 0) {
                    f = new Session.Failure((int) -outcome, "run");
                } else {
                    int status = Core.outcomeStatus(outcome);
                    if (status != Native.OK) {
                        f = new Session.Failure(status, Session.describe(outcome));
                    } else {
                        try {
                            byte[] json = Core.page(outcome);
                            if (json == null) {
                                throw new IllegalStateException("no page");
                            }
                            drawing = PageDrawing.parse(json);
                        } catch (RuntimeException | OutOfMemoryError e) {
                            f = new Session.Failure(Session.F_PARSE, e.toString());
                        }
                    }
                    Core.outcomeFree(outcome);
                }
                final Session.Failure failed = f;
                final PageDrawing shown = drawing;
                session.post(new Runnable() {
                    @Override
                    public void run() {
                        if (session.current(ep) && pep == previewEpoch) {
                            pageDrawn(index, shown, failed);
                        }
                    }
                });
            }
        }, new Session.Recovery() {
            @Override
            public void recover(final Throwable t) {
                session.post(new Runnable() {
                    @Override
                    public void run() {
                        if (session.current(ep) && pep == previewEpoch) {
                            pageDrawn(index, null, new Session.Failure(Session.F_PARSE, t.toString()));
                        }
                    }
                });
            }
        }));
    }

    /** On the main thread: keeps the result of page {@code index} and starts the next wanted page. */
    private void pageDrawn(int index, PageDrawing drawing, Session.Failure failed) {
        page.running = false;
        page.index = index;
        page.drawing = drawing;
        boolean cancelled = failed != null && failed.status == Native.CANCELLED;
        page.failure = cancelled ? null : failed;
        if (drawing != null) {
            page.pages = Math.max(page.pages, drawing.pages);
            pageCache.put(index, drawing);
            while (pageCache.size() > PAGE_CACHE) {
                Iterator<Integer> it = pageCache.keySet().iterator();
                it.next();
                it.remove();
            }
        } else if (page.failure != null) {
            pageFailures.put(index, page.failure);
        }
        session.changed();
        drawNextPage();
    }

    /** Loads one page of preview items (called on the page executor, blocking). */
    List<Model.Item> loadItems(long outcome, int section, long from, int count) {
        try {
            byte[] json = Core.previewItems(outcome, section, from, count);
            if (json == null) {
                throw new IllegalStateException("page not available");
            }
            return Model.parseItems(json);
        } catch (OutOfMemoryError e) {
            // An Error would skip the callers' Exception handlers and leave the page "loading".
            throw new IllegalStateException("out of memory", e);
        }
    }

    /** The native outcome handle of the current preview (for page loading), or 0. */
    long previewOutcome() {
        return preview.outcome;
    }

    /** Forgets the preview (when its screen is left). */
    void closePreview() {
        if (preview.running) {
            session.cancel();
        }
        long po = takeOutcomeAndReset();
        if (po > 0) {
            session.freeOutcomeAsync(po);
        }
    }
}
