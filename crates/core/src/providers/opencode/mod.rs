//! opencode (phase 0 R1, `spikes/r1-formats/opencode.md`). Phase 5 fills this in.
//!
//! Store: one SQLite DB, `~/.local/share/opencode/opencode.db`, read `mode=ro` in place. No live
//! file: `live()` is synthesised from the process table (argv, cwd, start time) and the last
//! message's running parts; non-bash "waiting" also needs the shared log's `asking` line.

use super::{
    IndexCursor, IndexDelta, Owner, ProseEntry, ProviderError, ResumeCmd, SessionProvider,
    resume_in_cwd, unchanged,
};
use crate::model::{Provider, Session};
use crate::platform::ProcInfo;

/// `opencode` subcommands that are not sessions; process matching skips them, and also skips
/// `opencode-mcp-server` processes (R1 gap 4). R1's list ends in "…", so it may be incomplete.
pub const NON_SESSION_SUBCOMMANDS: &[&str] = &["serve", "web", "attach", "acp", "mcp", "models"];

#[derive(Debug, Default, Clone, Copy)]
pub struct Opencode;

impl SessionProvider for Opencode {
    fn provider(&self) -> Provider {
        Provider::Opencode
    }

    fn live(&self, _procs: &[ProcInfo]) -> Result<Vec<Session>, ProviderError> {
        Ok(Vec::new())
    }

    fn index(&self, since: Option<&IndexCursor>) -> Result<IndexDelta, ProviderError> {
        Ok(unchanged(since))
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
        resume_in_cwd(s, vec!["opencode".into(), "-s".into(), s.id.clone()])
    }
}
