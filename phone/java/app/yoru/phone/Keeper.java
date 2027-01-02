package app.yoru.phone;

import android.app.NotificationManager;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.os.PowerManager;
import android.util.Log;

public final class Keeper extends Service {
    private static final int RUNNING = 1;
    private static final int PAUSED = 2;
    private static final long LOOK_AGAIN = 10_000;
    private static final long AWAKE = 120_000;

    private static boolean runs;

    private PowerManager.WakeLock awake;
    private HandlerThread thread;
    private Handler looks;
    private Downloads.Quiet quiet;

    static void start(Context app) {
        app.getSystemService(NotificationManager.class).cancel(PAUSED);
        try {
            app.startForegroundService(new Intent(app, Keeper.class));
        } catch (IllegalStateException err) {
            Log.w(Main.TAG, "downloads can't go on in the background", err);
        }
    }

    static void stop(Context app) {
        app.stopService(new Intent(app, Keeper.class));
        app.getSystemService(NotificationManager.class).cancel(PAUSED);
    }

    static boolean runs() {
        return runs;
    }

    static void tellPaused(Context app) {
        app.getSystemService(NotificationManager.class).notify(PAUSED, Downloads.paused(app));
    }

    @Override
    public void onCreate() {
        super.onCreate();
        runs = true;
        awake = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "yoru:downloads");
        awake.setReferenceCounted(false);
        thread = new HandlerThread("downloads");
        thread.start();
        looks = new Handler(thread.getLooper());
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        startForeground(RUNNING, Downloads.started(this), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        Log.i(Main.TAG, "downloads go on in the background");
        awake.acquire(AWAKE);
        looks.removeCallbacksAndMessages(null);
        quiet = new Downloads.Quiet();
        looks.post(this::look);
        return START_NOT_STICKY;
    }

    private void look() {
        Downloads now = Downloads.look();
        if (now.waits()) {
            Fetcher.later(this);
            stopSelf();
        } else if (quiet.lasts(now)) {
            if (!now.over()) {
                tellPaused(this);
            }
            stopSelf();
        } else {
            awake.acquire(AWAKE);
            startForeground(RUNNING, now.note(this), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
            looks.postDelayed(this::look, LOOK_AGAIN);
        }
    }

    @Override
    public void onTimeout(int id, int type) {
        Log.i(Main.TAG, "Android ended the background time for downloads");
        stopForeground(STOP_FOREGROUND_REMOVE);
        tellPaused(this);
        stopSelf();
    }

    @Override
    public void onDestroy() {
        runs = false;
        thread.quit();
        if (awake.isHeld()) {
            awake.release();
        }
        super.onDestroy();
        Main.rest(getApplicationContext());
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
