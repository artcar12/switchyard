// A session's status, R1 opencode.md §4 step 3, ported from the Rust reader
// (`crates/core/src/providers/opencode/status.rs`, which every R1 fixture case pins), with the
// 2026-10-08 decision for non-bash tools: waiting only on the log's `asking` line.

import type { LogTail } from "./log.ts";
import { hasSyntheticText, type Head, lastMessage, type Msg, type ToolPart, toolParts } from "./store.ts";

/** The rejected-permission error, exactly: the feedback variant (`PermissionCorrectedError`)
 * and a config deny let the loop go on. */
export const REJECTED = "The user rejected permission to use this specific tool call.";
/** A tool part younger than this is just starting (bash, task). */
const TOOL_GRACE_MS = 1000;
/** Other tools: below this, executing. */
const OTHER_TOOL_MS = 2000;
/** `finish = "tool-calls"`: the next assistant message normally follows within ms. */
const LOOP_GAP_MS = 5000;
/** A record older than the process start minus this belongs to an earlier, dead process (the
 * host's same-start tolerance, `SAME_START_TOLERANCE_S`). */
export const SAME_START_TOLERANCE_MS = 2000;
/** The parent user message of a user-typed `!cmd` run holds only this synthetic text. */
export const USER_SHELL_MARKER = "The following tool was executed by the user";
/** Tools that ask through the question service (`que_` ids), not permissions. */
const QUESTION_TOOLS = ["question", "plan_exit"];
/** Sub-agent sessions nest; deeper than this is not followed (a cycle can't hang the read). */
const MAX_DEPTH = 8;

export type State = "waiting" | "busy" | "idle" | "error" | "archived";

export type Detail =
  | { kind: "user_shell" }
  | { kind: "error"; name: string | null; status_code: number | null; message: string | null };

export interface Verdict {
  state: State;
  /** `permission` or `question`, when waiting. */
  waiting_for: string | null;
  /** Waiting inferred from the log (a non-bash tool), not read from storage. */
  inferred: boolean;
  /** How an idle turn ended. */
  outcome: string | null;
  detail: Detail | null;
  /** When this state began, as far as storage says. */
  since: number | null;
}

const verdict = (state: State, more: Partial<Verdict> = {}): Verdict => ({
  state,
  waiting_for: null,
  inferred: false,
  outcome: null,
  detail: null,
  since: null,
  ...more,
});

const idle = (outcome: string, since: number | null) => verdict("idle", { outcome, since });
const busy = (since: number | null) => verdict("busy", { since });

/** What `status` reads: the store, every session row (for heads and sub-agents), the log. */
export interface Sources {
  db: string;
  heads: Map<string, Head>;
  log: LogTail;
}

/** The status of session `sid` (null: no such session). `procStart` is the owning process's
 * start (epoch ms), null when no live process owns the session; `now` is epoch ms. The log is
 * read only for a non-bash tool part running ≥ 2 s. `last` is the session's last message when
 * the caller has it already. */
export function status(
  src: Sources,
  sid: string,
  procStart: number | null,
  now: number,
  last?: Msg | null,
  parts?: ToolPart[],
): Promise<Verdict | null> {
  return statusAt(src, sid, procStart, now, 0, last, parts);
}

async function statusAt(
  src: Sources,
  sid: string,
  procStart: number | null,
  now: number,
  depth: number,
  known?: Msg | null,
  knownParts?: ToolPart[],
): Promise<Verdict | null> {
  const s = src.heads.get(sid);
  if (s === undefined) return null;
  if (s.time_archived !== null) return verdict("archived", { since: s.time_archived });
  const m = known === undefined ? await lastMessage(src.db, sid) : known;
  if (m === null) return idle("empty", s.time_updated);
  const parts = m.user ? [] : (knownParts ?? await toolParts(src.db, m.id));

  // Terminal shapes (a completed assistant message): the same answer live or not, except
  // tool-calls.
  if (!m.user && m.completed !== null) return terminal(m, parts, procStart, now);

  // An incomplete turn: the last message is a user message, or an assistant message without
  // time.completed.
  if (procStart === null) return idle("interrupted", m.created);
  // Stale: written by a previous, dead process (crash, then `opencode -s`).
  if (m.created < procStart - SAME_START_TOLERANCE_MS) return idle("interrupted", m.created);
  if (s.time_compacting !== null || m.user) return busy(m.created);
  if (depth < MAX_DEPTH) {
    for (const child of children(src.heads, sid)) {
      const v = await statusAt(src, child, procStart, now, depth + 1);
      if (v !== null && v.state === "waiting") return v;
    }
  }
  const running = parts.filter((p) => p.status === "pending" || p.status === "running");
  // The model is streaming.
  if (running.length === 0) return busy(m.created);
  if (await userShell(src.db, m)) return verdict("busy", { since: m.created, detail: { kind: "user_shell" } });
  // Tools run in parallel: every pending or running part counts, not just the last one.
  const verdicts: [Ask, number | null][] = [];
  for (const p of running) verdicts.push([await partVerdict(p, now, sid, src.log), p.start]);
  const first = (want: Ask) => {
    let min: number | null = null;
    for (const [v, t] of verdicts) {
      if (v === want && t !== null && (min === null || t < min)) min = t;
    }
    return min;
  };
  for (
    const [want, waitingFor, inferred] of [
      ["question", "question", false],
      ["permission", "permission", false],
      ["inferred", "permission", true],
    ] as [Ask, string, boolean][]
  ) {
    if (verdicts.some(([v]) => v === want)) {
      return verdict("waiting", { waiting_for: waitingFor, inferred, since: first(want) });
    }
  }
  return busy(m.created);
}

/** Sub-agent sessions of `sid`, by id. */
function children(heads: Map<string, Head>, sid: string): string[] {
  const out: string[] = [];
  for (const h of heads.values()) if (h.parent_id === sid) out.push(h.id);
  return out.sort(byteOrder);
}

/** SQLite's BINARY order (UTF-8 bytes), which `ORDER BY id` uses. */
export function byteOrder(a: string, b: string): number {
  const enc = new TextEncoder();
  const x = enc.encode(a);
  const y = enc.encode(b);
  for (let i = 0; i < Math.min(x.length, y.length); i++) {
    if (x[i] !== y[i]) return x[i] - y[i];
  }
  return x.length - y.length;
}

/** A completed assistant message. */
export function terminal(m: Msg, parts: ToolPart[], procStart: number | null, now: number): Verdict {
  const since = m.completed;
  if (m.error && m.error_name === "MessageAbortedError") return idle("interrupted", since);
  if (m.error || m.finish === "error") {
    const detail: Detail = {
      kind: "error",
      name: m.error_name,
      status_code: m.status_code,
      message: m.error_message,
    };
    return procStart !== null
      ? verdict("error", { detail, since })
      : verdict("idle", { outcome: "error", detail, since });
  }
  if (m.finish === "tool-calls") {
    if (parts.some((p) => p.status === "error" && p.error === REJECTED)) {
      return idle("rejected", since);
    }
    if (procStart !== null && m.completed !== null && now - m.completed < LOOP_GAP_MS) {
      // The loop is about to write the next assistant message.
      return busy(since);
    }
    return idle("stopped", since);
  }
  return idle(m.finish !== null && m.finish !== "" ? "completed" : "ended", since);
}

/** Whether an assistant message carries a user-typed `!cmd` run: its parent user message holds
 * the synthetic marker. Those bash parts never ask and get metadata only with their first
 * output. */
async function userShell(db: string, m: Msg): Promise<boolean> {
  if (m.parent === null) return false;
  return await hasSyntheticText(db, m.parent, USER_SHELL_MARKER);
}

type Ask = "question" | "permission" | "inferred" | "busy";

/** One pending or running tool part. */
async function partVerdict(p: ToolPart, now: number, sid: string, log: LogTail): Promise<Ask> {
  // A pending part has no time.start: age 0, busy (asks only come after `running`).
  const age = p.start === null ? 0 : now - p.start;
  if (QUESTION_TOOLS.includes(p.tool)) return "question";
  if (p.tool === "bash" || (p.tool === "task" && p.metadata)) {
    // bash writes metadata the moment the command starts executing; task when the sub-agent
    // starts.
    return !p.metadata && age >= TOOL_GRACE_MS ? "permission" : "busy";
  }
  // Assumed, not observed (R1 §4 step 3.7).
  if (p.tool === "task" && age >= TOOL_GRACE_MS) return "permission";
  if (age < OTHER_TOOL_MS) return "busy";
  if (p.start !== null && await log.asked(sid, p.start)) return "inferred";
  return "busy";
}
