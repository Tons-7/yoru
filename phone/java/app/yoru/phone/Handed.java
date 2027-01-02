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
import android.os.SystemClock;
import android.util.Log;

public final class Handed extends Service {
    private static final int NOTE = 7;
    private static final String CHANNEL = "handed";
    private static final int OVER = 0;
    private static final int PLAYS = 1;
    private static final int PAUSED = 2;
    private static final long LOOK_AGAIN = 10_000;
    private static final long LONGEST_QUIET = 3 * 60_000;
    private static final long LONGEST_PAUSE = 30 * 60_000;

    private static boolean runs;
    private static Handed here;

    private HandlerThread thread;
    private Handler looks;
    private long played;

    static void start(Context app) {
        try {
            app.startForegroundService(new Intent(app, Handed.class));
            runs = true;
        } catch (IllegalStateException err) {
            Log.w(Main.TAG, "the episode may stop in the other app", err);
        }
    }

    static void stop(Context app) {
        app.stopService(new Intent(app, Handed.class));
        runs = false;
    }

    static void returned() {
        Handed now = here;
        if (now != null) {
            now.looks.post(() -> now.look(true));
        }
    }

    static boolean runs() {
        return runs;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        thread = new HandlerThread("handed");
        thread.start();
        looks = new Handler(thread.getLooper());
        played = SystemClock.elapsedRealtime();
        here = this;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        startForeground(NOTE, note(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
        Log.i(Main.TAG, "another app plays the episode");
        looks.post(() -> {
            played = SystemClock.elapsedRealtime();
            look(false);
        });
        return START_NOT_STICKY;
    }

    private void look(boolean returned) {
        looks.removeCallbacksAndMessages(null);
        int now = Main.handed();
        if (now == PLAYS) {
            played = SystemClock.elapsedRealtime();
        }
        long quiet = SystemClock.elapsedRealtime() - played;
        if ((returned && now == OVER) || quiet > (now == PAUSED ? LONGEST_PAUSE : LONGEST_QUIET)) {
            stopSelf();
            return;
        }
        looks.postDelayed(() -> look(false), LOOK_AGAIN);
    }

    private Notification note() {
        getSystemService(NotificationManager.class).createNotificationChannel(
                new NotificationChannel(CHANNEL, "Playing in another app", NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(
                this, 0, new Intent(this, Main.class), PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, CHANNEL)
                .setSmallIcon(android.R.drawable.ic_media_play)
                .setContentTitle("Playing in another app")
                .setContentText("Yoru sends it the episode.")
                .setContentIntent(open)
                .setOnlyAlertOnce(true)
                .setOngoing(true)
                .build();
    }

    @Override
    public void onDestroy() {
        runs = false;
        here = null;
        thread.quit();
        super.onDestroy();
        Main.rest(getApplicationContext());
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
