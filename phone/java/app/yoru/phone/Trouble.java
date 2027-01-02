package app.yoru.phone;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.os.Build;
import android.os.Bundle;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

public final class Trouble extends Activity {
    private static final String WORDS = "words";
    private static final int PAGE = Color.rgb(11, 12, 16);
    private static final int CARD = Color.rgb(23, 25, 33);
    private static final int TEXT = Color.rgb(214, 219, 230);
    private static final int QUIET = Color.rgb(151, 159, 179);
    private static final int TOUCH = Color.argb(60, 128, 128, 128);
    private static final int WIDEST = 480;

    static void open(Activity from, String words) {
        from.startActivity(new Intent(from, Trouble.class).putExtra(WORDS, words));
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        String details = details();
        LinearLayout all = new LinearLayout(this);
        all.setOrientation(LinearLayout.VERTICAL);
        all.setPadding(points(24), points(24), points(24), points(24));
        all.addView(words("Yoru couldn't start", 22, TEXT, true));
        all.addView(words("Try again. If it happens again, copy the details so it can be fixed.", 16, QUIET, false),
                under(8));
        TextView shown = words(details, 13, QUIET, false);
        shown.setTypeface(Typeface.MONOSPACE);
        shown.setTextIsSelectable(true);
        shown.setPadding(points(16), points(16), points(16), points(16));
        shown.setBackground(round(CARD));
        all.addView(shown, under(20));
        all.addView(button("Try again", TEXT, PAGE, view -> Main.again(getApplicationContext())), under(20));
        all.addView(button("Copy details", CARD, TEXT, view -> copy(details)), under(12));

        LinearLayout middle = new LinearLayout(this);
        middle.setGravity(Gravity.CENTER);
        int wide = Math.min(getResources().getDisplayMetrics().widthPixels, points(WIDEST));
        middle.addView(all, new LinearLayout.LayoutParams(wide, LinearLayout.LayoutParams.WRAP_CONTENT));
        ScrollView page = new ScrollView(this);
        page.setFillViewport(true);
        page.setBackgroundColor(PAGE);
        page.addView(middle);
        page.setOnApplyWindowInsetsListener((view, insets) -> {
            Insets edge = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            view.setPadding(edge.left, edge.top, edge.right, edge.bottom);
            return WindowInsets.CONSUMED;
        });
        setContentView(page);
    }

    private String details() {
        String version = "";
        try {
            version = getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
        } catch (PackageManager.NameNotFoundException err) {
            version = "of an unknown version";
        }
        return "Yoru " + version + ", Android " + Build.VERSION.RELEASE + ", " + Build.MANUFACTURER + " " + Build.MODEL
                + "\n\n" + getIntent().getStringExtra(WORDS);
    }

    private void copy(String details) {
        getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("Yoru", details));
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            Toast.makeText(this, "Copied", Toast.LENGTH_SHORT).show();
        }
    }

    private TextView words(String text, int size, int colour, boolean heading) {
        TextView view = new TextView(this);
        view.setText(text);
        view.setTextColor(colour);
        view.setTextSize(TypedValue.COMPLEX_UNIT_SP, size);
        view.setAccessibilityHeading(heading);
        if (heading) {
            view.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        }
        return view;
    }

    private Button button(String text, int behind, int colour, View.OnClickListener press) {
        Button button = new Button(this);
        button.setText(text);
        button.setAllCaps(false);
        button.setTextColor(colour);
        button.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        button.setMinHeight(points(48));
        button.setStateListAnimator(null);
        button.setBackground(new RippleDrawable(ColorStateList.valueOf(TOUCH), round(behind), null));
        button.setOnClickListener(press);
        return button;
    }

    private GradientDrawable round(int colour) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(colour);
        shape.setCornerRadius(points(14));
        return shape;
    }

    private LinearLayout.LayoutParams under(int room) {
        LinearLayout.LayoutParams place = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        place.topMargin = points(room);
        return place;
    }

    private int points(int size) {
        return Math.round(size * getResources().getDisplayMetrics().density);
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        if (isFinishing()) {
            Runtime.getRuntime().exit(0);
        }
    }
}
