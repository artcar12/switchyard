## S2: TCC consent with the claude-open sidecar (SY-3)

**Status.** Everything that can't raise a prompt is built and measured. The consent prompt, the rebuild re-prompt check, the `tauri dev` prompt and the fallback are **waiting on Arthur's run** (`spikes/s2-tcc-consent/ARTHUR.md`); results go where `ARTHUR-RUN` is marked. The signed builds and the identity exist only in the agent worktree (`.claude/worktrees/agent-ab5c302efcacf1d3b/spikes/s2-tcc-consent/`, gitignored parts); from a fresh checkout `build-all.sh` rebuilds them (~20 min, new identity).

### Setup

- macOS 26.7.1 (25G241), x86_64. Rust 1.98.0 (Homebrew). tauri-cli 2.12.1 (npm), tauri 2.12.1, tauri-build 2.7.1, tauri-plugin-shell 2.4.0. Swift 6.3.3. OpenSSL 3.6.5. apple-codesign (`rcodesign`) 0.29.0.
- claude-open from session-tiles tag `v0.1.0` (51ca7d3, includes c557058): `git archive v0.1.0 | tar -x`, `swift build -c release --product ClaudeOpen`; session-tiles tree untouched. **The exported copy's `Sources/ClaudeOpen/Info.plist` is patched first**: at the tag it carries Session Tiles' identity (`com.arthurcarroll.SessionTiles.claude-open`, `claude-open`, a Session Tiles usage string), identical to the installed SessionTiles.app's claude-open that ccsessiond uses daily, and it is linked into `__TEXT,__info_plist` and bound into the signature. Patched: `com.artcar12.switchyard.s2spike.claude-open`, "Switchyard S2 Open", a spike usage string.
- Spike app: Tauri 2, productName **Switchyard S2**, identifier **`com.artcar12.switchyard.s2spike`** (deliberately not the real identifier, so the spike's Automation record never attaches to the real app).
- `externalBin: ["binaries/claude-open"]`; `NSAppleEventsUsageDescription` "Switchyard S2 opens each Claude session in the Claude account that owns it."; entitlement `com.apple.security.automation.apple-events`; `hardenedRuntime: true`.
- Sidecar spawned with `ShellExt::sidecar("claude-open")` + `.env("CLAUDE_OPEN_DISCLAIMED","1")`, except in the fallback ops.
- Batch mode `switchyard-s2 --s2 [--log F] [--step S] ops…`: one JSON row per op, tagged by build (A/B/dev) and step, with argv, env flag, exit code, elapsed, claude-open's output and `processes`.
- Non-prompting probes: `info` (responsible pid via the private `responsibility_get_pid_responsible_for_pid`); `probe` (`AEDeterminePermissionToAutomateTarget(pid,'GURL','GURL', askUserIfNeeded=false)` per Claude main pid); `processes` on every sidecar row (the sidecar's responsible process and each child it spawns, re-sampled every 1 ms for 300 ms, then every 50 ms).

### Tauri bundling

Measured: `tauri build --bundles app` copies the sidecar to `Contents/MacOS/claude-open` byte-identical; with `signingIdentity: null` nothing is signed.

Read from source, not measured (`bundle/macos/app.rs`, `sign.rs`, `tauri-macos-sign/keychain.rs`): externalBin targets are signed as executables with the same entitlements and `--options runtime` as the main binary; an identity is passed as `codesign -s <identity>`; the `APPLE_CERTIFICATE` path creates a temp keychain and runs `security list-keychain -d user -s …` (changes the user search list).

### Signing: stable self-signed identity

**codesign: stopped.** Identity created in a dedicated keychain file (`setup-signing.sh`: `openssl req -x509`, CN "Switchyard S2 Local Signing", EKU codeSigning; `security create-keychain`/`import`/`set-key-partition-list` on that file only). Search list and default keychain snapshotted before and after: unchanged.

```
$ security find-identity -p codesigning signing/s2-signing.keychain-db
  DEC9D6F4… "Switchyard S2 Local Signing" (CSSMERR_TP_NOT_TRUSTED)   0 valid
$ codesign --force --keychain signing/s2-signing.keychain-db --sign DEC9D6F40F3D1EF309887045103EAD5E846BBE2A --options runtime --timestamp=none claude-open
DEC9D6F40F3D1EF309887045103EAD5E846BBE2A: no identity found
```

Fixing that needs a trust or search-list change (off limits); which of the two codesign needs wasn't isolated.

**Used instead: rcodesign with the PEM key, no keychain** (`sign-bundle.sh`): hardened runtime and the apple-events entitlement applied to the main executable and, **scoped explicitly**, to `Contents/MacOS/claude-open`. Unscoped settings alone did not reach the nested Mach-O (first signing left the sidecar at `flags=0x0(none)`, no entitlements; caught in review). The sidecar's signing identifier matches its patched plist id, `com.artcar12.switchyard.s2spike.claude-open`; the installed Session Tiles claude-open is `com.arthurcarroll.SessionTiles.claude-open` (ad-hoc, DR `cdhash H"499b6a81…"`). They differ in bundle id, signing identifier, name and signature (measured); how TCC keys a non-bundled client isn't (see below).

Verified on both builds, app and sidecar: `flags=0x10000(runtime)`, `com.apple.security.automation.apple-events`; `codesign --verify --deep --strict` valid.

| | build A | build B (same source, different `S2_BUILD_TAG`) |
|---|---|---|
| app DR | `identifier "com.artcar12.switchyard.s2spike" and certificate root = H"dec9d6f40f3d1ef309887045103ead5e846bbe2a"` | identical |
| app CDHash | `a09209bf…613c` | `e8427f0c…d0d3` |
| sidecar DR | `identifier "com.artcar12.switchyard.s2spike.claude-open" and certificate root = H"dec9d6…be2a"` | identical |
| sidecar CDHash | `e58b3343…0f5e` | **identical** |

On the current builds B satisfies A's DR explicitly, for app and sidecar (`codesign --verify -R '=<A's DR>'`). TCC stores the DR, so B should not re-prompt; ARTHUR-RUN confirms or refutes. B tests an app rebuild only: the sidecar's CDHash is unchanged.

### Measured without any Apple Event (A and B, each via `open -n -W …app --args --s2 …`)

| op | A | B |
|---|---|---|
| `info` | parent launchd; **responsible = own `switchyard-s2`** | same |
| `probe` (Claude Work main pid) | **-1744** `errAEEventWouldRequireUserConsent` (not determined: an open will prompt) | -1744 |
| `usage` (env set) | exit 2; sidecar's responsible process = `switchyard-s2`; no child | same |
| `resolve` live work session | exit 0 → `Claude`, main pid, sessionPid (ppid walk) | same |
| `resolve` personal record | exit 0 → `Claude-personal`, pid null (Personal not running) | same |
| `resolve-dir` both data dirs | exit 0 | same |
| `resolve-fallback` ×5 (no env) | 5/5 exit 0, same routing; **a self-responsible claude-open child seen 5/5** | 5/5 |

With the env var the disclaim is skipped and the sidecar's responsible process is Switchyard S2; without it claude-open re-spawns and the child is its own responsible process. Only Claude Work was running; routing to a running Personal instance is in ARTHUR-RUN.

### `tauri dev` (unsigned), measured from the agent shell

Unsigned binary; embedded `__info_plist` has `CFBundleName` and the usage string but no `CFBundleIdentifier`. The responsible process is whatever launched `tauri dev` (here the Claude Code CLI, where the probe returns allowed, which proves nothing). The disclaim re-spawn works under dev too. Expected from Terminal.app: a prompt naming the terminal, or none if the terminal already has Automation for Claude.

### What isn't proven yet

- Whether an open prompts, the wording, which app it names, and whether Allow leads to delivery (ARTHUR-RUN).
- How TCC keys a non-bundled client (signing identifier, embedded `CFBundleIdentifier`, or path). Neither of the spike sidecar's identities matches Session Tiles', so it can't land on that record by id.
- Which process TCC consulted: the re-spawn detector proves a self-responsible child existed, nothing more. The fallback client's consent state can't be probed on its behalf.

### Results of Arthur's run (ARTHUR-RUN)

| check | result |
|---|---|
| A-work: probe before open; dialog? | ARTHUR-RUN |
| A-work dialog wording, verbatim (bold line, body, buttons) | ARTHUR-RUN |
| App named | ARTHUR-RUN (pass = "Switchyard S2") |
| A-work routing (instance and pid vs probe, `launched` false) / throwaway visible (after switching away first) | ARTHUR-RUN |
| A-personal: dialog? routing / front | ARTHUR-RUN |
| B-work / B-personal: probe (expect 0), dialog? routing / front | ARTHUR-RUN |
| dev-pre: responsible exe, probe; dev: dialog?, wording, app named, button | ARTHUR-RUN |
| Fallback (only if needed): per open, dialog?, wording, `disclaimRespawnSeen`, routing | ARTHUR-RUN / not needed |

### Findings so far

1. **Spec §7 `setup-signing.sh` + Tauri signing conflicts with "never change security settings".** Options: (a) `tauri build` unsigned, then a post-build `rcodesign` step with a PEM key, scoping flags and entitlements to the sidecar explicitly (this spike; works, no keychain); (b) a one-time keychain search-list and/or trust change on Arthur's machine. Decision for Arthur.
2. **Sidecar identity.** Built as-is from `v0.1.0` with codesign's default identifier, Switchyard's sidecar would carry Session Tiles' identity in every field (bundle id, name, usage string), and a fallback Allow could rewrite Session Tiles' Automation record. Switchyard needs its own sidecar plist and identifier: a build-time patch (as here) or a session-tiles change (Arthur's call).
3. **`tauri dev` can't measure the release consent flow**: it inherits the launching terminal's responsibility.
