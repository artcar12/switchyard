//! agy (phase 0 R1, `spikes/r1-formats/agy.md`). Phase 5 fills this in.
//!
//! Store: `~/.gemini/antigravity-cli/` (per-conversation SQLite, read through a private copy;
//! `conversation_summaries.db`; `transcript.jsonl`). Live: the process holding the flock on
//! `presence/<uuid>.lock` (needs `Platform::open_files`), or a process with `--conversation=<uuid>`.

use super::{
    IndexCursor, IndexDelta, Owner, ProseEntry, ProviderError, ResumeCmd, SessionProvider,
    resume_in_cwd, unchanged,
};
use crate::model::{Provider, Session};
use crate::platform::ProcInfo;

/// `agy` subcommands that are not sessions; process matching skips them (R1 gap 4). R1's list
/// ends in "…", so it may be incomplete.
pub const NON_SESSION_SUBCOMMANDS: &[&str] = &[
    "models",
    "mcp",
    "remote-control",
    "mic-serve",
    "agentapi",
    "update",
];

#[derive(Debug, Default, Clone, Copy)]
pub struct Agy;

impl SessionProvider for Agy {
    fn provider(&self) -> Provider {
        Provider::Agy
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

    /// Not meaningful for agy: the lock holder's pid folds into `live()`.
    fn owner(&self, _of: &Session, _procs: &[ProcInfo]) -> Option<Owner> {
        None
    }

    /// `agy --conversation=<uuid>` in `workspace_uris[0]` (R1).
    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        resume_in_cwd(s, vec!["agy".into(), format!("--conversation={}", s.id)])
    }
}
