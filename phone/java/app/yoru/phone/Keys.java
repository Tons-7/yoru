package app.yoru.phone;

import android.view.KeyCharacterMap;
import android.view.KeyEvent;

final class Keys {
    private static final int SHIFT = 1;
    static final int CONTROL = 2;
    private static final int ALT = 4;
    private static final int REPEATED = 8;
    private static final int RELEASED = 16;

    private Keys() {}

    static boolean press(KeyEvent event) {
        String name = name(event);
        if (name.isEmpty()) {
            return false;
        }
        int held = (event.isShiftPressed() ? SHIFT : 0) | (event.isCtrlPressed() ? CONTROL : 0)
                | (event.isAltPressed() ? ALT : 0);
        if (event.getAction() == KeyEvent.ACTION_DOWN) {
            Main.key(name, letter(event), held | (event.getRepeatCount() > 0 ? REPEATED : 0));
        } else if (event.getAction() == KeyEvent.ACTION_UP) {
            Main.key(name, "", held | RELEASED);
        }
        return true;
    }

    static void tap(String name, int held) {
        Main.key(name, "", held);
        Main.key(name, "", held | RELEASED);
    }

    private static String letter(KeyEvent event) {
        int code = event.getUnicodeChar();
        boolean plain = code >= ' ' && (code & KeyCharacterMap.COMBINING_ACCENT) == 0 && !event.isCtrlPressed();
        return plain ? new String(Character.toChars(code)) : "";
    }

    private static String name(KeyEvent event) {
        switch (event.getKeyCode()) {
            case KeyEvent.KEYCODE_DEL:
                return "backspace";
            case KeyEvent.KEYCODE_FORWARD_DEL:
                return "delete";
            case KeyEvent.KEYCODE_ENTER:
            case KeyEvent.KEYCODE_NUMPAD_ENTER:
            case KeyEvent.KEYCODE_DPAD_CENTER:
                return "enter";
            case KeyEvent.KEYCODE_ESCAPE:
                return "escape";
            case KeyEvent.KEYCODE_TAB:
                return "tab";
            case KeyEvent.KEYCODE_SPACE:
                return "space";
            case KeyEvent.KEYCODE_DPAD_LEFT:
                return "left";
            case KeyEvent.KEYCODE_DPAD_RIGHT:
                return "right";
            case KeyEvent.KEYCODE_DPAD_UP:
                return "up";
            case KeyEvent.KEYCODE_DPAD_DOWN:
                return "down";
            case KeyEvent.KEYCODE_MOVE_HOME:
                return "home";
            case KeyEvent.KEYCODE_MOVE_END:
                return "end";
            case KeyEvent.KEYCODE_PAGE_UP:
                return "pageup";
            case KeyEvent.KEYCODE_PAGE_DOWN:
                return "pagedown";
            default:
                int code = event.getUnicodeChar(0);
                boolean known = code > ' ' && (code & KeyCharacterMap.COMBINING_ACCENT) == 0;
                return known ? new String(Character.toChars(code)) : "";
        }
    }
}
