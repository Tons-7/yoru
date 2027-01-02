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
import android.os.IBinder;
import android.os.Looper;
import android.util.Log;

public final class SignIn extends Service {
    private static final int NOTE = 6;
    private static final String CHANNEL = "sign-in";
    private static final int LATE = 8;
    private static final long LONGEST = 15 * 60_000;

    private static SignIn here;

    private final Handler ends = new Handler(Looper.getMainLooper());

    static void start(Context app) {
        try {
            app.startForegroundService(new Intent(app, SignIn.class));
        } catch (IllegalStateException err) {
            Log.w(Main.TAG, "Yoru may rest while the browser signs in", err);
        }
    }

    static void stop() {
        if (here != null) {
            here.stopSelf();
        }
    }

    static boolean runs() {
        return here != null;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        NotificationManager notes = getSystemService(NotificationManager.class);
        notes.cancel(LATE);
        Notification waits = note(
                "Waiting for your sign-in", "Press Allow in the browser, then you come back here.", true);
        startForeground(NOTE, waits, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        here = this;
        ends.removeCallbacksAndMessages(null);
        ends.postDelayed(this::tooLate, LONGEST);
        return START_NOT_STICKY;
    }

    private Notification note(String title, String text, boolean waits) {
        getSystemService(NotificationManager.class).createNotificationChannel(
                new NotificationChannel(CHANNEL, "Signing in", NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(
                this, 0, new Intent(this, Main.class), PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.note)
                .setContentTitle(title)
                .setContentText(text)
                .setContentIntent(open)
                .setOngoing(waits)
                .setAutoCancel(!waits)
                .build();
    }

    private void tooLate() {
        getSystemService(NotificationManager.class).notify(
                LATE, note("The sign-in took too long", "Open Yoru and sign in again.", false));
        stopSelf();
    }

    @Override
    public void onTimeout(int id, int type) {
        tooLate();
    }

    @Override
    public void onDestroy() {
        here = null;
        ends.removeCallbacksAndMessages(null);
        super.onDestroy();
        Main.rest(getApplicationContext());
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
