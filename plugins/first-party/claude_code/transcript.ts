// Transcripts (`<claude_dir>/projects/*/*.jsonl`): ccsession `TranscriptScan` and its helpers
// (`_text`, `api_error`, `notifications`, `outcome_of`), read incrementally. A port of
// `crates/core/src/providers/claude_code/transcript.rs`; the comments there say why each rule is
// as it is.

import { pyjson, pytext } from "switchyard:sdk";

type Json = pyjson.Json;
const { get, getStr, getTruthy, isObj, keys } = pyjson;
const { isoMsJson, strip } = pytext;

/** A user entry that starts with this is an interrupt (also "... for tool use]"). */
export const INTERRUPTED = "[Request interrupted by user";

const AGENT_TOOLS = new Set(["Agent", "Task"]);
const SHELL_TOOL = "Bash";

const BLOCK = keys({
  type: "all",
  text: "all",
  id: "all",
  name: "all",
  input: "all",
  tool_use_id: "all",
  is_error: "all",
});
const ORIGIN = keys({
  kind: "all",
  fromSession: "all",
  from: "all",
  hostInjected: "all",
  handback: "all",
});
/** The parts of a transcript entry this module and `prose` read. **A key read from an entry
 * must be listed here**, or it reads as missing. */
export const ENTRY = keys({
  type: "all",
  customTitle: "all",
  aiTitle: "all",
  summary: "all",
  timestamp: "all",
  cwd: "all",
  gitBranch: "all",
  isSidechain: "all",
  isMeta: "all",
  isCompactSummary: "all",
  origin: ORIGIN,
  uuid: "all",
  message: keys({ content: { each: BLOCK }, model: "all" }),
  toolUseResult: keys({
    agentId: "all",
    status: "all",
    resumedAgentId: "all",
    backgroundTaskId: "all",
  }),
  isApiErrorMessage: "all",
  quotaLimits: keys({ resetsAt: "all" }),
  apiErrorStatus: "all",
  error: "all",
  operation: "all",
  content: "all",
  attachment: keys({
    type: "all",
    prompt: "all",
    commandMode: "all",
    isMeta: "all",
    origin: ORIGIN,
  }),
});

/** `Option::max` for epoch ms: a missing value loses. */
export function maxOpt(a: number | null, b: number | null): number | null {
  if (a === null) return b;
  if (b === null) return a;
  return a > b ? a : b;
}

const opt = (v: number | undefined): number | null => v ?? null;

function promptOrigin(d: Json | undefined): boolean | null {
  const origin = get(d, "origin");
  switch (getStr(origin, "kind")) {
    case undefined:
      return null;
    case "human":
      return true;
    case "task-notification":
    case "coordinator":
      return false;
    case "peer":
      return !getTruthy(origin, "handback") &&
        (getTruthy(origin, "fromSession") ||
          (getTruthy(origin, "from") && getTruthy(origin, "hostInjected")));
    default:
      return null;
  }
}

function hasOrigin(d: Json | undefined): boolean {
  return getStr(get(d, "origin"), "kind") !== undefined;
}

function imageOnly(content: Json | undefined): boolean {
  if (!Array.isArray(content)) return false;
  const kind = (k: string) => content.some((b) => isObj(b) && getStr(b, "type") === k);
  return kind("image") && !kind("tool_result");
}

function isTextPrompt(content: Json | undefined): boolean {
  const txt = strip(textOf(content));
  return (txt !== "" && !txt.startsWith("<")) || imageOnly(content);
}

const CONTEXT_TAGS = ["system-reminder", "artifact-view-context"];

/** Stripped text without the closed context blocks it leads with (SY-43). */
export function unwrapContext(txt: string): string {
  const rest = pastContext(txt);
  if (rest.length < txt.length && CONTEXT_TAGS.some((t) => rest.includes(`</${t}>`))) return txt;
  return rest;
}

function pastContext(txt: string): string {
  next: for (;;) {
    for (const tag of CONTEXT_TAGS) {
      if (!txt.startsWith("<" + tag)) continue;
      const after = txt.slice(1 + tag.length);
      const c = after[0];
      if (!(c === ">" || c === " " || c === "\t" || c === "\n")) continue;
      const close = `</${tag}>`;
      const end = after.indexOf(close);
      if (end < 0) return txt;
      txt = strip(after.slice(end + close.length));
      continue next;
    }
    return txt;
  }
}

/** ccsession `_text`: string content as is, else the text blocks joined by newlines. */
export function textOf(content: Json | undefined): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  const parts: string[] = [];
  for (const b of content) {
    if (isObj(b) && getStr(b, "type") === "text") parts.push(getStr(b, "text") ?? "");
  }
  return parts.join("\n");
}

export interface ApiError {
  kind: string | null;
  api_status: number | null;
  resets_at: number | null;
  at: number | null;
}

const I64_MAX = 9.223372036854775807e18;

/** ccsession `api_error`: the facts of an `isApiErrorMessage` entry, else null. */
export function apiError(e: Json): ApiError | null {
  if (!getTruthy(e, "isApiErrorMessage")) return null;
  const q = get(e, "quotaLimits");
  const quota = isObj(q) ? q : undefined;
  const r = get(quota, "resetsAt");
  let resets_at: number | null = null;
  if (r === true) resets_at = 1000;
  else if (typeof r === "number" && r > 0) {
    // i64 `checked_mul`: an overflow is none.
    resets_at = r * 1000 < I64_MAX ? r * 1000 : null;
  } else if (r instanceof pyjson.PyFloat && r.v > 0 && Number.isFinite(r.v * 1000)) {
    const ms = Math.trunc(r.v * 1000);
    resets_at = ms < 9.2e18 ? ms : null;
  }
  const s = get(e, "apiErrorStatus");
  const api_status = typeof s === "number" && s >= 100 && s <= 599 ? s : null;
  return {
    kind: getStr(e, "error") ?? null,
    api_status,
    resets_at,
    at: opt(isoMsJson(get(e, "timestamp"))),
  };
}

function notificationBlocks(text: string): string[] {
  const OPEN = "<task-notification>";
  const CLOSE = "</task-notification>";
  const out: string[] = [];
  let i = 0;
  for (;;) {
    const start = text.indexOf(OPEN, i);
    if (start < 0) break;
    const c = text.indexOf(CLOSE, start + OPEN.length);
    if (c < 0) break;
    const end = c + CLOSE.length;
    out.push(text.slice(start, end));
    i = end;
  }
  return out;
}

function message(e: Json): Json | undefined {
  const m = get(e, "message");
  return isObj(m) ? m : undefined;
}

function notifications(e: Json): string[] {
  let text: string | undefined;
  switch (getStr(e, "type")) {
    case "queue-operation":
      if (getStr(e, "operation") === "enqueue") text = getStr(e, "content");
      break;
    case "user":
      text = textOf(get(message(e), "content"));
      break;
    case "attachment": {
      const a = get(e, "attachment");
      const att = pyjson.truthy(a) ? a : undefined;
      if (getStr(att, "type") === "queued_command") text = getStr(att, "prompt");
      break;
    }
  }
  return text === undefined ? [] : notificationBlocks(text);
}

const LOWER_RUN = /^[a-z_]+/;

/** `<status>([a-z_]+)</status>`, first match. */
function taskStatus(block: string): string | null {
  let i = 0;
  for (;;) {
    const o = block.indexOf("<status>", i);
    if (o < 0) return null;
    const s = o + "<status>".length;
    const m = LOWER_RUN.exec(block.slice(s, s + 256));
    const n = m ? m[0].length : 0;
    if (n > 0 && block.startsWith("</status>", s + n)) return block.slice(s, s + n);
    i = o + 1;
  }
}

/** `<task-id>([^<]+)</task-id>`, every match. */
function taskIds(block: string): string[] {
  const out: string[] = [];
  let i = 0;
  for (;;) {
    const o = block.indexOf("<task-id>", i);
    if (o < 0) return out;
    const s = o + "<task-id>".length;
    const lt = block.indexOf("<", s);
    const n = (lt < 0 ? block.length : lt) - s;
    if (n > 0 && block.startsWith("</task-id>", s + n)) {
      out.push(block.slice(s, s + n));
      i = s + n + "</task-id>".length;
    } else i = o + 1;
  }
}

export type Outcome = "ok" | "error" | "interrupted";

/** `Option<u64>` ordering: a missing one is the least. */
function after(a: number | null, b: number | null): boolean {
  if (a === null) return false;
  if (b === null) return true;
  return a > b;
}

function outcomeOf(
  err: ApiError | null,
  errAt: number | null,
  interruptAt: number | null,
  newestAt: number | null,
): [Outcome, ApiError | null, boolean] {
  if (err !== null && (interruptAt === null || after(errAt, interruptAt))) {
    return ["error", err, errAt === newestAt];
  }
  if (interruptAt !== null) return ["interrupted", null, false];
  return ["ok", null, false];
}

interface Call {
  tool: string;
  launched: number | null;
  task: string | null;
}

/** What a scan knows about a transcript (ccsession `TranscriptScan.facts()`). */
export interface Facts {
  id: string;
  cwd: string | null;
  branch: string | null;
  title: string | null;
  first_prompt: string | null;
  last_prompt: string | null;
  last_reply: string | null;
  created: number | null;
  last: number | null;
  last_message: number | null;
  last_prompt_at: number | null;
  turns: number;
  /** Repo name -> count, in first-mention order. */
  mentions: [string, number][];
  outcome: Outcome;
  error: ApiError | null;
  error_newest: boolean;
  /** Launch ms of each subagent or background shell still running. */
  agents: (number | null)[];
  agents_done_at: number | null;
  path: string | null;
}

/** The facts of a session with no transcript (a desktop record alone). */
export function bareFacts(id: string, turns: number): Facts {
  return {
    id,
    cwd: null,
    branch: null,
    title: null,
    first_prompt: null,
    last_prompt: null,
    last_reply: null,
    created: null,
    last: null,
    last_message: null,
    last_prompt_at: null,
    turns,
    mentions: [],
    outcome: "ok",
    error: null,
    error_newest: false,
    agents: [],
    agents_done_at: null,
    path: null,
  };
}

const U32_MAX = 4294967295;
const MENTION_CHAR = /[A-Za-z0-9._-]/;

/** ccsession `TranscriptScan`: a resumable pass over one transcript. `feed` takes one complete
 * line at a time; the caller keeps the byte offset. */
export class TranscriptScan {
  /** `projects_root` without trailing slashes, then `/`: the mentions prefix. */
  private root: string;
  /** Bytes read so far (complete lines only), and the file's inode then. */
  offset = 0;
  ino: number | null = null;
  private n = 0;
  private first: string | null = null;
  private lastUser: string | null = null;
  private lastAsst: string | null = null;
  private lastUserAt: number | null = null;
  private lastAsstAt: number | null = null;
  private lastPromptAt: number | null = null;
  private commandAt: number | null = null;
  private title: string | null = null;
  private cwd: string | null = null;
  private branch: string | null = null;
  private t0: Json | undefined = undefined;
  private t1: Json | undefined = undefined;
  private turns = 0;
  private mentions: [string, number][] = [];
  private mentionIx = new Map<string, number>();
  private err: ApiError | null = null;
  private errAt: number | null = null;
  private interruptAt: number | null = null;
  private newestAt: number | null = null;
  private calls = new Map<string, Call>();
  private agents = new Map<string, number | null>();
  private agentsDoneAt: number | null = null;
  private ended = new Map<string, number | null>();
  private seen = new Set<string>();
  /** Lines that weren't a JSON object. */
  badLines = 0;

  constructor(readonly path: string, projectsRoot: string) {
    this.root = projectsRoot.replace(/\/+$/, "") + "/";
  }

  /** The file was replaced (new inode) or truncated since the last read: start over. */
  stale(ino: number, size: number): boolean {
    return this.ino !== null && (this.ino !== ino || size < this.offset);
  }

  private prompted(e: Json, content: Json | undefined, txt: string, at: number | null) {
    const origin = promptOrigin(e);
    if (txt.startsWith("<")) {
      if (txt.includes("<command-name>")) {
        this.commandAt = at;
        return;
      }
      if (origin !== true) {
        if (hasOrigin(e) || !txt.startsWith("<local-command-")) this.commandAt = null;
        return;
      }
    }
    this.commandAt = null;
    if (origin === false || txt.startsWith(INTERRUPTED) || getTruthy(e, "isCompactSummary")) return;
    if (txt !== "" || imageOnly(content)) this.lastPromptAt = maxOpt(this.lastPromptAt, at);
  }

  private metaPrompted(e: Json, at: number | null) {
    if (!hasOrigin(e)) return;
    this.commandAt = null;
    if (promptOrigin(e) === true) this.lastPromptAt = maxOpt(this.lastPromptAt, at);
  }

  private queued(e: Json, at: number | null) {
    const att = get(e, "attachment");
    if (getStr(att, "type") !== "queued_command" || getStr(att, "commandMode") !== "prompt") return;
    this.commandAt = null;
    const o = promptOrigin(att);
    const prompt = o ?? (!getTruthy(att, "isMeta") && isTextPrompt(get(att, "prompt")));
    if (prompt) this.lastPromptAt = maxOpt(this.lastPromptAt, at);
  }

  /** One line (its text, newline included or not). */
  feed(line: string) {
    const n = this.n;
    this.n += 1;
    const e = pyjson.tryLoads(line, ENTRY);
    if (e === undefined || !isObj(e)) {
      this.badLines += 1;
      return;
    }
    const t = getStr(e, "type");
    if (t === "custom-title") {
      const c = getStr(e, "customTitle");
      if (c) this.title = c;
    } else if (t === "ai-title" && !this.title) {
      this.title = getStr(e, "aiTitle") ?? null;
    } else if (t === "summary" && !this.title) {
      this.title = getStr(e, "summary") ?? null;
    }
    const rawTs = get(e, "timestamp");
    const ts = pyjson.truthy(rawTs) ? rawTs : undefined;
    if (ts !== undefined) {
      if (this.t0 === undefined) this.t0 = ts;
      this.t1 = ts;
    }
    if (!this.cwd) this.cwd = getStr(e, "cwd") ?? null;
    const gb = getStr(e, "gitBranch");
    if (gb && gb !== "HEAD") this.branch = gb;
    if (getTruthy(e, "isSidechain")) return;
    if (line.includes("<task-notification>")) this.notified(e);
    const at = opt(isoMsJson(ts));
    if (getTruthy(e, "isMeta")) {
      if (t === "user") this.metaPrompted(e, at);
      return;
    }
    const msg = message(e);
    if (t === "attachment") {
      this.queued(e, at);
    } else if (t === "user") {
      this.agentResult(e, get(msg, "content"));
      this.newestAt = n;
      const content = get(msg, "content");
      const stripped = strip(textOf(content));
      this.prompted(e, content, stripped, at);
      if (stripped.startsWith(INTERRUPTED)) {
        this.interruptAt = n;
        return;
      }
      const txt = unwrapContext(stripped);
      if (txt !== "" && !txt.startsWith("<") && !txt.startsWith(INTERRUPTED)) {
        this.turns = Math.min(this.turns + 1, U32_MAX);
        if (this.first === null) this.first = txt;
        this.lastUser = txt;
        this.lastUserAt = maxOpt(this.lastUserAt, at);
        this.interruptAt = null;
      }
    } else if (t === "assistant") {
      this.newestAt = n;
      this.err = apiError(e);
      this.errAt = n;
      if (this.err !== null || getStr(msg, "model") !== "<synthetic>") {
        this.lastAsstAt = maxOpt(this.lastAsstAt, at);
        this.lastPromptAt = maxOpt(this.lastPromptAt, this.commandAt);
        this.commandAt = null;
      }
      if (this.err !== null) return;
      const content = get(msg, "content");
      const txt = strip(textOf(content));
      if (txt !== "") this.lastAsst = txt;
      if (Array.isArray(content)) {
        let firstCopy: boolean | null = null;
        for (const b of content) {
          if (!(isObj(b) && getStr(b, "type") === "tool_use")) continue;
          const got = get(b, "input");
          const input: Json = got === undefined ? new Map() : got;
          this.countMentions(pyjson.dumps(input));
          const name = getStr(b, "name");
          if (
            name === undefined ||
            !(AGENT_TOOLS.has(name) || name === "TaskStop" || name === SHELL_TOOL)
          ) continue;
          if (!getTruthy(b, "id")) continue;
          if (firstCopy === null) firstCopy = this.firstCopyUuid(e);
          if (!firstCopy) continue;
          const id = getStr(b, "id");
          if (id !== undefined) {
            const inp = isObj(input) ? input : undefined;
            const tid = get(inp, "task_id");
            const tv = pyjson.truthy(tid) ? tid : get(inp, "shell_id");
            this.calls.set(id, {
              tool: name,
              launched: at,
              task: typeof tv === "string" ? tv : null,
            });
          }
        }
      }
    }
  }

  /** `root_rx.findall(text)`: `<root>/([A-Za-z0-9._-]+)`, non-overlapping, left to right. */
  private countMentions(text: string) {
    const root = this.root;
    let i = 0;
    for (;;) {
      const o = text.indexOf(root, i);
      if (o < 0) return;
      const s = o + root.length;
      let e = s;
      while (e < text.length && MENTION_CHAR.test(text[e])) e++;
      if (e === s) {
        i = o + 1;
        continue;
      }
      const hit = text.slice(s, e);
      const j = this.mentionIx.get(hit);
      if (j !== undefined) {
        this.mentions[j][1] = Math.min(this.mentions[j][1] + 1, U32_MAX);
      } else {
        this.mentionIx.set(hit, this.mentions.length);
        this.mentions.push([hit, 1]);
      }
      i = e;
    }
  }

  /** `_first_copy(e)`: false for an entry whose uuid was already read; true without a uuid. */
  private firstCopyUuid(e: Json): boolean {
    const u = get(e, "uuid");
    if (u === undefined || u === null) return true;
    const key = "u" + (typeof u === "string" ? u : pyjson.dumps(u));
    if (this.seen.has(key)) return false;
    this.seen.add(key);
    return true;
  }

  private agentResult(e: Json, content: Json | undefined) {
    if (!Array.isArray(content)) return;
    const t = get(e, "toolUseResult");
    const tur = isObj(t) ? t : undefined;
    const at = opt(isoMsJson(get(e, "timestamp")));
    const nz = (v: number | null) => (v !== null && v !== 0 ? v : null);
    for (const b of content) {
      if (!(isObj(b) && getStr(b, "type") === "tool_result")) continue;
      const useId = getStr(b, "tool_use_id");
      if (useId === undefined) continue;
      const call = this.calls.get(useId);
      if (call === undefined) continue;
      this.calls.delete(useId);
      if (AGENT_TOOLS.has(call.tool)) {
        const agent = getStr(tur, "agentId");
        if (agent !== undefined && getStr(tur, "status") === "async_launched") {
          this.start(agent, nz(call.launched) ?? at);
        } else {
          this.agentsDoneAt = nz(at) ?? this.agentsDoneAt;
        }
      } else if (call.tool === SHELL_TOOL) {
        const shell = getStr(tur, "backgroundTaskId");
        if (shell) this.start(shell, nz(call.launched) ?? at);
      } else if (call.tool === "TaskStop" && !getTruthy(b, "is_error")) {
        if (call.task !== null && this.agents.has(call.task)) {
          const popped = this.agents.get(call.task) ?? null;
          this.agents.delete(call.task);
          if (popped !== null && popped !== 0) this.agentsDoneAt = nz(at) ?? this.agentsDoneAt;
        }
      }
    }
    const resumed = getStr(tur, "resumedAgentId");
    if (resumed !== undefined && this.firstCopyUuid(e)) this.start(resumed, at);
  }

  private notified(e: Json) {
    for (const block of notifications(e)) {
      const key = "b" + block;
      const first = !this.seen.has(key);
      this.seen.add(key);
      const status = taskStatus(block);
      if (!first || status === null || status === "running") continue;
      const at = opt(isoMsJson(get(e, "timestamp")));
      for (const raw of taskIds(block)) {
        const task = strip(raw);
        const had = this.agents.has(task) ? this.agents.get(task) ?? null : undefined;
        this.agents.delete(task);
        if (had !== undefined && had !== null) {
          this.agentsDoneAt = at !== null && at !== 0 ? at : this.agentsDoneAt;
        } else {
          this.ended.set(task, at);
        }
      }
    }
  }

  private start(agent: string, launched: number | null) {
    if (this.ended.has(agent)) {
      const ended = this.ended.get(agent) ?? null;
      this.ended.delete(agent);
      const both = [this.agentsDoneAt, ended].filter((v): v is number => v !== null && v !== 0);
      this.agentsDoneAt = both.length ? Math.max(...both) : null;
    } else {
      this.agents.set(agent, launched);
    }
  }

  private runningAgents(): (number | null)[] {
    const out: (number | null)[] = [];
    for (const [id, c] of this.calls) {
      if (AGENT_TOOLS.has(c.tool) && !this.agents.has(id)) out.push(c.launched);
    }
    for (const v of this.agents.values()) out.push(v);
    return out;
  }

  facts(): Facts {
    const [outcome, error, error_newest] = outcomeOf(
      this.err,
      this.errAt,
      this.interruptAt,
      this.newestAt,
    );
    return {
      id: pytext.stem(this.path),
      cwd: this.cwd,
      branch: this.branch,
      title: this.title,
      first_prompt: this.first,
      last_prompt: this.lastUser,
      last_reply: this.lastAsst,
      created: opt(isoMsJson(this.t0)),
      last: opt(isoMsJson(this.t1)),
      last_message: maxOpt(this.lastUserAt, this.lastAsstAt),
      last_prompt_at: this.lastPromptAt,
      turns: this.turns,
      mentions: this.mentions.map(([k, v]) => [k, v]),
      outcome,
      error,
      error_newest,
      agents: this.runningAgents(),
      agents_done_at: this.agentsDoneAt,
      path: this.path,
    };
  }
}

const dec = new TextDecoder("utf-8", { ignoreBOM: true });

/** Feed `scan` the complete lines in `bytes` (the file from `scan.offset`): a partial last line
 * waits for the next read. The bytes of each line are decoded as Rust's `from_utf8_lossy`. */
export function feedBytes(scan: TranscriptScan, bytes: Uint8Array): number {
  let start = 0;
  for (;;) {
    const nl = bytes.indexOf(0x0a, start);
    if (nl < 0) break;
    scan.feed(dec.decode(bytes.subarray(start, nl + 1)));
    start = nl + 1;
  }
  scan.offset += start;
  return start;
}
