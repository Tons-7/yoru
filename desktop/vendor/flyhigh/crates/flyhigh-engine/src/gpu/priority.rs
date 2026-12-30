use anyhow::Result;

/// The GPU scheduling priority of the whole process: the engine's work and anything else the process renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuPriority {
    Normal,
    /// Ahead of other processes' GPU work, a game's frames included, so the in-betweens and the warp do not wait
    /// behind them.
    Realtime,
}

/// Sets this process's GPU scheduling priority. `Ok(false)` where the platform has no such control (only Windows has).
pub fn set_gpu_priority(priority: GpuPriority) -> Result<bool> {
    #[cfg(windows)]
    {
        // D3DKMT_SCHEDULINGPRIORITYCLASS; HIGH (4) does not get ahead of a process that saturates the GPU, REALTIME does
        let class = match priority {
            GpuPriority::Normal => 2,
            GpuPriority::Realtime => 5,
        };
        // SAFETY: the pseudo-handle of the current process and a valid class; the call only reads them.
        let status = unsafe { D3DKMTSetProcessSchedulingPriorityClass(GetCurrentProcess(), class) };
        anyhow::ensure!(status == 0, "D3DKMTSetProcessSchedulingPriorityClass: NTSTATUS {:#x}", status as u32);
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        let _ = priority;
        Ok(false)
    }
}

#[cfg(windows)]
#[link(name = "gdi32")]
extern "system" {
    fn D3DKMTSetProcessSchedulingPriorityClass(process: *mut std::ffi::c_void, class: i32) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> *mut std::ffi::c_void;
}
