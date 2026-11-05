// Reading `opencode.db` (R1 opencode.md §2, §6), ported from the Rust reader
// (`crates/core/src/providers/opencode/store.rs`). Every read goes through the host's read-only
// SQLite service, which opens a WAL store in place with `readonly_shm` (or `immutable` without
// `-wal` and `-shm`), so nothing is ever written to the store or next to it.
//
// Only the columns and JSON fields the rules need are selected (`json_extract`), so tool outputs
// never leave SQLite. `account`, `control_account` and `credential` are never touched. Values are
// decoded as leniently as the Rust reader's `int`, `text` and `truthy`.

import { host } from "switchyard:sdk";

/** An integer column, leniently: a real reads truncated; anything else is null. */
export function int(v: unknown): number | null {
  if (typeof v !== "number" || !Number.isFinite(v)) return null;
  return Math.trunc(v);
}

/** A text column, leniently: anything but text is null. */
export function text(v: unknown): string | null {
  return typeof v === "string" ? v : null;
}

/** JSON truthiness as `json_extract` returns it (`true` is 1). */
export function truthy(v: unknown): boolean {
  if (typeof v === "number") return v !== 0;
  if (typeof v === "string") return v !== "";
  return false;
}

/** A column `row.get::<String>` reads: text, or the read fails as the Rust reader's does. */
function id(v: unknown): string {
  if (typeof v !== "string") throw new Error("opencode.db: an id isn't text");
  return v;
}

export async function query(db: string, sql: string, params: unknown[] = []): Promise<unknown[][]> {
  return (await host.sqlite(db, sql, params)).rows;
}

/** The `session` columns the reader uses. */
export interface Head {
  id: string;
  parent_id: string | null;
  directory: string;
  title: string;
  time_created: number;
  time_updated: number;
  time_compacting: number | null;
  time_archived: number | null;
}

const HEAD_COLS = "id, parent_id, directory, title, time_created, time_updated, " +
  "time_compacting, time_archived";

function head(r: unknown[]): Head {
  const nz = (v: unknown) => {
    const n = int(v);
    return n === 0 ? null : n;
  };
  return {
    id: id(r[0]),
    parent_id: text(r[1]),
    directory: text(r[2]) ?? "",
    title: text(r[3]) ?? "",
    time_created: int(r[4]) ?? 0,
    time_updated: int(r[5]) ?? 0,
    time_compacting: nz(r[6]),
    time_archived: nz(r[7]),
  };
}

/** Every session row (sub-agent sessions too). */
export async function heads(db: string): Promise<Head[]> {
  return (await query(db, `SELECT ${HEAD_COLS} FROM session`)).map(head);
}

/** `event_sequence`: the change cursor, one row per session (R1 §5). */
export async function eventSeqs(db: string): Promise<Map<string, number>> {
  const rows = await query(db, "SELECT aggregate_id, seq FROM event_sequence");
  return new Map(rows.map((r) => [id(r[0]), int(r[1]) ?? -1]));
}

/** The `event_sequence` rows of some sessions. */
export async function seqsOf(db: string, ids: string[]): Promise<Map<string, number>> {
  if (ids.length === 0) return new Map();
  const rows = await query(
    db,
    `SELECT aggregate_id, seq FROM event_sequence WHERE aggregate_id IN (${
      ids.map(() => "?").join(", ")
    })`,
    ids,
  );
  return new Map(rows.map((r) => [id(r[0]), int(r[1]) ?? -1]));
}

/** The `message.data` fields the rules use. */
export interface Msg {
  id: string;
  user: boolean;
  /** `data.time.created`, else the row's `time_created`. */
  created: number;
  /** `data.time.completed`, when set and non-zero. */
  completed: number | null;
  finish: string | null;
  /** `data.parentID` (an assistant message's user message). */
  parent: string | null;
  /** `data.error` is present (any value but null). */
  error: boolean;
  error_name: string | null;
  status_code: number | null;
  error_message: string | null;
}

const MSG_COLS = "id, json_extract(data, '$.role'), " +
  "coalesce(json_extract(data, '$.time.created'), time_created), " +
  "json_extract(data, '$.time.completed'), json_extract(data, '$.finish'), " +
  "json_extract(data, '$.parentID'), json_type(data, '$.error'), " +
  "json_extract(data, '$.error.name'), json_extract(data, '$.error.data.statusCode'), " +
  "json_extract(data, '$.error.data.message')";

function msg(r: unknown[]): Msg {
  const completed = int(r[3]);
  const errType = text(r[6]);
  return {
    id: id(r[0]),
    user: text(r[1]) === "user",
    created: int(r[2]) ?? 0,
    completed: completed === 0 ? null : completed,
    finish: text(r[4]),
    parent: text(r[5]),
    error: errType !== null && errType !== "null",
    error_name: text(r[7]),
    status_code: int(r[8]),
    error_message: text(r[9]),
  };
}

/** The last message of a session (by `time_created`, then id). */
export async function lastMessage(db: string, sid: string): Promise<Msg | null> {
  const rows = await query(
    db,
    `SELECT ${MSG_COLS} FROM message WHERE session_id = ?1 ` +
      "ORDER BY time_created DESC, id DESC LIMIT 1",
    [sid],
  );
  return rows.length === 0 ? null : msg(rows[0]);
}

/** The `text` parts that hold a turn: not synthetic, not blank (blank as SQLite's `trim` of
 * ASCII whitespace sees it; Rust's `trim`, which the reader's rules use, also takes other
 * whitespace, so this holds a few more). */
export const TURN_PARTS = "json_extract(data, '$.type') = 'text' " +
  "AND typeof(json_extract(data, '$.text')) = 'text' " +
  "AND trim(json_extract(data, '$.text'), ' ' || char(9, 10, 11, 12, 13)) <> '' " +
  "AND NOT CASE typeof(json_extract(data, '$.synthetic')) " +
  "WHEN 'null' THEN 0 WHEN 'text' THEN json_extract(data, '$.synthetic') <> '' " +
  "ELSE json_extract(data, '$.synthetic') <> 0 END";

/** A message, and whether it may hold a turn (`TURN_PARTS`; a superset of the reader's rule). */
export interface IndexMsg extends Msg {
  may_have_text: boolean;
}

/** Whether a user message holds a synthetic `text` part that is exactly `marker`; read in SQL,
 * so the prompt itself never leaves SQLite. */
export async function hasSyntheticText(db: string, mid: string, marker: string): Promise<boolean> {
  const rows = await query(
    db,
    "SELECT EXISTS (SELECT 1 FROM part WHERE message_id = ?1 " +
      "AND json_extract(data, '$.type') = 'text' AND json_extract(data, '$.text') = ?2 " +
      "AND CASE typeof(json_extract(data, '$.synthetic')) WHEN 'null' THEN 0 " +
      "WHEN 'text' THEN json_extract(data, '$.synthetic') <> '' " +
      "ELSE json_extract(data, '$.synthetic') <> 0 END)",
    [mid, marker],
  );
  return truthy(rows[0]?.[0]);
}

/** Every message of a session, oldest first, each with whether it may hold a turn. */
export async function indexMessages(db: string, sid: string): Promise<IndexMsg[]> {
  const rows = await query(
    db,
    `SELECT ${MSG_COLS}, EXISTS (SELECT 1 FROM part WHERE part.message_id = message.id ` +
      `AND ${TURN_PARTS}) FROM message WHERE session_id = ?1 ORDER BY time_created, id`,
    [sid],
  );
  return rows.map((r) => ({ ...msg(r), may_have_text: truthy(r[10]) }));
}

/** A message's `text` part as read: its text (cut to `clip` characters when `clip` is given),
 * whether the cut took anything off, and whether it is synthetic. */
export interface TextPart {
  message: string;
  text: string;
  /** The text was longer than `clip`. */
  cut: boolean;
  synthetic: boolean;
}

/** The `text` parts of `mids`, in message then part id order; each text cut to `clip`
 * characters when given, so a huge part never leaves SQLite whole. */
export async function textParts(
  db: string,
  mids: string[],
  clip: number | null = null,
): Promise<TextPart[]> {
  if (mids.length === 0) return [];
  const t = "json_extract(data, '$.text')";
  const n = clip === null ? 0 : Math.trunc(clip);
  const shown = clip === null ? t : `CASE WHEN typeof(${t}) = 'text' THEN substr(${t}, 1, ${n}) END`;
  // Whether a character follows the cut (`length` would stop at an embedded NUL; `substr`
  // doesn't, so the cut is tested the way it was made).
  const cut = clip === null
    ? "0"
    : `typeof(${t}) = 'text' AND length(CAST(substr(${t}, ${n + 1}, 1) AS BLOB)) > 0`;
  const rows = await query(
    db,
    `SELECT message_id, ${shown}, ${cut}, ` +
      "json_extract(data, '$.synthetic') FROM part WHERE message_id IN (" +
      mids.map(() => "?").join(", ") +
      ") AND json_extract(data, '$.type') = 'text' ORDER BY message_id, id",
    mids,
  );
  return rows.map((r) => ({
    message: id(r[0]),
    text: text(r[1]) ?? "",
    cut: truthy(r[2]),
    synthetic: truthy(r[3]),
  }));
}

/** A `tool` part's state. */
export interface ToolPart {
  tool: string;
  status: string;
  /** `state.time.start` (a `pending` part has none). */
  start: number | null;
  /** `state.metadata` is present and not null. */
  metadata: boolean;
  error: string | null;
}

/** The tool parts of a message, in id order. */
export async function toolParts(db: string, mid: string): Promise<ToolPart[]> {
  const rows = await query(
    db,
    "SELECT json_extract(data, '$.tool'), json_extract(data, '$.state.status'), " +
      "json_extract(data, '$.state.time.start'), json_type(data, '$.state.metadata'), " +
      "json_extract(data, '$.state.error') " +
      "FROM part WHERE message_id = ?1 AND json_extract(data, '$.type') = 'tool' ORDER BY id",
    [mid],
  );
  return rows.map((r) => {
    const meta = text(r[3]);
    return {
      tool: text(r[0]) ?? "",
      status: text(r[1]) ?? "",
      start: int(r[2]),
      metadata: meta !== null && meta !== "null",
      error: text(r[4]),
    };
  });
}

/** The prose of a session's messages: every message (role, created) with its `text` parts, in
 * the reader's order, read `per` messages at a time so one reply stays bounded. */
export async function proseParts(
  db: string,
  sid: string,
  per = 200,
): Promise<{ msg: Msg; parts: TextPart[] }[]> {
  const msgs = (await query(
    db,
    `SELECT ${MSG_COLS} FROM message WHERE session_id = ?1 ORDER BY time_created, id`,
    [sid],
  )).map(msg);
  const out: { msg: Msg; parts: TextPart[] }[] = [];
  for (let i = 0; i < msgs.length; i += per) {
    const chunk = msgs.slice(i, i + per);
    const parts = await textParts(db, chunk.map((m) => m.id));
    const by = new Map<string, TextPart[]>();
    for (const p of parts) {
      const l = by.get(p.message);
      if (l) l.push(p);
      else by.set(p.message, [p]);
    }
    for (const m of chunk) out.push({ msg: m, parts: by.get(m.id) ?? [] });
  }
  return out;
}
