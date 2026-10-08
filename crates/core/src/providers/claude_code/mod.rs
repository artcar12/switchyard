//! Claude Code: desktop app (every instance) and CLI. Phase 2 ports ccsession `reader.py` and
//! `owner.py` here, keeping their function names (PORTING.md maps them).
//!
//! Sources: live files `<claude_dir>/sessions/<pid>.json`, transcripts under
//! `<claude_dir>/projects`, desktop records `claude-code-sessions/<acct>/<org>/local_<uuid>.json` in
//! each instance's data dir (macOS `~/Library/Application Support/Claude*`, Linux
//! `${XDG_CONFIG_HOME:-~/.config}/Claude`).

use super::{
    IndexDelta, Owner, ProseEntry, ProviderError, ResumeCmd, Scan, ScanState, SessionProvider,
    program, resume_in_cwd,
};
use crate::model::{Config, LiveSession, Provider, Session, SessionKind};
use crate::platform::{Platform, ProcInfo};

#[derive(Debug, Clone)]
pub struct ClaudeCode {
    cfg: Config,
    scan: ScanState,
}

impl ClaudeCode {
    pub fn new(cfg: &Config) -> Self {
        ClaudeCode {
            cfg: cfg.clone(),
            scan: ScanState::default(),
        }
    }
}

impl SessionProvider for ClaudeCode {
    fn provider(&self) -> Provider {
        Provider::ClaudeCode
    }

    fn live(
        &mut self,
        _platform: &dyn Platform,
        _procs: &[ProcInfo],
    ) -> Result<Vec<LiveSession>, ProviderError> {
        Ok(Vec::new())
    }

    fn index(&mut self, scan: Scan) -> Result<IndexDelta, ProviderError> {
        Ok(self.scan.empty_delta(scan))
    }

    fn prose(&self, _id: &str) -> Result<Vec<ProseEntry>, ProviderError> {
        Ok(Vec::new())
    }

    fn owner(&self, _of: &Session, _procs: &[ProcInfo]) -> Option<Owner> {
        None
    }

    /// CLI sessions only: desktop sessions open in their owning instance instead.
    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        if s.kind != SessionKind::Cli {
            return None;
        }
        let claude = program(&self.cfg, Provider::ClaudeCode, "claude");
        resume_in_cwd(s, vec![claude, "--resume".into(), s.id.clone()])
    }
}
