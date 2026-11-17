---
id: decision-1
title: >-
  Spec and design move into Backlog; §12 stays the dated log, decisions carry
  the why
date: '2026-11-17 00:33'
status: accepted
---
## Context

Arthur's unified workflow (decided 2026-11-16) makes Backlog the only source of truth: an approved spec is Backlog doc-1, ADRs are Backlog decisions, nothing load-bearing lives in files under `docs/`. Switchyard's spec was `docs/switchyard-spec.md`, with Arthur checks in §5 and every decision and default as a dated line in its §12 change log (63 entries, 2026-10-07 to 2026-11-09). The provider plugins design was `docs/plugin-design.md`.

## Decision

Decided by Arthur 2026-11-16 (the workflow); the §12 handling below is a default (change if wrong), SY-46.

- The spec is Backlog doc-1 and the provider plugins design is doc-2; both files are deleted. "The spec" and "plugin design" in code comments, tickets and `spikes/REPORT.md` mean doc-1 and doc-2, so the many "spec §N" and "plugin design §N" comments stay as written. File paths to the old files were rewritten.
- §12 stays inside doc-1 as the dated log, history unchanged. It is not split into 63 decisions.
- From 2026-11-16 the why behind each decision (who decided, dated) is a Backlog decision, the affected doc-1 sections are updated, and §12 gets a dated one-line entry naming the decision. Defaults are still logged in §12 as "default (change if wrong)". Proposals not yet approved are decisions with status proposed and stay out of doc-1.
- `docs/release-notes.md` stays as a file: it is product documentation, not a design record.

## Consequences

- One place to read the spec on both machines (`backlog doc view doc-1`), changed only through `backlog doc update`.
- Old commits still name `docs/switchyard-spec.md` and `docs/plugin-design.md`; they map to doc-1 and doc-2.
