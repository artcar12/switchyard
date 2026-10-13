---
id: SY-42
title: 'Held sessions: mark a session as paused on something'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-13 15:14'
updated_date: '2026-10-13 16:13'
labels:
  - panel
  - store
  - cli
dependencies: []
ordinal: 66000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A session parked on something Switchyard cannot see (another session or ticket, a check only Arthur can do, a reply from a person) reads as idle, so the panel shows it as idle (STANDBY on Starship) and the standby slider later hides it. Arthur asked on 2026-10-13 for a way to mark such a session held. Kickoff answers: an own tile status in every skin; the hold clears itself when the session next starts work; not counted in the tray waiting count or Needs-you; no Claude desktop mod, instead a panel and drawer button plus a CLI the session can call on itself. The SY-40 example that prompted this was a background shell, which SY-22 already shows as busy. The installed app predated SY-22.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 A session can be held or unheld from its panel tile and from the dashboard drawer, with an optional note
- [ ] #2 `switchyard hold (<id> | --self) [--note] [--clear]` sets or clears a hold. `--self` finds the calling Claude Code session through its parent processes. An unknown id or no Claude ancestor exits non-zero with a clear message
- [ ] #3 A held idle or dormant session shows as its own held status in all seven skins, with the note when given. It is never hidden by the standby slider and sorts after idle
- [ ] #4 A hold written by the CLI shows in the running app within about 2 s, without a restart
- [ ] #5 A hold clears itself when the session gets a new prompt after the hold was set (Claude, opencode and agy); a background shell, a permission prompt or an app restart does not clear it
- [ ] #6 Held idle and dormant sessions do not count toward the tray waiting count or Needs-you, and the dashboard does not hide them as quiet idle; a held session that is waiting or in error keeps its real status and still counts
- [ ] #7 Tests cover the store migration, the API round-trip, the auto-clear rule, the CLI including --self, the panel model and every skin; spec §2/§12 updated; Arthur checks appended to SY-12
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Store: migration 6 adds held_at and hold_note to user_meta; UserMeta, MetaRequest (held, hold_note) and POST /api/meta carry them; set/clear helpers; clear_resumed_holds(rows) clears a hold once its live row is busy with status_since after held_at.
2. App engine: each tick clear resumed holds, and watch PRAGMA data_version for outside writes; either emits changed("meta").
3. CLI: hold subcommand (id or --self via parent pids and Claude live files, --note, --clear, --data-dir), exit codes 0/2/3.
4. UI: TileStatus held (idle or dormant row with a hold), exempt from standby, ranked after idle, since = held_at; hold badge with optimistic override; note as subtitle; held look in all seven skins; dashboard exempts held from idle hiding, shows held + note, drawer Hold/Unhold; mock transport.
5. Bindings, goldens, spec §1/§12, README CLI install line, SY-12 checks; gates; fresh-context review; merge to main, push.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Review round 1 (Claude subagent + opencode minimax-m3): clear rule moved from busy-after-hold to a new prompt after the hold (a background shell or permission prompt re-stamped busy and cleared a hold set in the same turn); explicit hold always sets held_at = now, note-only edits keep it; panel note form uses pointerdown click-away (WebKit buttons take no focus); held waiting/error keep counting (default, change if wrong); holds thread on INDEX_POLL, seeds data_version at start; CLI errors to stderr, unreadable config exit 1, 200-char note cap.
<!-- SECTION:NOTES:END -->
