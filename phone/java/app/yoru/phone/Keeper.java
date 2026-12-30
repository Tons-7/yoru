package app.yoru.phone;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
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
    private static final String CHANNEL = "downloads";
    private static final int RUNNING = 1;
    private static final int PAUSED = 2;
    private static final int QUIET_LOOKS = 3;
    private static final long LOOK_AGAIN = 30_000;
    private static final long LONGEST = 6 * 60 * 60 * 1000L;

    private PowerManager.WakeLock awake;
    private HandlerThread thread;
    private Handler looks;
    private int quiet;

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

    @Override
    public void onCreate() {
        super.onCreate();
        NotificationManager notes = getSystemService(NotificationManager.class);
        notes.createNotificationChannel(
                new NotificationChannel(CHANNEL, "Downloads", NotificationManager.IMPORTANCE_LOW));
        awake = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "yoru:downloads");
        thread = new HandlerThread("downloads");
        thread.start();
        looks = new Handler(thread.getLooper());
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        startForeground(RUNNING, note("Downloading episodes", true), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        Log.i(Main.TAG, "downloads go on in the background");
        awake.acquire(LONGEST);
        looks.removeCallbacksAndMessages(null);
        looks.postDelayed(this::look, LOOK_AGAIN);
        return START_NOT_STICKY;
    }

    private void look() {
        quiet = Main.busy() ? 0 : quiet + 1;
        if (quiet >= QUIET_LOOKS) {
            stopSelf();
        } else {
            looks.postDelayed(this::look, LOOK_AGAIN);
        }
    }

    @Override
    public void onTimeout(int id, int type) {
        Log.i(Main.TAG, "Android ended the background time for downloads");
        stopForeground(STOP_FOREGROUND_REMOVE);
        getSystemService(NotificationManager.class)
                .notify(PAUSED, note("Downloads are paused. Open Yoru to go on.", false));
        stopSelf();
    }

    private Notification note(String text, boolean busy) {
        PendingIntent open = PendingIntent.getActivity(
                this, 0, new Intent(this, Main.class), PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, CHANNEL)
                .setSmallIcon(busy ? android.R.drawable.stat_sys_download : android.R.drawable.stat_sys_download_done)
                .setContentTitle("Yoru")
                .setContentText(text)
                .setContentIntent(open)
                .setOngoing(busy)
                .setAutoCancel(!busy)
                .build();
    }

    @Override
    public void onDestroy() {
        thread.quit();
        if (awake.isHeld()) {
            awake.release();
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
