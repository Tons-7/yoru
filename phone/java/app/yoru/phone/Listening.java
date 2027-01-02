package app.yoru.phone;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import java.util.Arrays;

final class Listening {
    private static final long CAN = PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE
            | PlaybackState.ACTION_PLAY_PAUSE | PlaybackState.ACTION_SEEK_TO | PlaybackState.ACTION_REWIND
            | PlaybackState.ACTION_FAST_FORWARD;

    private final Context app;
    private final AudioManager sound;
    private final AudioFocusRequest wish;
    private final MediaSession session;
    private final BroadcastReceiver unplugged = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            Main.run(false);
        }
    };

    private boolean shown;
    private boolean elsewhere;
    private boolean playing;
    private boolean ours;
    private boolean again;
    private byte[] painted;
    private Bitmap picture;

    Listening(Context app) {
        this.app = app;
        sound = app.getSystemService(AudioManager.class);
        wish = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                        .build())
                .setOnAudioFocusChangeListener(this::changed)
                .build();
        session = new MediaSession(app, "Yoru");
        session.setCallback(new Buttons());
    }

    void setShown(boolean shown) {
        this.shown = shown;
    }

    void tell(boolean open, boolean playing, boolean elsewhere, long at, long length, float speed, String title,
            String show, boolean previous, boolean next, byte[] cover) {
        this.elsewhere = open && elsewhere;
        boolean heard = playing && !elsewhere;
        if (heard != this.playing) {
            this.playing = heard;
            if (heard) {
                app.registerReceiver(unplugged, new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY));
            } else {
                app.unregisterReceiver(unplugged);
            }
        }
        if (heard) {
            again = false;
            ask();
        } else if (!open || elsewhere) {
            letGo();
        }
        paint(cover);
        int now = !open ? PlaybackState.STATE_NONE
                : !playing ? PlaybackState.STATE_PAUSED
                : PlaybackState.STATE_PLAYING;
        session.setPlaybackState(new PlaybackState.Builder()
                .setActions(CAN | (previous ? PlaybackState.ACTION_SKIP_TO_PREVIOUS : 0)
                        | (next ? PlaybackState.ACTION_SKIP_TO_NEXT : 0))
                .setState(now, at, playing ? speed : 0f)
                .build());
        MediaMetadata.Builder about = new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, title)
                .putString(MediaMetadata.METADATA_KEY_ARTIST, show)
                .putLong(MediaMetadata.METADATA_KEY_DURATION, length);
        if (picture != null) {
            about.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, picture);
        }
        session.setMetadata(about.build());
        session.setActive(open);
    }

    private void paint(byte[] cover) {
        if (Arrays.equals(cover, painted)) {
            return;
        }
        painted = cover;
        picture = cover == null ? null : BitmapFactory.decodeByteArray(cover, 0, cover.length);
    }

    private void ask() {
        if (ours) {
            return;
        }
        ours = sound.requestAudioFocus(wish) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
        if (!ours) {
            Main.run(false);
            Main.say("Another app is using the sound.");
        }
    }

    private void letGo() {
        again = false;
        if (ours) {
            ours = false;
            sound.abandonAudioFocusRequest(wish);
        }
    }

    private void changed(int change) {
        switch (change) {
            case AudioManager.AUDIOFOCUS_GAIN:
                ours = true;
                if (again && shown) {
                    Main.run(true);
                }
                again = false;
                break;
            case AudioManager.AUDIOFOCUS_LOSS:
                Main.run(false);
                letGo();
                break;
            case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT:
                again = playing;
                ours = false;
                Main.run(false);
                break;
            default:
                break;
        }
    }

    private final class Buttons extends MediaSession.Callback {
        @Override
        public void onPlay() {
            if (shown || elsewhere) {
                Main.run(true);
            }
        }

        @Override
        public void onPause() {
            Main.run(false);
        }

        @Override
        public void onSeekTo(long to) {
            Main.seek(to);
        }

        @Override
        public void onSkipToNext() {
            Main.press(Main.NEXT_KEY);
        }

        @Override
        public void onSkipToPrevious() {
            Main.press(Main.PREVIOUS_KEY);
        }

        @Override
        public void onRewind() {
            Main.press(Main.BACK_KEY);
        }

        @Override
        public void onFastForward() {
            Main.press(Main.FORWARD_KEY);
        }
    }
}
