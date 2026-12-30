package app.yoru.phone;

import android.content.Context;
import java.io.File;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.Locale;

final class Episodes {
    private static final String FOLDER = "Episodes";
    private static final String[] KINDS = {".mkv", ".mp4", ".m4v", ".webm"};

    private Episodes() {}

    static List<File> find(Context context) {
        List<File> found = new ArrayList<>();
        for (File folder : folders(context)) {
            folder.mkdirs();
            File[] files = folder.listFiles(Episodes::isVideo);
            if (files != null) {
                found.addAll(List.of(files));
            }
        }
        found.sort(Comparator.comparing(File::getName, String.CASE_INSENSITIVE_ORDER));
        return found;
    }

    static File shared(Context context) {
        List<File> folders = folders(context);
        return folders.isEmpty() ? new File(FOLDER) : folders.get(0);
    }

    static String title(File file) {
        String name = file.getName();
        int dot = name.lastIndexOf('.');
        return dot > 0 ? name.substring(0, dot) : name;
    }

    @SuppressWarnings("deprecation")
    private static List<File> folders(Context context) {
        List<File> folders = new ArrayList<>();
        File[] shared = context.getExternalMediaDirs();
        if (shared.length > 0 && shared[0] != null) {
            folders.add(new File(shared[0], FOLDER));
        }
        File own = context.getExternalFilesDir(FOLDER);
        if (own != null) {
            folders.add(own);
        }
        return folders;
    }

    private static boolean isVideo(File file) {
        String name = file.getName().toLowerCase(Locale.ROOT);
        if (name.startsWith(".") || !file.isFile()) {
            return false;
        }
        for (String kind : KINDS) {
            if (name.endsWith(kind)) {
                return true;
            }
        }
        return false;
    }
}
