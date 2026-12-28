// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer;

import android.content.Context;
import android.net.Uri;
import android.os.ParcelFileDescriptor;

import org.arca.viewer.core.Model;

import java.io.FileNotFoundException;

/**
 * Sterile-copy creation and saving for {@link Session}.
 *
 * <p>All public-facing calls and state mutations run on the main thread; blocking native calls run
 * on {@link Session#worker}.
 */
final class SessionSanitize {
    private final Session session;
    final Session.SanitizeState sanitize = new Session.SanitizeState();
    // Bumped whenever the sterile copy is reset, so a late run is dropped (main thread only).
    private int sanitizeEpoch;

    SessionSanitize(Session session) {
        this.session = session;
    }

    /** Clears sanitize state, returning the previous native outcome handle to free. */
    long takeOutcomeAndReset() {
        long oldOutcome = sanitize.outcome;
        resetSanitize();
        return oldOutcome;
    }

    void resetSanitize() {
        sanitizeEpoch++;
        sanitize.running = false;
        sanitize.cancelled = false;
        sanitize.outcome = 0;
        sanitize.info = null;
        sanitize.failure = null;
        sanitize.saving = false;
        sanitize.saved = false;
        sanitize.savedUri = null;
        sanitize.savedBytes = 0;
        sanitize.saveFailure = null;
    }

    /** Builds the sterile copy with the given {@code Native.SANITIZE_*} options. */
    void startSanitize(final int flags) {
        if (!session.isReady() || sanitize.running) {
            return;
        }
        final int ep = session.currentEpoch();
        final long d = session.docHandle();
        final long oldOutcome = takeOutcomeAndReset();
        final int sep = sanitizeEpoch;
        sanitize.running = true;
        sanitize.flags = flags;
        session.changed();
        session.worker.execute(Session.guarded(new Runnable() {
            @Override
            public void run() {
                if (oldOutcome > 0) {
                    Core.outcomeFree(oldOutcome);
                }
                long j = Core.jobNew();
                session.setJob(ep, j);
                long outcome = Core.run(j, d, Native.OP_SANITIZE, flags);
                session.clearJob(ep, j);
                Core.jobFree(j);
                Session.Failure f = null;
                Model.SanitizedInfo info = null;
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
                            byte[] json = Core.sanitizedInfo(outcome);
                            if (json == null) {
                                throw new IllegalStateException("no description");
                            }
                            info = Model.parseSanitized(json);
                        } catch (RuntimeException | OutOfMemoryError e) {
                            f = new Session.Failure(Session.F_PARSE, e.toString());
                            Core.outcomeFree(outcome);
                            outcome = 0;
                        }
                    }
                }
                final long out = outcome;
                final Session.Failure failed = f;
                final Model.SanitizedInfo parsed = info;
                session.post(new Runnable() {
                    @Override
                    public void run() {
                        if (!session.current(ep) || sep != sanitizeEpoch) {
                            if (out > 0) {
                                session.freeOutcomeAsync(out);
                            }
                            return;
                        }
                        sanitize.running = false;
                        sanitize.outcome = out;
                        sanitize.info = parsed;
                        sanitize.cancelled = failed != null && failed.status == Native.CANCELLED;
                        sanitize.failure = sanitize.cancelled ? null : failed;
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
                        if (session.current(ep) && sep == sanitizeEpoch) {
                            sanitize.running = false;
                            sanitize.failure = new Session.Failure(Session.F_PARSE, t.toString());
                            session.changed();
                        }
                    }
                });
            }
        }));
    }

    /** Writes the sterile copy to {@code dest} (a document chosen with the system picker). */
    void saveSanitized(Context context, final Uri dest) {
        if (!sanitize.ready() || sanitize.saving) {
            return;
        }
        final Context app = context.getApplicationContext();
        final int ep = session.currentEpoch();
        final long outcome = sanitize.outcome;
        final int sep = sanitizeEpoch;
        sanitize.saving = true;
        sanitize.saved = false;
        sanitize.savedUri = null;
        sanitize.saveFailure = null;
        session.changed();
        session.worker.execute(Session.guarded(new Runnable() {
            @Override
            public void run() {
                long written = -Native.IO;
                String technical = "";
                try {
                    // "wt": create or truncate; plain "w" may leave old bytes behind on some providers.
                    ParcelFileDescriptor pfd = app.getContentResolver().openFileDescriptor(dest, "wt");
                    if (pfd == null) {
                        technical = "the provider returned no descriptor";
                    } else {
                        written = Core.sanitizedWriteFd(outcome, pfd.detachFd());
                    }
                } catch (FileNotFoundException | SecurityException | IllegalArgumentException e) {
                    technical = e.toString();
                } catch (RuntimeException e) {
                    technical = e.toString();
                }
                final long bytes = written;
                final String why = technical;
                session.post(new Runnable() {
                    @Override
                    public void run() {
                        if (!session.current(ep) || sep != sanitizeEpoch) {
                            return;
                        }
                        sanitize.saving = false;
                        if (bytes >= 0) {
                            sanitize.saved = true;
                            sanitize.savedBytes = bytes;
                            sanitize.savedUri = dest;
                            Stats.recordSterileCopy(app);
                        } else {
                            sanitize.saveFailure = new Session.Failure((int) -bytes, why);
                        }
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
                        if (session.current(ep) && sep == sanitizeEpoch) {
                            sanitize.saving = false;
                            sanitize.saveFailure = new Session.Failure(Native.IO, t.toString());
                            session.changed();
                        }
                    }
                });
            }
        }));
    }

    /** Forgets the sterile copy (when its screen is left). */
    void closeSanitize() {
        if (sanitize.running) {
            session.cancel();
        }
        long so = takeOutcomeAndReset();
        if (so > 0) {
            session.freeOutcomeAsync(so);
        }
    }
}
