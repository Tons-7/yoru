package app.yoru.phone;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;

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
    private boolean playing;
    private boolean ours;
    private boolean again;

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

    void tell(boolean open, boolean playing, boolean waiting, long at, long length, String title) {
        if (playing != this.playing) {
            this.playing = playing;
            if (playing) {
                app.registerReceiver(unplugged, new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY));
            } else {
                app.unregisterReceiver(unplugged);
            }
        }
        if (playing) {
            again = false;
            ask();
        } else if (!open) {
            letGo();
        }
        show(open, playing, waiting, at, length, title);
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

    private void show(boolean open, boolean playing, boolean waiting, long at, long length, String title) {
        int now = !open ? PlaybackState.STATE_NONE
                : !playing ? PlaybackState.STATE_PAUSED
                : waiting ? PlaybackState.STATE_BUFFERING
                : PlaybackState.STATE_PLAYING;
        session.setPlaybackState(new PlaybackState.Builder()
                .setActions(CAN)
                .setState(now, at, playing && !waiting ? 1f : 0f)
                .build());
        session.setMetadata(new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, title)
                .putLong(MediaMetadata.METADATA_KEY_DURATION, length)
                .build());
        session.setActive(open);
    }

    private final class Buttons extends MediaSession.Callback {
        @Override
        public void onPlay() {
            if (shown) {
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
        public void onRewind() {
            Main.press(Main.BACK_KEY);
        }

        @Override
        public void onFastForward() {
            Main.press(Main.FORWARD_KEY);
        }
    }
}
