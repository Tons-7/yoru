use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use super::shows::Done;
use super::{Client, Reply, Route};

const BACKUP_BEGINS_WITHIN: Duration = Duration::from_secs(900);

words! {
    InstallStage {
        Resolving = "resolving",
        Downloading = "downloading",
        Extracting = "extracting",
        Done = "done",
        Failed = "failed",
    }

    UpdateStage {
        Idle = "idle",
        Downloading = "downloading",
        Verifying = "verifying",
        Ready = "ready",
        Restarting = "restarting",
        Failed = "failed",
    }

    Place { Data = "data", Cache = "cache", Programs = "bin", Config = "config", Library = "library" }
}

shapes! {
    Health { ok: bool, settings: i64, anilist: bool, version: String, up: Option<f64> }

    Component {
        name: String,
        label: String,
        purpose: String,
        size: String,
        required: bool,
        role: String,
        present: bool,
        version: String,
        latest: String,
        needs: String,
        manual: String,
        system: bool,
        problem: String,
    }

    Install {
        component: String,
        stage: InstallStage,
        version: String,
        bytes: i64,
        total: i64,
        error: String,
        unchecked: bool,
    }

    GpuVideo {
        upscale: String,
        vlc: bool,
        rtx: bool,
        hdr: bool,
        upscale_off: bool,
        hdr_off: bool,
        rtx_second: bool,
    }

    Setup {
        components: Vec<Component>,
        ready: bool,
        indexers: i64,
        bad_indexers: Vec<String>,
        default_data_dir: String,
        config_path: String,
        data_dir: String,
        stray_config: String,
        unknown_config: Vec<String>,
        vlc: String,
        vlc_upscale: bool,
        #[serde(rename = "vlcHDR")]
        vlc_hdr: bool,
        gpu_video: GpuVideo,
        temporary: bool,
        synced: bool,
        tls_problem: String,
        bin_dir: String,
        cache_dir: String,
        cache_budget: i64,
        library_paths: Vec<String>,
        library_folders: i64,
        progress: Vec<Install>,
        encoder: String,
        tone_mapper: String,
        formats: Vec<String>,
        encoder_resting: bool,
    }

    Moved { data_dir: String, copied: bool, restart: bool, same: bool }

    Smooth { ready: bool, version: String, wanted: String, can_install: bool, progress: Option<Install> }

    Latest { version: String, url: String, notes: String }

    Notes { version: String, notes: String, published: String }

    Update {
        current: String,
        latest: Option<Latest>,
        available: bool,
        checked_at: String,
        check_error: String,
        stage: UpdateStage,
        bytes: i64,
        total: i64,
        error: String,
        staged: String,
        pending: Vec<Notes>,
        whats_new: Vec<Notes>,
        updated_from: String,
        auto: bool,
        busy: Vec<String>,
        fixed: bool,
        by_link: bool,
    }

    Since { current: String, updated_from: String }

    OldWindow { values: std::collections::BTreeMap<String, String>, problem: bool }

    Job {
        name: String,
        every: String,
        running: bool,
        last_run: String,
        last_ok: String,
        next_run: String,
        runs: i64,
        failures: i64,
        last_error: String,
        took: String,
    }

    Elsewhere { device: String, title: String, episode: i64 }

    Activity { watching: Vec<Elsewhere>, guests: i64 }

    StartMenu { on: bool, other: String }

    Startup { on: bool, tray: bool, awake_problem: String, other: String, start_menu: Option<StartMenu> }

    Restored { restart: bool }
}

impl Update {
    pub fn changing(&self) -> bool {
        matches!(self.stage, UpdateStage::Downloading | UpdateStage::Verifying | UpdateStage::Restarting)
    }
}

impl Client {
    pub fn health(&self) -> Reply<Health> {
        self.within(5).once().get("/api/health")
    }

    pub fn setup(&self) -> Reply<Setup> {
        self.get("/api/setup")
    }

    pub fn install(&self, component: &str) -> Reply<()> {
        self.poke::<Done>(format!("/api/setup/install/{component}")).map(|_| ())
    }

    pub fn move_data(&self, path: &str, use_existing: bool) -> Reply<Moved> {
        self.within(900).post("/api/setup/data-dir", json!({ "path": path, "useExisting": use_existing }))
    }

    pub fn show_folder(&self, place: Place, path: &str) -> Reply<()> {
        self.post::<Done>("/api/setup/show", json!({ "which": place, "path": path })).map(|_| ())
    }

    pub fn can_pick_folder(&self) -> Reply<bool> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            available: bool,
        }
        Ok(self.get::<Told>("/api/setup/pick")?.available)
    }

    pub fn pick_folder(&self, title: &str, start: &str) -> Reply<Option<String>> {
        #[derive(Deserialize)]
        struct Told {
            path: Option<String>,
        }
        let body = json!({ "title": title, "start": start });
        Ok(self.within(3600).post::<Told>("/api/setup/pick", body)?.path)
    }

    pub fn smooth(&self) -> Reply<Smooth> {
        self.get("/api/smooth")
    }

    pub fn update(&self) -> Reply<Update> {
        self.within(15).get("/api/update")
    }

    pub fn old_window(&self) -> Reply<OldWindow> {
        self.within(15).get("/api/old-window")
    }

    pub fn updated_since(&self) -> Reply<Since> {
        self.within(15).get("/api/update/since")
    }

    pub fn check_update(&self) -> Reply<Update> {
        self.within(60).poke("/api/update/check")
    }

    pub fn download_update(&self) -> Reply<Update> {
        self.poke("/api/update/download")
    }

    pub fn restart_into_update(&self) -> Reply<Update> {
        self.within(120).poke("/api/update/restart")
    }

    pub fn jobs(&self) -> Reply<Vec<Job>> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            jobs: Vec<Job>,
        }
        Ok(self.get::<Told>("/api/jobs")?.jobs)
    }

    pub fn run_job(&self, name: &str) -> Reply<()> {
        self.poke::<serde_json::Value>(format!("/api/jobs/{name}")).map(|_| ())
    }

    pub fn activity(&self) -> Reply<Activity> {
        self.get("/api/app/activity")
    }

    pub fn startup(&self) -> Reply<Startup> {
        self.get("/api/app/startup")
    }

    pub fn set_startup(&self, on: bool) -> Reply<Startup> {
        self.post("/api/app/startup", json!({ "on": on }))
    }

    pub fn set_start_menu(&self, on: bool) -> Reply<Startup> {
        self.post("/api/app/start-menu", json!({ "on": on }))
    }

    pub fn exit(&self) -> Reply<()> {
        self.poke::<Done>("/api/app/exit").map(|_| ())
    }

    pub fn app_closed(&self) -> Reply<()> {
        self.within(2).once().poke::<serde_json::Value>("/api/app/closed").map(|_| ())
    }

    pub fn show_window(&self) -> Reply<()> {
        self.poke::<Done>("/api/app/show").map(|_| ())
    }

    pub fn open_in_browser(&self, url: &str) -> Reply<()> {
        self.post::<Done>("/api/open-link", json!({ "url": url })).map(|_| ())
    }

    pub fn log(&self) -> Reply<String> {
        self.within(60).text("/api/log")
    }

    pub fn show_log(&self) -> Reply<()> {
        self.poke::<Done>("/api/log/folder").map(|_| ())
    }

    pub fn report_crash(&self, message: &str, stack: &str, place: &str) -> Reply<()> {
        let body = json!({ "message": message, "stack": stack, "path": place });
        self.within(10).post::<Done>("/api/client-error", body).map(|_| ())
    }

    pub fn can_back_up(&self) -> Reply<()> {
        self.get::<Done>(Route::to("/api/backup/full").with("check", 1)).map(|_| ())
    }

    pub fn back_up(&self, to: &Path, arrived: impl FnMut(u64) -> bool) -> Reply<u64> {
        self.quiet_for(BACKUP_BEGINS_WITHIN).save("/api/backup/full", to, arrived)
    }

    pub fn restore(&self, from: &Path) -> Reply<Restored> {
        self.send_file("/api/backup/full", "application/octet-stream", from)
    }
}
