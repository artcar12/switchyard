//! Live status of an open conversation (R1 agy.md §4; reference: `agy_status` in R1's
//! `tools/check_status.py`, which this ports rule for rule).

use super::store::{Step, SummaryRow};
use crate::constants::SAME_START_TOLERANCE_S;
use crate::model::LiveStatus;

/// `CORTEX_STEP_STATUS_*`: PENDING, RUNNING, GENERATING, QUEUED.
const ACTIVE: [i64; 4] = [1, 2, 8, 11];
/// `CORTEX_STEP_STATUS_WAITING`.
const WAITING: i64 = 9;
/// `CORTEX_STEP_TYPE_ASK_QUESTION` (not observed in R1).
const ASK_QUESTION: i64 = 138;
/// `CORTEX_STEP_TYPE_ERROR_MESSAGE`.
const ERROR_MESSAGE: i64 = 17;

const IDLE: &str = "CASCADE_RUN_STATUS_IDLE";
const BUSY: [&str; 3] = [
    "CASCADE_RUN_STATUS_RUNNING",
    "CASCADE_RUN_STATUS_BUSY",
    "CASCADE_RUN_STATUS_CANCELING",
];

/// Statuses the stale guard looks at (their creation time is decoded).
pub(crate) fn guarded(status: i64) -> bool {
    status == WAITING || ACTIVE.contains(&status)
}

/// The status and what a waiting session waits for.
///
/// `summary` is the conversation's summaries row (`None` before agy wrote one), `steps` every
/// step, and `start_ms` the owning process's start: an active or waiting step created more than
/// `SAME_START_TOLERANCE_S` before it was left by a dead process and is ignored, and so are the
/// summary's RUNNING and `not_fully_idle` then (R1 §4 item 2). On Linux the start is the
/// platform's epoch estimate, which moves when the clock is stepped: a step of more than the
/// tolerance while agy runs can make a current step look stale (shown idle) until it settles.
pub(crate) fn status(
    summary: Option<&SummaryRow>,
    steps: &[Step],
    start_ms: Option<i64>,
) -> (LiveStatus, Option<&'static str>) {
    let tol = SAME_START_TOLERANCE_S as i64 * 1000;
    let stale_step = |s: &Step| {
        guarded(s.status)
            && matches!((s.created, start_ms), (Some(c), Some(start)) if c < start - tol)
    };
    let fresh: Vec<&Step> = steps.iter().filter(|s| !stale_step(s)).collect();
    let stale = fresh.len() < steps.len();
    if let Some(w) = fresh.iter().rev().find(|s| s.status == WAITING) {
        let what = if w.step_type == ASK_QUESTION {
            "question"
        } else {
            "permission"
        };
        return (LiveStatus::Waiting, Some(what));
    }
    // '' only in desktop-app rows, which the index drops; read as IDLE, as the reference does.
    let st = summary
        .map(|s| s.status.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(IDLE);
    let nfi = summary.is_some_and(|s| s.not_fully_idle);
    // The turn is over and a background task still runs: busy (spec: background shell is busy).
    if st == IDLE && nfi && !stale {
        return (LiveStatus::Busy, None);
    }
    if fresh.iter().any(|s| ACTIVE.contains(&s.status)) || (BUSY.contains(&st) && !stale) {
        return (LiveStatus::Busy, None);
    }
    // Unobserved in R1 (kept from the reference for completeness).
    if fresh.last().is_some_and(|s| s.step_type == ERROR_MESSAGE) {
        return (LiveStatus::Error, None);
    }
    (LiveStatus::Idle, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(status: &str, nfi: bool) -> SummaryRow {
        SummaryRow {
            id: "c".into(),
            title: String::new(),
            workspace: None,
            last_modified: None,
            last_user_input: None,
            status: status.into(),
            not_fully_idle: nfi,
            top_level: true,
        }
    }

    fn step(idx: i64, step_type: i64, status: i64, created: Option<i64>) -> Step {
        Step {
            idx,
            step_type,
            status,
            created,
        }
    }

    const T: i64 = 1_000_000;

    #[test]
    fn the_r1_rules() {
        let done = [step(0, 14, 3, None), step(1, 15, 3, None)];
        let idle = summary(IDLE, false);
        let run = summary("CASCADE_RUN_STATUS_RUNNING", true);
        assert_eq!(
            status(Some(&idle), &done, Some(T)),
            (LiveStatus::Idle, None)
        );
        assert_eq!(status(Some(&run), &done, Some(T)).0, LiveStatus::Busy);
        assert_eq!(
            status(Some(&summary(IDLE, true)), &done, Some(T)).0,
            LiveStatus::Busy
        );
        assert_eq!(
            status(
                Some(&summary("CASCADE_RUN_STATUS_CANCELING", false)),
                &done,
                None
            )
            .0,
            LiveStatus::Busy
        );
        let ask = [step(0, 14, 3, None), step(1, ASK_QUESTION, 9, Some(T))];
        assert_eq!(
            status(Some(&run), &ask, Some(T)),
            (LiveStatus::Waiting, Some("question"))
        );
        let generating = [step(0, 14, 3, None), step(1, 15, 8, Some(T))];
        assert_eq!(
            status(Some(&idle), &generating, Some(T)).0,
            LiveStatus::Busy
        );
        let err = [step(0, 14, 3, None), step(1, ERROR_MESSAGE, 3, None)];
        assert_eq!(status(Some(&idle), &err, Some(T)).0, LiveStatus::Error);
        assert_eq!(status(None, &[], None).0, LiveStatus::Idle);
        assert_eq!(
            status(Some(&summary("", false)), &done, None).0,
            LiveStatus::Idle
        );
    }

    #[test]
    fn stale_guard() {
        let wait = [step(0, 14, 3, None), step(2, 132, 9, Some(T))];
        let run = summary("CASCADE_RUN_STATUS_RUNNING", true);
        // Same run: holder started up to 2 s after the step.
        assert_eq!(
            status(Some(&run), &wait, Some(T + 2000)).0,
            LiveStatus::Waiting
        );
        // A later process: the step and the summary's RUNNING are leftovers.
        assert_eq!(
            status(Some(&run), &wait, Some(T + 2001)).0,
            LiveStatus::Idle
        );
        // No start known: no guard.
        assert_eq!(status(Some(&run), &wait, None).0, LiveStatus::Waiting);
        // A step without a creation time is never stale.
        let undated = [step(2, 132, 9, None)];
        assert_eq!(
            status(Some(&run), &undated, Some(T * 10)).0,
            LiveStatus::Waiting
        );
    }
}
