package app.yoru.phone;

import android.annotation.SuppressLint;
import android.content.Context;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;

@SuppressLint("ViewConstructor")
final class Layer extends SurfaceView implements SurfaceHolder.Callback {
    private static final int DOWN = 0;
    private static final int MOVE = 1;
    private static final int UP = 2;
    private static final int CANCEL = 3;
    private static final int CONTROLS = 2;
    private static final Layer[] OWNERS = new Layer[CONTROLS + 1];

    private final int layer;
    private final Writing writing;

    Layer(Context context, int layer) {
        super(context);
        this.layer = layer;
        writing = new Writing(this);
        getHolder().addCallback(this);
        if (layer == CONTROLS && Main.isApp()) {
            setFocusable(true);
            setFocusableInTouchMode(true);
            setDefaultFocusHighlightEnabled(false);
        }
    }

    Writing writing() {
        return writing;
    }

    @Override
    public boolean onCheckIsTextEditor() {
        return writing.isOpen();
    }

    @Override
    public InputConnection onCreateInputConnection(EditorInfo about) {
        return writing.connect(about);
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {}

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        OWNERS[layer] = this;
        if (layer == CONTROLS) {
            Under.follow(getSurfaceControl());
        }
        Main.surface(layer, holder.getSurface(), width, height, getResources().getDisplayMetrics().density);
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        if (OWNERS[layer] == this) {
            OWNERS[layer] = null;
            Main.surfaceGone(layer);
        }
    }

    @SuppressLint("ClickableViewAccessibility")
    @Override
    public boolean onTouchEvent(MotionEvent event) {
        if (layer != CONTROLS) {
            return false;
        }
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
            case MotionEvent.ACTION_POINTER_DOWN:
                send(DOWN, event, event.getActionIndex());
                break;
            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_POINTER_UP:
                send(UP, event, event.getActionIndex());
                break;
            case MotionEvent.ACTION_MOVE:
                sendAll(MOVE, event);
                break;
            case MotionEvent.ACTION_CANCEL:
                sendAll(CANCEL, event);
                break;
            default:
                return false;
        }
        return true;
    }

    private static void sendAll(int action, MotionEvent event) {
        for (int index = 0; index < event.getPointerCount(); index++) {
            send(action, event, index);
        }
    }

    private static void send(int action, MotionEvent event, int index) {
        Main.touch(action, event.getPointerId(index), event.getX(index), event.getY(index), event.getEventTime());
    }
}
