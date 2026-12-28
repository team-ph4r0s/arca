// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under AGPLv3 section 7: see LICENSE_ADDITIONAL_TERMS.md in the repository root.

package org.arca.viewer.core;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;

/**
 * The drawing of one page as the engine describes it (see {@code render::page_json} in
 * {@code arca-engine}): paths, text runs, picture placeholders and clips, in points with the origin
 * at the top left. No Android dependencies; the canvas code is in {@code ui/PageView}.
 */
public final class PageDrawing {
    /** Primitive kinds. */
    public static final int PATH = 0;
    public static final int TEXT = 1;
    public static final int IMAGE = 2;
    public static final int SAVE = 3;
    public static final int RESTORE = 4;
    public static final int CLIP = 5;
    public static final int CLIP_PATH = 6;
    public static final int PATH_EX = 7;

    /** Stroke line-cap styles for {@link #PATH_EX}. */
    public static final int CAP_BUTT = 0;
    public static final int CAP_ROUND = 1;
    public static final int CAP_SQUARE = 2;

    /** Stroke line-join styles for {@link #PATH_EX}. */
    public static final int JOIN_MITER = 0;
    public static final int JOIN_ROUND = 1;
    public static final int JOIN_BEVEL = 2;

    /** Bounds on extended path strokes and gradients. */
    public static final int MAX_DASH_LEN = 64;
    public static final int MAX_GRADIENT_STOPS = 64;

    /** Text style bits. */
    public static final int BOLD = 1;
    public static final int ITALIC = 2;
    public static final int MONO = 4;
    public static final int SERIF = 8;

    /** Most primitives accepted on one page. */
    public static final int MAX_PRIMS = 200_000;

    /** Linear or radial gradient fill for {@link #PATH_EX} primitives. */
    public static final class Gradient {
        public boolean radial;
        /** Canonical {@code [x0, y0, x1, y1, r0, r1]} in page points. */
        public float[] coords;
        /** Non-decreasing stop offsets clamped to {@code [0, 1]}. */
        public float[] offsets;
        /** Stop colours as ARGB. */
        public int[] colors;
    }

    /** One thing to draw; the fields that a kind does not use stay at their defaults. */
    public static final class Prim {
        public int kind;
        /** Path / clip path: {@code 0 x y}, {@code 1 x y}, {@code 2 x1 y1 x2 y2 x y}, {@code 3}. */
        public float[] ops;
        /** Colours as ARGB. */
        public int fill;
        public int stroke;
        public float width;
        public boolean evenOdd;
        /** Extended path: alternating dash and gap lengths, dash offset, cap, join, miter limit. */
        public float[] dash;
        public float dashOffset;
        public int cap;
        public int join;
        public float miterLimit = 4f;
        /** Extended path: optional gradient fill replacing solid {@link #fill}. */
        public Gradient gradient;
        /** Text: baseline start, size, direction (radians), width along the baseline. */
        public float x;
        public float y;
        public float size;
        public float angle;
        public float advance;
        public int style;
        public int color;
        public String text = "";
        /** Image: matrix {@code a b c d e f} of the unit square; clip: {@code x y w h}. */
        public float[] m;
        public String label = "";
        /** Image: what to ask the engine for to see it, or -1 (also for an id the app cannot carry). */
        public int id = -1;
        /** Cached platform object (an {@code android.graphics.Path}); the view's business. */
        public Object cache;
        /** Cached platform shader (an {@code android.graphics.Shader}); the view's business. */
        public Object shaderCache;
        /** Cached platform dash effect (an {@code android.graphics.PathEffect}); the view's business. */
        public Object dashCache;
    }

    public float width;
    public float height;
    public int index;
    public int pages;
    public boolean truncated;
    public boolean approximate;
    public final List<Prim> prims = new ArrayList<>();

    /**
     * A picture id: the engine writes it as a decimal string so that it never passes through a
     * float (which holds integers exactly only up to 2^24); a plain JSON number is read as a long.
     * -1 for anything else.
     */
    static long idOf(Object o) {
        if (o instanceof String) {
            String s = (String) o;
            if (s.isEmpty() || s.length() > 10) {
                return -1L;
            }
            long v = 0;
            for (int i = 0; i < s.length(); i++) {
                char c = s.charAt(i);
                if (c < '0' || c > '9') {
                    return -1L;
                }
                v = v * 10 + (c - '0');
            }
            return v;
        }
        return Json.num(o, -1L);
    }

    private static float f(Object o) {
        if (o instanceof Number) {
            float v = ((Number) o).floatValue();
            return Float.isNaN(v) || Float.isInfinite(v) ? 0f : v;
        }
        return 0f;
    }

    private static int argb(Object o) {
        return o instanceof Number ? (int) (((Number) o).longValue() & 0xFFFFFFFFL) : 0;
    }

    private static int clampInt(int v, int min, int max) {
        return v < min ? min : v > max ? max : v;
    }

    private static float[] parseOps(Object o) {
        List<Object> ops = Json.arr(o);
        float[] out = new float[ops.size()];
        for (int i = 0; i < out.length; i++) {
            out[i] = f(ops.get(i));
        }
        return out;
    }

    private static float[] parseDash(Object o) {
        List<Object> list = Json.arr(o);
        int n = Math.min(list.size(), MAX_DASH_LEN);
        if (n == 0) {
            return new float[0];
        }
        float[] tmp = new float[n];
        int count = 0;
        for (int i = 0; i < n; i++) {
            float v = f(list.get(i));
            if (v >= 0f) {
                tmp[count++] = v;
            }
        }
        if (count == n) {
            return tmp;
        }
        float[] out = new float[count];
        System.arraycopy(tmp, 0, out, 0, count);
        return out;
    }

    private static Gradient parseGradient(Object o) {
        if (!(o instanceof Map)) {
            return null;
        }
        Map<String, Object> m = Json.obj(o);
        String t = Json.str(m.get("t"), "");
        boolean radial;
        if ("l".equals(t)) {
            radial = false;
        } else if ("r".equals(t)) {
            radial = true;
        } else {
            return null;
        }
        Object cRaw = m.get("c");
        if (!(cRaw instanceof List)) {
            return null;
        }
        List<Object> cList = Json.arr(cRaw);
        int minCoords = radial ? 6 : 4;
        if (cList.size() < minCoords) {
            return null;
        }
        float[] coords = new float[6];
        int limit = Math.min(cList.size(), 6);
        for (int i = 0; i < limit; i++) {
            Object item = cList.get(i);
            if (!(item instanceof Number)) {
                if (i < minCoords) {
                    return null;
                }
                break;
            }
            coords[i] = f(item);
        }
        Object sRaw = m.get("s");
        if (!(sRaw instanceof List)) {
            return null;
        }
        List<Object> sList = Json.arr(sRaw);
        int cap = Math.min(sList.size(), MAX_GRADIENT_STOPS);
        if (cap < 2) {
            return null;
        }
        float[] tmpOff = new float[cap];
        int[] tmpCol = new int[cap];
        int count = 0;
        float prev = 0f;
        for (int i = 0; i < sList.size() && count < MAX_GRADIENT_STOPS; i++) {
            Object entry = sList.get(i);
            if (!(entry instanceof List)) {
                continue;
            }
            List<Object> pair = Json.arr(entry);
            if (pair.size() < 2 || !(pair.get(0) instanceof Number) || !(pair.get(1) instanceof Number)) {
                continue;
            }
            float off = f(pair.get(0));
            if (off < 0f) {
                off = 0f;
            } else if (off > 1f) {
                off = 1f;
            }
            if (off < prev) {
                off = prev;
            }
            prev = off;
            tmpOff[count] = off;
            tmpCol[count] = argb(pair.get(1));
            count++;
        }
        if (count < 2) {
            return null;
        }
        Gradient g = new Gradient();
        g.radial = radial;
        g.coords = coords;
        if (count == cap) {
            g.offsets = tmpOff;
            g.colors = tmpCol;
        } else {
            g.offsets = new float[count];
            g.colors = new int[count];
            System.arraycopy(tmpOff, 0, g.offsets, 0, count);
            System.arraycopy(tmpCol, 0, g.colors, 0, count);
        }
        return g;
    }

    /** Parses the JSON of a page. Throws {@link Json.JsonException} or {@link IllegalArgumentException}. */
    public static PageDrawing parse(byte[] json) {
        Map<String, Object> root = Json.obj(Json.parse(json));
        PageDrawing d = new PageDrawing();
        d.width = f(root.get("w"));
        d.height = f(root.get("h"));
        d.index = Json.integer(root, "index");
        d.pages = Json.integer(root, "pages");
        d.truncated = Json.bool(root, "truncated");
        d.approximate = Json.bool(root, "approx");
        if (!(d.width > 0f) || !(d.height > 0f) || d.width > 100000f || d.height > 100000f) {
            throw new IllegalArgumentException("bad page size");
        }
        List<Object> list = Json.arr(root.get("p"));
        if (list.size() > MAX_PRIMS) {
            throw new IllegalArgumentException("too many primitives");
        }
        for (Object o : list) {
            List<Object> a = Json.arr(o);
            if (a.isEmpty()) {
                continue;
            }
            Prim p = new Prim();
            String tag = Json.str(a.get(0), "");
            switch (tag) {
                case "P": {
                    if (a.size() < 6) {
                        continue;
                    }
                    p.kind = PATH;
                    p.fill = argb(a.get(1));
                    p.stroke = argb(a.get(2));
                    p.width = f(a.get(3));
                    p.evenOdd = f(a.get(4)) != 0f;
                    p.ops = parseOps(a.get(5));
                    break;
                }
                case "T": {
                    if (a.size() < 9) {
                        continue;
                    }
                    p.kind = TEXT;
                    p.x = f(a.get(1));
                    p.y = f(a.get(2));
                    p.size = f(a.get(3));
                    p.angle = f(a.get(4));
                    p.advance = f(a.get(5));
                    p.style = (int) f(a.get(6));
                    p.color = argb(a.get(7));
                    p.text = Json.str(a.get(8), "");
                    break;
                }
                case "I": {
                    if (a.size() < 8) {
                        continue;
                    }
                    p.kind = IMAGE;
                    p.m = new float[6];
                    for (int i = 0; i < 6; i++) {
                        p.m[i] = f(a.get(1 + i));
                    }
                    p.label = Json.str(a.get(7), "");
                    if (a.size() > 8) {
                        long id = idOf(a.get(8));
                        p.id = id >= 0 && id < Integer.MAX_VALUE ? (int) id : -1;
                    }
                    break;
                }
                case "S":
                    p.kind = SAVE;
                    break;
                case "R":
                    p.kind = RESTORE;
                    break;
                case "C": {
                    if (a.size() < 5) {
                        continue;
                    }
                    p.kind = CLIP;
                    p.m = new float[] {f(a.get(1)), f(a.get(2)), f(a.get(3)), f(a.get(4))};
                    break;
                }
                case "K": {
                    if (a.size() < 3 || !(a.get(2) instanceof List)) {
                        continue;
                    }
                    p.kind = CLIP_PATH;
                    p.evenOdd = f(a.get(1)) != 0f;
                    p.ops = parseOps(a.get(2));
                    break;
                }
                case "X": {
                    if (a.size() < 11) {
                        continue;
                    }
                    p.kind = PATH_EX;
                    p.fill = argb(a.get(1));
                    p.stroke = argb(a.get(2));
                    p.width = f(a.get(3));
                    p.evenOdd = f(a.get(4)) != 0f;
                    p.ops = parseOps(a.get(5));
                    p.dash = parseDash(a.get(6));
                    p.dashOffset = f(a.get(7));
                    p.cap = clampInt((int) f(a.get(8)), CAP_BUTT, CAP_SQUARE);
                    p.join = clampInt((int) f(a.get(9)), JOIN_MITER, JOIN_BEVEL);
                    float miter = f(a.get(10));
                    p.miterLimit = miter > 0f ? miter : 4f;
                    if (a.size() > 11) {
                        p.gradient = parseGradient(a.get(11));
                    }
                    break;
                }
                default:
                    continue;
            }
            d.prims.add(p);
        }
        return d;
    }

    /**
     * The matrix that puts a picture stored top row first into the frame of an image primitive.
     *
     * <p>The engine gives the matrix {@code a b c d e f} of the unit square with the convention of a
     * PDF page: the origin of the square is the picture's <em>bottom</em> left corner and its second
     * axis runs up the picture. A bitmap is stored the other way round (its first row is the top),
     * so drawing it straight into the unit square shows it upside down. This returns the matrix of
     * the square with the second axis turned over, in which the bitmap can be drawn as it is.
     */
    public static float[] topDown(float[] m) {
        if (m == null || m.length < 6) {
            return new float[] {1f, 0f, 0f, 1f, 0f, 0f};
        }
        return new float[] {m[0], m[1], -m[2], -m[3], m[4] + m[2], m[5] + m[3]};
    }

    /** How much text the page holds (for tests and diagnostics). */
    public int textRuns() {
        int n = 0;
        for (Prim p : prims) {
            if (p.kind == TEXT) {
                n++;
            }
        }
        return n;
    }
}
