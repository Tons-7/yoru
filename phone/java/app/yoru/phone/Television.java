package app.yoru.phone;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.drawable.Icon;
import android.net.wifi.WifiManager;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.os.PowerManager;
import android.os.SystemClock;
import android.util.Log;

public final class Television extends Service {
    private static final int NOTE = 5;
    private static final String CHANNEL = "television";
    private static final String STOP = "stop";
    private static final int OVER = 0;
    private static final int PAUSED = 2;
    private static final int UNKNOWN = 3;
    private static final int MISSES = 3;
    private static final long LOOK_AGAIN = 10_000;
    private static final long AWAKE = 120_000;
    private static final long LONGEST_PAUSE = 30 * 60_000;

    private static boolean runs;

    private PowerManager.WakeLock awake;
    private WifiManager.WifiLock wifi;
    private HandlerThread thread;
    private Handler looks;
    private String name = "";
    private int missed;
    private boolean gone;
    private long played;

    static boolean start(Context app) {
        if (Main.television().isEmpty()) {
            return false;
        }
        try {
            app.startForegroundService(new Intent(app, Television.class));
            runs = true;
        } catch (IllegalStateException err) {
            Log.w(Main.TAG, "the TV can't go on in the background", err);
        }
        return runs;
    }

    static void stop(Context app) {
        app.stopService(new Intent(app, Television.class));
        runs = false;
    }

    static boolean runs() {
        return runs;
    }

    @SuppressWarnings("deprecation")
    @Override
    public void onCreate() {
        super.onCreate();
        awake = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "yoru:television");
        awake.setReferenceCounted(false);
        wifi = getApplicationContext().getSystemService(WifiManager.class)
                .createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "yoru:television");
        wifi.setReferenceCounted(false);
        thread = new HandlerThread("television");
        thread.start();
        looks = new Handler(thread.getLooper());
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        looks.removeCallbacksAndMessages(null);
        if (intent != null && STOP.equals(intent.getAction())) {
            looks.post(this::stopTheTv);
            return START_NOT_STICKY;
        }
        name = Main.television();
        startForeground(NOTE, note(false), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
        Log.i(Main.TAG, "the TV goes on in the background");
        awake.acquire(AWAKE);
        wifi.acquire();
        missed = 0;
        played = SystemClock.elapsedRealtime();
        looks.post(this::look);
        return START_NOT_STICKY;
    }

    private void stopTheTv() {
        Main.televisionStops();
        stopSelf();
    }

    private void look() {
        int now = Main.televisionPlays();
        getMainExecutor().execute(() -> {
            if (!gone) {
                heard(now);
            }
        });
    }

    private void heard(int now) {
        missed = now == UNKNOWN ? missed + 1 : 0;
        if (now != PAUSED) {
            played = SystemClock.elapsedRealtime();
        }
        if (now == OVER || missed >= MISSES || SystemClock.elapsedRealtime() - played > LONGEST_PAUSE) {
            stopSelf();
            return;
        }
        awake.acquire(AWAKE);
        if (now != UNKNOWN) {
            getSystemService(NotificationManager.class).notify(NOTE, note(now == PAUSED));
        }
        looks.postDelayed(this::look, LOOK_AGAIN);
    }

    private Notification note(boolean paused) {
        getSystemService(NotificationManager.class).createNotificationChannel(
                new NotificationChannel(CHANNEL, "Playing on a TV", NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(
                this, 0, new Intent(this, Main.class), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent stop = PendingIntent.getService(
                this, 0, new Intent(this, Television.class).setAction(STOP), PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, CHANNEL)
                .setSmallIcon(android.R.drawable.ic_media_play)
                .setContentTitle((paused ? "Paused on " : "Playing on ") + name)
                .setContentText("This device sends the episode to the TV.")
                .setContentIntent(open)
                .setOnlyAlertOnce(true)
                .setOngoing(true)
                .addAction(new Notification.Action.Builder(
                        Icon.createWithResource(this, android.R.drawable.ic_menu_close_clear_cancel),
                        "Stop on the TV", stop).build())
                .build();
    }

    @Override
    public void onDestroy() {
        gone = true;
        runs = false;
        thread.quit();
        if (awake.isHeld()) {
            awake.release();
        }
        if (wifi.isHeld()) {
            wifi.release();
        }
        getSystemService(NotificationManager.class).cancel(NOTE);
        super.onDestroy();
        Main.rest(getApplicationContext());
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
