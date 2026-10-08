//! Work/personal classification (spec §2 Classification), phase 2.
//!
//! Project first: a repo in `Config::work_repos` is work, any other repo is personal, whichever
//! account ran it. Only a session with no project falls back to its account
//! (`Config::account_class`, else `Config::default_class`). One override: a per-project flip,
//! either way. Nothing else: no class source, no ticket extraction, no probe dropping.
