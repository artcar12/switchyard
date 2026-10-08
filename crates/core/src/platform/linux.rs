//! Linux: `/proc/<pid>/{stat,cmdline,exe,cwd,fd}` and `btime` from `/proc/stat`. Start time is
//! `stat` field 22 (ticks since boot), compared exactly with the live file's `procStart`
//! (phase 0 R2). Stub until phase 2: reports nothing.

use std::path::PathBuf;

use super::{Platform, ProcInfo, ProcStart};

#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxPlatform;

impl Platform for LinuxPlatform {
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
