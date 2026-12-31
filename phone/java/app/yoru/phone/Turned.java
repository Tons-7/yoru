package app.yoru.phone;

import android.app.Activity;
import android.content.pm.ActivityInfo;
import android.provider.Settings;
import android.view.OrientationEventListener;

final class Turned extends OrientationEventListener {
    private static final int FREE = 0;
    private static final int UPRIGHT = 1;
    private static final int NEAR = 25;

    private final Activity main;
    private int wanted = FREE;

    Turned(Activity main) {
        super(main);
        this.main = main;
    }

    void ask(int way) {
        wanted = way;
        if (way == FREE) {
            disable();
            main.setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_FULL_USER);
            return;
        }
        main.setRequestedOrientation(way == UPRIGHT
                ? ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
                : ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE);
        if (canDetectOrientation()) {
            enable();
        }
    }

    @Override
    public void onOrientationChanged(int degrees) {
        if (degrees == ORIENTATION_UNKNOWN || wanted == FREE) {
            return;
        }
        int off = degrees % 180;
        boolean there = wanted == UPRIGHT ? off <= NEAR || off >= 180 - NEAR : Math.abs(off - 90) <= NEAR;
        if (there && follows()) {
            ask(FREE);
        }
    }

    private boolean follows() {
        return Settings.System.getInt(main.getContentResolver(), Settings.System.ACCELEROMETER_ROTATION, 0) == 1;
    }
}
