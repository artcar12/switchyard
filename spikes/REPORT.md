# Phase 0 report: spikes and research

Spec: `docs/switchyard-spec.md` §5–§6. Tickets SY-1..SY-7. Spike code under `spikes/<id>/` is throwaway.

Machine for the Mac items: Intel Mac (x86_64), macOS 26.7.1, Rust 1.98 (Homebrew), Node 24.15.

## Summary

| Item | Result | Waiting on |
|---|---|---|
| S1 Mac overlay | | |
| S2 TCC consent | | |
| S3 Linux WebKitGTK | | |
| R1 opencode / agy formats | | |
| R2 Claude desktop on Linux | | |
| R3 terminal resume | | |

## Setup notes

- The session-tiles disclaim fix (S2 prerequisite) was already committed and merged upstream (`c557058`, merge `51ca7d3`, PR 10). Tagged locally as `v0.1.0` at `51ca7d3`; not pushed.
- The ticket for S1 says the DJ Deck and Starship CSS lives in claude-dash `web/`. It doesn't: the skins exist only as Swift/Core Animation in session-tiles. S1 ported them to CSS for the measurement.
