package app.yoru.phone;

import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.util.Log;

public final class Watcher extends JobService {
    private static final int JOB = 2;
    private static final long EVERY = 30 * 60_000;

    private JobParameters running;

    static void start(Context app) {
        JobScheduler jobs = app.getSystemService(JobScheduler.class);
        if (jobs.getPendingJob(JOB) == null) {
            jobs.schedule(new JobInfo.Builder(JOB, new ComponentName(app, Watcher.class))
                    .setPeriodic(EVERY)
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                    .setRequiresBatteryNotLow(true)
                    .setPersisted(true)
                    .build());
        }
    }

    @Override
    public boolean onStartJob(JobParameters job) {
        if (Main.isVisible() || Alerts.switchedOff(this)) {
            return false;
        }
        Main.prepare(this);
        if (!Main.isReady()) {
            return false;
        }
        running = job;
        new Thread(() -> look(job), "alerts").start();
        return true;
    }

    private void look(JobParameters job) {
        boolean checked = Main.check(true);
        Log.i(Main.TAG, checked ? "looked for new episodes" : "couldn't look for new episodes");
        getMainExecutor().execute(() -> {
            if (running == job) {
                running = null;
                Main.rest(this);
                jobFinished(job, false);
            }
        });
    }

    @Override
    public boolean onStopJob(JobParameters job) {
        running = null;
        return false;
    }
}
