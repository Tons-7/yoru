package app.yoru.phone;

import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.ActivityNotFoundException;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Environment;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.util.Log;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayDeque;
import java.util.Locale;
import java.util.Queue;

final class Picks {
    static final int OPEN = 21;
    static final int SAVE = 22;
    private static final String ANY = "application/octet-stream";
    private static final String LATER = "later";
    private static final int NOTE = 10;

    private static boolean opens;
    private static final Queue<File> WAITS = new ArrayDeque<>();
    private static File saves;
    private static volatile String gives;

    private Picks() {}

    static void open(Main main) {
        if (main == null) {
            Main.picked("", "Yoru has to be open to choose a file.");
            return;
        }
        Intent ask = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
        try {
            main.startActivityForResult(ask, OPEN);
            opens = true;
        } catch (ActivityNotFoundException err) {
            Main.picked("", "This device has no app for choosing files.");
        }
    }

    static String gives() {
        return gives;
    }

    static void save(Context app, Main main, File file) {
        if (main != null && Main.isVisible()) {
            WAITS.add(file);
            shown(main);
            return;
        }
        File folder = new File(app.getCacheDir(), LATER);
        File kept = new File(folder, file.getName());
        if ((!folder.isDirectory() && !folder.mkdirs()) || !file.renameTo(kept)) {
            WAITS.add(file);
        }
        NotificationManager notes = app.getSystemService(NotificationManager.class);
        notes.createNotificationChannel(
                new NotificationChannel(LATER, "Saved copies", NotificationManager.IMPORTANCE_DEFAULT));
        PendingIntent open = PendingIntent.getActivity(
                app, 0, new Intent(app, Main.class), PendingIntent.FLAG_IMMUTABLE);
        notes.notify(NOTE, new Notification.Builder(app, LATER)
                .setSmallIcon(R.drawable.note)
                .setContentTitle(file.getName() + " is ready")
                .setContentText("Open Yoru to choose where to keep it.")
                .setContentIntent(open)
                .setAutoCancel(true)
                .build());
    }

    private static void findKept(Main main) {
        File[] kept = new File(main.getCacheDir(), LATER).listFiles();
        if (kept == null) {
            return;
        }
        for (File file : kept) {
            if (!WAITS.contains(file) && !file.equals(saves) && !file.getName().equals(gives)) {
                WAITS.add(file);
            }
        }
    }

    static void shown(Main main) {
        main.getSystemService(NotificationManager.class).cancel(NOTE);
        findKept(main);
        if (WAITS.isEmpty() || saves != null) {
            return;
        }
        File file = WAITS.remove();
        Intent ask = new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                .setType(kindOf(file.getName())).putExtra(Intent.EXTRA_TITLE, file.getName());
        try {
            main.startActivityForResult(ask, SAVE);
            saves = file;
        } catch (ActivityNotFoundException err) {
            drop(file);
            Main.say("This device has no app for saving files.");
            shown(main);
        }
    }

    static void answered(Main main, int request, int result, Intent answer) {
        Uri chosen = result == Activity.RESULT_OK && answer != null ? answer.getData() : null;
        Context app = main.getApplicationContext();
        if (request == OPEN && opens) {
            opens = false;
            if (chosen == null) {
                Main.picked("", "");
            } else {
                new Thread(() -> take(app, chosen), "take-file").start();
            }
        } else if (request == SAVE && saves != null) {
            File file = saves;
            saves = null;
            if (chosen == null) {
                drop(file);
            } else {
                gives = file.getName();
                Main.say("Saving " + gives);
                new Thread(() -> give(app, file, chosen), "give-file").start();
            }
            shown(main);
        } else if (request == SAVE && chosen != null) {
            new Thread(() -> takeBack(app, chosen), "take-back").start();
        } else if (request == OPEN && chosen != null) {
            Main.say("Android closed Yoru in between. Choose the file again.");
        }
    }

    private static void takeBack(Context app, Uri chosen) {
        ContentResolver files = app.getContentResolver();
        try (Cursor row = files.query(chosen, new String[] {OpenableColumns.SIZE}, null, null, null)) {
            if (row != null && row.moveToFirst() && !row.isNull(0) && row.getLong(0) == 0) {
                DocumentsContract.deleteDocument(files, chosen);
            }
        } catch (FileNotFoundException | RuntimeException err) {
            Log.w(Main.TAG, "an empty file stays", err);
        }
        Main.say("Android closed Yoru in between, so nothing was saved. Save it again.");
    }

    private static void take(Context app, Uri chosen) {
        File folder = new File(app.getCacheDir(), "incoming");
        File[] old = folder.listFiles();
        if (old != null) {
            for (File file : old) {
                drop(file);
            }
        }
        File to = new File(folder, nameOf(app.getContentResolver(), chosen));
        try {
            if (!folder.isDirectory() && !folder.mkdirs()) {
                throw new IOException("no folder for it");
            }
            try (InputStream from = app.getContentResolver().openInputStream(chosen)) {
                if (from == null) {
                    throw new FileNotFoundException();
                }
                java.nio.file.Files.copy(from, to.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
            }
            Main.picked(to.getPath(), "");
        } catch (IOException | RuntimeException err) {
            Log.w(Main.TAG, "a chosen file", err);
            drop(to);
            Main.picked("", "That file couldn't be read.");
        }
    }

    private static void give(Context app, File file, Uri chosen) {
        try (InputStream from = new FileInputStream(file);
                OutputStream to = app.getContentResolver().openOutputStream(chosen, "wt")) {
            if (to == null) {
                throw new FileNotFoundException();
            }
            from.transferTo(to);
            to.flush();
            Main.say("Saved " + file.getName());
        } catch (IOException | RuntimeException err) {
            Log.w(Main.TAG, "a saved file", err);
            Main.say(file.getName() + " couldn't be saved there.");
        } finally {
            drop(file);
            gives = null;
        }
    }

    static void toGallery(Context app, File file) {
        ContentResolver files = app.getContentResolver();
        Uri made = null;
        try (InputStream from = new FileInputStream(file)) {
            ContentValues row = new ContentValues();
            row.put(MediaStore.MediaColumns.DISPLAY_NAME, file.getName());
            row.put(MediaStore.MediaColumns.MIME_TYPE, kindOf(file.getName()));
            row.put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_PICTURES + "/Yoru");
            row.put(MediaStore.MediaColumns.IS_PENDING, 1);
            made = files.insert(MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY), row);
            if (made == null) {
                throw new FileNotFoundException();
            }
            try (OutputStream to = files.openOutputStream(made)) {
                if (to == null) {
                    throw new FileNotFoundException();
                }
                from.transferTo(to);
            }
            row.clear();
            row.put(MediaStore.MediaColumns.IS_PENDING, 0);
            files.update(made, row, null, null);
            Main.say("Screenshot saved to your gallery");
        } catch (IOException | RuntimeException err) {
            Log.w(Main.TAG, "a screenshot", err);
            if (made != null) {
                files.delete(made, null, null);
            }
            Main.say("The screenshot couldn't be saved.");
        } finally {
            drop(file);
        }
    }

    private static String nameOf(ContentResolver files, Uri chosen) {
        String name = null;
        try (Cursor row = files.query(chosen, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (row != null && row.moveToFirst()) {
                name = row.getString(0);
            }
        } catch (RuntimeException err) {
            Log.w(Main.TAG, "the name of a chosen file", err);
        }
        name = name == null ? "" : name.replaceAll("[\\\\/:*?\"<>|\\p{Cntrl}]", " ").trim();
        if (name.length() > 120) {
            name = name.substring(name.length() - 120);
        }
        return name.isEmpty() || name.startsWith(".") ? "file" + name : name;
    }

    private static String kindOf(String name) {
        int dot = name.lastIndexOf('.');
        String end = dot < 0 ? "" : name.substring(dot + 1).toLowerCase(Locale.ROOT);
        String kind = MimeTypeMap.getSingleton().getMimeTypeFromExtension(end);
        return kind == null ? ANY : kind;
    }

    private static void drop(File file) {
        if (file.exists() && !file.delete()) {
            Log.w(Main.TAG, file.getName() + " stays in the app's own folder");
        }
    }
}
