package app.yoru.phone;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;

final class Downloads {
    private static final String CHANNEL = "downloads";
    private static final int LINES = 4;

    private final String doing;
    private final int percent;
    final boolean anywhere;
    final String words;

    private Downloads(String said) {
        String[] lines = said.split("\n", LINES);
        boolean whole = lines.length == LINES;
        doing = whole ? lines[0] : "nothing";
        percent = whole ? Integer.parseInt(lines[1]) : 0;
        anywhere = whole && !lines[2].isEmpty();
        words = whole ? lines[3] : "";
    }

    static Downloads look() {
        String copy = Picks.gives();
        return new Downloads(copy == null ? Main.downloads() : "moving\n0\nanywhere\nSaving " + copy);
    }

    boolean over() {
        return doing.equals("nothing");
    }

    boolean moves() {
        return doing.equals("moving");
    }

    boolean runs() {
        return moves() || doing.equals("looking");
    }

    boolean waits() {
        return doing.equals("waiting");
    }

    Notification note(Context app) {
        return start(app, moves() ? "Downloading" : "Downloads", words, true)
                .setProgress(100, percent, !moves())
                .build();
    }

    static Notification started(Context app) {
        return start(app, "Downloads", "Going on", true).setProgress(0, 0, true).build();
    }

    static Notification paused(Context app) {
        return start(app, "Downloads are paused", "Open Yoru to go on.", false).build();
    }

    static Notification waiting(Context app) {
        return start(app, "Downloads wait for Wi-Fi", "They go on when this device is on Wi-Fi again.", false).build();
    }

    private static Notification.Builder start(Context app, String title, String text, boolean busy) {
        app.getSystemService(NotificationManager.class).createNotificationChannel(
                new NotificationChannel(CHANNEL, "Downloads", NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(
                app, 0, new Intent(app, Main.class), PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(app, CHANNEL)
                .setSmallIcon(busy ? android.R.drawable.stat_sys_download : android.R.drawable.stat_sys_download_done)
                .setContentTitle(title)
                .setContentText(text)
                .setContentIntent(open)
                .setOnlyAlertOnce(true)
                .setOngoing(busy)
                .setAutoCancel(!busy);
    }

    static final class Quiet {
        private static final long NOTHING_LEFT = 20_000;
        private static final long NOTHING_FOUND = 180_000;

        private long since = System.nanoTime();

        boolean lasts(Downloads now) {
            if (now.moves()) {
                since = System.nanoTime();
            }
            long quiet = (System.nanoTime() - since) / 1_000_000;
            return quiet > (now.over() ? NOTHING_LEFT : NOTHING_FOUND);
        }
    }
}
