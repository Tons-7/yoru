package app.yoru.phone;

import android.app.Notification;
import android.app.NotificationManager;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Log;

public final class Fetcher extends JobService {
    private static final int JOB = 1;
    private static final int NOTE = 3;
    private static final int WAITS = 9;
    private static final long LOOK_AGAIN = 3_000;

    private Run running;

    static boolean start(Context app, Downloads now) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            return false;
        }
        JobInfo job = new JobInfo.Builder(JOB, new ComponentName(app, Fetcher.class))
                .setUserInitiated(true)
                .setRequiredNetworkType(now.anywhere ? JobInfo.NETWORK_TYPE_ANY : JobInfo.NETWORK_TYPE_UNMETERED)
                .build();
        boolean taken = app.getSystemService(JobScheduler.class).schedule(job) == JobScheduler.RESULT_SUCCESS;
        Log.i(Main.TAG, taken ? "downloads go on as a job" : "Android refused the download job");
        return taken;
    }

    static void later(Context app) {
        JobInfo job = new JobInfo.Builder(JOB, new ComponentName(app, Fetcher.class))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED)
                .build();
        if (app.getSystemService(JobScheduler.class).schedule(job) == JobScheduler.RESULT_SUCCESS) {
            Log.i(Main.TAG, "downloads wait for Wi-Fi as a job");
            app.getSystemService(NotificationManager.class).notify(NOTE, Downloads.waiting(app));
        } else {
            Log.w(Main.TAG, "Android refused the job that waits for Wi-Fi");
        }
    }

    static void tellWaiting(Context app) {
        app.getSystemService(NotificationManager.class).notify(WAITS, Downloads.waiting(app));
    }

    static void stop(Context app) {
        app.getSystemService(JobScheduler.class).cancel(JOB);
        NotificationManager notes = app.getSystemService(NotificationManager.class);
        notes.cancel(NOTE);
        notes.cancel(WAITS);
    }

    private void tell(JobParameters job, Notification note) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            setNotification(job, NOTE, note, JOB_END_NOTIFICATION_POLICY_REMOVE);
        } else {
            getSystemService(NotificationManager.class).notify(NOTE, note);
        }
    }

    private void ended(boolean forWifi) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            if (forWifi) {
                tellWaiting(this);
            }
            return;
        }
        NotificationManager notes = getSystemService(NotificationManager.class);
        if (forWifi) {
            notes.notify(NOTE, Downloads.waiting(this));
        } else {
            notes.cancel(NOTE);
        }
    }

    static boolean waits(Context app) {
        return app.getSystemService(JobScheduler.class).getPendingJob(JOB) != null;
    }

    @Override
    public boolean onStartJob(JobParameters job) {
        Log.i(Main.TAG, "download job started");
        getSystemService(NotificationManager.class).cancel(WAITS);
        tell(job, Downloads.started(this));
        Main.prepare(this);
        if (!Main.isReady()) {
            ended(false);
            return false;
        }
        running = new Run(job);
        return true;
    }

    @Override
    public boolean onStopJob(JobParameters job) {
        Log.i(Main.TAG, "Android stopped the download job, reason " + job.getStopReason());
        if (running != null) {
            running.leave();
        }
        ended(job.getStopReason() == JobParameters.STOP_REASON_CONSTRAINT_CONNECTIVITY);
        return job.getStopReason() != JobParameters.STOP_REASON_USER;
    }

    private final class Run {
        private final JobParameters job;
        private final HandlerThread thread = new HandlerThread("downloads");
        private final Downloads.Quiet quiet = new Downloads.Quiet();
        private final Handler looks;

        Run(JobParameters job) {
            this.job = job;
            thread.start();
            looks = new Handler(thread.getLooper());
            looks.post(this::serve);
        }

        private void serve() {
            if (Main.serve()) {
                look();
            } else {
                getMainExecutor().execute(() -> end(true, false));
            }
        }

        private void look() {
            Downloads now = Downloads.look();
            boolean over = quiet.lasts(now);
            getMainExecutor().execute(() -> {
                if (over) {
                    if (running == this && !now.over() && !now.waits()) {
                        Keeper.tellPaused(Fetcher.this);
                    }
                    end(now.waits(), now.waits());
                } else if (running == this) {
                    tell(job, now.note(Fetcher.this));
                }
            });
            if (!over) {
                looks.postDelayed(this::look, LOOK_AGAIN);
            }
        }

        private void end(boolean again, boolean forWifi) {
            if (running == this) {
                Log.i(Main.TAG, "download job is over");
                leave();
                ended(forWifi);
                jobFinished(job, again);
            }
        }

        void leave() {
            running = null;
            thread.quit();
        }
    }
}
