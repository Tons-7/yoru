package app.yoru.phone;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.graphics.Insets;
import android.graphics.PixelFormat;
import android.media.AudioManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.view.Choreographer;
import android.view.Gravity;
import android.view.Surface;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.widget.Toast;
import android.window.OnBackInvokedDispatcher;
import java.io.File;
import java.io.IOException;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;

public final class Main extends Activity {
    static final String TAG = "Yoru";
    private static final int FILM = 0;
    private static final int TITLES = 1;
    private static final int CONTROLS = 2;

    private static final Handler ON_UI = new Handler(Looper.getMainLooper());
    private static final AtomicBoolean ASKED = new AtomicBoolean();
    private static boolean begun;
    private static Context app;
    private static Main here;

    private FrameLayout stage;
    private Layer film;
    private Layer titles;
    private Layer controls;
    private AlertDialog picker;
    private boolean watching;
    private int shapeWidth;
    private int shapeHeight;

    static native void begin(Context app, String filesDir, String nativeDir, String fontsDir);

    static native void surface(int layer, Surface surface, int width, int height, float density);

    static native void surfaceGone(int layer);

    static native void touch(int action, int pointer, float x, float y, long timeMillis);

    static native void insets(int left, int top, int right, int bottom);

    static native void frame(long nanos);

    static native boolean back();

    static native void shown(boolean shown);

    static native void play(String path, String title);

    static native void close();

    static native void end();

    static void askFrame() {
        if (!ASKED.compareAndSet(false, true)) {
            return;
        }
        if (Looper.myLooper() == Looper.getMainLooper()) {
            Choreographer.getInstance().postFrameCallback(Main::onFrame);
        } else {
            ON_UI.post(() -> Choreographer.getInstance().postFrameCallback(Main::onFrame));
        }
    }

    private static void onFrame(long nanos) {
        ASKED.set(false);
        frame(nanos);
    }

    static void say(String text) {
        ON_UI.post(() -> Toast.makeText(app, text, Toast.LENGTH_LONG).show());
    }

    static void shape(int width, int height) {
        ON_UI.post(() -> {
            if (here != null) {
                here.shapeWidth = width;
                here.shapeHeight = height;
                here.fit();
            }
        });
    }

    static void left() {
        ON_UI.post(() -> {
            if (here != null && here.watching) {
                here.watching = false;
                here.pick();
            }
        });
    }

    @SuppressWarnings("deprecation")
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        here = this;
        prepare();
        setVolumeControlStream(AudioManager.STREAM_MUSIC);

        Window window = getWindow();
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        window.setDecorFitsSystemWindows(false);
        WindowManager.LayoutParams look = window.getAttributes();
        look.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
        window.setAttributes(look);

        film = new Layer(this, FILM);
        titles = new Layer(this, TITLES);
        titles.setZOrderMediaOverlay(true);
        titles.getHolder().setFormat(PixelFormat.TRANSLUCENT);
        controls = new Layer(this, CONTROLS);
        controls.setZOrderOnTop(true);
        controls.getHolder().setFormat(PixelFormat.TRANSLUCENT);

        stage = new FrameLayout(this);
        stage.addView(film, whole());
        stage.addView(titles, whole());
        stage.addView(controls, whole());
        stage.setOnApplyWindowInsetsListener(Main::onInsets);
        stage.addOnLayoutChangeListener((view, l, t, r, b, wasL, wasT, wasR, wasB) -> {
            if (r - l != wasR - wasL || b - t != wasB - wasT) {
                ON_UI.post(this::fit);
            }
        });
        setContentView(stage);
        hideBars();

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            NewBack.follow(this);
        }
        pick();
    }

    private void prepare() {
        if (begun) {
            return;
        }
        begun = true;
        app = getApplicationContext();
        System.loadLibrary("yoruphone");
        File fonts = new File(getFilesDir(), "fonts");
        try {
            Fonts.copy(this, fonts);
        } catch (IOException err) {
            Log.e(TAG, "fonts", err);
        }
        begin(app, getFilesDir().getPath(), getApplicationInfo().nativeLibraryDir, fonts.getPath());
    }

    private static FrameLayout.LayoutParams whole() {
        return new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT, Gravity.CENTER);
    }

    private void fit() {
        int width = stage.getWidth();
        int height = stage.getHeight();
        if (width == 0 || height == 0 || shapeWidth <= 0 || shapeHeight <= 0) {
            return;
        }
        long wide = (long) height * shapeWidth / shapeHeight;
        if (wide <= width) {
            width = (int) wide;
        } else {
            height = (int) ((long) width * shapeHeight / shapeWidth);
        }
        for (Layer layer : new Layer[] {film, titles}) {
            FrameLayout.LayoutParams now = (FrameLayout.LayoutParams) layer.getLayoutParams();
            if (now.width != width || now.height != height) {
                layer.setLayoutParams(new FrameLayout.LayoutParams(width, height, Gravity.CENTER));
            }
        }
    }

    private static WindowInsets onInsets(View view, WindowInsets all) {
        Insets room = all.getInsetsIgnoringVisibility(
                WindowInsets.Type.displayCutout() | WindowInsets.Type.navigationBars());
        insets(room.left, room.top, room.right, room.bottom);
        return WindowInsets.CONSUMED;
    }

    private void hideBars() {
        WindowInsetsController bars = getWindow().getInsetsController();
        if (bars != null) {
            bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            bars.hide(WindowInsets.Type.systemBars());
        }
    }

    private void pick() {
        if (isFinishing() || (picker != null && picker.isShowing())) {
            return;
        }
        List<File> found = Episodes.find(this);
        AlertDialog.Builder box = new AlertDialog.Builder(this)
                .setTitle("Pick an episode")
                .setNegativeButton("Close", (dialog, which) -> finish())
                .setNeutralButton("Look again", (dialog, which) -> ON_UI.post(this::pick))
                .setOnCancelListener(dialog -> finish());
        if (found.isEmpty()) {
            box.setMessage("Copy a video to this folder first:\n" + Episodes.shared(this));
        } else {
            String[] names = found.stream().map(Episodes::title).toArray(String[]::new);
            box.setItems(names, (dialog, which) -> watch(found.get(which)));
        }
        picker = box.create();
        picker.setCanceledOnTouchOutside(false);
        picker.show();
    }

    private void watch(File file) {
        watching = true;
        hideBars();
        say("Opening the episode.");
        play(file.getPath(), Episodes.title(file));
    }

    void goBack() {
        if (!watching) {
            finish();
        } else if (!back()) {
            watching = false;
            close();
            pick();
        }
    }

    @SuppressWarnings("deprecation")
    @Override
    public void onBackPressed() {
        goBack();
    }

    @Override
    protected void onStart() {
        super.onStart();
        shown(true);
    }

    @Override
    protected void onStop() {
        shown(false);
        super.onStop();
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) {
            hideBars();
        }
    }

    @Override
    protected void onDestroy() {
        if (picker != null) {
            picker.dismiss();
        }
        if (here == this) {
            here = null;
            if (isFinishing()) {
                end();
            }
        }
        super.onDestroy();
    }

    private static final class NewBack {
        static void follow(Main main) {
            main.getOnBackInvokedDispatcher()
                    .registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, main::goBack);
        }
    }
}
