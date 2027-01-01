package app.yoru.phone;

import android.Manifest;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Arrays;
import org.json.JSONException;
import org.json.JSONObject;

final class Alerts {
    private static final String CHANNEL = "alerts";
    private static final String KEPT = "alerts";
    private static final String WANTED = "wanted";
    private static final String ANSWERED = "answered";
    private static final String SETTINGS = "yoru-desktop/this-pc.json";
    private static final String SETTING = "yoru.notify.desktop";
    private static final int NOTE = 4;

    private Alerts() {}

    static boolean allowed(Context app) {
        if (permitted(app)) {
            return app.getSystemService(NotificationManager.class).areNotificationsEnabled();
        }
        kept(app).edit().putBoolean(WANTED, true).apply();
        return false;
    }

    static boolean permitted(Context app) {
        return Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU
                || app.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                        == PackageManager.PERMISSION_GRANTED;
    }

    static boolean blocked(Context app) {
        if (!permitted(app)) {
            return kept(app).getBoolean(ANSWERED, false);
        }
        NotificationManager notes = app.getSystemService(NotificationManager.class);
        NotificationChannel channel = notes.getNotificationChannel(CHANNEL);
        return !notes.areNotificationsEnabled()
                || (channel != null && channel.getImportance() == NotificationManager.IMPORTANCE_NONE);
    }

    static void answered(Context app, String[] names, int[] answers) {
        if (answers.length > 0 && Arrays.asList(names).contains(Manifest.permission.POST_NOTIFICATIONS)) {
            kept(app).edit().putBoolean(ANSWERED, true).apply();
        }
    }

    static void settings(Context app) {
        app.startActivity(new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                .putExtra(Settings.EXTRA_APP_PACKAGE, app.getPackageName())
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
    }

    static boolean takeWanted(Context app) {
        boolean wanted = kept(app).getBoolean(WANTED, false);
        if (wanted) {
            kept(app).edit().remove(WANTED).apply();
        }
        return wanted;
    }

    private static SharedPreferences kept(Context app) {
        return app.getSharedPreferences(KEPT, Context.MODE_PRIVATE);
    }

    static boolean switchedOff(Context app) {
        File settings = new File(app.getFilesDir(), SETTINGS);
        try {
            String text = new String(Files.readAllBytes(settings.toPath()), StandardCharsets.UTF_8);
            return new JSONObject(text).optString(SETTING).equals("0");
        } catch (IOException | JSONException err) {
            return false;
        }
    }

    static void show(Context app, String tag, String title, String body, String link, String picture) {
        NotificationManager notes = app.getSystemService(NotificationManager.class);
        notes.createNotificationChannel(
                new NotificationChannel(CHANNEL, "New episodes", NotificationManager.IMPORTANCE_DEFAULT));
        Intent open = new Intent(Intent.ACTION_VIEW, Uri.parse(link), app, Main.class);
        Notification.Builder note = new Notification.Builder(app, CHANNEL)
                .setSmallIcon(R.drawable.note)
                .setColor(app.getColor(R.color.moon))
                .setContentTitle(title)
                .setContentText(body)
                .setStyle(new Notification.BigTextStyle().bigText(body))
                .setContentIntent(PendingIntent.getActivity(app, 0, open, PendingIntent.FLAG_IMMUTABLE))
                .setOnlyAlertOnce(true)
                .setAutoCancel(true);
        Bitmap cover = picture.isEmpty() ? null : BitmapFactory.decodeFile(picture);
        if (cover != null) {
            note.setLargeIcon(cover);
        }
        notes.notify(tag, NOTE, note.build());
    }

    static void close(Context app, String tag) {
        app.getSystemService(NotificationManager.class).cancel(tag, NOTE);
    }
}
