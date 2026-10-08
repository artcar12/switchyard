//! opencode (phase 0 R1, `spikes/r1-formats/opencode.md`). Phase 5 fills this in.
//!
//! Store: one SQLite DB, `~/.local/share/opencode/opencode.db`, read `mode=ro` in place. No live
//! file: `live()` is synthesised from the process table (argv, cwd, start time) and the last
//! message's running parts; non-bash "waiting" also needs the shared log's `asking` line.

use super::{
    IndexDelta, IndexJob, IndexResult, Owner, ProseEntry, ProviderError, ResumeCmd, Scan,
    ScanState, SessionProvider, apply_ready, program, ready, resume_in_cwd,
};
use crate::model::{Config, LiveSession, Provider, Session};
use crate::platform::{Platform, ProcInfo};

/// `opencode` subcommands that are not sessions; process matching skips them (R1 opencode.md §4
/// item 1). Python `opencode-mcp-server` processes never match, since their argv[0] is
/// `python`/`uv`, not `opencode`.
pub const NON_SESSION_SUBCOMMANDS: &[&str] = &[
    "serve", "web", "attach", "acp", "mcp", "models", "session", "export", "stats", "db", "debug",
];

#[derive(Debug, Clone)]
pub struct Opencode {
    cfg: Config,
    scan: ScanState,
}

impl Opencode {
    pub fn new(cfg: &Config) -> Self {
        Opencode {
            cfg: cfg.clone(),
            scan: ScanState::default(),
        }
    }
}

impl SessionProvider for Opencode {
    fn provider(&self) -> Provider {
        Provider::Opencode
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

    /// Not meaningful for opencode: the pid folds into `live()`.
    fn owner(&self, _of: &Session, _procs: &[ProcInfo]) -> Option<Owner> {
        None
    }

    /// `opencode -s <id>` in `session.directory` (R1).
    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        let opencode = program(&self.cfg, Provider::Opencode, "opencode");
        resume_in_cwd(s, vec![opencode, "-s".into(), s.id.clone()])
    }
}
