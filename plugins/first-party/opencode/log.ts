// The shared `opencode.log` (R1 opencode.md §1, §4 step 3.7), ported from the Rust reader
// (`crates/core/src/providers/opencode/log.rs`): the only place a permission prompt for a tool
// other than bash shows (decided 2026-10-08: storage plus the log).
//
// One append log for every opencode process, `key=value` lines, `run=<8 hex>` per process and
// no pid. What the rules read from it:
// - a line with `session.id=S` ties its `run` to S (the latest such line wins);
// - `message=loop session.id=S` is a new agent-loop step of S (it ends any prompt before it);
// - `message=asking id=per_…` in S's run is a permission prompt shown (no line is written when
//   it is answered).
//
// The file is read only when a rule needs it (a non-bash tool running ≥ 2 s in a live session),
// at most once per live poll, and only the bytes appended since the last read. The first read
// starts `FIRST_READ` bytes before the end.

import { host, HostError } from "switchyard:sdk";

/** How far back the first read (and a read after rotation, or after a long gap) starts. */
const FIRST_READ = 4 << 20;

/** The `asking` line follows the part's `time.start` by 3 to 6 ms; this absorbs clock and ordering
 * skew (R1 `ASK_SKEW_MS`). */
export const ASK_SKEW_MS = 50;

/** A line's place in the file and its timestamp. */
interface Mark {
  line: number;
  at: number;
}

class State {
  lines = 0;
  /** session id → the run of its latest line. */
  runOf = new Map<string, string>();
  /** session id → its latest `loop` line. */
  lastLoop = new Map<string, Mark>();
  /** run → its latest permission `asking` line. */
  lastAsk = new Map<string, Mark>();

  feed(line: string) {
    this.lines += 1;
    if (!line.includes("session.id=") && !line.includes("message=asking")) return;
    const kv = fields(line);
    const get = (k: string) => kv.find(([key]) => key === k)?.[1];
    const ts = get("timestamp");
    const at = ts === undefined ? null : isoMs(ts);
    if (at === null) return;
    const mark = { line: this.lines, at };
    const run = get("run");
    const message = get("message");
    const sid = get("session.id");
    if (sid !== undefined) {
      if (run !== undefined) this.runOf.set(sid, run);
      if (message === "loop") this.lastLoop.set(sid, mark);
    } else if (
      message === "asking" && get("id")?.startsWith("per_") === true && run !== undefined
    ) {
      this.lastAsk.set(run, mark);
    }
  }

  /** R1 `oc_log_waiting`: S's run asked for a permission at or after `since − ASK_SKEW_MS`, and
   * no `loop` line of S at or after `since` came after that ask. */
  asked(sid: string, since: number): boolean {
    const run = this.runOf.get(sid);
    const ask = run === undefined ? undefined : this.lastAsk.get(run);
    if (ask === undefined) return false;
    if (ask.at < since - ASK_SKEW_MS) return false;
    const l = this.lastLoop.get(sid);
    return !(l !== undefined && l.at >= since && l.line > ask.line);
  }
}

const NL = 0x0a;
const lossy = new TextDecoder("utf-8", { ignoreBOM: true });

/** The log as far as it has been read. */
export class LogTail {
  /** The file read so far (its inode), and the offset after the last complete line. */
  private file: number | null = null;
  private pos = 0;
  /** Whether this poll has read the file already. */
  private fresh = false;
  private state = new State();

  /** The log at `path` (it may not exist), or null for a tail fed only by `feed`. */
  constructor(private path: string | null) {}

  /** Lines given by hand (tests). */
  feed(lines: string[]) {
    for (const l of lines) this.state.feed(l);
  }

  /** A new live poll: the next question reads what was appended since the last one. */
  newPoll() {
    this.fresh = false;
  }

  /** Whether the log shows a permission prompt for session `sid` since `since` (epoch ms) with
   * no agent-loop step after it. */
  async asked(sid: string, since: number): Promise<boolean> {
    if (!this.fresh) {
      this.fresh = true;
      // An unreadable log only costs the inferred waits (R1 §4 option (a), residual 2).
      try {
        await this.refresh();
      } catch {
        // Kept as read.
      }
    }
    return this.state.asked(sid, since);
  }

  private async refresh() {
    if (this.path === null) return;
    let st;
    try {
      st = await host.fs.stat(this.path);
      if (st.kind !== "file") throw new HostError("not_regular", "not a regular file");
    } catch (e) {
      this.file = null;
      this.state = new State();
      throw e;
    }
    const len = st.size;
    if (this.file !== st.ino || len < this.pos) {
      // A new or truncated file: start over.
      this.file = st.ino;
      this.state = new State();
      this.pos = 0;
    }
    let skipPartial = false;
    if (len - this.pos > FIRST_READ) {
      this.pos = len - FIRST_READ;
      skipPartial = true;
    }
    if (len === this.pos) return;
    const buf = (await host.fs.read(this.path, { offset: this.pos, max: len - this.pos })).bytes;
    let start = 0;
    if (skipPartial) {
      const i = buf.indexOf(NL);
      if (i < 0) return;
      start = i + 1;
    }
    // Only complete lines; a line still being written is read next time.
    const last = buf.lastIndexOf(NL);
    if (last < 0 || last + 1 <= start) {
      this.pos += start;
      return;
    }
    const end = last + 1;
    let at = start;
    while (at < end) {
      const nl = buf.indexOf(NL, at);
      if (nl > at) this.state.feed(lossy.decode(buf.subarray(at, nl)));
      at = nl + 1;
    }
    this.pos += end;
  }
}

/** `key=value` pairs; a value may be double-quoted (with `\"` inside). */
export function fields(line: string): [string, string][] {
  const out: [string, string][] = [];
  let rest = line;
  for (;;) {
    rest = rest.replace(/^ +/, "");
    if (rest === "") break;
    const eq = rest.indexOf("=");
    if (eq < 0) break;
    const key = rest.slice(0, eq);
    if (key.includes(" ")) {
      // Not a pair: skip the word.
      const sp = rest.indexOf(" ");
      rest = sp < 0 ? "" : rest.slice(sp + 1);
      continue;
    }
    const after = rest.slice(eq + 1);
    let value: string;
    let next: string;
    if (after.startsWith('"')) {
      const q = after.slice(1);
      let i = 0;
      while (i < q.length && q[i] !== '"') i += q[i] === "\\" ? 2 : 1;
      i = Math.min(i, q.length);
      value = q.slice(0, i);
      next = q.slice(i + 1);
    } else {
      const sp = after.indexOf(" ");
      const i = sp < 0 ? after.length : sp;
      value = after.slice(0, i);
      next = after.slice(i);
    }
    out.push([key, value]);
    rest = next;
  }
  return out;
}

function daysFromCivil(y: number, m: number, d: number): number {
  const yy = m <= 2 ? y - 1 : y;
  const era = Math.floor(yy / 400);
  const yoe = yy - era * 400;
  const mp = (m + 9) % 12;
  const doy = Math.floor((153 * mp + 2) / 5);
  const doe = yoe * 365 + Math.floor(yoe / 4) - Math.floor(yoe / 100) + doy;
  return era * 146097 + doe - 719468 + d - 1;
}

function daysInMonth(y: number, m: number): number {
  if (m === 2) return (y % 4 === 0 && y % 100 !== 0) || y % 400 === 0 ? 29 : 28;
  return [4, 6, 9, 11].includes(m) ? 30 : 31;
}

const isDigit = (c: string | undefined) => c !== undefined && c >= "0" && c <= "9";
const nonzero = (c: string | undefined) => c !== undefined && c >= "1" && c <= "9";

/** One `_strptime` field: a 1- or 2-character token (`pytext::field`). */
function field(
  tok: string,
  one: (c: string) => boolean,
  pair: (a: string, c: string) => boolean,
): number | null {
  const good = tok.length === 1 ? one(tok) : tok.length === 2 ? pair(tok[0], tok[1]) : false;
  return good ? Number(tok.replace(/^\s+/, "")) : null;
}

const month = (t: string) =>
  field(t, nonzero, (a, c) => (a === "1" && c >= "0" && c <= "2") || (a === "0" && nonzero(c)));
const day = (t: string) =>
  field(t, nonzero, (a, c) =>
    (a === "3" && (c === "0" || c === "1")) ||
    ((a === "1" || a === "2") && isDigit(c)) ||
    ((a === "0" || a === " ") && nonzero(c)));
const hour = (t: string) =>
  field(t, isDigit, (a, c) => (a === "2" && c >= "0" && c <= "3") || ((a === "0" || a === "1") && isDigit(c)));
const minute = (t: string) => field(t, isDigit, (a, c) => a >= "0" && a <= "5" && isDigit(c));
const second = (t: string) =>
  field(t, isDigit, (a, c) => (a === "6" && (c === "0" || c === "1")) || (a >= "0" && a <= "5" && isDigit(c)));

/** ccsession `iso_ms` (`pytext::iso_ms`): the first 19 code points as
 * `%Y-%m-%dT%H:%M:%S`, in whole seconds. */
function isoSecondsMs(ts: string): number | null {
  if (ts === "") return null;
  const head = [...ts].slice(0, 19).join("");
  const y = head.slice(0, 4);
  if (y.length < 4 || !/^[0-9]{4}$/.test(y)) return null;
  let rest = head.slice(4);
  if (!rest.startsWith("-")) return null;
  rest = rest.slice(1);
  const split = (s: string, sep: RegExp): [string, string] | null => {
    const m = sep.exec(s);
    return m === null ? null : [s.slice(0, m.index), s.slice(m.index + 1)];
  };
  const a = split(rest, /-/);
  if (a === null) return null;
  const b = split(a[1], /[Tt]/);
  if (b === null) return null;
  const c = split(b[1], /:/);
  if (c === null) return null;
  const d = split(c[1], /:/);
  if (d === null) return null;
  const [mo, dd, h, mi, s] = [month(a[0]), day(b[0]), hour(c[0]), minute(d[0]), second(d[1])];
  if (mo === null || dd === null || h === null || mi === null || s === null) return null;
  const yr = Number(y);
  if (yr < 1 || dd > daysInMonth(yr, mo)) return null;
  return (daysFromCivil(yr, mo, dd) * 86400 + h * 3600 + mi * 60 + s) * 1000;
}

/** `2026-10-07T20:16:02.497Z` → epoch ms (the fraction to the millisecond). */
export function isoMs(ts: string): number | null {
  const secs = isoSecondsMs(ts);
  if (secs === null) return null;
  let frac = 0;
  if (ts.slice(19, 20) === ".") {
    const digits = (/^[0-9]{0,3}/.exec(ts.slice(20)) ?? [""])[0];
    if (digits === "") return null;
    frac = Number(digits) * 10 ** (3 - digits.length);
  }
  return secs + frac;
}
