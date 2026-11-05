// Python's `json.loads` and `json.dumps` (defaults), as ccsession uses them: a port of
// `crates/core/src/providers/claude_code/pyjson.rs`, for a reader that must match Python byte for
// byte.
//
// `JSON.parse` differs from Python in ways a reader can see: it refuses `NaN`/`Infinity`, which
// Python reads; it keeps no difference between `1` and `1.0`; it reorders integer-like object keys
// (the mentions rule matches paths in `json.dumps(tool_use.input)`, so key order decides ties); and
// it keeps a lone surrogate escape. Here objects are `Map`s in source order (a repeated key keeps
// its first position and takes the last value, as a Python dict does), a float is a `PyFloat`, an
// integer beyond JavaScript's safe range is a `PyBig` (its decimal text), and a lone surrogate
// escape becomes U+FFFD, as in the Rust port. `dumps` writes `ensure_ascii`, `", "` / `": "`
// separators and Python's float repr.
//
// Differences left (as the Rust port): nesting deeper than `MAX_DEPTH` is an error. And one of its
// own: an integer between 2^53 and 2^63 reads as an exact `PyBig`, which `toMs` rounds to a double.

const MAX_DEPTH = 512;

/** A JSON float (Python `float`): kept apart from an integer, which is a plain `number`. */
export class PyFloat {
  constructor(readonly v: number) {}
}

/** An integer beyond JavaScript's safe range, as its decimal text (Python ints are unbounded). */
export class PyBig {
  constructor(readonly text: string) {}
}

export type Json =
  | null
  | boolean
  | number
  | string
  | PyFloat
  | PyBig
  | Json[]
  | JsonObj;

export type JsonObj = Map<string, Json>;

export function isObj(v: Json | undefined): v is JsonObj {
  return v instanceof Map;
}

/** Python truthiness. */
export function truthy(v: Json | undefined): boolean {
  if (v === undefined || v === null) return false;
  if (typeof v === "boolean") return v;
  if (typeof v === "number") return v !== 0;
  if (typeof v === "string") return v.length > 0;
  if (v instanceof PyFloat) return v.v !== 0;
  if (v instanceof PyBig) return true;
  if (Array.isArray(v)) return v.length > 0;
  return v.size > 0;
}

/** `d.get(key)` on an object; `undefined` for a missing key or a non-object. */
export function get(d: Json | undefined, key: string): Json | undefined {
  return d instanceof Map ? d.get(key) : undefined;
}

/** `d.get(key)` as a string, `undefined` when missing or not a string. */
export function getStr(d: Json | undefined, key: string): string | undefined {
  const v = get(d, key);
  return typeof v === "string" ? v : undefined;
}

/** `d.get(key)` as a non-empty string. */
export function getText(d: Json | undefined, key: string): string | undefined {
  const v = getStr(d, key);
  return v ? v : undefined;
}

/** `bool(d.get(key))`. */
export function getTruthy(d: Json | undefined, key: string): boolean {
  return truthy(get(d, key));
}

/** Which parts of a value to keep. Everything is still parsed and validated exactly as `loads`
 * does (a text `json.loads` refuses is refused here too); only what `want` leaves out isn't
 * built. `"all"`: the whole value. `{ keys }`: an object keeps only these keys, each as its own
 * `Want` says (any other value is kept whole). `{ each }`: an array's elements, each as this
 * `Want` (any other value is kept whole). */
export type Want = "all" | { keys: Map<string, Want> } | { each: Want };

/** A `{ keys }` want from a plain object. */
export function keys(k: Record<string, Want>): Want {
  return { keys: new Map(Object.entries(k)) };
}

export class ParseError extends Error {
  constructor() {
    super("not JSON");
    this.name = "ParseError";
  }
}

/** `json.loads(text)`. Throws `ParseError`. */
export function loads(text: string, want: Want = "all"): Json {
  if (text.charCodeAt(0) === 0xfeff) throw new ParseError(); // "Unexpected UTF-8 BOM"
  const p = new Parser(text);
  p.ws();
  const v = p.value(want);
  p.ws();
  if (p.i !== text.length) throw new ParseError(); // "Extra data"
  return v;
}

/** `loads`, or `undefined` for text it refuses. */
export function tryLoads(text: string, want: Want = "all"): Json | undefined {
  try {
    return loads(text, want);
  } catch (e) {
    if (e instanceof ParseError) return undefined;
    throw e;
  }
}

// The first quote, backslash or control character from `lastIndex`: where a string's plain run
// ends.
const STOP = /["\\\u0000-\u001f]/g;
const NUMBER = /-?(?:0|[1-9][0-9]*)(\.[0-9]+)?([eE][-+]?[0-9]+)?/y;
const HEX4 = /^[0-9a-fA-F]{4}$/;

class Parser {
  i = 0;
  depth = 0;
  constructor(readonly s: string) {}

  ws() {
    const s = this.s;
    let i = this.i;
    for (;;) {
      const c = s.charCodeAt(i);
      if (c === 0x20 || c === 0x09 || c === 0x0a || c === 0x0d) i++;
      else break;
    }
    this.i = i;
  }

  eat(lit: string): boolean {
    if (this.s.startsWith(lit, this.i)) {
      this.i += lit.length;
      return true;
    }
    return false;
  }

  enter() {
    if (++this.depth > MAX_DEPTH) throw new ParseError();
  }

  value(want: Want): Json {
    const c = this.s.charCodeAt(this.i);
    switch (c) {
      case 0x7b: { // {
        this.enter();
        const v = this.object(want);
        this.depth--;
        return v;
      }
      case 0x5b: { // [
        this.enter();
        const v = this.array(want);
        this.depth--;
        return v;
      }
      case 0x22: // "
        this.i++;
        return this.string();
      case 0x6e: // n
        if (this.eat("null")) return null;
        break;
      case 0x74: // t
        if (this.eat("true")) return true;
        break;
      case 0x66: // f
        if (this.eat("false")) return false;
        break;
      case 0x4e: // N
        if (this.eat("NaN")) return new PyFloat(NaN);
        break;
      case 0x49: // I
        if (this.eat("Infinity")) return new PyFloat(Infinity);
        break;
      case 0x2d: // -
        if (this.eat("-Infinity")) return new PyFloat(-Infinity);
        return this.number();
      default:
        if (c >= 0x30 && c <= 0x39) return this.number();
    }
    throw new ParseError();
  }

  /** `value` without building it: the same grammar, the same errors. */
  skip() {
    const c = this.s.charCodeAt(this.i);
    switch (c) {
      case 0x7b:
        this.enter();
        this.skipSeq(0x7d, true);
        this.depth--;
        return;
      case 0x5b:
        this.enter();
        this.skipSeq(0x5d, false);
        this.depth--;
        return;
      case 0x22:
        this.i++;
        this.skipString();
        return;
      case 0x6e:
        if (this.eat("null")) return;
        break;
      case 0x74:
        if (this.eat("true")) return;
        break;
      case 0x66:
        if (this.eat("false")) return;
        break;
      case 0x4e:
        if (this.eat("NaN")) return;
        break;
      case 0x49:
        if (this.eat("Infinity")) return;
        break;
      case 0x2d:
        if (this.eat("-Infinity")) return;
        this.numberEnd();
        return;
      default:
        if (c >= 0x30 && c <= 0x39) {
          this.numberEnd();
          return;
        }
    }
    throw new ParseError();
  }

  /** After a member or element: `,` (more follow) or `close` (done). */
  next(close: number): boolean {
    this.ws();
    const c = this.s.charCodeAt(this.i);
    if (c === 0x2c) {
      this.i++;
      this.ws();
      return true;
    }
    if (c === close) {
      this.i++;
      return false;
    }
    throw new ParseError();
  }

  /** `"key":` with the whitespace after the colon. */
  key(build: boolean): string {
    if (this.s.charCodeAt(this.i) !== 0x22) throw new ParseError();
    this.i++;
    let k = "";
    if (build) k = this.string();
    else this.skipString();
    this.ws();
    if (this.s.charCodeAt(this.i) !== 0x3a) throw new ParseError();
    this.i++;
    this.ws();
    return k;
  }

  skipSeq(close: number, keyed: boolean) {
    this.i++;
    this.ws();
    if (this.s.charCodeAt(this.i) === close) {
      this.i++;
      return;
    }
    do {
      if (keyed) this.key(false);
      this.skip();
    } while (this.next(close));
  }

  skipString() {
    const s = this.s;
    for (;;) {
      STOP.lastIndex = this.i;
      if (!STOP.test(s)) throw new ParseError();
      const at = STOP.lastIndex - 1;
      const c = s.charCodeAt(at);
      if (c === 0x22) {
        this.i = at + 1;
        return;
      }
      if (c !== 0x5c) throw new ParseError(); // a control character
      const e = s.charCodeAt(at + 1);
      this.i = at + 2;
      if (e === 0x75) this.hex4(); // u
      else if (!isEscape(e)) throw new ParseError();
    }
  }

  object(want: Want): JsonObj {
    this.i++;
    const out: JsonObj = new Map();
    this.ws();
    if (this.s.charCodeAt(this.i) === 0x7d) {
      this.i++;
      return out;
    }
    const only = typeof want === "object" && "keys" in want ? want.keys : null;
    do {
      const k = this.key(true);
      const member: Want | undefined = only ? only.get(k) : "all";
      if (member === undefined) {
        this.skip();
        continue;
      }
      // A Python dict: a repeated key keeps its first position and takes the last value (a Map
      // does the same).
      out.set(k, this.value(member));
    } while (this.next(0x7d));
    return out;
  }

  array(want: Want): Json[] {
    const elem: Want = typeof want === "object" && "each" in want ? want.each : "all";
    this.i++;
    const out: Json[] = [];
    this.ws();
    if (this.s.charCodeAt(this.i) === 0x5d) {
      this.i++;
      return out;
    }
    do out.push(this.value(elem)); while (this.next(0x5d));
    return out;
  }

  /** After the opening quote. Strict, as Python's default: raw control characters are refused. */
  string(): string {
    const s = this.s;
    let out = "";
    for (;;) {
      STOP.lastIndex = this.i;
      if (!STOP.test(s)) throw new ParseError();
      const at = STOP.lastIndex - 1;
      const c = s.charCodeAt(at);
      if (c === 0x22) {
        const run = s.slice(this.i, at);
        this.i = at + 1;
        return out ? out + run : run;
      }
      if (c !== 0x5c) throw new ParseError();
      out += s.slice(this.i, at);
      const e = s.charCodeAt(at + 1);
      this.i = at + 2;
      switch (e) {
        case 0x22:
          out += '"';
          break;
        case 0x5c:
          out += "\\";
          break;
        case 0x2f:
          out += "/";
          break;
        case 0x62:
          out += "\b";
          break;
        case 0x66:
          out += "\f";
          break;
        case 0x6e:
          out += "\n";
          break;
        case 0x72:
          out += "\r";
          break;
        case 0x74:
          out += "\t";
          break;
        case 0x75: {
          const hi = this.hex4();
          if (hi >= 0xd800 && hi < 0xdc00 && s.startsWith("\\u", this.i)) {
            const save = this.i;
            this.i += 2;
            const lo = this.hex4();
            if (lo >= 0xdc00 && lo < 0xe000) {
              out += String.fromCharCode(hi, lo);
              break;
            }
            this.i = save;
            out += "�";
            break;
          }
          out += hi >= 0xd800 && hi < 0xe000 ? "�" : String.fromCharCode(hi);
          break;
        }
        default:
          throw new ParseError();
      }
    }
  }

  hex4(): number {
    const h = this.s.slice(this.i, this.i + 4);
    if (!HEX4.test(h)) throw new ParseError();
    this.i += 4;
    return parseInt(h, 16);
  }

  /** `-?(0|[1-9]\d*)(\.\d+)?([eE][-+]?\d+)?`; an integer when there is neither part. */
  number(): Json {
    const start = this.i;
    const float = this.numberEnd();
    const text = this.s.slice(start, this.i);
    if (float) return new PyFloat(Number(text));
    const n = Number(text);
    return Number.isSafeInteger(n) ? n : new PyBig(text);
  }

  numberEnd(): boolean {
    NUMBER.lastIndex = this.i;
    const m = NUMBER.exec(this.s);
    if (!m) throw new ParseError();
    this.i = NUMBER.lastIndex;
    return m[1] !== undefined || m[2] !== undefined;
  }
}

function isEscape(c: number): boolean {
  // " \ / b f n r t
  return c === 0x22 || c === 0x5c || c === 0x2f || c === 0x62 || c === 0x66 || c === 0x6e ||
    c === 0x72 || c === 0x74;
}

/** `json.dumps(v)` with Python's defaults. */
export function dumps(v: Json): string {
  if (v === null) return "null";
  if (v === true) return "true";
  if (v === false) return "false";
  if (typeof v === "number") return String(v);
  if (typeof v === "string") return dumpStr(v);
  if (v instanceof PyFloat) return floatRepr(v.v);
  if (v instanceof PyBig) return v.text;
  if (Array.isArray(v)) return "[" + v.map(dumps).join(", ") + "]";
  const parts: string[] = [];
  for (const [k, x] of v) parts.push(dumpStr(k) + ": " + dumps(x));
  return "{" + parts.join(", ") + "}";
}

// Anything `ensure_ascii` escapes: not printable ASCII, or a quote or backslash.
const ESCAPED = /[^ !#-[\]-~]/g;

/** `ensure_ascii` string: printable ASCII as is, everything else escaped (astral characters as
 * surrogate pairs), lowercase hex. */
function dumpStr(s: string): string {
  return '"' + s.replace(ESCAPED, (c) => {
    switch (c) {
      case '"':
        return '\\"';
      case "\\":
        return "\\\\";
      case "\n":
        return "\\n";
      case "\r":
        return "\\r";
      case "\t":
        return "\\t";
      case "\b":
        return "\\b";
      case "\f":
        return "\\f";
      default:
        return "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0");
    }
  }) + '"';
}

/** Python's `float.__repr__` as `json.dumps` writes it (`NaN`, `Infinity`, `-Infinity`). */
export function floatRepr(f: number): string {
  if (Number.isNaN(f)) return "NaN";
  if (!Number.isFinite(f)) return f > 0 ? "Infinity" : "-Infinity";
  if (f === 0) return Object.is(f, -0) ? "-0.0" : "0.0";
  // `toExponential()` with no argument is the shortest round-trip digit string, as Python's repr.
  const sci = Math.abs(f).toExponential();
  const [mant, e] = sci.split("e");
  const exp = Number(e);
  const digits = mant.replace(".", "");
  const sign = f < 0 ? "-" : "";
  if (exp < -4 || exp >= 16) {
    const frac = digits.length > 1 ? "." + digits.slice(1) : "";
    const esign = exp < 0 ? "-" : "+";
    return `${sign}${digits[0]}${frac}e${esign}${String(Math.abs(exp)).padStart(2, "0")}`;
  }
  const decpt = exp + 1;
  const n = digits.length;
  let body: string;
  if (decpt <= 0) body = "0." + "0".repeat(-decpt) + digits;
  else if (decpt >= n) body = digits + "0".repeat(decpt - n) + ".0";
  else body = digits.slice(0, decpt) + "." + digits.slice(decpt);
  return sign + body;
}
