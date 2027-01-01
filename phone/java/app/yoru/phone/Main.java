package app.yoru.phone;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.app.PictureInPictureParams;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ColorFilter;
import android.graphics.Insets;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.media.AudioManager;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.util.Log;
import android.util.Rational;
import android.view.Choreographer;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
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
import java.util.TimeZone;
import java.util.concurrent.atomic.AtomicBoolean;

public final class Main extends Activity {
    static final String TAG = "Yoru";
    private static final int FILM = 0;
    private static final int TITLES = 1;
    private static final int CONTROLS = 2;
    static final int PLAY_KEY = 0;
    static final int BACK_KEY = 1;
    static final int FORWARD_KEY = 2;
    static final int NEXT_KEY = 3;
    static final int PREVIOUS_KEY = 4;
    private static final int PAGE = 0;
    private static final int UPRIGHT = 1;
    private static final int SIDEWAYS = 2;
    private static final int TABLET = 600;
    private static final double WIDEST = 2.39;
    private static final String LOCAL_NETWORK = "android.permission.ACCESS_LOCAL_NETWORK";
    private static final int LOCAL_NETWORK_RULE = 37;
    private static final int NEAR_REQUEST = 1;
    private static final int NEAR_ASKING = 0;
    private static final int NEAR_YES = 1;
    private static final int NEAR_NO = 2;
    private static final int NEAR_UNASKED = 3;

    private static final Handler ON_UI = new Handler(Looper.getMainLooper());
    private static final AtomicBoolean ASKED = new AtomicBoolean();
    private static boolean begun;
    private static String trouble = "";
    private static Context app;
    private static Main here;
    private static Listening listening;
    private static boolean visible;
    private static boolean kept;
    private static int page = Color.BLACK;
    private static boolean pageIsLight;
    private static int scene;
    private static float loudness;
    private static int nearby = NEAR_UNASKED;
    private static Boolean onMobile;

    private FrameLayout stage;
    private Turned turned;
    private Layer film;
    private Layer titles;
    private Layer controls;
    private AlertDialog picker;
    private static boolean watching;
    private static int shapeWidth;
    private static int shapeHeight;
    private boolean playing;

    static native String begin(Context app, String filesDir, String nativeDir, String fontsDir, String timeZone);

    static native void surface(int layer, Surface surface, int width, int height, float density);

    static native void surfaceGone(int layer);

    static native void touch(int action, int pointer, float x, float y, long timeMillis);

    static native void insets(int left, int top, int right, int bottom);

    static native void keyboard(boolean open);

    static native void frame(long nanos);

    static native boolean back();

    static native void shown(boolean shown);

    static native void play(String path, String title);

    static native void run(boolean playing);

    static native void seek(long timeMillis);

    static native void press(int key);

    static native void small(boolean small);

    static native String downloads();

    static native boolean serve();

    static native void mobile(boolean mobile);

    static native boolean check(boolean show);

    static native void link(String link);

    static native void pushed(String endpoint, String point, String auth);

    static native boolean isApp();

    static native void key(String name, String letter, int held);

    static native void write(int from, int to, String text, String whole, int start, int end);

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

    static void field(boolean there, String text, int from, int to) {
        ON_UI.post(() -> {
            if (here != null) {
                here.controls.writing().field(there, text, from, to);
            }
        });
    }

    static void raise() {
        ON_UI.post(() -> {
            if (here != null) {
                here.controls.writing().raise();
            }
        });
    }

    static void paint(int colour, boolean light) {
        ON_UI.post(() -> {
            page = colour;
            pageIsLight = light;
            if (here != null) {
                here.paintPage();
            }
        });
    }

    static Surface underMake(int id, int width, int height, boolean solid) {
        return Under.make(id, width, height, solid);
    }

    static void underLay(int id, int left, int top, int width, int height, int order, boolean shown) {
        Under.lay(id, left, top, width, height, order, shown);
    }

    static void underDrop(int id) {
        Under.drop(id);
    }

    private void paintPage() {
        getWindow().setBackgroundDrawable(new ColorDrawable(scene == SIDEWAYS ? Color.BLACK : page));
        stage.setBackground(new Behind(scene == PAGE ? page : Color.BLACK, scene == SIDEWAYS ? Color.BLACK : page));
        WindowInsetsController bars = getWindow().getInsetsController();
        if (bars == null) {
            return;
        }
        int top = pageIsLight && scene == PAGE ? WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS : 0;
        int bottom = pageIsLight ? WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS : 0;
        bars.setSystemBarsAppearance(top | bottom, WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS);
        if (scene == SIDEWAYS) {
            bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            bars.hide(WindowInsets.Type.systemBars());
        } else {
            bars.show(WindowInsets.Type.systemBars());
        }
    }

    private final class Behind extends Drawable {
        private final Paint paint = new Paint();
        private final int top;
        private final int rest;

        Behind(int top, int rest) {
            this.top = top;
            this.rest = rest;
        }

        @Override
        public void draw(Canvas canvas) {
            int edge = ((FrameLayout.LayoutParams) controls.getLayoutParams()).topMargin;
            Rect all = getBounds();
            paint.setColor(top);
            canvas.drawRect(all.left, all.top, all.right, edge, paint);
            paint.setColor(rest);
            canvas.drawRect(all.left, edge, all.right, all.bottom, paint);
        }

        @Override
        public void setAlpha(int alpha) {}

        @Override
        public void setColorFilter(ColorFilter filter) {}

        @SuppressWarnings("deprecation")
        @Override
        public int getOpacity() {
            return PixelFormat.OPAQUE;
        }
    }

    static void scene(int now) {
        ON_UI.post(() -> {
            scene = now;
            if (here == null) {
                return;
            }
            if (now == PAGE) {
                here.setBrightness(WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE);
            }
            here.paintPage();
            here.stage.requestApplyInsets();
        });
    }

    static boolean turns() {
        Main main = here;
        return main != null && !main.isInMultiWindowMode()
                && main.getResources().getConfiguration().smallestScreenWidthDp < TABLET;
    }

    static void turn(int way) {
        ON_UI.post(() -> {
            if (here != null) {
                here.turned.ask(way);
            }
        });
    }

    static void awake(boolean on) {
        ON_UI.post(() -> {
            if (here != null) {
                here.stayAwake(on);
            }
        });
    }

    static void floatNow() {
        ON_UI.post(() -> {
            if (here != null && here.canFloat()) {
                here.enterPictureInPictureMode(here.small());
            }
        });
    }

    static float brighter(float by) {
        return here == null ? 0 : here.brighten(by);
    }

    private float brighten(float by) {
        float now = getWindow().getAttributes().screenBrightness;
        if (now < 0) {
            now = Settings.System.getInt(getContentResolver(), Settings.System.SCREEN_BRIGHTNESS, 128) / 255f;
        }
        now = Math.max(0.01f, Math.min(1, now + by));
        setBrightness(now);
        return now;
    }

    private void setBrightness(float level) {
        WindowManager.LayoutParams look = getWindow().getAttributes();
        if (look.screenBrightness != level) {
            look.screenBrightness = level;
            getWindow().setAttributes(look);
        }
    }

    static float louder(float by) {
        AudioManager sound = app.getSystemService(AudioManager.class);
        int most = sound.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
        int least = sound.getStreamMinVolume(AudioManager.STREAM_MUSIC);
        int now = sound.getStreamVolume(AudioManager.STREAM_MUSIC);
        if (most <= least) {
            return 1;
        }
        if (Math.round(loudness * most) != now) {
            loudness = (float) now / most;
        }
        loudness = Math.max((float) least / most, Math.min(1, loudness + by));
        int wanted = Math.round(loudness * most);
        if (wanted != now) {
            sound.setStreamVolume(AudioManager.STREAM_MUSIC, wanted, 0);
        }
        return loudness;
    }

    static void playing(boolean open, boolean playing, long at, long length, float speed, String title, String show,
            boolean previous, boolean next, byte[] cover) {
        listening.tell(open, playing, false, at, length, speed, title, show, previous, next, cover);
        if (here != null) {
            here.follow(playing);
        }
    }

    static void buzz() {
        ON_UI.post(() -> {
            if (here != null) {
                here.controls.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
            }
        });
    }

    static void copy(String text) {
        ClipboardManager board = app.getSystemService(ClipboardManager.class);
        board.setPrimaryClip(ClipData.newPlainText("Yoru", text));
    }

    static String pasted() {
        ClipData held = app.getSystemService(ClipboardManager.class).getPrimaryClip();
        if (held == null || held.getItemCount() == 0) {
            return "";
        }
        CharSequence text = held.getItemAt(0).coerceToText(app);
        return text == null ? "" : text.toString();
    }

    static void browse(String link) {
        ON_UI.post(() -> {
            try {
                Intent open = new Intent(Intent.ACTION_VIEW, Uri.parse(link)).addCategory(Intent.CATEGORY_BROWSABLE);
                app.startActivity(open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            } catch (ActivityNotFoundException err) {
                Toast.makeText(app, "No app here can open this link.", Toast.LENGTH_LONG).show();
            }
        });
    }

    static void handOver(boolean plays, String link, String title) {
        ON_UI.post(() -> {
            Intent given = plays
                    ? new Intent(Intent.ACTION_VIEW).setDataAndType(Uri.parse(link), "video/*").putExtra("title", title)
                    : new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link);
            try {
                app.startActivity(Intent.createChooser(given, title).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            } catch (ActivityNotFoundException err) {
                Toast.makeText(app, "No app here can take this.", Toast.LENGTH_LONG).show();
            }
        });
    }

    static void leave() {
        ON_UI.post(() -> {
            if (here != null) {
                here.finishAndRemoveTask();
            }
        });
    }

    static void fade(float strength) {
        ON_UI.post(() -> {
            if (here != null) {
                here.controls.setAlpha(strength);
            }
        });
    }

    static void shape(int width, int height) {
        ON_UI.post(() -> {
            shapeWidth = width;
            shapeHeight = height;
            if (here != null) {
                here.fit();
            }
        });
    }

    static void left() {
        ON_UI.post(() -> {
            boolean left = watching;
            watching = false;
            if (left && here != null) {
                here.pick();
            }
        });
    }

    static void news(boolean open, boolean playing, boolean waiting, long at, long length, String title) {
        listening.tell(open, playing, waiting, at, length, 1, title, "", false, false, null);
        if (here != null) {
            here.stayAwake(playing);
            here.follow(playing);
        }
    }

    private void stayAwake(boolean on) {
        if (on) {
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        } else {
            getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        }
    }

    private void follow(boolean playing) {
        this.playing = playing;
        floatWhilePlaying();
    }

    private boolean canFloat() {
        return getPackageManager().hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE);
    }

    private void floatWhilePlaying() {
        if (canFloat()) {
            setPictureInPictureParams(small());
        }
    }

    private PictureInPictureParams small() {
        PictureInPictureParams.Builder small =
                new PictureInPictureParams.Builder().setAutoEnterEnabled(playing).setSeamlessResizeEnabled(true);
        if (shapeWidth > 0 && shapeHeight > 0) {
            double shape = (double) shapeWidth / shapeHeight;
            shape = Math.max(1 / WIDEST, Math.min(WIDEST, shape));
            small.setAspectRatio(new Rational((int) (shape * 10_000), 10_000));
        }
        Rect place = new Rect();
        if (!isInPictureInPictureMode() && (isApp() ? shownAt(place) : film.getGlobalVisibleRect(place))) {
            small.setSourceRectHint(place);
        }
        return small.build();
    }

    private boolean shownAt(Rect place) {
        if (scene == PAGE || shapeHeight <= 0 || !controls.getGlobalVisibleRect(place)) {
            return false;
        }
        if (scene == UPRIGHT) {
            place.bottom = Math.min(place.bottom, place.top + place.width() * 9 / 16);
        }
        double shape = (double) shapeWidth / shapeHeight;
        int width = (int) Math.min(place.width(), place.height() * shape);
        int height = (int) Math.min(place.height(), place.width() / shape);
        place.inset((place.width() - width) / 2, (place.height() - height) / 2);
        return true;
    }

    @SuppressWarnings("deprecation")
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        prepare(this);
        if (!isReady()) {
            Trouble.open(this, trouble);
            finish();
            return;
        }
        here = this;
        turned = new Turned(this);
        setVolumeControlStream(AudioManager.STREAM_MUSIC);

        Window window = getWindow();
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
        if (isApp()) {
            film.setVisibility(View.INVISIBLE);
            titles.setVisibility(View.INVISIBLE);
            paintPage();
            if (state == null) {
                follow(getIntent());
            }
        } else {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE);
            if (!watching) {
                pick();
            }
        }
    }

    static void prepare(Context from) {
        if (begun) {
            return;
        }
        begun = true;
        app = from.getApplicationContext();
        listening = new Listening(app);
        try {
            System.loadLibrary("yoruphone");
        } catch (UnsatisfiedLinkError err) {
            Log.e(TAG, "library", err);
            trouble = "A part of Yoru can't be loaded: " + err.getMessage();
            return;
        }
        File fonts = new File(app.getFilesDir(), "fonts");
        try {
            Fonts.copy(app, fonts);
        } catch (IOException err) {
            Log.e(TAG, "fonts", err);
        }
        trouble = begin(app, app.getFilesDir().getPath(), app.getApplicationInfo().nativeLibraryDir, fonts.getPath(),
                TimeZone.getDefault().getID());
        if (isReady()) {
            followNetwork();
        }
    }

    static void trouble(String words) {
        if (here == null || Looper.myLooper() != Looper.getMainLooper() || !isReady()) {
            return;
        }
        trouble = words;
        Trouble.open(here, words);
        here.finish();
    }

    private static void followNetwork() {
        ConnectivityManager networks = app.getSystemService(ConnectivityManager.class);
        setMobile(networks.isActiveNetworkMetered());
        networks.registerDefaultNetworkCallback(new ConnectivityManager.NetworkCallback() {
            @Override
            public void onCapabilitiesChanged(Network network, NetworkCapabilities can) {
                setMobile(!can.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                        && !can.hasCapability(NetworkCapabilities.NET_CAPABILITY_TEMPORARILY_NOT_METERED));
            }
        }, ON_UI);
    }

    private static void setMobile(boolean now) {
        if (onMobile == null || onMobile != now) {
            onMobile = now;
            mobile(now);
        }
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
        stage.post(this::floatWhilePlaying);
    }

    @Override
    public void onPictureInPictureModeChanged(boolean small, Configuration look) {
        super.onPictureInPictureModeChanged(small, look);
        if (isApp()) {
            small(small);
        } else {
            controls.setVisibility(small ? View.INVISIBLE : View.VISIBLE);
        }
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        if (isApp()) {
            return Keys.press(event) || super.dispatchKeyEvent(event);
        }
        int key = keyOf(event.getKeyCode());
        if (!watching || key < 0) {
            return super.dispatchKeyEvent(event);
        }
        if (event.getAction() == KeyEvent.ACTION_DOWN && (key != PLAY_KEY || event.getRepeatCount() == 0)) {
            press(key);
        }
        return true;
    }

    private static int keyOf(int code) {
        switch (code) {
            case KeyEvent.KEYCODE_SPACE:
            case KeyEvent.KEYCODE_ENTER:
            case KeyEvent.KEYCODE_DPAD_CENTER:
                return PLAY_KEY;
            case KeyEvent.KEYCODE_DPAD_LEFT:
                return BACK_KEY;
            case KeyEvent.KEYCODE_DPAD_RIGHT:
                return FORWARD_KEY;
            default:
                return -1;
        }
    }

    private static WindowInsets onInsets(View view, WindowInsets all) {
        if (isApp()) {
            Insets hole = all.getInsets(WindowInsets.Type.displayCutout());
            Insets keys = all.getInsets(WindowInsets.Type.ime());
            Insets taken = Insets.max(Insets.max(hole, keys), all.getInsets(WindowInsets.Type.systemBars()));
            if (scene == SIDEWAYS) {
                int side = Math.max(hole.left, hole.right);
                taken = Insets.of(side, 0, side, keys.bottom);
            }
            if (here != null) {
                here.keepClear(here.isInPictureInPictureMode() ? Insets.NONE : taken);
            }
            keyboard(all.isVisible(WindowInsets.Type.ime()));
            return WindowInsets.CONSUMED;
        }
        Insets room = all.getInsetsIgnoringVisibility(
                WindowInsets.Type.displayCutout() | WindowInsets.Type.navigationBars());
        insets(room.left, room.top, room.right, room.bottom);
        return WindowInsets.CONSUMED;
    }

    private void keepClear(Insets taken) {
        FrameLayout.LayoutParams now = (FrameLayout.LayoutParams) controls.getLayoutParams();
        if (now.leftMargin == taken.left && now.topMargin == taken.top && now.rightMargin == taken.right
                && now.bottomMargin == taken.bottom) {
            return;
        }
        FrameLayout.LayoutParams place = new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT,
                Gravity.TOP | Gravity.LEFT);
        place.setMargins(taken.left, taken.top, taken.right, taken.bottom);
        controls.setLayoutParams(place);
        stage.invalidate();
    }

    private void hideBars() {
        WindowInsetsController bars = getWindow().getInsetsController();
        if (bars != null && !isApp()) {
            bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            bars.hide(WindowInsets.Type.systemBars());
        }
    }

    private void pick() {
        if (isFinishing() || (picker != null && picker.isShowing())) {
            return;
        }
        film.setVisibility(View.INVISIBLE);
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
        film.setVisibility(View.VISIBLE);
        hideBars();
        say("Opening the episode.");
        play(file.getPath(), Episodes.title(file));
    }

    void goBack() {
        if (isApp()) {
            if (back()) {
                return;
            }
            if (!playing || !canFloat() || !enterPictureInPictureMode(small())) {
                moveTaskToBack(true);
            }
        } else if (!watching) {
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
        visible = true;
        listening.setShown(true);
        shown(true);
        Fetcher.stop(app);
        Keeper.stop(app);
        askForNotes();
        if (isApp()) {
            Watcher.start(app);
        }
    }

    @Override
    protected void onNewIntent(Intent asked) {
        super.onNewIntent(asked);
        follow(asked);
    }

    private static void follow(Intent asked) {
        boolean old = (asked.getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0;
        if (isApp() && !old && asked.getData() != null) {
            link(asked.getDataString());
        }
    }

    static boolean isVisible() {
        return visible;
    }

    static boolean isReady() {
        return begun && trouble.isEmpty();
    }

    static void rest(Context from) {
        if (!visible && !Fetcher.waits(from) && !Keeper.runs()) {
            end();
        }
    }

    static boolean alerts() {
        boolean allowed = Alerts.allowed(app);
        ON_UI.post(() -> {
            if (visible && here != null) {
                here.askForNotes();
            }
        });
        return allowed;
    }

    static boolean alertsBlocked() {
        return Alerts.blocked(app);
    }

    static void alertSettings() {
        ON_UI.post(() -> Alerts.settings(app));
    }

    static void alert(String tag, String title, String body, String link, String picture) {
        Alerts.show(app, tag, title, body, link, picture);
    }

    static void unalert(String tag) {
        Alerts.close(app, tag);
    }

    static void push(String server) {
        if (server.isEmpty()) {
            Push.forget(app);
        } else {
            Push.follow(app, server);
        }
    }

    @Override
    protected void onStop() {
        super.onStop();
        if (here != this) {
            return;
        }
        visible = false;
        listening.setShown(false);
        shown(false);
        if (!isFinishing()) {
            new Thread(Main::keepDownloading, "downloads").start();
        }
    }

    private static void keepDownloading() {
        if (isApp()) {
            check(false);
        }
        Downloads now = Downloads.look();
        if (now.over()) {
            return;
        }
        ON_UI.post(() -> {
            if (visible) {
                return;
            }
            kept = true;
            if (!Fetcher.start(app, now) && now.runs()) {
                Keeper.start(app);
            }
        });
    }

    private void askForNotes() {
        boolean wanted = Alerts.takeWanted(this);
        if ((!kept && !wanted) || Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            return;
        }
        kept = false;
        if (!Alerts.permitted(this)) {
            requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 0);
        }
    }

    static synchronized int near() {
        if (Build.VERSION.SDK_INT < LOCAL_NETWORK_RULE
                || app.checkSelfPermission(LOCAL_NETWORK) == PackageManager.PERMISSION_GRANTED) {
            nearby = NEAR_UNASKED;
            return NEAR_YES;
        }
        if (nearby == NEAR_NO) {
            nearby = NEAR_UNASKED;
            return NEAR_NO;
        }
        if (nearby == NEAR_UNASKED) {
            nearby = NEAR_ASKING;
            ON_UI.post(() -> {
                if (here == null) {
                    nearAnswered();
                } else {
                    here.requestPermissions(new String[] {LOCAL_NETWORK}, NEAR_REQUEST);
                }
            });
        }
        return NEAR_ASKING;
    }

    private static synchronized void nearAnswered() {
        nearby = NEAR_NO;
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] names, int[] answers) {
        super.onRequestPermissionsResult(request, names, answers);
        Alerts.answered(this, names, answers);
        if (request == NEAR_REQUEST) {
            nearAnswered();
        }
    }

    static void again() {
        ON_UI.post(() -> {
            Fetcher.stop(app);
            Keeper.stop(app);
            app.startActivity(Intent.makeRestartActivityTask(new ComponentName(app, Main.class)));
            Runtime.getRuntime().exit(0);
        });
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused && isApp()) {
            paintPage();
        } else if (focused) {
            hideBars();
        }
    }

    @Override
    protected void onDestroy() {
        if (turned == null) {
            super.onDestroy();
            return;
        }
        if (picker != null) {
            picker.dismiss();
        }
        turned.disable();
        if (here == this) {
            here = null;
            if (isFinishing()) {
                watching = false;
                close();
                Keeper.stop(app);
                if (!Fetcher.waits(app)) {
                    end();
                }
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
