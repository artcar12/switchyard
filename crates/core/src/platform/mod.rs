//! Process information from the OS (spec §3 `trait Platform`, plus the phase 0 additions from
//! spec §12: open files for agy's presence lock, and process start times for the TUI providers'
//! `live()`).
//!
//! Phase 1 ships stubs that report nothing; phase 2 ports the real calls
//! (macOS: sysctl/proc_pidinfo, KERN_PROCARGS2; Linux: /proc + btime).

use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
pub use linux::LinuxPlatform as NativePlatform;
#[cfg(target_os = "macos")]
pub use macos::MacPlatform as NativePlatform;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
compile_error!("Switchyard supports macOS and Linux only (spec §2).");

/// When a process started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcStart {
    /// Wall-clock start, epoch ms. Compared with `constants::SAME_START_TOLERANCE_S` on macOS.
    pub epoch_ms: i64,
    /// Linux only: `/proc/<pid>/stat` field 22 (clock ticks since boot). The Claude CLI writes this
    /// value as `procStart` in its live files, so Linux compares it exactly (phase 0 R2).
    pub ticks: Option<u64>,
}

/// One row of the process table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub start: Option<ProcStart>,
    /// argv, split. Empty when unreadable.
    pub args: Vec<String>,
    /// Executable path (Linux `/proc/<pid>/exe`). Electron rewrites its argv, so matching the
    /// desktop app goes by executable (phase 0 R2).
    pub exe: Option<PathBuf>,
    /// Working directory. opencode and agy sessions are matched to processes by cwd (phase 0 R1).
    pub cwd: Option<PathBuf>,
}

pub trait Platform: Send + Sync {
    /// Whether `pid` names a running process (EPERM counts as alive).
    fn is_alive(&self, pid: u32) -> bool;
    /// When `pid` started, if it is running and readable.
    fn start_time(&self, pid: u32) -> Option<ProcStart>;
    /// Every process the user can see.
    fn process_table(&self) -> Vec<ProcInfo>;
    fn parent_pid(&self, pid: u32) -> Option<u32>;
    /// argv of `pid` (macOS: KERN_PROCARGS2).
    fn arguments(&self, pid: u32) -> Option<Vec<String>>;
    /// Files `pid` holds open, for the agy presence-lock check (phase 0 R1).
    fn open_files(&self, pid: u32) -> Option<Vec<PathBuf>>;
}

/// The platform this build runs on.
pub fn native() -> NativePlatform {
    NativePlatform
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_platform_answers_every_method() {
        // Phase 1 stubs report nothing; phase 2 replaces this with real assertions on this process.
        let p: &dyn Platform = &native();
        let pid = std::process::id();
        let _ = p.is_alive(pid);
        let _ = p.start_time(pid);
        let _ = p.process_table();
        let _ = p.parent_pid(pid);
        let _ = p.arguments(pid);
        let _ = p.open_files(pid);
    }
}
