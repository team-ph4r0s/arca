// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.ui;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Shader;
import android.view.GestureDetector;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.ScaleGestureDetector;
import android.view.View;
import android.widget.OverScroller;

/**
 * Draws one bitmap and lets the reader pinch, drag, fling, double-tap and use keyboard zoom.
 * The bitmap is a buffer of pixels that the sandbox built; this view only paints it (no decoding
 * of any kind).
 */
final class ZoomImageView extends View {
    private static final float MAX_ZOOM = 8f;
    private static final float ZOOM_STEP = 1.25f;

    private final Bitmap bitmap;
    private final Matrix matrix = new Matrix();
    private final float[] matVals = new float[9];
    private final Paint paint = new Paint(Paint.FILTER_BITMAP_FLAG | Paint.ANTI_ALIAS_FLAG);
    private final Paint checker = new Paint();
    private final RectF bounds = new RectF();
    private final ScaleGestureDetector scaler;
    private final GestureDetector gestures;
    private final OverScroller scroller;
    private Bitmap checkerTile;
    private int lastFlingX;
    private int lastFlingY;
    private float fit = 1f;

    ZoomImageView(Context context, Bitmap bitmap) {
        super(context);
        this.bitmap = bitmap;
        scroller = new OverScroller(context);
        ensureChecker();
        scaler = new ScaleGestureDetector(context, new ScaleGestureDetector.SimpleOnScaleGestureListener() {
            @Override
            public boolean onScale(ScaleGestureDetector d) {
                zoomBy(d.getScaleFactor(), d.getFocusX(), d.getFocusY());
                return true;
            }
        });
        gestures = new GestureDetector(context, new GestureDetector.SimpleOnGestureListener() {
            @Override
            public boolean onDown(MotionEvent e) {
                scroller.forceFinished(true);
                return true;
            }

            @Override
            public boolean onScroll(MotionEvent e1, MotionEvent e2, float dx, float dy) {
                scroller.forceFinished(true);
                matrix.postTranslate(-dx, -dy);
                clamp();
                invalidate();
                return true;
            }

            @Override
            public boolean onFling(MotionEvent e1, MotionEvent e2, float vx, float vy) {
                return startFling(vx, vy);
            }

            @Override
            public boolean onDoubleTap(MotionEvent e) {
                float current = scale();
                if (current > fit * 1.05f) {
                    fit();
                } else if (current > 0f) {
                    zoomBy(Math.min(MAX_ZOOM * fit, Math.max(2.5f * fit, 1f)) / current, e.getX(), e.getY());
                }
                return true;
            }
        });
        setFocusable(true);
    }

    private void ensureChecker() {
        if (checkerTile != null && !checkerTile.isRecycled()) {
            return;
        }
        // A light checkerboard shows through transparent pixels.
        Bitmap tile = Bitmap.createBitmap(2, 2, Bitmap.Config.ARGB_8888);
        tile.setPixel(0, 0, 0xFFFFFFFF);
        tile.setPixel(1, 1, 0xFFFFFFFF);
        tile.setPixel(1, 0, 0xFFD9D9D9);
        tile.setPixel(0, 1, 0xFFD9D9D9);
        BitmapShader shader = new BitmapShader(tile, Shader.TileMode.REPEAT, Shader.TileMode.REPEAT);
        Matrix tileScale = new Matrix();
        float cell = 8f * getResources().getDisplayMetrics().density;
        tileScale.setScale(cell, cell);
        shader.setLocalMatrix(tileScale);
        checker.setShader(shader);
        checkerTile = tile;
    }

    private void releaseChecker() {
        checker.setShader(null);
        if (checkerTile != null) {
            if (!checkerTile.isRecycled()) {
                checkerTile.recycle();
            }
            checkerTile = null;
        }
    }

    private float scale() {
        matrix.getValues(matVals);
        return matVals[Matrix.MSCALE_X];
    }

    void resetZoom() {
        fit();
    }

    void zoomStep(int steps) {
        if (steps == 0 || getWidth() == 0 || getHeight() == 0) {
            return;
        }
        zoomBy((float) Math.pow(ZOOM_STEP, steps), getWidth() / 2f, getHeight() / 2f);
    }

    private void fit() {
        scroller.forceFinished(true);
        if (getWidth() == 0 || getHeight() == 0 || bitmap.isRecycled()
                || bitmap.getWidth() == 0 || bitmap.getHeight() == 0) {
            return;
        }
        fit = Math.min((float) getWidth() / bitmap.getWidth(), (float) getHeight() / bitmap.getHeight());
        matrix.reset();
        matrix.postScale(fit, fit);
        clamp();
        invalidate();
    }

    private void zoomBy(float factor, float fx, float fy) {
        scroller.forceFinished(true);
        float current = scale();
        if (current <= 0f) {
            return;
        }
        float target = Math.max(fit * 0.9f, Math.min(MAX_ZOOM * Math.max(fit, 1f), current * factor));
        float f = target / current;
        matrix.postScale(f, f, fx, fy);
        clamp();
        invalidate();
    }

    private boolean startFling(float vx, float vy) {
        int vw = getWidth();
        int vh = getHeight();
        if (vw == 0 || vh == 0 || bitmap.isRecycled()) {
            return false;
        }
        bounds.set(0, 0, bitmap.getWidth(), bitmap.getHeight());
        matrix.mapRect(bounds);
        int curX = Math.round(bounds.left);
        int curY = Math.round(bounds.top);
        int minX = bounds.width() <= vw ? curX : Math.round(vw - bounds.width());
        int maxX = bounds.width() <= vw ? curX : 0;
        int minY = bounds.height() <= vh ? curY : Math.round(vh - bounds.height());
        int maxY = bounds.height() <= vh ? curY : 0;
        int velX = minX == maxX ? 0 : Math.round(vx);
        int velY = minY == maxY ? 0 : Math.round(vy);
        if (velX == 0 && velY == 0) {
            return false;
        }
        lastFlingX = curX;
        lastFlingY = curY;
        scroller.fling(curX, curY, velX, velY, minX, maxX, minY, maxY);
        postInvalidateOnAnimation();
        return true;
    }

    @Override
    public void computeScroll() {
        if (scroller.computeScrollOffset()) {
            int x = scroller.getCurrX();
            int y = scroller.getCurrY();
            int dx = x - lastFlingX;
            int dy = y - lastFlingY;
            lastFlingX = x;
            lastFlingY = y;
            if (dx != 0 || dy != 0) {
                matrix.postTranslate(dx, dy);
                clamp();
            }
            postInvalidateOnAnimation();
        }
    }

    /** Keeps the picture on the screen: centred when smaller than the view, never past an edge otherwise. */
    private void clamp() {
        bounds.set(0, 0, bitmap.getWidth(), bitmap.getHeight());
        matrix.mapRect(bounds);
        float dx = 0;
        float dy = 0;
        if (bounds.width() <= getWidth()) {
            dx = (getWidth() - bounds.width()) / 2f - bounds.left;
        } else if (bounds.left > 0) {
            dx = -bounds.left;
        } else if (bounds.right < getWidth()) {
            dx = getWidth() - bounds.right;
        }
        if (bounds.height() <= getHeight()) {
            dy = (getHeight() - bounds.height()) / 2f - bounds.top;
        } else if (bounds.top > 0) {
            dy = -bounds.top;
        } else if (bounds.bottom < getHeight()) {
            dy = getHeight() - bounds.bottom;
        }
        matrix.postTranslate(dx, dy);
    }

    @Override
    protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        ensureChecker();
    }

    @Override
    protected void onDetachedFromWindow() {
        scroller.forceFinished(true);
        releaseChecker();
        super.onDetachedFromWindow();
    }

    @Override
    protected void onSizeChanged(int w, int h, int oldw, int oldh) {
        super.onSizeChanged(w, h, oldw, oldh);
        // Initial layout, rotation or folding: fit again, the reader's position is not meaningful any more.
        fit();
    }

    @Override
    protected void onDraw(Canvas canvas) {
        if (bitmap.isRecycled()) {
            return;
        }
        bounds.set(0, 0, bitmap.getWidth(), bitmap.getHeight());
        matrix.mapRect(bounds);
        if (checkerTile != null && !checkerTile.isRecycled() && checker.getShader() != null) {
            canvas.drawRect(bounds, checker);
        }
        canvas.drawBitmap(bitmap, matrix, paint);
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (keyCode == KeyEvent.KEYCODE_PLUS || keyCode == KeyEvent.KEYCODE_EQUALS
                || keyCode == KeyEvent.KEYCODE_NUMPAD_ADD) {
            zoomStep(1);
            return true;
        }
        if (keyCode == KeyEvent.KEYCODE_MINUS || keyCode == KeyEvent.KEYCODE_NUMPAD_SUBTRACT) {
            zoomStep(-1);
            return true;
        }
        if (keyCode == KeyEvent.KEYCODE_0 || keyCode == KeyEvent.KEYCODE_NUMPAD_0) {
            resetZoom();
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }

    @Override
    public boolean onTouchEvent(MotionEvent event) {
        if (event.getActionMasked() == MotionEvent.ACTION_DOWN) {
            scroller.forceFinished(true);
        }
        scaler.onTouchEvent(event);
        if (!scaler.isInProgress()) {
            gestures.onTouchEvent(event);
        }
        if (event.getActionMasked() == MotionEvent.ACTION_UP) {
            performClick();
        }
        return true;
    }

    @Override
    public boolean performClick() {
        return super.performClick();
    }
}
