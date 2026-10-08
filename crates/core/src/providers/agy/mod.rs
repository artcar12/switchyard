//! agy (phase 0 R1, `spikes/r1-formats/agy.md`). Phase 5 fills this in.
//!
//! Store: `~/.gemini/antigravity-cli/` (per-conversation SQLite, read through a private copy;
//! `conversation_summaries.db`; `transcript.jsonl`). Live: the process holding the flock on
//! `presence/<uuid>.lock` (needs `Platform::open_files`), or a process with `--conversation=<uuid>`.

use super::{
    IndexDelta, IndexJob, IndexResult, Owner, ProseEntry, ProviderError, ResumeCmd, Scan,
    ScanState, SessionProvider, apply_ready, program, ready, resume_in_cwd,
};
use crate::model::{Config, LiveSession, Provider, Session};
use crate::platform::{Platform, ProcInfo};

/// `agy` subcommands that are not sessions; process matching skips them (R1 agy.md §4 item 1a).
pub const NON_SESSION_SUBCOMMANDS: &[&str] = &[
    "agent",
    "agents",
    "agentapi",
    "changelog",
    "help",
    "install",
    "mcp",
    "mic-serve",
    "models",
    "plugin",
    "plugins",
    "remote-control",
    "update",
];

#[derive(Debug, Clone)]
pub struct Agy {
    cfg: Config,
    scan: ScanState,
}

impl Agy {
    pub fn new(cfg: &Config) -> Self {
        Agy {
            cfg: cfg.clone(),
            scan: ScanState::default(),
        }
    }
}

impl SessionProvider for Agy {
    fn provider(&self) -> Provider {
        Provider::Agy
    }

    fn live(
        &mut self,
        _platform: &dyn Platform,
        _procs: &[ProcInfo],
    ) -> Result<Vec<LiveSession>, ProviderError> {
        Ok(Vec::new())
    }

    fn index_job(&mut self, scan: Scan) -> IndexJob {
        ready(self.scan.empty_delta(scan))
    }

    fn apply_index(&mut self, result: IndexResult) -> Result<IndexDelta, ProviderError> {
        apply_ready(result)
    }

    fn prose(&self, _id: &str) -> Result<Vec<ProseEntry>, ProviderError> {
        Ok(Vec::new())
    }

    /// Not meaningful for agy: the lock holder's pid folds into `live()`.
    fn owner(&self, _of: &Session, _procs: &[ProcInfo]) -> Option<Owner> {
        None
    }

    /// `agy --conversation=<uuid>` in `workspace_uris[0]` (R1).
    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        let agy = program(&self.cfg, Provider::Agy, "agy");
        resume_in_cwd(s, vec![agy, format!("--conversation={}", s.id)])
    }
}
