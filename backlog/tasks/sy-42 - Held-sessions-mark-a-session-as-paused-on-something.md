---
id: SY-42
title: 'Held sessions: mark a session as paused on something'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-13 15:14'
updated_date: '2026-10-13 18:30'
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
- [x] #1 A session can be held or unheld from its panel tile and from the dashboard drawer, with an optional note
- [x] #2 `switchyard hold (<id> | --self) [--note] [--clear]` sets or clears a hold. `--self` finds the calling Claude Code session through its parent processes. An unknown id or no Claude ancestor exits non-zero with a clear message
- [x] #3 A held idle or dormant session shows as its own held status in all seven skins, with the note when given. It is never hidden by the standby slider and sorts after idle
- [x] #4 A hold written by the CLI shows in the running app within about 2 s, without a restart
- [x] #5 A hold clears itself when the session gets a new prompt after the hold was set (Claude, opencode and agy); a background shell, a permission prompt or an app restart does not clear it
- [x] #6 Held idle and dormant sessions do not count toward the tray waiting count or Needs-you, and the dashboard does not hide them as quiet idle; a held session that is waiting or in error keeps its real status and still counts
- [x] #7 Tests cover the store migration, the API round-trip, the auto-clear rule, the CLI including --self, the panel model and every skin; spec §2/§12 updated; Arthur checks appended to SY-12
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

Review rounds 2-6 (fresh Claude subagents): last_prompt_at for Claude Code counts origin-human entries whatever their text (desktop <system-reminder>/<pasted_content> prompts), queued prompt attachments sent while busy, answered slash commands and skills, image-only prompts, another session's message (fromSession or host-injected peer); never task notifications, handbacks, compact summaries, coordinator, CI monitor events or local commands; opencode skips synthetic user messages; unknown-id exit moved to 5 (clap uses 2); no-op unholds write nothing. Round 6 found nothing worth fixing. Merged main (SY-40 ticker) and ported Starship's held line onto it. Gates on main 7710951: fmt, clippy -D warnings, cargo test 432 passed, UI 205 passed, typecheck clean, bindings no diff; CI macOS job green (ubuntu job not started: GitHub billing). Installed: Switchyard.app from 7710951 (store now schema 6), CLI via cargo install; switchyard hold --self in this desktop session printed held <id> and wrote the row. Gap outside SY-42: Claude Code last_user/last_message/turns use the same <-text test and miss desktop prompts that lead with <system-reminder> or <pasted_content>, and queued prompts (affects SY-39 last used).
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Held sessions: a session can be marked as waiting on something Switchyard cannot see, from the panel tile (pause badge + note), the dashboard drawer, or switchyard hold (<id> | --self) [--note] [--clear]. Stored as user meta (migration 6); a held idle or dormant session is its own held status in all seven skins, never hidden by standby, sorted after idle, not counted in the tray or Needs-you; a held waiting/error session keeps its real status. A hold clears when the session gets a new prompt after it (per-provider last_prompt_at), so background shells, permission prompts, task notifications and restarts leave it. The app notices CLI writes via PRAGMA data_version within 2 s. Verified with unit/integration tests (cargo 432, UI 205), six review rounds, CI macOS green, and a live --self hold on the installed build; by-eye UI checks are in SY-12. The SY-40 trigger was a background shell, already shown busy since SY-22; the installed app predated SY-22 and was rebuilt.
<!-- SECTION:FINAL_SUMMARY:END -->
