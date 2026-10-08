# R2 deep-link test, 2026-10-07 22:54
- command: `xdg-open "claude://claude.ai/epitaxy/<HOST-SESSION-ID>"` (<HOST-SESSION-ID> = the record's sessionId, local_<uuid>); run detached (own session, stdio to /dev/null)
- opener exit code: 0 after 0.0 s
- app state before: running (1 main, 12 helpers); after: 1 main; new main processes: 0
- record lastFocusedAt changed: True (2.0 s after sending) (before set); record mtime changed: True
- Arthur: routed to that session? other
- note: it created a chip at the top of the screen, clicking that opened claude with the correct session
