// Live files: `<claude_dir>/sessions/<pid>.json`, one per running Claude Code process. A port of
// `crates/core/src/providers/claude_code/live.rs` (ccsession `read_live`, `live_status`,
// `is_live`).

import { host, HostError, type LiveStatus, pyjson, pytext } from "switchyard:sdk";
import { absent, cmpBytes, glob1, readAll, utf8 } from "./files.ts";

type Json = pyjson.Json;
const { get, getStr, isObj, truthy } = pyjson;

/** One live file, read. */
export interface LiveFile {
  id: string;
  host_session_id: string | null;
  pid: number;
  cwd: string | null;
  /** The file's `name`. */
  title: string | null;
  status: LiveStatus;
  waiting_for: string | null;
  entrypoint: string | null;
  started: number | null;
  status_since: number | null;
}

/** ccsession `live_status`: `shell` (a background shell still running after the turn) is busy;
 * anything not known is unknown. */
export function liveStatus(raw: string | undefined): LiveStatus {
  switch (raw) {
    case "shell":
    case "busy":
      return "busy";
    case "waiting":
      return "waiting";
    case "idle":
      return "idle";
    default:
      return "unknown";
  }
}

const U32_MAX = 4294967295;

/** The pid, for an integer value in u32 range above 0. */
function pidOf(v: Json | undefined): number | null {
  return typeof v === "number" && Number.isInteger(v) && v > 0 && v <= U32_MAX ? v : null;
}

/** What reading the live files ran into. */
export interface LiveFailures {
  files: string[];
  skipped: string[];
  unreadable: string[];
}

/** ccsession `is_live` for many files at once: the pid runs and, when the file has a (truthy)
 * `procStart`, it is this process's start. */
async function liveOnes(cands: { pid: number; procStart: Json | undefined }[]): Promise<boolean[]> {
  const out: boolean[] = new Array(cands.length).fill(false);
  const LOOKUP_MAX = 256;
  const running = new Set<number>();
  const pids = [...new Set(cands.map((c) => c.pid))];
  for (let i = 0; i < pids.length; i += LOOKUP_MAX) {
    for (const l of await host.proc.lookup(pids.slice(i, i + LOOKUP_MAX))) {
      if (l.running) running.add(l.pid);
    }
  }
  for (const [i, c] of cands.entries()) {
    if (!running.has(c.pid)) continue;
    const ps = c.procStart;
    if (ps === undefined || !truthy(ps)) {
      out[i] = true;
      continue;
    }
    // Text, or (Linux) an integer the host compares as i64.
    if (typeof ps === "string" || typeof ps === "number") {
      out[i] = await host.proc.matchesRecorded(c.pid, ps);
    }
  }
  return out;
}

/** The last good content of each live file, by path. */
export type LiveCache = Map<string, Json>;

/** ccsession `read_live`: the live sessions whose process is running. A file that can't be
 * parsed (caught mid-write) is read as its last good content; when the dir can't be listed the
 * files last read are used. */
export async function readLive(
  sessionsDir: string,
  cache: LiveCache,
  failures: LiveFailures,
): Promise<LiveFile[]> {
  const failed: string[] = [];
  let paths = await glob1(sessionsDir, "", ".json", false, failed);
  if (failed.length > 0) {
    const have = new Set(paths);
    paths.push(...[...cache.keys()].filter((p) => !have.has(p)));
    paths = paths.sort(cmpBytes);
    failures.unreadable = failed;
  }
  const keep = new Set(paths);
  for (const p of [...cache.keys()]) if (!keep.has(p)) cache.delete(p);
  const docs: [string, Json][] = [];
  for (const path of paths) {
    let fresh: Json | undefined;
    let gone = false;
    try {
      const text = utf8(await readAll(path));
      const j = text === undefined ? undefined : pyjson.tryLoads(text);
      if (j !== undefined && isObj(j)) fresh = j;
    } catch (e) {
      if (e instanceof HostError && e.code === "not_found") gone = failures.unreadable.length === 0;
      else if (e instanceof HostError && e.code === "not_regular") gone = true;
      else if (absent(e)) gone = true;
    }
    let d: Json;
    if (fresh !== undefined) {
      cache.set(path, fresh);
      d = fresh;
    } else {
      if (gone) {
        cache.delete(path);
        continue;
      }
      failures.files.push(path);
      const had = cache.get(path);
      if (had === undefined) continue;
      d = had;
    }
    docs.push([path, d]);
  }
  const cands: { path: string; d: Json; pid: number }[] = [];
  for (const [path, d] of docs) {
    const pid = pidOf(get(d, "pid"));
    if (pid === null) {
      failures.skipped.push(path);
      continue;
    }
    cands.push({ path, d, pid });
  }
  const alive = await liveOnes(cands.map((c) => ({ pid: c.pid, procStart: get(c.d, "procStart") })));
  const out: LiveFile[] = [];
  for (const [i, { path, d, pid }] of cands.entries()) {
    if (!alive[i]) continue;
    const id = getStr(d, "sessionId");
    if (!id) {
      failures.skipped.push(path);
      continue;
    }
    const wf = get(d, "waitingFor");
    const waiting_for = typeof wf === "string" ? wf : wf !== undefined && truthy(wf) ? pyjson.dumps(wf) : null;
    const s = (k: string) => getStr(d, k) ?? null;
    const since = pytext.toMs(get(d, "statusUpdatedAt"));
    out.push({
      id,
      host_session_id: s("hostSessionId"),
      pid,
      cwd: s("cwd"),
      title: s("name"),
      status: liveStatus(getStr(d, "status")),
      waiting_for,
      entrypoint: s("entrypoint"),
      started: pytext.toMs(get(d, "startedAt")) ?? null,
      status_since: since !== undefined && since !== 0 ? since : pytext.toMs(get(d, "startedAt")) ?? null,
    });
  }
  return out;
}
