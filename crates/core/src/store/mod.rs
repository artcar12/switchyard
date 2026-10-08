//! Local storage (spec §3 Store), phase 2: rusqlite `bundled` with FTS5, tokenizer
//! `unicode61 tokenchars '-_'`, one DB per machine in the app data dir. Holds the session index,
//! user meta (pins, tags, notes, done marks), per-project flips, topics and settings.
