package app.yoru.phone;

import android.content.Context;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;

final class Fonts {
    private static final String FROM = "fonts";

    private Fonts() {}

    static void copy(Context context, File folder) throws IOException {
        Files.createDirectories(folder.toPath());
        String[] names = context.getAssets().list(FROM);
        if (names == null) {
            return;
        }
        for (String name : names) {
            File place = new File(folder, name);
            try (InputStream from = context.getAssets().open(FROM + "/" + name)) {
                if (place.length() == from.available()) {
                    continue;
                }
                File part = new File(folder, name + ".part");
                Files.copy(from, part.toPath(), StandardCopyOption.REPLACE_EXISTING);
                Files.move(part.toPath(), place.toPath(), StandardCopyOption.REPLACE_EXISTING);
            }
        }
    }
}
