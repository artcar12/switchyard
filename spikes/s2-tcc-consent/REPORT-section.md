## S2: TCC consent with the claude-open sidecar (SY-3)

**Status.** Everything that can't raise a prompt is built and measured. The consent prompt, the rebuild re-prompt check, the `tauri dev` prompt and the fallback are **waiting on Arthur's run** (`spikes/s2-tcc-consent/ARTHUR.md`); results go where `ARTHUR-RUN` is marked. The signed builds and the identity exist only in the agent worktree (`.claude/worktrees/agent-ab5c302efcacf1d3b/spikes/s2-tcc-consent/`, gitignored parts); from a fresh checkout `build-all.sh` rebuilds them (~20 min, new identity).

### Setup

- macOS 26.7.1 (25G241), x86_64. Rust 1.98.0 (Homebrew). tauri-cli 2.12.1 (npm), tauri 2.12.1, tauri-build 2.7.1, tauri-plugin-shell 2.4.0. Swift 6.3.3. OpenSSL 3.6.5. apple-codesign (`rcodesign`) 0.29.0.
- claude-open from session-tiles tag `v0.1.0` (51ca7d3, includes c557058): `git archive v0.1.0 | tar -x`, `swift build -c release --product ClaudeOpen`; session-tiles tree untouched. Unsigned output sha256 `5d101f22…0538`.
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

**Used instead: rcodesign with the PEM key, no keychain** (`sign-bundle.sh`): hardened runtime and the apple-events entitlement applied to the main executable and, **scoped explicitly**, to `Contents/MacOS/claude-open`. Unscoped settings alone did not reach the nested Mach-O (first signing left the sidecar at `flags=0x0(none)`, no entitlements; caught in review). The sidecar is signed as **`com.artcar12.switchyard.s2spike.claude-open`**, so it can't share a TCC record with the installed Session Tiles claude-open (`com.arthurcarroll.SessionTiles.claude-open`, ad-hoc, DR `cdhash H"499b6a81…"`, used daily by ccsessiond).

Verified on both builds, app and sidecar: `flags=0x10000(runtime)`, `com.apple.security.automation.apple-events`; `codesign --verify --deep --strict` valid.

| | build A | build B (same source, different `S2_BUILD_TAG`) |
|---|---|---|
| app DR | `identifier "com.artcar12.switchyard.s2spike" and certificate root = H"dec9d6f40f3d1ef309887045103ead5e846bbe2a"` | identical |
| app CDHash | `66b4c848…b964` | `45a51ff3…da54` |
| sidecar DR | `identifier "com.artcar12.switchyard.s2spike.claude-open" and certificate root = H"dec9d6…be2a"` | identical |

Same DR, new cdhash; B satisfied A's DR when checked explicitly (`codesign --verify -R`, earlier signing round). TCC stores the DR, so B should not re-prompt; ARTHUR-RUN confirms or refutes.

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
- That a fallback prompt's TCC record keys on the sidecar's signing identifier rather than the `CFBundleIdentifier` in claude-open's embedded plist (still Session Tiles'). The prompt may say "claude-open" either way.
- The re-spawn detector proves a self-responsible child existed, not which process TCC consulted.

### Results of Arthur's run (ARTHUR-RUN)

| check | result |
|---|---|
| A-work: probe before open; dialog? | ARTHUR-RUN |
| A-work dialog wording, verbatim (bold line, body, buttons) | ARTHUR-RUN |
| App named | ARTHUR-RUN (pass = "Switchyard S2") |
| A-work routing (claude-open JSON) / window to front | ARTHUR-RUN |
| A-personal: dialog? routing / front | ARTHUR-RUN |
| B-work / B-personal: probe (expect 0), dialog? routing / front | ARTHUR-RUN |
| dev-pre: responsible exe, probe; dev: dialog?, wording, app named, button | ARTHUR-RUN |
| Fallback (only if needed): per open, dialog?, wording, `disclaimRespawnSeen`, routing | ARTHUR-RUN / not needed |

### Findings so far

1. **Spec §7 `setup-signing.sh` + Tauri signing conflicts with "never change security settings".** Options: (a) `tauri build` unsigned, then a post-build `rcodesign` step with a PEM key, scoping flags and entitlements to the sidecar explicitly (this spike; works, no keychain); (b) a one-time keychain search-list and/or trust change on Arthur's machine. Decision for Arthur.
2. **Sidecar identity.** Signing claude-open with defaults would give it Session Tiles' identifier and collide with the installed Session Tiles claude-open's TCC record. Switchyard must set its own sidecar identifier. A fallback prompt would still carry session-tiles text (`CFBundleName claude-open`, usage string about Session Tiles).
3. **`tauri dev` can't measure the release consent flow**: it inherits the launching terminal's responsibility.
