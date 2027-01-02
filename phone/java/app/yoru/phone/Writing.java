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
    private static final String HIDDEN = "\u2022";

    private final View view;
    private final InputMethodManager keyboard;
    private final Editable words = Editable.Factory.getInstance().newEditable("");
    private boolean open;
    private boolean secret;
    private int toldStart;
    private int toldEnd;

    Writing(View view) {
        this.view = view;
        keyboard = view.getContext().getSystemService(InputMethodManager.class);
    }

    boolean isOpen() {
        return open;
    }

    void field(boolean there, String text, int from, int to, boolean secret) {
        if (!there) {
            if (open) {
                open = false;
                keyboard.hideSoftInputFromWindow(view.getWindowToken(), 0);
                keyboard.restartInput(view);
            }
            return;
        }
        boolean changed = this.secret != secret;
        this.secret = secret;
        if (!words.toString().equals(text)) {
            changed = true;
            BaseInputConnection.removeComposingSpans(words);
            words.replace(0, words.length(), text);
        }
        toldStart = Math.max(0, Math.min(from, words.length()));
        toldEnd = Math.max(0, Math.min(to, words.length()));
        boolean moved = Selection.getSelectionStart(words) != toldStart || Selection.getSelectionEnd(words) != toldEnd;
        Selection.setSelection(words, toldStart, toldEnd);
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
        about.inputType = InputType.TYPE_CLASS_TEXT | (secret ? InputType.TYPE_TEXT_VARIATION_PASSWORD : 0);
        about.imeOptions = DONE | (secret ? EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING : 0);
        about.initialSelStart = Selection.getSelectionStart(words);
        about.initialSelEnd = Selection.getSelectionEnd(words);
        about.setInitialSurroundingText(words);
        return new Line();
    }

    private void send(String before) {
        String now = words.toString();
        int start = Math.max(0, Selection.getSelectionStart(words));
        int end = Math.max(0, Selection.getSelectionEnd(words));
        if (!before.equals(now)) {
            int most = Math.min(before.length(), now.length());
            int front = Math.min(most, Math.min(start, end));
            int same = 0;
            while (same < front && before.charAt(same) == now.charAt(same)) {
                same++;
            }
            if (same > 0 && Character.isHighSurrogate(now.charAt(same - 1))) {
                same--;
            }
            int rest = 0;
            while (rest < most - same
                    && before.charAt(before.length() - 1 - rest) == now.charAt(now.length() - 1 - rest)) {
                rest++;
            }
            if (rest > 0 && Character.isLowSurrogate(now.charAt(now.length() - rest))) {
                rest--;
            }
            String added = now.substring(same, now.length() - rest);
            int shown = added.length();
            if (secret) {
                shown = added.codePointCount(0, added.length());
                words.replace(same, now.length() - rest, HIDDEN.repeat(shown));
                start = Math.min(start, words.length());
                end = Math.min(end, words.length());
                Selection.setSelection(words, start, end);
            }
            Main.write(same, before.length() - rest, added, words.toString(), start, end);
            toldStart = same + shown;
            toldEnd = toldStart;
        }
        if (start != toldStart || end != toldEnd) {
            Main.select(start, end);
            toldStart = start;
            toldEnd = end;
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
        public boolean setSelection(int start, int end) {
            begin();
            boolean done = super.setSelection(start, end);
            finish();
            return done;
        }

        @Override
        public boolean performContextMenuAction(int action) {
            if (action == android.R.id.selectAll) {
                Keys.tap("a", Keys.CONTROL);
            } else if (action == android.R.id.copy) {
                Keys.tap("c", Keys.CONTROL);
            } else if (action == android.R.id.cut) {
                Keys.tap("x", Keys.CONTROL);
            } else if (action == android.R.id.paste || action == android.R.id.pasteAsPlainText) {
                Keys.tap("v", Keys.CONTROL);
            } else {
                return super.performContextMenuAction(action);
            }
            return true;
        }

        @Override
        public boolean performEditorAction(int action) {
            Keys.tap("enter", 0);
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
