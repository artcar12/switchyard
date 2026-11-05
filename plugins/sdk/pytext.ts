// The Python built-ins ccsession's rules lean on, with their exact semantics: a port of
// `crates/core/src/providers/claude_code/pytext.rs`. `str.split()` and `str.strip()` whitespace,
// code-point slicing, `time.strptime` for transcript timestamps and `procStart`, `int(float(v))`,
// and `os.path.normpath`.

import { type Json, PyBig, PyFloat } from "./pyjson.ts";

// Python `str.isspace()`: Unicode White_Space plus the information separators U+001C..U+001F.
const SPACE = "\\t\\n\\v\\f\\r\\u001c-\\u001f \\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029" +
  "\\u202f\\u205f\\u3000";
const SPLIT = new RegExp(`[${SPACE}]+`);
const STRIP = new RegExp(`^[${SPACE}]+|[${SPACE}]+$`, "g");
const SPACE_ONE = new RegExp(`^[${SPACE}]$`);

/** Python `c.isspace()` for one character. */
export function isPySpace(c: string): boolean {
  return SPACE_ONE.test(c);
}

/** `" ".join(text.split())`. */
export function collapse(text: string): string {
  return text.split(SPLIT).filter((w) => w !== "").join(" ");
}

/** `text.strip()`. */
export function strip(text: string): string {
  return text.replace(STRIP, "");
}

/** The number of code points in `s`. */
export function codePoints(s: string): number {
  let n = s.length;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c >= 0xd800 && c < 0xdc00 && i + 1 < s.length) {
      const d = s.charCodeAt(i + 1);
      if (d >= 0xdc00 && d < 0xe000) {
        n--;
        i++;
      }
    }
  }
  return n;
}

/** The first `n` code points of `s`. */
export function takeCodePoints(s: string, n: number): string {
  let i = 0;
  let k = 0;
  while (k < n && i < s.length) {
    const c = s.charCodeAt(i);
    i += c >= 0xd800 && c < 0xdc00 && i + 1 < s.length &&
        s.charCodeAt(i + 1) >= 0xdc00 && s.charCodeAt(i + 1) < 0xe000
      ? 2
      : 1;
    k++;
  }
  return s.slice(0, i);
}

/** ccsession `clip`: whitespace collapsed, then at most `n` code points (`n - 1` and an
 * ellipsis). `null`/`undefined` clips to `""`, as `clip(None)` does. */
export function clip(text: string | null | undefined, n: number): string {
  const t = collapse(text ?? "");
  // Fewer UTF-16 units than `n` is fewer code points too.
  if (t.length <= n || codePoints(t) <= n) return t;
  return takeCodePoints(t, Math.max(0, n - 1)) + "…";
}

function daysFromCivil(y: number, m: number, d: number): number {
  y = m <= 2 ? y - 1 : y;
  const era = Math.floor(y / 400);
  const yoe = y - era * 400;
  const mp = (m + 9) % 12;
  const doy = Math.floor((153 * mp + 2) / 5);
  const doe = yoe * 365 + Math.floor(yoe / 4) - Math.floor(yoe / 100) + doy;
  return era * 146_097 + doe - 719_468 + d - 1;
}

function daysInMonth(y: number, m: number): number {
  if (m === 2) return (y % 4 === 0 && y % 100 !== 0) || y % 400 === 0 ? 29 : 28;
  return m === 4 || m === 6 || m === 9 || m === 11 ? 30 : 31;
}

const isDigit = (c: string) => c >= "0" && c <= "9";
const nonzero = (c: string) => c >= "1" && c <= "9";

/** One `_strptime` field (C locale): the whole token, 1 or 2 characters (bytes in the Rust
 * port; a non-ASCII token never passes either way). */
function field(
  tok: string,
  one: (c: string) => boolean,
  pair: (a: string, c: string) => boolean,
): number | undefined {
  const good = tok.length === 1 ? one(tok) : tok.length === 2 ? pair(tok[0], tok[1]) : false;
  return good ? Number(tok.trimStart()) : undefined;
}

const month = (t: string) =>
  field(t, nonzero, (a, c) => (a === "1" && c >= "0" && c <= "2") || (a === "0" && nonzero(c)));
const day = (t: string) =>
  field(
    t,
    nonzero,
    (a, c) =>
      (a === "3" && (c === "0" || c === "1")) || ((a === "1" || a === "2") && isDigit(c)) ||
      ((a === "0" || a === " ") && nonzero(c)),
  );
const hour = (t: string) =>
  field(t, isDigit, (a, c) => (a === "2" && c >= "0" && c <= "3") || ((a === "0" || a === "1") && isDigit(c)));
const minute = (t: string) => field(t, isDigit, (a, c) => a >= "0" && a <= "5" && isDigit(c));
const second = (t: string) =>
  field(t, isDigit, (a, c) => (a === "6" && (c === "0" || c === "1")) || (a >= "0" && a <= "5" && isDigit(c)));

function timegm(
  y: number,
  mo: number | undefined,
  d: number | undefined,
  h: number | undefined,
  mi: number | undefined,
  s: number | undefined,
): number | undefined {
  if (mo === undefined || d === undefined || h === undefined || mi === undefined || s === undefined) {
    return undefined;
  }
  if (y < 1 || d > daysInMonth(y, mo)) return undefined;
  return daysFromCivil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s;
}

/** `s.split_once(sep)` for one or more separator characters. */
function splitOnce(s: string, seps: string): [string, string] | undefined {
  let at = -1;
  for (const c of seps) {
    const i = s.indexOf(c);
    if (i >= 0 && (at < 0 || i < at)) at = i;
  }
  return at < 0 ? undefined : [s.slice(0, at), s.slice(at + 1)];
}

const FOUR_DIGITS = /^[0-9]{4}$/;

/** ccsession `iso_ms`: `timegm(strptime(ts[:19], "%Y-%m-%dT%H:%M:%S")) * 1000`. Milliseconds and
 * any offset after the 19th code point are ignored; anything `strptime` refuses is `undefined`. */
export function isoMs(ts: string | null | undefined): number | undefined {
  if (!ts) return undefined;
  const head = takeCodePoints(ts, 19);
  const y = head.slice(0, 4);
  if (!FOUR_DIGITS.test(y)) return undefined;
  let rest = head.slice(4);
  if (!rest.startsWith("-")) return undefined;
  rest = rest.slice(1);
  const a = splitOnce(rest, "-");
  if (!a) return undefined;
  const b = splitOnce(a[1], "Tt");
  if (!b) return undefined;
  const c = splitOnce(b[1], ":");
  if (!c) return undefined;
  const d = splitOnce(c[1], ":");
  if (!d) return undefined;
  const secs = timegm(Number(y), month(a[0]), day(b[0]), hour(c[0]), minute(d[0]), second(d[1]));
  return secs === undefined ? undefined : secs * 1000;
}

/** `isoMs` of a JSON value: only a string can be parsed. */
export function isoMsJson(v: Json | undefined): number | undefined {
  return typeof v === "string" ? isoMs(v) : undefined;
}

const WEEKDAYS = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
const MONTHS = [
  "january",
  "february",
  "march",
  "april",
  "may",
  "june",
  "july",
  "august",
  "september",
  "october",
  "november",
  "december",
];

/** `time.strptime(" ".join(text.split()), "%a %b %d %H:%M:%S %Y")` read as UTC: the epoch
 * seconds of an asctime `procStart` (macOS). The weekday is checked for spelling only. */
export function asctimeSecs(text: string): number | undefined {
  const toks = collapse(text).split(" ");
  if (toks.length !== 5) return undefined;
  const [wd, mon, d, hms, y] = toks;
  const nameAt = (tok: string, names: string[]) => {
    const t = tok.toLowerCase();
    return names.findIndex((n) => t === n || (t.length === 3 && n.startsWith(t)));
  };
  if (nameAt(wd, WEEKDAYS) < 0) return undefined;
  const mo = nameAt(mon, MONTHS);
  if (mo < 0) return undefined;
  const a = splitOnce(hms, ":");
  if (!a) return undefined;
  const b = splitOnce(a[1], ":");
  if (!b) return undefined;
  if (!FOUR_DIGITS.test(y)) return undefined;
  return timegm(Number(y), mo + 1, day(d), hour(a[0]), minute(b[0]), second(b[1]));
}

const I64_LIMIT = 9.223_372_036_854_775e18;

/** ccsession `to_ms`: `int(float(v))`, for an int, a float, a bool or a numeric string;
 * `undefined` where Python raises (and for infinities and values beyond i64). */
export function toMs(v: Json | undefined): number | undefined {
  let f: number;
  if (typeof v === "number") return v;
  if (typeof v === "boolean") return v ? 1 : 0;
  if (v instanceof PyBig) f = Number(v.text);
  else if (v instanceof PyFloat) f = v.v;
  else if (typeof v === "string") {
    const p = pyFloat(v);
    if (p === undefined) return undefined;
    f = p;
  } else return undefined;
  if (!Number.isFinite(f)) return undefined;
  const t = Math.trunc(f);
  if (t < -I64_LIMIT || t >= I64_LIMIT) return undefined;
  return t === 0 ? 0 : t;
}

const ASCII = /^[\x00-\x7f]*$/;
const DECIMAL = /^[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$/;

/** Python `float(str)`: surrounding whitespace allowed, underscores only between digits,
 * `inf`/`infinity`/`nan` in any case with an optional sign. */
export function pyFloat(s: string): number | undefined {
  s = strip(s);
  if (s === "" || !ASCII.test(s)) return undefined;
  let clean = "";
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (c === "_") {
      if (!(i > 0 && isDigit(s[i - 1]) && i + 1 < s.length && isDigit(s[i + 1]))) return undefined;
      continue;
    }
    clean += c;
  }
  const body = clean.replace(/^[+-]+/, "");
  const lower = body.toLowerCase();
  if (lower === "inf" || lower === "infinity" || lower === "nan") {
    if (clean.length - body.length > 1) return undefined;
    if (lower === "nan") return NaN;
    return clean.startsWith("-") ? -Infinity : Infinity;
  }
  if (!DECIMAL.test(clean)) return undefined;
  return Number(clean);
}

/** `os.path.normpath` (posix). */
export function normpath(path: string): string {
  if (path === "") return ".";
  let initial = path.startsWith("/") ? 1 : 0;
  if (path.startsWith("//") && !path.startsWith("///")) initial = 2;
  const parts: string[] = [];
  for (const comp of path.split("/")) {
    if (comp === "" || comp === ".") continue;
    if (comp !== ".." || (initial === 0 && parts.length === 0) || parts[parts.length - 1] === "..") {
      parts.push(comp);
    } else if (parts.length > 0) parts.pop();
  }
  const out = "/".repeat(initial) + parts.join("/");
  return out === "" ? "." : out;
}

/** `os.path.basename`. */
export function basename(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

/** `os.path.splitext(os.path.basename(p))[0]`. */
export function stem(p: string): string {
  const name = basename(p);
  const lead = name.length - name.replace(/^\.+/, "").length;
  const dot = name.lastIndexOf(".");
  return dot > lead - 1 && dot >= lead ? name.slice(0, dot) : name;
}
