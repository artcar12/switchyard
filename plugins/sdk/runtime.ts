// The plugin side of the protocol (plugin design §5 Protocol): runs inside each plugin Worker,
// answers the host's JSON-RPC requests by calling the plugin, and carries the plugin's
// host-service calls out. The host's bootstrap imports it as `switchyard:sdk-runtime`.

import {
  _rootsChanged,
  _setHostCall,
  HostError,
  type LiveRow,
  type OwnerAsk,
  type Plugin,
  PROTOCOL,
  type Row,
  SDK_VERSION,
} from "./mod.ts";

type Msg = {
  jsonrpc: "2.0";
  id?: string | number;
  method?: string;
  params?: Record<string, unknown>;
  result?: Record<string, unknown>;
  error?: { code: number; message: string; data?: { code?: string } };
  bytes?: Uint8Array;
};

// The Worker's own scope (typed as a Worker: Deno's types know only the window scope).
const scope = self as unknown as Worker;
const post = (m: unknown) => scope.postMessage(m);

/** The resume arguments the plugin gives a row, checked: strings only. */
function resumeOf(plugin: Plugin, row: Row): { args: string[]; cwd?: string } | undefined {
  if (!plugin.resume) return undefined;
  const r = plugin.resume(row);
  if (!r) return undefined;
  if (!Array.isArray(r.args) || !r.args.every((a) => typeof a === "string")) {
    throw new Error("resume: args must be a list of strings");
  }
  if (r.cwd !== undefined && typeof r.cwd !== "string") {
    throw new Error("resume: cwd must be a string");
  }
  return r.cwd === undefined ? { args: r.args } : { args: r.args, cwd: r.cwd };
}

function withResume<T extends Row>(plugin: Plugin, rows: T[]): (T & { resume?: unknown })[] {
  // A row whose resume arguments are bad just can't be resumed; the host checks the rest of the
  // row and skips it if it is bad too, so one bad row never fails the others.
  return rows.map((row) => {
    let resume;
    try {
      // A live row's `if_unindexed` fields stand in for the indexed row it may not have yet.
      const unindexed = (row as { if_unindexed?: Partial<Row> }).if_unindexed;
      resume = resumeOf(plugin, unindexed ? { ...unindexed, ...row } : row);
    } catch {
      resume = undefined;
    }
    return resume ? { ...row, resume } : row;
  });
}

// What the last index result shared (`IndexResult.shared`), as the host last sent it here, with
// its version; this context keeps it until another comes.
let shared: unknown = null;
let sharedVersion: number | null = null;

function takeShared(p: Record<string, unknown>) {
  if ("shared" in p && typeof p.shared_version === "number") {
    shared = p.shared;
    sharedVersion = p.shared_version;
  }
}

const NO_PROJECTS = { root: "", worktree_dirs: [] };

function usesProcs(plugin: Plugin): boolean {
  const v = plugin.liveUsesProcs;
  return typeof v === "function" ? Boolean(v()) : Boolean(v);
}

async function handle(plugin: Plugin, method: string, p: Record<string, unknown>) {
  switch (method) {
    case "initialize":
      return {
        protocol: PROTOCOL,
        sdk_version: SDK_VERSION,
        methods: ["index", "live", "prose", "resume", "openNative", "owner", "archive", "tags"].filter(
          (m) => typeof (plugin as Record<string, unknown>)[m] === "function",
        ),
        live_uses_procs: usesProcs(plugin),
      };
    case "index": {
      if (!plugin.index) return { full: true, upserts: [], removals: [], cursor: null };
      const r = await plugin.index(
        p.scan as "changed" | "full" | "live",
        p.cursor ?? null,
        (p.live_ids as string[]) ?? [],
        {
          summaryRoots: (p.summary_roots as string[]) ?? [],
          changed: (p.changed as string[] | null) ?? null,
          projects: (p.projects as never) ?? NO_PROJECTS,
        },
      );
      const out: Record<string, unknown> = {
        full: Boolean(r.full),
        upserts: withResume(plugin, r.upserts ?? []),
        removals: r.removals ?? [],
        cursor: r.cursor ?? null,
        faults: r.faults ?? [],
      };
      if (r.shared !== undefined) out.shared = r.shared;
      return out;
    }
    case "live": {
      takeShared(p);
      const rows: LiveRow[] = plugin.live
        ? await plugin.live((p.procs as never) ?? [], {
          now: typeof p.now === "number" ? p.now : Date.now(),
          summaryRoots: (p.summary_roots as string[]) ?? [],
          projects: (p.projects as never) ?? NO_PROJECTS,
          shared,
        })
        : [];
      return {
        sessions: withResume(plugin, rows),
        live_uses_procs: usesProcs(plugin),
        shared_version: sharedVersion,
      };
    }
    case "prose":
      takeShared(p);
      // `null`: no `prose` at all, so a host serving in place of a Rust provider falls back.
      return {
        entries: plugin.prose ? await plugin.prose(String(p.id), { shared }) : null,
        shared_version: sharedVersion,
      };
    case "resume":
      // Open's resume when the plugin serves its agent's capabilities (P6 prep): the same
      // checked answer `index` and `live` attach to rows, for the session the host names.
      return { resume: resumeOf(plugin, p.session as Row) ?? null };
    case "owner": {
      const asked = (p.sessions as OwnerAsk[]) ?? [];
      const got = plugin.owner
        ? await plugin.owner(asked, (p.procs as never) ?? [], {
          home: typeof p.home === "string" ? p.home : null,
          shared,
        })
        : [];
      return { owners: asked.map((_, i) => got[i] ?? null) };
    }
    case "open_native": {
      const r = plugin.openNative ? await plugin.openNative(p.session as Row) : null;
      return { link: r?.link ?? null };
    }
    case "archive": {
      // The record a session is archived through, for the host to write (P6 prep): `null`
      // when it has none; no `target` at all when the plugin has no `archive`, so the host
      // falls back.
      if (!plugin.archive) return {};
      const r = await plugin.archive(p.session as Row);
      return { target: r ? { file: String(r.file), key: String(r.key) } : null };
    }
    case "tags": {
      // Instance and account tags for the values the host names (P6 prep); `null` when the
      // plugin has no `tags`, so the host keeps its own.
      if (!plugin.tags) return { instances: null, accounts: null };
      const r = await plugin.tags({
        instances: (p.instances as string[]) ?? [],
        accounts: (p.accounts as string[]) ?? [],
      });
      return { instances: r.instances ?? {}, accounts: r.accounts ?? {} };
    }
    default:
      throw Object.assign(new Error(`no method ${method}`), { rpc: -32601 });
  }
}

/** Serve `plugin` in this Worker. */
export function serve(plugin: Plugin) {
  // Ids carry this Worker's own tag, so an answer meant for a Worker it replaced never resolves
  // one of its calls.
  const tag = Math.random().toString(36).slice(2, 10);
  let n = 0;
  const waiting = new Map<string, { res: (v: unknown) => void; rej: (e: unknown) => void }>();
  _setHostCall((method, params) => {
    const id = `s${tag}.${++n}`;
    post({ jsonrpc: "2.0", id, method, params });
    return new Promise((res, rej) => waiting.set(id, { res, rej }));
  });
  scope.onmessage = async (e: MessageEvent<Msg>) => {
    const msg = e.data;
    if (msg.method === undefined) {
      const w = waiting.get(String(msg.id));
      if (!w) return;
      waiting.delete(String(msg.id));
      if (msg.error) w.rej(new HostError(msg.error.data?.code ?? "io", msg.error.message));
      else w.res(msg.bytes ? { ...msg.result, bytes: msg.bytes } : msg.result);
      return;
    }
    if (msg.id === undefined) {
      if (msg.method === "roots.changed") _rootsChanged((msg.params?.roots as string[]) ?? []);
      return;
    }
    try {
      const result = await handle(plugin, msg.method, msg.params ?? {});
      post({ jsonrpc: "2.0", id: msg.id, result });
    } catch (err) {
      const code = (err as { rpc?: number }).rpc ?? -32000;
      const message = err instanceof Error ? `${err.name}: ${err.message}` : String(err);
      post({ jsonrpc: "2.0", id: msg.id, error: { code, message: message.slice(0, 500) } });
    }
  };
}
