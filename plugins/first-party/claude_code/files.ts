// File listing and reading through the host services, with the Rust reader's rules: `glob1`
// (hidden names left out, sorted, a dir that can't be listed reported apart from one that is
// gone) and whole-file reads that refuse FIFOs and devices.

import { type Entry, host, HostError, type Stat } from "switchyard:sdk";

/** The most bytes asked of one `fs.read` (the host allows up to 32 MiB): smaller frames keep the
 * engine's and Deno's buffers small, which they keep as resident memory after a large one
 * (SY-44.12). */
export const READ_CHUNK = 4 * 1024 * 1024;
/** The most bytes `readAll` asks of one `fs.read`: the host's limit, so a whole file up to that
 * size comes from one read (one consistent view of a file rewritten in place). */
const READ_ALL = 32 * 1024 * 1024;
/** The most paths one `fs.statMany` takes. */
const STAT_MANY_MAX = 4096;

/** A host error that means the path isn't there (or isn't a folder where one was walked):
 * nothing to keep. "outside" is a path the read roots don't cover, which the Rust reader would
 * have read; it is missing here too. */
export const absent = (e: unknown) =>
  e instanceof HostError && (e.code === "not_found" || e.code === "outside");

/** Byte order of two names (Rust's `PathBuf` order): UTF-16 order differs only for astral
 * characters against U+E000..U+FFFF, so compare code points. */
export function cmpBytes(a: string, b: string): number {
  if (a === b) return 0;
  const n = Math.min(a.length, b.length);
  for (let i = 0; i < n; i++) {
    const x = a.codePointAt(i)!;
    const y = b.codePointAt(i)!;
    if (x !== y) return x < y ? -1 : 1;
    if (x > 0xffff) i++;
  }
  return a.length - b.length;
}

/** Rust `Path::starts_with` for absolute paths: whole components. */
export function under(path: string, root: string): boolean {
  const p = comps(path);
  const r = comps(root);
  if (r.length > p.length) return false;
  return r.every((c, i) => p[i] === c);
}

function comps(p: string): string[] {
  const out = p.split("/").filter((c, i) => c !== "" && (c !== "." || i === 0));
  return p.startsWith("/") ? ["/", ...out] : out;
}

/** How recent a file's or folder's mtime may be, against the clock when it was last read, for
 * that read to be trusted while its signature is unchanged: a change within the file system's
 * timestamp granularity of the read (a jiffy on Linux) could leave the signature as it was. */
export const RACY_MS = 2000;

/** A stat's "did it change" signature: inode, size and mtime to the nanosecond. */
export const sigOf = (st: Stat) => `${st.ino}:${st.size}:${st.mtime_ns}`;

/** Whether what was read at `at` (the wall clock), when the file or folder had signature `sig`,
 * still stands: `st` (its stat now) has that signature and its mtime was already `RACY_MS`
 * older than the read. */
export function still(sig: string | null, at: number, st: Stat | { error: string } | undefined): boolean {
  if (sig === null || st === undefined || "error" in st || sig !== sigOf(st)) return false;
  return Number(BigInt(st.mtime_ns) / 1_000_000n) + RACY_MS <= at;
}

/** Folder listings kept between passes (SY-44.12): a folder whose own stat is unchanged since it
 * was listed (and not racy) has the same entries, so it isn't listed again. Listing a folder is
 * a host call and an `opendir`, and the index listed every project folder on every pass. Only a
 * folder whose stat the caller has (from its parent's listing) is kept; a pass drops the
 * listings it didn't ask for. */
export class Listings {
  private kept = new Map<string, { sig: string; at: number; entries: Entry[] }>();
  private used = new Set<string>();

  /** Start a pass. */
  begin() {
    this.used.clear();
  }

  /** End a pass: listings it didn't ask for are dropped. */
  end() {
    for (const k of [...this.kept.keys()]) if (!this.used.has(k)) this.kept.delete(k);
  }

  /** `dir`'s entries; `st` is its stat now, when the caller has it. Throws as `fs.list`. */
  async list(dir: string, st: Stat | undefined): Promise<Entry[]> {
    return (await this.listing(dir, st)).entries;
  }

  /** `list`, saying whether the entries are the kept ones: their stats are then as they were
   * when listed, not now (a folder's stat changes when its own entries do, not its parent's). */
  async listing(dir: string, st: Stat | undefined): Promise<{ entries: Entry[]; kept: boolean }> {
    const had = this.kept.get(dir);
    if (had !== undefined && still(had.sig, had.at, st)) {
      this.used.add(dir);
      return { entries: had.entries, kept: true };
    }
    const at = Date.now();
    this.kept.delete(dir);
    const entries = await host.fs.list(dir);
    if (st !== undefined && st.kind === "dir") {
      this.kept.set(dir, { sig: sigOf(st), at, entries });
      this.used.add(dir);
    }
    return { entries, kept: false };
  }
}

/** A folder found by `globDirs`, with its stat (what to pass when listing it in turn). */
export interface Dir {
  path: string;
  st: Stat;
}

/** `pytext::glob1`: the entries of `dir` named `<prefix>*<suffix>` (not hidden), sorted, as
 * full paths; with `dirsOnly`, only those that are folders (symlinks followed). A missing dir is
 * empty; one that can't be listed, or an entry that can't be checked, goes to `failed`. With
 * `ls`, the listing comes from there (`st` is `dir`'s stat now, when known). */
export async function glob1(
  dir: string,
  prefix: string,
  suffix: string,
  dirsOnly: boolean,
  failed: string[],
  ls?: Listings,
  st?: Stat,
): Promise<string[]> {
  if (dirsOnly) return (await globDirs(dir, prefix, suffix, failed, ls, st)).map((d) => d.path);
  const names = await matching(dir, prefix, suffix, failed, ls, st);
  const base = dir.endsWith("/") ? dir : dir + "/";
  return names.map((e) => base + e.name).sort(cmpBytes);
}

/** `glob1` with `dirsOnly`, each folder with its stat now: as listed, or for a symlink (anything
 * else `list` doesn't follow), what it points at. When the listing is a kept one its stats are
 * old, so every match is stated again (one call): a kept child listing is only trusted on a
 * current stat. */
export async function globDirs(
  dir: string,
  prefix: string,
  suffix: string,
  failed: string[],
  ls?: Listings,
  st?: Stat,
): Promise<Dir[]> {
  const kept = { is: false };
  const names = await matching(dir, prefix, suffix, failed, ls, st, kept);
  const base = dir.endsWith("/") ? dir : dir + "/";
  const listed = kept.is ? [] : names.filter((e) => e.kind === "dir");
  const out: Dir[] = listed.map((e) => ({ path: base + e.name, st: e }));
  const other = names.filter((e) => kept.is ? e.kind === "dir" || e.kind === "other" : e.kind === "other")
    .map((e) => base + e.name);
  const got = await statAll(other);
  other.forEach((p, i) => {
    const s = got[i];
    if ("error" in s) {
      if (s.error !== "not_found" && s.error !== "outside") failed.push(p);
    } else if (s.kind === "dir") out.push({ path: p, st: s });
  });
  return out.sort((a, b) => cmpBytes(a.path, b.path));
}

/** The entries of `dir` `glob1` keeps by name. */
async function matching(
  dir: string,
  prefix: string,
  suffix: string,
  failed: string[],
  ls: Listings | undefined,
  st: Stat | undefined,
  kept?: { is: boolean },
): Promise<Entry[]> {
  let entries;
  try {
    if (ls) {
      const l = await ls.listing(dir, st);
      entries = l.entries;
      if (kept) kept.is = l.kept;
    } else entries = await host.fs.list(dir);
  } catch (e) {
    // Gone, or not a folder (`NotADirectory`): empty, as in `glob1`.
    const notDir = e instanceof HostError && e.code === "io" && /not a directory/i.test(e.message);
    if (!absent(e) && !notDir) failed.push(dir);
    return [];
  }
  return entries.filter((e) =>
    !e.name.startsWith(".") && !e.name.includes("\uFFFD") &&
    e.name.length >= prefix.length + suffix.length &&
    e.name.startsWith(prefix) && e.name.endsWith(suffix)
  );
}

/** `fs.statMany` for any number of paths. */
export async function statAll(paths: string[]): Promise<(Stat | { error: string })[]> {
  const out: (Stat | { error: string })[] = [];
  for (let i = 0; i < paths.length; i += STAT_MANY_MAX) {
    out.push(...await host.fs.statMany(paths.slice(i, i + STAT_MANY_MAX)));
  }
  return out;
}

/** A whole regular file's bytes (FIFOs and devices refused by the host). */
export async function readAll(path: string): Promise<Uint8Array> {
  const first = await host.fs.read(path, { max: READ_ALL });
  if (!first.truncated) return first.bytes;
  const parts = [first.bytes];
  let at = first.bytes.length;
  for (;;) {
    const r = await host.fs.read(path, { offset: at, max: READ_ALL });
    parts.push(r.bytes);
    at += r.bytes.length;
    if (!r.truncated || r.bytes.length === 0) break;
  }
  return concat(parts);
}

export function concat(parts: Uint8Array[]): Uint8Array {
  const n = parts.reduce((a, p) => a + p.length, 0);
  const out = new Uint8Array(n);
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

const strict = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

/** Bytes as strict UTF-8 (Rust's `String::from_utf8`), else undefined. A leading BOM is kept, so
 * the JSON parser refuses it as Rust's does. */
export function utf8(bytes: Uint8Array): string | undefined {
  try {
    return strict.decode(bytes);
  } catch {
    return undefined;
  }
}

/** The whole seconds of a `mtime_ns` (`MetadataExt::mtime`: floor, so a time before 1970
 * rounds down). */
export function mtimeSecs(ns: string): number {
  const n = BigInt(ns);
  const s = n / 1_000_000_000n;
  return Number(n < 0n && s * 1_000_000_000n !== n ? s - 1n : s);
}
