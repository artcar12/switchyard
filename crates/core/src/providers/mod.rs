//! The provider layer (spec §3): one `SessionProvider` per coding agent. The engine calls them;
//! nothing above this layer knows an agent's file formats.
//!
//! Phase 1 declares the seam only. Phase 2 ports Claude Code (ccsession `reader.py` + `owner.py`,
//! function names kept); phase 5 fills in opencode and agy from research R1.

use std::fmt;
use std::path::PathBuf;

use crate::model::{Provider, Session};
use crate::platform::ProcInfo;

pub mod agy;
pub mod claude_code;
pub mod opencode;

/// Where a provider's last `index()` stopped. Opaque to the engine: each provider decides what it
/// holds (file mtimes and sizes, an event sequence number, a modification-time string).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexCursor(pub String);

/// What changed in a provider's store since a cursor.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IndexDelta {
    /// New or changed sessions.
    pub sessions: Vec<Session>,
    /// Ids gone from the store since the cursor.
    pub removed: Vec<String>,
    /// Pass back as `since` on the next call.
    pub cursor: IndexCursor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProseRole {
    User,
    Assistant,
}

/// One turn's text, for summaries and search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProseEntry {
    pub role: ProseRole,
    pub text: String,
    /// Epoch ms, when known.
    pub at: Option<i64>,
}

/// The app instance that owns a session (Claude desktop: which account's process to route Open
/// to). opencode and agy fold the owning pid into `live()` instead (R1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    /// The owning app's main process.
    pub pid: u32,
    /// Its data dir (Claude desktop: `--user-data-dir`, or the default dir when absent).
    pub data_dir: Option<PathBuf>,
}

/// The command that resumes a CLI session in a terminal (spec §3 Resume in a terminal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeCmd {
    pub cwd: PathBuf,
    /// argv. `argv[0]` is the bare program name until phase 2 resolves it to the absolute path
    /// stored in the config file.
    pub argv: Vec<String>,
}

#[derive(Debug)]
pub enum ProviderError {
    Io(std::io::Error),
    /// A store or file the provider could read but not understand.
    Format(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::Io(e) => write!(f, "i/o error: {e}"),
            ProviderError::Format(m) => write!(f, "unexpected format: {m}"),
        }
    }
}

impl std::error::Error for ProviderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ProviderError::Io(e) => Some(e),
            ProviderError::Format(_) => None,
        }
    }
}

impl From<std::io::Error> for ProviderError {
    fn from(e: std::io::Error) -> Self {
        ProviderError::Io(e)
    }
}

pub trait SessionProvider: Send + Sync {
    fn provider(&self) -> Provider;

    /// Sessions with a running process, with live status. `procs` is the engine's process
    /// snapshot (with start times), which the TUI providers match sessions against (R1).
    fn live(&self, procs: &[ProcInfo]) -> Result<Vec<Session>, ProviderError>;

    /// Sessions changed since `since` (everything when `None`).
    fn index(&self, since: Option<&IndexCursor>) -> Result<IndexDelta, ProviderError>;

    /// The text of a session's turns. Empty when the id is unknown.
    fn prose(&self, id: &str) -> Result<Vec<ProseEntry>, ProviderError>;

    /// The app instance that owns a session, if this provider routes Open through one.
    fn owner(&self, of: &Session, procs: &[ProcInfo]) -> Option<Owner>;

    /// How to resume a session in a terminal, if it can be resumed there.
    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd>;
}

/// Every provider, in display order.
pub fn all() -> Vec<Box<dyn SessionProvider>> {
    vec![
        Box::new(claude_code::ClaudeCode),
        Box::new(opencode::Opencode),
        Box::new(agy::Agy),
    ]
}

/// The empty result every stub returns from `index`: nothing changed, cursor kept.
pub(crate) fn unchanged(since: Option<&IndexCursor>) -> IndexDelta {
    IndexDelta {
        cursor: since.cloned().unwrap_or_default(),
        ..IndexDelta::default()
    }
}

/// `resume_cmd` for providers whose resume is `<program> <args...>` in the session's cwd.
pub(crate) fn resume_in_cwd(s: &Session, argv: Vec<String>) -> Option<ResumeCmd> {
    let cwd = s.cwd.as_deref().filter(|c| !c.is_empty())?;
    Some(ResumeCmd {
        cwd: PathBuf::from(cwd),
        argv,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::sample_session;

    #[test]
    fn all_lists_each_provider_once_in_order() {
        let ids: Vec<Provider> = all().iter().map(|p| p.provider()).collect();
        assert_eq!(ids, Provider::ALL.to_vec());
    }

    #[test]
    fn stubs_return_empty_results() {
        let s = sample_session();
        let cursor = IndexCursor("c1".into());
        for p in all() {
            assert!(p.live(&[]).unwrap().is_empty());
            let delta = p.index(Some(&cursor)).unwrap();
            assert!(delta.sessions.is_empty() && delta.removed.is_empty());
            assert_eq!(delta.cursor, cursor);
            assert!(p.prose("nope").unwrap().is_empty());
            assert_eq!(p.owner(&s, &[]), None);
        }
    }

    #[test]
    fn resume_commands_follow_r1() {
        let mut s = sample_session();
        let cases = [
            (Provider::ClaudeCode, vec!["claude", "--resume", "sample-1"]),
            (Provider::Opencode, vec!["opencode", "-s", "sample-1"]),
            (Provider::Agy, vec!["agy", "--conversation=sample-1"]),
        ];
        for (p, (id, argv)) in all().iter().zip(cases) {
            assert_eq!(p.provider(), id);
            s.provider = id;
            let cmd = p.resume_cmd(&s).unwrap();
            assert_eq!(cmd.cwd, PathBuf::from("/tmp/switchyard"));
            assert_eq!(cmd.argv, argv);
        }
        s.cwd = None;
        assert!(all().iter().all(|p| p.resume_cmd(&s).is_none()));
    }
}
