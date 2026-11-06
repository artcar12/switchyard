// Desktop records: `<data dir>/claude-code-sessions/<acct>/<org>/local_<uuid>.json` (Code) and
// `<data dir>/local-agent-mode-sessions/...` (Cowork), in every desktop data dir. A port of
// `crates/core/src/providers/claude_code/desktop.rs` (ccsession `discover_data_dirs`,
// `data_dirs`, `read_desktop_index`).

import { host, HostError, pyjson, pytext, type Pr } from "switchyard:sdk";
import { cmpBytes, glob1, globDirs, type Listings, readAll, statAll, utf8 } from "./files.ts";

type Json = pyjson.Json;
const { get, getStr, getText, getTruthy, isObj } = pyjson;

export type Kind = "code" | "cowork" | "cli";

/** One desktop record, as ccsession's desktop index holds it (keyed by `cliSessionId`). */
export interface Meta {
  /** The data dir's name (`Claude`, `Claude-personal`). */
  instance: string;
  /** The account-id folder. */
  account: string;
  kind: Kind;
  /** The record's `sessionId` (`local_<uuid>`); live files carry it as `hostSessionId`. */
  desktop_id: string | null;
  /** `spawnedFrom.sessionId`: the desktop id of the session that started this one. */
  parent: string | null;
  cwd: string | null;
  title: string | null;
  summary: string | null;
  needs_user: boolean | null;
  needs_action_text: string | null;
  prs: Pr[];
  last_branch: string | null;
  archived: boolean;
  created: number | null;
  last: number | null;
  turns: number | null;
  initial: string | null;
  /** The record's mtime (ns, decimal text), part of its transcript's change signature. */
  mtime: string;
  /** Cowork: the record's folder (the path without `.json`), which holds its transcript. */
  cowork_dir: string | null;
  /** The data dir, normalised. */
  data_dir: string;
  path: string;
}

/** cliSessionId -> record, in first-read order (a Python dict: a repeated id keeps its first
 * position and takes the last record). A JS `Map` keeps exactly that order. */
export class DesktopIndex {
  readonly map = new Map<string, Meta>();

  insert(cli: string, meta: Meta) {
    this.map.set(cli, meta);
  }

  get(cli: string): Meta | undefined {
    return this.map.get(cli);
  }

  get size(): number {
    return this.map.size;
  }

  /** The id of the record whose `sessionId` is `host`: the last such record. */
  cliOfHost(host: string): string | undefined {
    let out: string | undefined;
    for (const [cli, m] of this.map) if (m.desktop_id === host) out = cli;
    return out;
  }

  /** `{m["desktop_id"]: m for m in desktop.values() if m.get("desktop_id")}`. */
  byHost(): Map<string, Meta> {
    const out = new Map<string, Meta>();
    for (const m of this.map.values()) if (m.desktop_id) out.set(m.desktop_id, m);
    return out;
  }
}

/** Every `Claude*` dir under `root` with a `claude-code-sessions` dir, sorted. The root itself
 * isn't readable (only the two record folders in each `Claude*` dir under it are), so the names
 * come from the read roots the host matched for that glob. */
export async function discoverDataDirs(root: string): Promise<string[]> {
  const names = new Set<string>();
  for (const r of await host.roots()) {
    const m = /\/([^/]+)\/claude-code-sessions$/.exec(r);
    if (m && m[1].startsWith("Claude")) names.add(m[1]);
  }
  const base = root.endsWith("/") ? root : root + "/";
  const dirs = [...names].sort(cmpBytes).map((n) => base + n);
  if (dirs.length === 0) return [];
  const got = await statAll(dirs.map((d) => `${d}/claude-code-sessions`));
  return dirs.filter((_, i) => {
    const s = got[i];
    return !("error" in s) && s.kind === "dir";
  });
}

/** The configured data dirs, else the discovered ones. */
export async function dataDirs(settings: Record<string, unknown>): Promise<string[]> {
  const set = settings.data_dirs;
  if (Array.isArray(set)) return set.filter((d): d is string => typeof d === "string");
  const root = settings.data_root;
  return typeof root === "string" && root !== "" ? await discoverDataDirs(root) : [];
}

/** A record file's signature: mtime (ns) and size. */
type Sig = string;

/** What each record file held the last time it was read: its signature and its entry (null for
 * a record without `cliSessionId`). */
export type Cache = Map<string, { sig: Sig; entry: [string, Meta] | null }>;

/** What reading the desktop records ran into. */
export interface DesktopFailures {
  parsed: number;
  records: string[];
  unreadable: string[];
}

/** `<base>/<sub>/*\/*\/local_*.json`, with the account folder of each. */
async function records(
  base: string,
  sub: string,
  failed: string[],
  ls: Listings | undefined,
): Promise<[string, string][]> {
  const out: [string, string][] = [];
  for (const acct of await globDirs(`${base}/${sub}`, "", "", failed, ls)) {
    const name = pytext.basename(acct.path);
    for (const org of await globDirs(acct.path, "", "", failed, ls, acct.st)) {
      for (const f of await glob1(org.path, "local_", ".json", false, failed, ls, org.st)) out.push([name, f]);
    }
  }
  return out;
}

/** ccsession `read_desktop_index` with its cache: records whose signature is unchanged aren't
 * read again; one that fails to parse keeps its last good entry, as do the records under a dir
 * that can't be listed. */
export async function readDesktopIndex(
  dirs: string[],
  cache: Cache,
  failures: DesktopFailures,
  faults: Map<string, [string, string]>,
  ls?: Listings,
): Promise<DesktopIndex> {
  const idx = new DesktopIndex();
  const used = new Set<string>();
  const failed: string[] = [];
  const cached = (f: string) => {
    const hit = cache.get(f);
    if (hit?.entry) idx.insert(hit.entry[0], hit.entry[1]);
  };
  for (const raw of dirs) {
    const base = pytext.normpath(raw);
    const instance = pytext.basename(base);
    for (const [kind, sub] of [["code", "claude-code-sessions"], ["cowork", "local-agent-mode-sessions"]] as const) {
      const found = await records(base, sub, failed, ls);
      const stats = await statAll(found.map(([, f]) => f));
      for (const [i, [account, f]] of found.entries()) {
        const st = stats[i];
        if ("error" in st) {
          if (st.error !== "not_found" && st.error !== "outside") {
            failures.unreadable.push(f);
            cached(f);
            used.add(f);
          }
          continue;
        }
        // A FIFO, socket or device named like a record is not one.
        if (st.kind !== "file") continue;
        used.add(f);
        const sig = `${st.mtime_ns}:${st.size}`;
        if (cache.get(f)?.sig === sig) {
          cached(f);
          continue;
        }
        if (faults.get(f)?.[0] === sig) {
          // Its read threw at this signature: as it was, until it changes.
          cached(f);
          continue;
        }
        let entry: [string, Meta] | null | undefined;
        try {
          const text = utf8(await readAll(f));
          const j = text === undefined ? undefined : pyjson.tryLoads(text);
          if (j !== undefined && isObj(j)) {
            const cli = getText(j, "cliSessionId");
            entry = cli === undefined
              ? null
              : [cli, metaOf(j, kind, instance, account, base, f, st.mtime_ns)];
          }
        } catch (e) {
          if (!(e instanceof HostError)) {
            // A bug in the reader (Rust's panic): skipped until its signature changes.
            faults.set(f, [sig, e instanceof Error ? e.message : String(e)]);
            cached(f);
            continue;
          }
          entry = undefined;
        }
        faults.delete(f);
        if (entry === undefined) {
          // The cache keeps its old signature, so the record is read again next scan.
          failures.records.push(f);
          cached(f);
          continue;
        }
        failures.parsed += 1;
        if (entry) idx.insert(entry[0], entry[1]);
        cache.set(f, { sig, entry });
      }
    }
  }
  // Records under a dir that couldn't be listed: as they were.
  const kept = [...cache.keys()]
    .filter((p) => !used.has(p) && failed.some((d) => p.startsWith(d.endsWith("/") ? d : d + "/")))
    .sort(cmpPaths);
  for (const p of kept) {
    cached(p);
    used.add(p);
  }
  for (const p of [...cache.keys()]) if (!used.has(p)) cache.delete(p);
  // A fault is kept while its record is in use, as in Rust.
  for (const p of [...faults.keys()]) if (!used.has(p)) faults.delete(p);
  failures.unreadable.push(...failed);
  return idx;
}

/** Rust's `PathBuf` order: component by component, each in byte order. */
function cmpPaths(a: string, b: string): number {
  const x = a.split("/").filter((c) => c !== "");
  const y = b.split("/").filter((c) => c !== "");
  for (let i = 0; i < Math.min(x.length, y.length); i++) {
    const c = cmpBytes(x[i], y[i]);
    if (c !== 0) return c;
  }
  return x.length - y.length;
}

const U32_MAX = 4294967295;

function metaOf(
  j: Json,
  kind: "code" | "cowork",
  instance: string,
  account: string,
  dataDir: string,
  path: string,
  mtime: string,
): Meta {
  const p = get(j, "postTurnSummary");
  const pts = isObj(p) ? p : undefined;
  let cwd: string | null;
  if (kind === "cowork") {
    const f = get(j, "userSelectedFolders");
    cwd = Array.isArray(f) && typeof f[0] === "string" ? f[0] : null;
  } else {
    cwd = getText(j, "originCwd") ?? getStr(j, "cwd") ?? null;
  }
  const rawPrs = get(j, "prs");
  const prs: Pr[] = Array.isArray(rawPrs)
    ? rawPrs.filter(isObj).map((pr) => {
      const n = get(pr, "prNumber");
      const s = (k: string) => getStr(pr, k) ?? null;
      return {
        number: typeof n === "number" && Number.isInteger(n) && n >= 0 && n <= U32_MAX ? n : null,
        url: s("url"),
        repo: s("repo"),
        state: s("state"),
        branch: s("branch"),
      };
    })
    : [];
  const wb = get(j, "writtenBranches");
  const lastB = Array.isArray(wb) && wb.length > 0 ? wb[wb.length - 1] : undefined;
  const [needs_user, needs_action_text] = needs(pts);
  const sf = get(j, "spawnedFrom");
  const opt = (v: number | undefined) => v ?? null;
  return {
    instance,
    account,
    kind,
    desktop_id: getStr(j, "sessionId") ?? null,
    parent: getText(isObj(sf) ? sf : undefined, "sessionId") ?? null,
    cwd,
    title: getStr(j, "title") ?? null,
    summary: getStr(pts, "status_detail") ?? null,
    needs_user,
    needs_action_text,
    prs,
    last_branch: typeof lastB === "string" ? lastB : null,
    archived: getTruthy(j, "isArchived"),
    created: opt(pytext.toMs(get(j, "createdAt"))),
    last: opt(pytext.toMs(get(j, "lastActivityAt"))),
    turns: opt(pytext.toMs(get(j, "completedTurns"))),
    initial: getStr(j, "initialMessage") ?? null,
    mtime,
    cowork_dir: kind === "cowork" ? withoutExtension(path) : null,
    data_dir: dataDir,
    path,
  };
}

/** `Path::with_extension("")`. */
function withoutExtension(p: string): string {
  const slash = p.lastIndexOf("/");
  const name = p.slice(slash + 1);
  const dot = name.lastIndexOf(".");
  return dot <= 0 ? p : p.slice(0, slash + 1 + dot);
}

/** `postTurnSummary.needs_action` (bool, or text: non-blank after `strip()`), else a boolean
 * `needs_user` (fixture `divergences/needs-action`). */
function needs(pts: Json | undefined): [boolean | null, string | null] {
  const a = get(pts, "needs_action");
  if (typeof a === "boolean") return [a, null];
  if (typeof a === "string") {
    const s = pytext.strip(a);
    return [s !== "", s !== "" ? s : null];
  }
  const u = get(pts, "needs_user");
  return typeof u === "boolean" ? [u, null] : [null, null];
}
