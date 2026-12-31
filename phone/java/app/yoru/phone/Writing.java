package app.yoru.phone;

import android.text.Editable;
import android.text.InputType;
import android.text.Selection;
import android.view.KeyEvent;
import android.view.View;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;

final class Writing {
    private static final int DONE = EditorInfo.IME_ACTION_DONE | EditorInfo.IME_FLAG_NO_EXTRACT_UI
            | EditorInfo.IME_FLAG_NO_FULLSCREEN;

    private final View view;
    private final InputMethodManager keyboard;
    private final Editable words = Editable.Factory.getInstance().newEditable("");
    private boolean open;

    Writing(View view) {
        this.view = view;
        keyboard = view.getContext().getSystemService(InputMethodManager.class);
    }

    boolean isOpen() {
        return open;
    }

    void field(boolean there, String text, int from, int to) {
        if (!there) {
            if (open) {
                open = false;
                keyboard.hideSoftInputFromWindow(view.getWindowToken(), 0);
                keyboard.restartInput(view);
            }
            return;
        }
        boolean changed = !words.toString().equals(text);
        if (changed) {
            BaseInputConnection.removeComposingSpans(words);
            words.replace(0, words.length(), text);
        }
        int start = Math.max(0, Math.min(from, words.length()));
        int end = Math.max(0, Math.min(to, words.length()));
        boolean moved = Selection.getSelectionStart(words) != start || Selection.getSelectionEnd(words) != end;
        Selection.setSelection(words, start, end);
        if (!open) {
            open = true;
            view.requestFocus();
            keyboard.restartInput(view);
            view.post(this::raise);
        } else if (changed) {
            keyboard.restartInput(view);
        } else if (moved) {
            tell();
        }
    }

    void raise() {
        if (open) {
            keyboard.showSoftInput(view, 0);
        }
    }

    private void tell() {
        keyboard.updateSelection(view, Selection.getSelectionStart(words), Selection.getSelectionEnd(words),
                BaseInputConnection.getComposingSpanStart(words), BaseInputConnection.getComposingSpanEnd(words));
    }

    InputConnection connect(EditorInfo about) {
        if (!open) {
            return null;
        }
        about.inputType = InputType.TYPE_CLASS_TEXT;
        about.imeOptions = DONE;
        about.initialSelStart = Selection.getSelectionStart(words);
        about.initialSelEnd = Selection.getSelectionEnd(words);
        about.setInitialSurroundingText(words);
        return new Line();
    }

    private void send(String before) {
        String now = words.toString();
        int same = 0;
        int most = Math.min(before.length(), now.length());
        while (same < most && before.charAt(same) == now.charAt(same)) {
            same++;
        }
        int end = 0;
        while (end < most - same
                && before.charAt(before.length() - 1 - end) == now.charAt(now.length() - 1 - end)) {
            end++;
        }
        if (!before.equals(now)) {
            Main.write(same, before.length() - end, now.substring(same, now.length() - end), now,
                    Selection.getSelectionStart(words), Selection.getSelectionEnd(words));
        }
        tell();
    }

    private final class Line extends BaseInputConnection {
        private String before = "";
        private int depth;

        Line() {
            super(view, true);
        }

        @Override
        public Editable getEditable() {
            return words;
        }

        private void begin() {
            if (depth++ == 0) {
                before = words.toString();
            }
        }

        private void finish() {
            if (--depth == 0) {
                send(before);
            }
        }

        @Override
        public boolean beginBatchEdit() {
            begin();
            return true;
        }

        @Override
        public boolean endBatchEdit() {
            if (depth > 0) {
                finish();
            }
            return depth > 0;
        }

        @Override
        public boolean commitText(CharSequence text, int caret) {
            begin();
            boolean done = super.commitText(text.toString().replace('\n', ' '), caret);
            finish();
            return done;
        }

        @Override
        public boolean setComposingText(CharSequence text, int caret) {
            begin();
            boolean done = super.setComposingText(text, caret);
            finish();
            return done;
        }

        @Override
        public boolean finishComposingText() {
            begin();
            boolean done = super.finishComposingText();
            finish();
            return done;
        }

        @Override
        public boolean deleteSurroundingText(int left, int right) {
            begin();
            boolean done = super.deleteSurroundingText(left, right);
            finish();
            return done;
        }

        @Override
        public boolean performEditorAction(int action) {
            Main.key("enter", "", 0);
            return true;
        }

        @Override
        public boolean sendKeyEvent(KeyEvent event) {
            Keys.press(event);
            return true;
        }

        @Override
        public void closeConnection() {
            super.closeConnection();
            depth = 0;
        }
    }
}
