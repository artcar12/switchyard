// File listing and reading through the host services, with the Rust reader's rules: `glob1`
// (hidden names left out, sorted, a dir that can't be listed reported apart from one that is
// gone) and whole-file reads that refuse FIFOs and devices.

import { host, HostError, type Stat } from "switchyard:sdk";

/** The most bytes one `fs.read` returns (the host's `READ_MAX`). */
const READ_CHUNK = 32 * 1024 * 1024;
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

/** `pytext::glob1`: the entries of `dir` named `<prefix>*<suffix>` (not hidden), sorted, as
 * full paths; with `dirsOnly`, only those that are folders (symlinks followed). A missing dir is
 * empty; one that can't be listed, or an entry that can't be checked, goes to `failed`. */
export async function glob1(
  dir: string,
  prefix: string,
  suffix: string,
  dirsOnly: boolean,
  failed: string[],
): Promise<string[]> {
  let entries;
  try {
    entries = await host.fs.list(dir);
  } catch (e) {
    // Gone, or not a folder (`NotADirectory`): empty, as in `glob1`.
    const notDir = e instanceof HostError && e.code === "io" && /not a directory/i.test(e.message);
    if (!absent(e) && !notDir) failed.push(dir);
    return [];
  }
  const names = entries.filter((e) =>
    !e.name.startsWith(".") && !e.name.includes("�") &&
    e.name.length >= prefix.length + suffix.length &&
    e.name.startsWith(prefix) && e.name.endsWith(suffix)
  );
  const base = dir.endsWith("/") ? dir : dir + "/";
  let out: string[];
  if (!dirsOnly) {
    out = names.map((e) => base + e.name);
  } else {
    out = names.filter((e) => e.kind === "dir").map((e) => base + e.name);
    // Symlinks (and anything else `list` doesn't follow): what they point at.
    const other = names.filter((e) => e.kind === "other").map((e) => base + e.name);
    const got = await statAll(other);
    other.forEach((p, i) => {
      const s = got[i];
      if ("error" in s) {
        if (s.error !== "not_found" && s.error !== "outside") failed.push(p);
      } else if (s.kind === "dir") out.push(p);
    });
  }
  return out.sort(cmpBytes);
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
  const first = await host.fs.read(path, { max: READ_CHUNK });
  if (!first.truncated) return first.bytes;
  const parts = [first.bytes];
  let at = first.bytes.length;
  for (;;) {
    const r = await host.fs.read(path, { offset: at, max: READ_CHUNK });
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
