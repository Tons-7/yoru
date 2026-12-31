package app.yoru.phone;

import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.util.SparseArray;
import android.view.Surface;
import android.view.SurfaceControl;

final class Under {
    private static final SparseArray<Under> ALL = new SparseArray<>();
    private static SurfaceControl above;

    private final SurfaceControl layer;
    private final Surface surface;

    private Under(SurfaceControl layer) {
        this.layer = layer;
        surface = new Surface(layer);
    }

    static Surface make(int id, int width, int height, boolean solid) {
        drop(id);
        SurfaceControl layer = new SurfaceControl.Builder()
                .setName("Yoru " + id)
                .setBufferSize(Math.max(1, width), Math.max(1, height))
                .setFormat(solid ? PixelFormat.RGBX_8888 : PixelFormat.RGBA_8888)
                .setOpaque(solid)
                .build();
        Under made = new Under(layer);
        ALL.put(id, made);
        return made.surface;
    }

    @SuppressWarnings("deprecation")
    static void lay(int id, int left, int top, int width, int height, int order, boolean shown) {
        Under it = ALL.get(id);
        if (it == null) {
            return;
        }
        SurfaceControl parent = above != null && above.isValid() ? above : null;
        Rect whole = new Rect(0, 0, Math.max(1, width), Math.max(1, height));
        Rect place = new Rect(whole);
        place.offset(left, top);
        try (SurfaceControl.Transaction change = new SurfaceControl.Transaction()) {
            change.reparent(it.layer, parent)
                    .setLayer(it.layer, order)
                    .setBufferSize(it.layer, whole.width(), whole.height())
                    .setGeometry(it.layer, whole, place, Surface.ROTATION_0)
                    .setVisibility(it.layer, shown && parent != null)
                    .apply();
        }
    }

    static void drop(int id) {
        Under it = ALL.get(id);
        if (it == null) {
            return;
        }
        ALL.remove(id);
        it.surface.release();
        try (SurfaceControl.Transaction change = new SurfaceControl.Transaction()) {
            change.reparent(it.layer, null).apply();
        }
        it.layer.release();
    }

    static void follow(SurfaceControl controls) {
        above = controls;
    }
}
