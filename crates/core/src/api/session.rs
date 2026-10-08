//! GET /api/sessions/{id}: one session for the drawer, with its turns read from its provider.
//!
//! The row is the session's live row when it has one, else its index row (as open). The turns
//! are the provider's prose (`ProseSource::read`: prompts and replies, no tool calls), read now,
//! on the caller's thread: the app calls `api` off its async runtime. The answer is bounded: each
//! turn is clipped to `PROSE_TURN_CLIP` characters, and only the newest turns that fit in
//! `PROSE_MAX_TURNS` and `PROSE_MAX_CHARS` are sent (oldest first); `prose_omitted` counts the
//! older ones left out. A read that fails answers the row with no turns and `prose_error`.

use super::{Ctx, ProseTurn, SessionDetail, SessionRow, TurnRole};
use super::{project_key, projects::class_override, session_meta};
use crate::engine::Row;
use crate::providers::{ProseEntry, ProseRole};

/// Characters kept from one turn.
pub const PROSE_TURN_CLIP: usize = 4_000;

/// Turns sent at most.
pub const PROSE_MAX_TURNS: usize = 200;

/// Characters sent at most, over every turn (after clipping).
pub const PROSE_MAX_CHARS: usize = 60_000;

/// The session's detail; None when the snapshot has no row with that id.
pub(super) fn session_detail(ctx: &Ctx, id: &str) -> Option<SessionDetail> {
    let row = find(ctx, id)?;
    let key = project_key(row.session.project.as_deref());
    let meta = ctx.all_meta();
    let (prose, prose_omitted, prose_error) = match row.prose.as_ref().map(|p| p.read()) {
        None => (Vec::new(), 0, None),
        Some(Ok(entries)) => {
            let (turns, omitted) = bounded(entries);
            (turns, omitted, None)
        }
        Some(Err(e)) => (
            Vec::new(),
            0,
            Some(format!("could not read the session's turns: {e}")),
        ),
    };
    Some(SessionDetail {
        class_override: key.as_deref().and_then(|k| class_override(ctx, k)),
        session: SessionRow {
            session: row.session.clone(),
            status: row.status,
            project_key: key,
            meta: session_meta(&meta, id),
        },
        prose,
        prose_omitted,
        prose_error,
    })
}

/// The session's live row, else its index row.
fn find<'a>(ctx: &Ctx<'a>, id: &str) -> Option<&'a Row> {
    let snapshot = ctx.snapshot;
    snapshot
        .live
        .iter()
        .find(|r| r.session.id == id)
        .or_else(|| {
            snapshot
                .sessions
                .iter()
                .map(|r| &**r)
                .find(|r| r.session.id == id)
        })
}

/// The newest turns within the bounds, oldest first, each clipped; and how many were left out.
fn bounded(entries: Vec<ProseEntry>) -> (Vec<ProseTurn>, u32) {
    let total = entries.len();
    let mut chars = 0;
    let mut kept: Vec<ProseTurn> = Vec::new();
    for e in entries.into_iter().rev() {
        if kept.len() == PROSE_MAX_TURNS {
            break;
        }
        let turn = clipped(e);
        let n = turn.text.chars().count();
        // A clipped turn is far below the budget, so the newest one always fits.
        if chars + n > PROSE_MAX_CHARS {
            break;
        }
        chars += n;
        kept.push(turn);
    }
    kept.reverse();
    let omitted = u32::try_from(total - kept.len()).unwrap_or(u32::MAX);
    (kept, omitted)
}

/// One turn, its text cut to `PROSE_TURN_CLIP` characters (an ellipsis marks the cut).
fn clipped(e: ProseEntry) -> ProseTurn {
    let role = match e.role {
        ProseRole::User => TurnRole::User,
        ProseRole::Assistant => TurnRole::Assistant,
    };
    let clip = e.text.char_indices().nth(PROSE_TURN_CLIP).map(|(i, _)| i);
    let (text, clipped) = match clip {
        Some(i) => {
            let mut t = e.text;
            t.truncate(i);
            t.push('…');
            (t, true)
        }
        None => (e.text, false),
    };
    ProseTurn {
        role,
        text,
        clipped,
        at: e.at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: usize, chars: usize) -> ProseEntry {
        ProseEntry {
            role: if n.is_multiple_of(2) {
                ProseRole::User
            } else {
                ProseRole::Assistant
            },
            text: "x".repeat(chars),
            at: Some(n as i64),
        }
    }

    #[test]
    fn a_long_turn_is_clipped_at_a_char_boundary() {
        let t = clipped(ProseEntry {
            role: ProseRole::User,
            text: "é".repeat(PROSE_TURN_CLIP + 5),
            at: None,
        });
        assert!(t.clipped);
        assert_eq!(t.text.chars().count(), PROSE_TURN_CLIP + 1);
        assert!(t.text.ends_with('…'));
        let short = clipped(entry(1, 10));
        assert!(!short.clipped);
        assert_eq!(short.role, TurnRole::Assistant);
    }

    #[test]
    fn the_newest_turns_are_kept_in_order_within_the_bounds() {
        let few: Vec<ProseEntry> = (0..5).map(|n| entry(n, 10)).collect();
        let (turns, omitted) = bounded(few);
        assert_eq!(omitted, 0);
        assert_eq!(
            turns.iter().map(|t| t.at).collect::<Vec<_>>(),
            (0..5).map(Some).collect::<Vec<_>>()
        );

        let many: Vec<ProseEntry> = (0..PROSE_MAX_TURNS + 30).map(|n| entry(n, 1)).collect();
        let (turns, omitted) = bounded(many);
        assert_eq!(turns.len(), PROSE_MAX_TURNS);
        assert_eq!(omitted, 30);
        assert_eq!(turns[0].at, Some(30));

        // Each turn is a twentieth of the budget: twenty fit.
        let big: Vec<ProseEntry> = (0..30).map(|n| entry(n, PROSE_MAX_CHARS / 20)).collect();
        let (turns, omitted) = bounded(big);
        assert_eq!((turns.len(), omitted), (20, 10));
        assert_eq!(turns.last().unwrap().at, Some(29));
        let sent: usize = turns.iter().map(|t| t.text.chars().count()).sum();
        assert_eq!(sent, PROSE_MAX_CHARS);

        // A turn longer than the whole budget counts clipped.
        let (turns, omitted) = bounded(vec![entry(0, 10), entry(1, PROSE_MAX_CHARS * 2)]);
        assert_eq!((turns.len(), omitted), (2, 0));
        assert!(turns[1].clipped && !turns[0].clipped);
    }
}
