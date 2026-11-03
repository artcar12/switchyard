// Live status of an open conversation (R1 agy.md §4), ported rule for rule from the Rust
// reader's `providers/agy/status.rs`.

import type { LiveStatus } from "switchyard:sdk";
import { ACTIVE, guarded, type Step, type SummaryRow, WAITING } from "./records.ts";

/** `CORTEX_STEP_TYPE_ASK_QUESTION` (not observed in R1). */
const ASK_QUESTION = 138;
/** `CORTEX_STEP_TYPE_ERROR_MESSAGE`. */
const ERROR_MESSAGE = 17;

const IDLE = "CASCADE_RUN_STATUS_IDLE";
const BUSY = [
  "CASCADE_RUN_STATUS_RUNNING",
  "CASCADE_RUN_STATUS_BUSY",
  "CASCADE_RUN_STATUS_CANCELING",
];

/** The host's same-start tolerance (`SAME_START_TOLERANCE_S`), in ms. */
const TOLERANCE_MS = 2000;

/** The status and what a waiting session waits for.
 *
 * `summary` is the conversation's summaries row (null before agy wrote one), `steps` every step,
 * and `startMs` the owning process's start: an active or waiting step created more than the
 * tolerance before it was left by a dead process and is ignored, and so are the summary's
 * RUNNING and `not_fully_idle` then (R1 §4 item 2). */
export function status(
  summary: SummaryRow | null,
  steps: Step[],
  startMs: number | null,
): [LiveStatus, string | null] {
  const staleStep = (s: Step) =>
    guarded(s.status) && s.created !== null && startMs !== null &&
    s.created < startMs - TOLERANCE_MS;
  const fresh = steps.filter((s) => !staleStep(s));
  const stale = fresh.length < steps.length;
  const w = fresh.findLast((s) => s.status === WAITING);
  if (w !== undefined) return ["waiting", w.step_type === ASK_QUESTION ? "question" : "permission"];
  // '' only in desktop-app rows, which the index drops; read as IDLE, as the reference does.
  const st = summary !== null && summary.status !== "" ? summary.status : IDLE;
  const nfi = summary !== null && summary.not_fully_idle;
  // The turn is over and a background task still runs: busy (spec: background shell is busy).
  if (st === IDLE && nfi && !stale) return ["busy", null];
  if (fresh.some((s) => ACTIVE.includes(s.status)) || (BUSY.includes(st) && !stale)) {
    return ["busy", null];
  }
  // Unobserved in R1 (kept from the reference for completeness).
  if (fresh.length > 0 && fresh[fresh.length - 1].step_type === ERROR_MESSAGE) {
    return ["error", null];
  }
  return ["idle", null];
}
