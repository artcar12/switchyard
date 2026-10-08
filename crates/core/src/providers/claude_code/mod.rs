//! Claude Code: desktop app (every instance) and CLI. Phase 2 ports ccsession `reader.py` and
//! `owner.py` here, keeping their function names (PORTING.md maps them).
//!
//! Sources: live files `~/.claude/sessions/<pid>.json`, transcripts under `~/.claude/projects`,
//! desktop records `claude-code-sessions/<acct>/<org>/local_<uuid>.json` in each instance's data
//! dir (macOS `~/Library/Application Support/Claude*`, Linux `${XDG_CONFIG_HOME:-~/.config}/Claude`).

use super::{
    IndexCursor, IndexDelta, Owner, ProseEntry, ProviderError, ResumeCmd, SessionProvider,
    resume_in_cwd, unchanged,
};
use crate::model::{Provider, Session, SessionKind};
use crate::platform::ProcInfo;

#[derive(Debug, Default, Clone, Copy)]
pub struct ClaudeCode;

impl SessionProvider for ClaudeCode {
    fn provider(&self) -> Provider {
        Provider::ClaudeCode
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

    fn owner(&self, _of: &Session, _procs: &[ProcInfo]) -> Option<Owner> {
        None
    }

    /// CLI sessions only: desktop sessions open in their owning instance instead.
    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        if s.kind != SessionKind::Cli {
            return None;
        }
        resume_in_cwd(s, vec!["claude".into(), "--resume".into(), s.id.clone()])
    }
}
