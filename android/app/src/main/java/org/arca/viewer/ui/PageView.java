// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.Context;
import android.graphics.*;
import android.util.SparseArray;
import android.view.*;
import android.widget.OverScroller;

import org.arca.viewer.MainActivity;
import org.arca.viewer.Native;
import org.arca.viewer.Prefs;
import org.arca.viewer.Session;
import org.arca.viewer.core.PageDrawing;

import java.util.*;
import java.util.function.IntConsumer;

/**
 * Draws a {@link PageDrawing} on a white sheet scaled to the width of the view. The drawing is
 * plain data (paths, text runs, placeholders for pictures); nothing from the document runs here.
 */
final class PageView extends View {
    /** Notified when interactive zoom changes meaningfully. */
    interface ZoomListener {
        void onZoomChanged(float zoom);
    }

    private final PageDrawing page;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint sheet = new Paint();
    private final Paint notePaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final String tooLargeText;
    private final int placeholder;
    private final int placeholderText;
    /** Obsidian Vault: the lightness of the sheet and of everything on it is turned around. */
    private final boolean invert;

    /** Pre-allocated drawing state so steady-state {@link #onDraw} allocates nothing. */
    private final Matrix drawMatrix = new Matrix();
    private final Matrix invMatrix = new Matrix();
    private final float[] matVals = new float[9];
    private final float[] hitPt = new float[2];
    private final RectF unitRect = new RectF(0f, 0f, 1f, 1f);
    private final Typeface[] typefaces = new Typeface[12];

    /** Sentinel cached in {@code p.dashCache} when dash intervals cannot form a valid effect. */
    private static final Object NO_DASH = new Object();

    private static final float MAX_SCALE = 8f;
    private static final int MAX_HEIGHT_PX = 32768;
    private static final float MIN_ZOOM = 1f;
    private static final float MAX_ZOOM = 4f;
    private static final float DOUBLE_TAP_ZOOM = 2.25f;
    private static final float ZOOM_ACTIVE_EPS = 1.02f;
    private static final long PICTURE_BYTES = 48L << 20;
    private static final int RETRIES = 3;
    private static final long RETRY_MS = 400L;

    private float scale = 1f;
    private boolean tooLarge;
    private boolean attached;

    private boolean interactiveZoom;
    private float userZoom = 1f;
    private float panX;
    private float panY;
    private float lastReportedZoom = 1f;
    private ZoomListener zoomListener;
    private ScaleGestureDetector scaler;
    private GestureDetector gestures;
    private OverScroller scroller;
    private boolean scaling;

    private final boolean autoPictures;
    private final SparseArray<Bitmap> pictures = new SparseArray<>();
    private final Set<Bitmap> ownedCopies = new HashSet<>();
    private final Set<Integer> asked = new HashSet<>();
    private final Map<Integer, Session.ImageCallback> waiting = new HashMap<>();
    private final Map<Integer, Integer> retried = new HashMap<>();
    private final List<Runnable> pendingRetries = new ArrayList<>();
    private long pictureBytes;
    private IntConsumer slideSwipe;
    private float touchX, touchY;
    private boolean singleTouch;

    private static final class CachedShader {
        final boolean inverted, hasFallback;
        final Shader shader;
        final int fallbackColor;
        CachedShader(boolean inverted, Shader shader, boolean hasFallback, int fallbackColor) {
            this.inverted = inverted; this.shader = shader;
            this.hasFallback = hasFallback; this.fallbackColor = fallbackColor;
        }
    }

    PageView(Context context, PageDrawing page, int placeholder, int placeholderText) {
        super(context);
        this.page = page;
        this.placeholder = placeholder;
        this.placeholderText = placeholderText;
        this.invert = Theme.invertSheet(context);
        this.autoPictures = Prefs.autoImages(context);
        this.tooLargeText = context.getString(org.arca.viewer.R.string.pages_too_large);
        sheet.setColor(tone(0xFFFFFFFF));
        notePaint.setColor(placeholderText);
        notePaint.setTextAlign(Paint.Align.CENTER);
        notePaint.setTextSize(getResources().getDisplayMetrics().scaledDensity * 14f);
        String[] families = {"sans-serif", "serif", "monospace"};
        int[] styles = {Typeface.NORMAL, Typeface.BOLD, Typeface.ITALIC, Typeface.BOLD_ITALIC};
        for (int f = 0; f < 3; f++) {
            for (int s = 0; s < 4; s++) {
                typefaces[f * 4 + s] = Typeface.create(families[f], styles[s]);
            }
        }
        setContentDescription(null);
        setClickable(true);
    }

    private int tone(int argb) { return invert ? Theme.invertTone(argb) : argb; }
    void setSlideSwipe(IntConsumer slideSwipe) { this.slideSwipe = slideSwipe; }
    void setZoomListener(ZoomListener listener) { this.zoomListener = listener; }
    float interactiveZoom() { return userZoom; }

    void enableInteractiveZoom(boolean enabled) {
        this.interactiveZoom = enabled;
        if (enabled && scroller == null) {
            Context ctx = getContext();
            scroller = new OverScroller(ctx);
            scaler = new ScaleGestureDetector(ctx, new ScaleListener());
            gestures = new GestureDetector(ctx, new TapAndPanListener());
        }
        if (!enabled) { resetZoom(); }
    }

    void resetZoom() {
        if (scroller != null) { scroller.forceFinished(true); }
        boolean changed = userZoom != 1f || panX != 0f || panY != 0f;
        userZoom = 1f; panX = 0f; panY = 0f;
        reportZoom();
        if (changed) { invalidate(); }
    }

    private void reportZoom() {
        if (Math.abs(userZoom - lastReportedZoom) >= 0.01f
            || (userZoom == 1f && lastReportedZoom != 1f)) {
            lastReportedZoom = userZoom;
            if (zoomListener != null) {
                zoomListener.onZoomChanged(userZoom);
            }
        }
    }

    private void zoomAt(float targetZoom, float focusX, float focusY) {
        float clamped = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, targetZoom));
        if (clamped < 1.005f) { clamped = 1f; }
        float ux = (focusX - panX) / userZoom, uy = (focusY - panY) / userZoom;
        userZoom = clamped;
        panX = focusX - ux * clamped;
        panY = focusY - uy * clamped;
        clampPan();
        reportZoom();
        invalidate();
    }

    private void clampPan() {
        int w = getWidth(), h = getHeight();
        if (w <= 0 || h <= 0 || userZoom <= 1f) { panX = 0f; panY = 0f; return; }
        panX = Math.max(-(w * (userZoom - 1f)), Math.min(0f, panX));
        panY = Math.max(-(h * (userZoom - 1f)), Math.min(0f, panY));
    }

    @Override protected void onSizeChanged(int w, int h, int ow, int oh) { super.onSizeChanged(w, h, ow, oh); clampPan(); }
    @Override public boolean performClick() { return super.performClick(); }
    @Override protected void onAttachedToWindow() { super.onAttachedToWindow(); attached = true; }

    @Override
    public void computeScroll() {
        if (scroller != null && scroller.computeScrollOffset()) {
            panX = scroller.getCurrX();
            panY = scroller.getCurrY();
            clampPan();
            postInvalidateOnAnimation();
        }
    }

    @Override
    public boolean onTouchEvent(MotionEvent e) {
        int action = e.getActionMasked();
        if (interactiveZoom && scaler != null && gestures != null) {
            scaler.onTouchEvent(e);
            gestures.onTouchEvent(e);
            ViewParent parent = getParent();
            if (parent != null) {
                if (action == MotionEvent.ACTION_POINTER_DOWN || scaler.isInProgress() || userZoom > ZOOM_ACTIVE_EPS) {
                    parent.requestDisallowInterceptTouchEvent(true);
                } else if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                    parent.requestDisallowInterceptTouchEvent(false);
                }
            }
        }
        if (slideSwipe != null) {
            if (interactiveZoom && userZoom > ZOOM_ACTIVE_EPS) {
                singleTouch = false;
                return true;
            }
            switch (action) {
                case MotionEvent.ACTION_DOWN:
                    touchX = e.getX();
                    touchY = e.getY();
                    singleTouch = true;
                    break;
                case MotionEvent.ACTION_POINTER_DOWN:
                case MotionEvent.ACTION_CANCEL:
                    singleTouch = false;
                    break;
                case MotionEvent.ACTION_UP:
                    float dx = e.getX() - touchX;
                    float dy = e.getY() - touchY;
                    float distance = 48f * getResources().getDisplayMetrics().density;
                    if (singleTouch && Math.abs(dx) >= distance && Math.abs(dx) > 1.5f * Math.abs(dy)) {
                        setPressed(false);
                        slideSwipe.accept(dx < 0 ? 1 : -1);
                        return true;
                    }
                    if (!singleTouch || Math.max(Math.abs(dx), Math.abs(dy))
                        > ViewConfiguration.get(getContext()).getScaledTouchSlop()) {
                        setPressed(false);
                        return true;
                    }
                    break;
                default:
                    break;
            }
        }
        if (interactiveZoom) {
            return true;
        }
        if (action == MotionEvent.ACTION_UP && e.getEventTime() - e.getDownTime() < 400
            && handlePictureTap(e.getX(), e.getY())) {
            return true;
        }
        return super.onTouchEvent(e);
    }

    private boolean handlePictureTap(float viewX, float viewY) {
        float denom = scale * userZoom;
        if (tooLarge || !(denom > 0f) || !(getContext() instanceof MainActivity)) { return false; }
        PageDrawing.Prim hit = pictureAt((viewX - panX) / denom, (viewY - panY) / denom);
        if (hit != null) {
            performClick();
            ImageViewer.show((MainActivity) getContext(), hit.id, hit.label);
            return true;
        }
        return false;
    }

    /** The last openable picture that covers the page point (x, y), or {@code null}. */
    private PageDrawing.Prim pictureAt(float x, float y) {
        PageDrawing.Prim found = null;
        for (int i = 0, n = page.prims.size(); i < n; i++) {
            PageDrawing.Prim p = page.prims.get(i);
            if (p.kind != PageDrawing.IMAGE || p.id < 0 || p.m == null || p.m.length < 6) {
                continue;
            }
            setMatrix(p.m[0], p.m[1], p.m[2], p.m[3], p.m[4], p.m[5]);
            if (!drawMatrix.invert(invMatrix)) {
                continue;
            }
            hitPt[0] = x;
            hitPt[1] = y;
            invMatrix.mapPoints(hitPt);
            if (hitPt[0] >= 0f && hitPt[0] <= 1f && hitPt[1] >= 0f && hitPt[1] <= 1f) {
                found = p;
            }
        }
        return found;
    }

    @Override
    protected void onMeasure(int widthSpec, int heightSpec) {
        int w = MeasureSpec.getSize(widthSpec);
        scale = Math.min(w / page.width, MAX_SCALE);
        float wanted = page.height * scale;
        tooLarge = !(wanted <= MAX_HEIGHT_PX);
        if (tooLarge) {
            setMeasuredDimension(w, Math.round(getResources().getDisplayMetrics().density * 120f));
            return;
        }
        setMeasuredDimension(w, Math.max(1, Math.round(wanted)));
    }

    @Override
    protected void onDraw(Canvas c) {
        c.drawRect(0, 0, getWidth(), getHeight(), sheet);
        if (tooLarge) {
            c.drawText(tooLargeText, getWidth() / 2f, getHeight() / 2f, notePaint);
            return;
        }
        c.save();
        c.translate(panX, panY);
        c.scale(userZoom, userZoom);
        c.scale(scale, scale);
        int depth = 0;
        for (int i = 0, n = page.prims.size(); i < n; i++) {
            PageDrawing.Prim p = page.prims.get(i);
            switch (p.kind) {
                case PageDrawing.SAVE: c.save(); depth++; break;
                case PageDrawing.RESTORE: if (depth > 0) { c.restore(); depth--; } break;
                case PageDrawing.CLIP:
                    if (p.m != null && p.m.length >= 4) { c.clipRect(p.m[0], p.m[1], p.m[0] + p.m[2], p.m[1] + p.m[3]); }
                    break;
                case PageDrawing.CLIP_PATH: c.clipPath(buildPath(p)); break;
                case PageDrawing.PATH: drawPath(c, p); break;
                case PageDrawing.PATH_EX: drawPathEx(c, p); break;
                case PageDrawing.TEXT: drawText(c, p); break;
                case PageDrawing.IMAGE: drawImage(c, p); break;
                default: break;
            }
        }
        while (depth-- > 0) { c.restore(); }
        c.restore();
    }

    private Path buildPath(PageDrawing.Prim p) {
        Path path = (Path) p.cache;
        if (path != null) { return path; }
        path = new Path();
        float[] o = p.ops;
        if (o != null) {
            for (int i = 0; i < o.length; ) {
                int code = (int) o[i];
                if (code == 0 && i + 2 < o.length) { path.moveTo(o[i + 1], o[i + 2]); i += 3; }
                else if (code == 1 && i + 2 < o.length) { path.lineTo(o[i + 1], o[i + 2]); i += 3; }
                else if (code == 2 && i + 6 < o.length) { path.cubicTo(o[i + 1], o[i + 2], o[i + 3], o[i + 4], o[i + 5], o[i + 6]); i += 7; }
                else if (code == 3) { path.close(); i += 1; }
                else { break; }
            }
        }
        path.setFillType(p.evenOdd ? Path.FillType.EVEN_ODD : Path.FillType.WINDING);
        p.cache = path;
        return path;
    }

    private void drawPath(Canvas c, PageDrawing.Prim p) {
        Path path = buildPath(p);
        if ((p.fill >>> 24) != 0) {
            paint.setStyle(Paint.Style.FILL);
            paint.setColor(tone(p.fill));
            c.drawPath(path, paint);
        }
        if ((p.stroke >>> 24) != 0) {
            paint.setStyle(Paint.Style.STROKE);
            paint.setColor(tone(p.stroke));
            paint.setStrokeWidth(p.width > 0f ? p.width : 1f / scale);
            c.drawPath(path, paint);
        }
    }

    private void drawPathEx(Canvas c, PageDrawing.Prim p) {
        Path path = buildPath(p);
        try {
            boolean filled = false;
            if (p.gradient != null && p.gradient.colors != null && p.gradient.colors.length >= 2) {
                CachedShader cs = getOrBuildShader(p);
                if (cs.shader != null) {
                    paint.setStyle(Paint.Style.FILL);
                    paint.setShader(cs.shader);
                    paint.setColor(0xFFFFFFFF);
                    c.drawPath(path, paint);
                    paint.setShader(null);
                    filled = true;
                } else if (cs.hasFallback) {
                    paint.setStyle(Paint.Style.FILL);
                    paint.setColor(cs.fallbackColor);
                    c.drawPath(path, paint);
                    filled = true;
                }
            }
            if (!filled && (p.fill >>> 24) != 0) {
                paint.setStyle(Paint.Style.FILL);
                paint.setColor(tone(p.fill));
                c.drawPath(path, paint);
            }
            if ((p.stroke >>> 24) != 0) {
                paint.setStyle(Paint.Style.STROKE);
                paint.setColor(tone(p.stroke));
                paint.setStrokeWidth(p.width > 0f ? p.width : 1f / scale);
                paint.setStrokeCap(p.cap == PageDrawing.CAP_ROUND ? Paint.Cap.ROUND
                    : p.cap == PageDrawing.CAP_SQUARE ? Paint.Cap.SQUARE : Paint.Cap.BUTT);
                paint.setStrokeJoin(p.join == PageDrawing.JOIN_ROUND ? Paint.Join.ROUND
                    : p.join == PageDrawing.JOIN_BEVEL ? Paint.Join.BEVEL : Paint.Join.MITER);
                paint.setStrokeMiter(p.miterLimit > 0f && Float.isFinite(p.miterLimit) ? p.miterLimit : 4f);
                paint.setPathEffect(getOrBuildDash(p));
                c.drawPath(path, paint);
            }
        } finally {
            paint.setShader(null); paint.setPathEffect(null);
            paint.setStrokeCap(Paint.Cap.BUTT); paint.setStrokeJoin(Paint.Join.MITER); paint.setStrokeMiter(4f);
        }
    }

    private CachedShader getOrBuildShader(PageDrawing.Prim p) {
        if (p.shaderCache instanceof CachedShader && ((CachedShader) p.shaderCache).inverted == invert) {
            return (CachedShader) p.shaderCache;
        }
        PageDrawing.Gradient g = p.gradient;
        float[] co = g.coords;
        CachedShader built = null;
        if (co != null && co.length >= 4) {
            int[] colors = new int[g.colors.length];
            for (int i = 0; i < colors.length; i++) {
                colors[i] = tone(g.colors[i]);
            }
            float[] offsets = validOffsets(g.offsets, colors.length);
            if (g.radial) {
                float r1 = co.length >= 6 ? co[5] : 0f;
                if (Float.isFinite(co[2]) && Float.isFinite(co[3]) && Float.isFinite(r1) && r1 > 0f) {
                    built = new CachedShader(invert,
                        new RadialGradient(co[2], co[3], r1, colors, offsets, Shader.TileMode.CLAMP), false, 0);
                }
            } else {
                float dx = co[2] - co[0];
                float dy = co[3] - co[1];
                if (Float.isFinite(co[0]) && Float.isFinite(co[1]) && Float.isFinite(co[2])
                    && Float.isFinite(co[3]) && dx * dx + dy * dy > 1e-6f) {
                    built = new CachedShader(invert,
                        new LinearGradient(co[0], co[1], co[2], co[3], colors, offsets, Shader.TileMode.CLAMP), false, 0);
                } else {
                    built = new CachedShader(invert, null, true, colors[0]);
                }
            }
        }
        if (built == null) {
            built = new CachedShader(invert, null, false, 0);
        }
        p.shaderCache = built;
        return built;
    }

    private static float[] validOffsets(float[] raw, int count) {
        if (raw == null || raw.length != count) {
            return null;
        }
        float prev = -Float.MAX_VALUE;
        for (float v : raw) {
            if (!Float.isFinite(v) || v < prev) {
                return null;
            }
            prev = v;
        }
        return raw;
    }

    private static PathEffect getOrBuildDash(PageDrawing.Prim p) {
        if (p.dash == null || p.dash.length < 2 || p.dashCache == NO_DASH) {
            return null;
        }
        if (p.dashCache instanceof DashPathEffect) {
            return (DashPathEffect) p.dashCache;
        }
        int n = p.dash.length;
        float[] intervals = new float[(n % 2 == 1) ? n * 2 : n];
        float sum = 0f;
        for (int i = 0; i < n; i++) {
            float clean = Float.isFinite(p.dash[i]) && p.dash[i] > 0f ? p.dash[i] : 0f;
            intervals[i] = clean;
            sum += clean;
        }
        if (n % 2 == 1) {
            System.arraycopy(intervals, 0, intervals, n, n);
        }
        if (!(sum > 0f)) {
            p.dashCache = NO_DASH;
            return null;
        }
        try {
            DashPathEffect effect = new DashPathEffect(intervals, Float.isFinite(p.dashOffset) ? p.dashOffset : 0f);
            p.dashCache = effect;
            return effect;
        } catch (IllegalArgumentException e) {
            p.dashCache = NO_DASH;
            return null;
        }
    }

    private void drawText(Canvas c, PageDrawing.Prim p) {
        if (p.text == null || p.text.isEmpty() || !(p.size > 0f)) {
            return;
        }
        int fam = (p.style & PageDrawing.MONO) != 0 ? 2 : (p.style & PageDrawing.SERIF) != 0 ? 1 : 0;
        int style = ((p.style & PageDrawing.BOLD) != 0 ? 1 : 0) + ((p.style & PageDrawing.ITALIC) != 0 ? 2 : 0);
        paint.setStyle(Paint.Style.FILL);
        paint.setTypeface(typefaces[fam * 4 + style]);
        paint.setTextSize(p.size);
        paint.setColor(tone(p.color));
        paint.setTextScaleX(1f);
        float natural = paint.measureText(p.text);
        if (p.advance > 0f && natural > 0f) {
            paint.setTextScaleX(Math.max(0.5f, Math.min(2f, p.advance / natural)));
        }
        c.save();
        c.translate(p.x, p.y);
        c.rotate((float) Math.toDegrees(p.angle));
        c.drawText(p.text, 0, 0, paint);
        c.restore();
        paint.setTextScaleX(1f);
    }

    private void drawImage(Canvas c, PageDrawing.Prim p) {
        float[] m = p.m;
        if (m == null || m.length < 6) {
            return;
        }
        Bitmap bmp = pictures.get(p.id);
        if (bmp == null && autoPictures && p.id >= 0 && !asked.contains(p.id) && pictureBytes < PICTURE_BYTES) {
            ask(p.id);
        }
        if (bmp != null && !bmp.isRecycled()) {
            c.save();
            setMatrix(m[0], m[1], -m[2], -m[3], m[4] + m[2], m[5] + m[3]);
            c.concat(drawMatrix);
            paint.setStyle(Paint.Style.FILL);
            paint.setColor(0xFFFFFFFF);
            paint.setFilterBitmap(true);
            c.drawBitmap(bmp, null, unitRect, paint);
            paint.setFilterBitmap(false);
            c.restore();
            return;
        }
        c.save();
        setMatrix(m[0], m[1], m[2], m[3], m[4], m[5]);
        c.concat(drawMatrix);
        paint.setStyle(Paint.Style.FILL);
        paint.setColor(placeholder);
        c.drawRect(0f, 0f, 1f, 1f, paint);
        c.restore();
        if (p.label != null && !p.label.isEmpty()) {
            float cx = m[4] + (m[0] + m[2]) / 2f;
            float cy = m[5] + (m[1] + m[3]) / 2f;
            paint.setTypeface(Typeface.DEFAULT);
            paint.setTextSize(Math.max(6f, Math.min(14f, Math.abs(m[0]) / 8f)));
            paint.setTextScaleX(1f);
            paint.setColor(placeholderText);
            paint.setTextAlign(Paint.Align.CENTER);
            c.drawText(p.label, cx, cy, paint);
            paint.setTextAlign(Paint.Align.LEFT);
        }
    }

    private void ask(final int id) {
        asked.add(id);
        Session.ImageCallback cb = new Session.ImageCallback() {
            @Override
            public void onImage(int got, Session.ImageResult r) {
                waiting.remove(got);
                if (!attached) {
                    return;
                }
                if (r.bitmap != null) {
                    if (pictures.get(got) == null) {
                        Bitmap shown = fitted(got, r.bitmap);
                        pictures.put(got, shown);
                        pictureBytes += shown.getByteCount();
                    }
                } else if (r.failure != null && r.failure.status == Native.CANCELLED) {
                    asked.remove(got);
                    Integer n = retried.get(got);
                    int tries = n == null ? 0 : n;
                    if (tries < RETRIES) {
                        retried.put(got, tries + 1);
                        final Runnable retry = new Runnable() {
                            @Override
                            public void run() {
                                pendingRetries.remove(this);
                                if (attached) {
                                    invalidate();
                                }
                            }
                        };
                        pendingRetries.add(retry);
                        postDelayed(retry, RETRY_MS * (tries + 1));
                    }
                    return;
                }
                invalidate();
            }
        };
        waiting.put(id, cb);
        Session.get().loadImage(id, cb);
    }

    private Bitmap fitted(int id, Bitmap src) {
        float shown = 0f;
        for (int i = 0, n = page.prims.size(); i < n; i++) {
            PageDrawing.Prim p = page.prims.get(i);
            if (p.kind == PageDrawing.IMAGE && p.id == id && p.m != null && p.m.length >= 6) {
                shown = Math.max(shown, Math.max((float) Math.hypot(p.m[0], p.m[1]), (float) Math.hypot(p.m[2], p.m[3])));
            }
        }
        float want = shown * scale * 2f;
        int side = Math.max(src.getWidth(), src.getHeight());
        if (!(want >= 64f) || side <= want) {
            return src;
        }
        float k = want / side;
        try {
            Bitmap copy = Bitmap.createScaledBitmap(src, Math.max(1, Math.round(src.getWidth() * k)),
                Math.max(1, Math.round(src.getHeight() * k)), true);
            if (copy != src) {
                ownedCopies.add(copy);
            }
            return copy;
        } catch (OutOfMemoryError e) {
            return src;
        }
    }

    @Override
    protected void onDetachedFromWindow() {
        attached = false;
        if (scroller != null) { scroller.forceFinished(true); }
        for (int i = 0, n = pendingRetries.size(); i < n; i++) { removeCallbacks(pendingRetries.get(i)); }
        pendingRetries.clear();
        for (Map.Entry<Integer, Session.ImageCallback> e : new HashMap<>(waiting).entrySet()) {
            Session.get().cancelImage(e.getKey(), e.getValue());
            asked.remove(e.getKey());
        }
        waiting.clear();
        for (Bitmap b : ownedCopies) {
            if (b != null && !b.isRecycled()) {
                if (b.isMutable()) { b.eraseColor(0); }
                b.recycle();
            }
        }
        ownedCopies.clear(); pictures.clear(); asked.clear(); retried.clear(); pictureBytes = 0L;
        super.onDetachedFromWindow();
    }

    private void setMatrix(float a, float b, float c, float d, float e, float f) {
        matVals[0] = a; matVals[1] = c; matVals[2] = e;
        matVals[3] = b; matVals[4] = d; matVals[5] = f;
        matVals[6] = 0f; matVals[7] = 0f; matVals[8] = 1f;
        drawMatrix.setValues(matVals);
    }

    private final class ScaleListener extends ScaleGestureDetector.SimpleOnScaleGestureListener {
        @Override public boolean onScaleBegin(ScaleGestureDetector d) {
            scaling = true;
            if (scroller != null) { scroller.forceFinished(true); }
            return true;
        }
        @Override public boolean onScale(ScaleGestureDetector d) {
            float factor = d.getScaleFactor();
            if (!(factor > 0f) || Float.isNaN(factor) || Float.isInfinite(factor)) { return false; }
            zoomAt(userZoom * factor, d.getFocusX(), d.getFocusY());
            return true;
        }
        @Override public void onScaleEnd(ScaleGestureDetector d) {
            scaling = false;
            if (userZoom < ZOOM_ACTIVE_EPS) { resetZoom(); }
        }
    }

    private final class TapAndPanListener extends GestureDetector.SimpleOnGestureListener {
        @Override public boolean onDown(MotionEvent e) {
            if (scroller != null && !scroller.isFinished()) { scroller.forceFinished(true); }
            return true;
        }
        @Override public boolean onDoubleTap(MotionEvent e) {
            if (tooLarge) { return false; }
            if (scroller != null) { scroller.forceFinished(true); }
            if (userZoom > ZOOM_ACTIVE_EPS) { resetZoom(); } else { zoomAt(DOUBLE_TAP_ZOOM, e.getX(), e.getY()); }
            return true;
        }
        @Override public boolean onSingleTapConfirmed(MotionEvent e) { return handlePictureTap(e.getX(), e.getY()); }
        @Override public boolean onScroll(MotionEvent e1, MotionEvent e2, float dx, float dy) {
            if (scaling || userZoom <= ZOOM_ACTIVE_EPS) { return false; }
            panX -= dx; panY -= dy; clampPan(); invalidate();
            return true;
        }
        @Override public boolean onFling(MotionEvent e1, MotionEvent e2, float vx, float vy) {
            if (scaling || userZoom <= ZOOM_ACTIVE_EPS || scroller == null) { return false; }
            int minX = Math.min(0, Math.round(-(getWidth() * (userZoom - 1f))));
            int minY = Math.min(0, Math.round(-(getHeight() * (userZoom - 1f))));
            scroller.fling(Math.round(panX), Math.round(panY), Math.round(vx), Math.round(vy), minX, 0, minY, 0);
            postInvalidateOnAnimation();
            return true;
        }
    }
}
