//! macOS: sysctl `kinfo_proc` start time, `proc_listallpids`, `KERN_PROCARGS2`, `proc_pidinfo`
//! (as ccsession `owner.py`). Stub until phase 2: reports nothing.

use std::path::PathBuf;

use super::{Platform, ProcInfo, ProcStart};

#[derive(Debug, Default, Clone, Copy)]
pub struct MacPlatform;

impl Platform for MacPlatform {
    fn is_alive(&self, _pid: u32) -> bool {
        false
    }

    fn start_time(&self, _pid: u32) -> Option<ProcStart> {
        None
    }

    fn process_table(&self) -> Vec<ProcInfo> {
        Vec::new()
    }

    fn parent_pid(&self, _pid: u32) -> Option<u32> {
        None
    }

    fn arguments(&self, _pid: u32) -> Option<Vec<String>> {
        None
    }

    fn open_files(&self, _pid: u32) -> Option<Vec<PathBuf>> {
        None
    }
}
