// agy's records (R1 agy.md §2, §5), ported from the Rust reader (`providers/agy/store.rs`):
// `conversation_summaries` rows, `steps` rows and the step metadata's creation time (protobuf
// field 1), agy's two timestamp layouts, `file://` workspace URIs and `transcript.jsonl` lines.
// Each function keeps the Rust one's result byte for byte, edge cases included.

import { trimWhitespace } from "switchyard:sdk";

/** `app_data_dir` of the CLI's rows (the desktop app writes `antigravity`). */
export const CLI_APP_DATA_DIR = "antigravity-cli";

/** Python's `str.split()` whitespace: Unicode White_Space and U+001C to U+001F. */
const PY_SPACE = /[\t\n\v\f\r \x1c-\x1f\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+/g;

/** Text cut short for a row the host clips to `n` code points (whitespace collapsed, then
 * `n - 1` and an ellipsis): whitespace collapsed and at most `n + 2` code points kept, which
 * clips to the same text (a cut can end in one space, which the host's collapse drops), so a
 * long prompt never crosses the wire whole. */
export function preclip(t: string | null, n: number): string | null {
  if (t === null) return null;
  const c = t.split(PY_SPACE).filter((w) => w !== "").join(" ");
  if (c.length <= n) return c;
  let out = "";
  let k = 0;
  for (const ch of c) {
    if (k++ === n + 2) break;
    out += ch;
  }
  return out;
}

/** The host's clip lengths (`TITLE_CLIP`, `PROMPT_CLIP`). */
export const TITLE_CLIP = 120;
export const PROMPT_CLIP = 280;

/** One `conversation_summaries` row, as the reader uses it. */
export interface SummaryRow {
  id: string;
  title: string;
  /** `workspace_uris[0]` as a path (`file://` stripped, percent-decoded). */
  workspace: string | null;
  /** `last_modified_time`, epoch ms; null for the `0001-01-01` sentinel. */
  last_modified: number | null;
  last_user_input: number | null;
  /** `CASCADE_RUN_STATUS_*` text. */
  status: string;
  not_fully_idle: boolean;
  /** A CLI conversation of its own: the CLI's `app_data_dir` and no sub-agent's (R1 §4 item 5).
   * Only these are sessions. */
  top_level: boolean;
}

/** Every column as text, the way the Rust reader turns each value into a string. */
export const SUMMARIES_SQL = "SELECT CAST(conversation_id AS TEXT), CAST(title AS TEXT), " +
  "CAST(workspace_uris AS TEXT), CAST(last_modified_time AS TEXT), " +
  "CAST(last_user_input_time AS TEXT), CAST(status AS TEXT), not_fully_idle, " +
  "CAST(app_data_dir AS TEXT), CAST(parent_conversation_id AS TEXT), nesting_depth " +
  "FROM conversation_summaries ORDER BY conversation_id";

const text = (v: unknown): string => (typeof v === "string" ? v : "");

/** A GORM `numeric` boolean: `1`/`0`, or `true`/`false` text. */
export function truthy(v: unknown): boolean {
  if (typeof v === "number") return v !== 0;
  if (typeof v === "string") return ["1", "true", "TRUE", "True"].includes(trimWhitespace(v));
  return false;
}

/** The summaries rows from `SUMMARIES_SQL`, ids not fit for a path left out. */
export function summaryRows(rows: unknown[][]): SummaryRow[] {
  const out: SummaryRow[] = [];
  for (const r of rows) {
    const row: SummaryRow = {
      id: text(r[0]),
      title: text(r[1]),
      workspace: firstWorkspace(text(r[2])),
      last_modified: tsMs(text(r[3])),
      last_user_input: tsMs(text(r[4])),
      status: text(r[5]),
      not_fully_idle: truthy(r[6]),
      top_level: text(r[7]) === CLI_APP_DATA_DIR && text(r[8]) === "" && !truthy(r[9]),
    };
    if (validId(row.id)) out.push(row);
  }
  return out;
}

/** A conversation id fit for a path component: a uuid's characters only. */
export function validId(id: string): boolean {
  return id.length > 0 && id.length <= 64 && /^[0-9a-fA-F-]+$/.test(id);
}

/** `workspace_uris` (a JSON array of `file://` URIs): the first one as a path. */
export function firstWorkspace(json: string): string | null {
  let v: unknown;
  try {
    v = JSON.parse(json);
  } catch {
    return null;
  }
  if (!Array.isArray(v) || v.length === 0 || typeof v[0] !== "string") return null;
  return fileUriPath(v[0]);
}

const utf8 = new TextEncoder();
const lossy = new TextDecoder("utf-8", { ignoreBOM: true });

function hexDigit(c: number | undefined): number | null {
  if (c === undefined) return null;
  if (c >= 0x30 && c <= 0x39) return c - 0x30;
  if (c >= 0x61 && c <= 0x66) return c - 0x61 + 10;
  if (c >= 0x41 && c <= 0x46) return c - 0x41 + 10;
  return null;
}

/** `file:///a%20b` → `/a b`. Only local `file://` URIs (empty or `localhost` host). */
export function fileUriPath(uri: string): string | null {
  if (!uri.startsWith("file://")) return null;
  let rest = uri.slice("file://".length);
  if (rest.startsWith("localhost")) rest = rest.slice("localhost".length);
  if (!rest.startsWith("/")) return null;
  const b = utf8.encode(rest);
  const out: number[] = [];
  for (let i = 0; i < b.length;) {
    const h = hexDigit(b[i + 1]);
    const l = hexDigit(b[i + 2]);
    if (b[i] === 0x25 && h !== null && l !== null) {
      out.push(h * 16 + l);
      i += 3;
      continue;
    }
    out.push(b[i]);
    i += 1;
  }
  const p = lossy.decode(new Uint8Array(out)).replace(/\/+$/, "");
  return p === "" ? "/" : p;
}

const I64_MAX = 9223372036854775807n;

/** A whole number of ASCII digits that fits an i64, as Rust's `parse::<i64>` takes it. */
function num(t: string): number | null {
  if (!/^[0-9]+$/.test(t) || BigInt(t) > I64_MAX) return null;
  return Number(t);
}

/** Days since 1970-01-01 of a proleptic Gregorian date. */
function daysFromCivil(y0: number, m: number, d: number): number {
  const y = m <= 2 ? y0 - 1 : y0;
  const era = Math.floor(y / 400);
  const yoe = y - era * 400;
  const mp = (m + 9) % 12;
  const doy = Math.floor((153 * mp + 2) / 5) + d - 1;
  const doe = yoe * 365 + Math.floor(yoe / 4) - Math.floor(yoe / 100) + doy;
  return era * 146_097 + doe - 719_468;
}

/** agy's timestamps as epoch ms: Go's `2006-01-02 15:04:05.999999-07:00` (the summaries) or RFC
 * 3339 `2026-10-07T19:24:53Z` (the transcript). Null for anything else and for years before
 * 1970 (the `0001-01-01` "unset" sentinel). */
export function tsMs(raw: string): number | null {
  const s = trimWhitespace(raw);
  const cut = [s.indexOf(" "), s.indexOf("T")].filter((i) => i >= 0);
  if (cut.length === 0) return null;
  const at = Math.min(...cut);
  const date = s.slice(0, at);
  const time = s.slice(at + 1);
  const d = splitN(date, "-", 3);
  if (d.length < 3) return null;
  const [y, mo, da] = [num(d[0]), num(d[1]), num(d[2])];
  if (y === null || mo === null || da === null) return null;
  let clock: string;
  let offMin: number;
  if (time.endsWith("Z") || time.endsWith("z")) {
    clock = time.slice(0, -1);
    offMin = 0;
  } else {
    const i = Math.max(time.lastIndexOf("+"), time.lastIndexOf("-"));
    if (i < 0) return null;
    clock = time.slice(0, i);
    const off = time.slice(i);
    const sign = off.startsWith("-") ? -1 : 1;
    const body = off.slice(1);
    const colon = body.indexOf(":");
    const [oh, om] = colon < 0 ? [num(body), 0] : [num(body.slice(0, colon)), num(body.slice(colon + 1))];
    if (oh === null || om === null) return null;
    offMin = sign * (oh * 60 + om);
  }
  const dot = clock.indexOf(".");
  const hms = dot < 0 ? clock : clock.slice(0, dot);
  const frac = dot < 0 ? "" : clock.slice(dot + 1);
  const t = splitN(hms, ":", 3);
  if (t.length < 3) return null;
  const [h, mi, se] = [num(t[0]), num(t[1]), num(t[2])];
  if (h === null || mi === null || se === null) return null;
  if (y < 1970 || mo < 1 || mo > 12 || da < 1 || da > 31 || h > 23 || mi > 59) return null;
  if (se > 60) return null;
  let ms = 0;
  if (frac !== "") {
    if (num(frac) === null) return null;
    ms = Number((frac + "000").slice(0, 3));
  }
  const days = daysFromCivil(y, mo, da);
  return ((days * 86_400 + h * 3600 + mi * 60 + se) - offMin * 60) * 1000 + ms;
}

/** Rust's `splitn(n, sep)`: at most `n` parts, the last holding the rest. */
function splitN(s: string, sep: string, n: number): string[] {
  const out: string[] = [];
  let rest = s;
  while (out.length < n - 1) {
    const i = rest.indexOf(sep);
    if (i < 0) break;
    out.push(rest.slice(0, i));
    rest = rest.slice(i + sep.length);
  }
  out.push(rest);
  return out;
}

/** One `steps` row, as the status rules use it. */
export interface Step {
  idx: number;
  step_type: number;
  status: number;
  /** `metadata` field 1, epoch ms; decoded for the statuses the stale guard looks at only. */
  created: number | null;
}

/** `CORTEX_STEP_STATUS_*` PENDING, RUNNING, GENERATING, QUEUED, and WAITING. */
export const ACTIVE = [1, 2, 8, 11];
export const WAITING = 9;

/** Statuses the stale guard looks at (their creation time is decoded). */
export const guarded = (status: number) => status === WAITING || ACTIVE.includes(status);

/** The metadata comes back as hex: the host's query service sends a blob's length only. */
export const STEPS_SQL = "SELECT idx, step_type, status, CASE WHEN status IN (1, 2, 8, 9, 11) " +
  "AND typeof(metadata) = 'blob' THEN hex(metadata) END FROM steps ORDER BY idx";

function int(v: unknown): number {
  if (typeof v !== "number" || !Number.isInteger(v)) throw new Error("steps: not an integer");
  return v;
}

export function steps(rows: unknown[][]): Step[] {
  return rows.map((r) => {
    const status = int(r[2]);
    const meta = guarded(status) && typeof r[3] === "string" ? r[3] : null;
    return {
      idx: int(r[0]),
      step_type: int(r[1]),
      status,
      created: meta === null ? null : stepCreatedMs(fromHex(meta)),
    };
  });
}

function fromHex(h: string): Uint8Array {
  const out = new Uint8Array(h.length >> 1);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(h.slice(2 * i, 2 * i + 2), 16);
  return out;
}

type Pb = { field: bigint; int?: bigint; bytes?: Uint8Array };

/** A protobuf wire reader over one message: (field, value) pairs, stopping at the first
 * malformed byte. Varints and length-delimited fields only, as the creation time needs. */
function pbFields(b: Uint8Array): Pb[] {
  let i = 0;
  const varint = (): bigint | null => {
    let v = 0n;
    for (let shift = 0n; shift < 64n; shift += 7n) {
      if (i >= b.length) return null;
      const x = b[i++];
      v |= (BigInt(x & 0x7f) << shift) & 0xffffffffffffffffn;
      if ((x & 0x80) === 0) return v;
    }
    return null;
  };
  const out: Pb[] = [];
  while (i < b.length) {
    const key = varint();
    if (key === null) break;
    const field = key >> 3n;
    const wire = key & 7n;
    if (wire === 0n) {
      const v = varint();
      if (v === null) break;
      out.push({ field, int: v });
    } else if (wire === 1n || wire === 5n) {
      const n = wire === 1n ? 8 : 4;
      if (i + n > b.length) break;
      i += n;
      out.push({ field });
    } else if (wire === 2n) {
      const n = varint();
      if (n === null || n > BigInt(b.length - i)) break;
      const bytes = b.subarray(i, i + Number(n));
      i += Number(n);
      out.push({ field, bytes });
    } else {
      break;
    }
  }
  return out;
}

/** `steps.metadata` field 1: the step's creation `Timestamp {1: seconds, 2: nanos}`, epoch ms. */
export function stepCreatedMs(meta: Uint8Array): number | null {
  const ts = pbFields(meta).find((f) => f.field === 1n && f.bytes !== undefined)?.bytes;
  if (ts === undefined) return null;
  let secs = 0n;
  let nanos = 0n;
  for (const f of pbFields(ts)) {
    if (f.field === 1n && f.int !== undefined) secs = f.int;
    if (f.field === 2n && f.int !== undefined) nanos = f.int;
  }
  if (secs > I64_MAX) return null;
  const ms = secs * 1000n + nanos / 1_000_000n;
  return ms > I64_MAX ? null : Number(ms);
}

/** What the index takes from `transcript.jsonl`: one line per settled step, append-only. */
export interface Facts {
  created: number | null;
  turns: number;
  first_prompt: string | null;
  last_prompt: string | null;
  last_reply: string | null;
  /** The newest `USER_INPUT` or `PLANNER_RESPONSE` line's `created_at`, epoch ms. */
  last_message: number | null;
  /** The newest `USER_INPUT` line's `created_at`, epoch ms. */
  last_prompt_at: number | null;
}

export const noFacts = (): Facts => ({
  created: null,
  turns: 0,
  first_prompt: null,
  last_prompt: null,
  last_reply: null,
  last_message: null,
  last_prompt_at: null,
});

/** Rust's `Option::max`: none is less than any value. */
export const maxOpt = (a: number | null, b: number | null) =>
  a === null ? b : b === null ? a : Math.max(a, b);

type Line = Record<string, unknown>;

const field = (v: unknown, k: string): unknown =>
  typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Line)[k] : undefined;

const createdAt = (v: unknown): number | null => {
  const t = field(v, "created_at");
  return typeof t === "string" ? tsMs(t) : null;
};

/** The prompt inside `<USER_REQUEST>…</USER_REQUEST>`; the whole content without the tags. */
function userRequest(content: string): string {
  const OPEN = "<USER_REQUEST>";
  const CLOSE = "</USER_REQUEST>";
  const i = content.indexOf(OPEN);
  if (i < 0) return trimWhitespace(content);
  const rest = content.slice(i + OPEN.length);
  const end = rest.indexOf(CLOSE);
  return trimWhitespace(end < 0 ? rest : rest.slice(0, end));
}

/** One transcript line's prose: a user prompt or a model reply (`PLANNER_RESPONSE.content`).
 * Anything else, or blank text, is null. */
export function lineProse(v: unknown): { user: boolean; text: string; at: number | null } | null {
  const content = field(v, "content");
  if (typeof content !== "string") return null;
  const at = createdAt(v);
  const kind = field(v, "type");
  let user: boolean;
  let t: string;
  if (kind === "USER_INPUT") {
    user = true;
    t = userRequest(content);
  } else if (kind === "PLANNER_RESPONSE") {
    user = false;
    t = trimWhitespace(content);
  } else {
    return null;
  }
  return t === "" ? null : { user, text: t, at };
}

/** One parsed transcript line folded into `facts`. */
export function foldLine(facts: Facts, v: unknown) {
  if (facts.created === null) facts.created = createdAt(v);
  const kind = field(v, "type");
  if (kind === "USER_INPUT") facts.turns += 1;
  if (kind === "USER_INPUT" || kind === "PLANNER_RESPONSE") {
    const at = createdAt(v);
    if (at !== null) {
      facts.last_message = maxOpt(facts.last_message, at);
      if (kind === "USER_INPUT") facts.last_prompt_at = maxOpt(facts.last_prompt_at, at);
    }
  }
  const p = lineProse(v);
  if (p !== null) {
    if (p.user) {
      if (facts.first_prompt === null) facts.first_prompt = p.text;
      facts.last_prompt = p.text;
    } else {
      facts.last_reply = p.text;
    }
  }
}

const strict = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

/** One line's JSON, or undefined when it isn't valid UTF-8 JSON (skipped, as serde_json does). */
export function parseLine(bytes: Uint8Array): unknown {
  try {
    return JSON.parse(strict.decode(bytes));
  } catch {
    return undefined;
  }
}
