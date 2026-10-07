## S2: TCC consent with the claude-open sidecar (SY-3)

**Status.** Everything that can't raise a prompt is built and measured. The consent prompt, the rebuild re-prompt check and the `tauri dev` prompt are **waiting on Arthur's run** (`spikes/s2-tcc-consent/ARTHUR.md`); their results go where `ARTHUR-RUN` is marked. The signed builds and the identity exist only in the agent's worktree (`.claude/worktrees/agent-ab5c302efcacf1d3b/spikes/s2-tcc-consent/`, gitignored parts); from a fresh checkout `build-all.sh` rebuilds them (~20 min, new identity).

### Setup

- macOS 26.7.1 (25G241), x86_64. Rust 1.98.0 (Homebrew). tauri-cli 2.12.1 (npm), tauri 2.12.1, tauri-build 2.7.1, tauri-plugin-shell 2.4.0. Swift 6.3.3. OpenSSL 3.6.5. apple-codesign (`rcodesign`) 0.29.0.
- claude-open from session-tiles tag `v0.1.0` (51ca7d3, includes c557058): `git archive v0.1.0 | tar -x`, `swift build -c release --product ClaudeOpen` (`build-claude-open.sh`); session-tiles tree untouched.
- Spike app: Tauri 2, productName **Switchyard S2**, identifier **`com.artcar12.switchyard.s2spike`** (deliberately not `com.artcar12.switchyard`, so the spike's Automation record never attaches to the real app; prompt naming, rebuild and dev behaviour don't depend on the string).
- `externalBin: ["binaries/claude-open"]`; `Info.plist` adds `NSAppleEventsUsageDescription`; `entitlements.plist` = `com.apple.security.automation.apple-events`; `hardenedRuntime: true`.
- Sidecar spawned with `ShellExt::sidecar("claude-open")` plus `.env("CLAUDE_OPEN_DISCLAIMED","1")`, except in the fallback ops.
- Batch mode: `switchyard-s2 --s2 [--log F] ops…` (or `S2_ARGS` under `tauri dev`): one JSON line per op with argv, env flag, exit code, elapsed time and claude-open's output.
- Non-prompting probes in the app: `info` (responsible pid via the private `responsibility_get_pid_responsible_for_pid`) and `probe` (`AEDeterminePermissionToAutomateTarget(pid,'GURL','GURL', askUserIfNeeded=false)` per Claude main pid).

### Tauri bundling (measured)

- `tauri build --bundles app` copies the sidecar to `Contents/MacOS/claude-open` byte-identical.
- With `signingIdentity: null` nothing is signed (app and sidecar `not signed at all`).
- From the bundler source (`bundle/macos/app.rs`, `sign.rs`, `tauri-macos-sign/keychain.rs`): externalBin targets are signed as executables, with the same `--entitlements` and `--options runtime` as the main binary, so spec §3's claim holds. An identity is passed as `codesign -s <identity>` (`--keychain` only for a keychain the bundler made). The `APPLE_CERTIFICATE` path creates a temp keychain and runs `security list-keychain -d user -s …`, i.e. changes the user search list.

### Signing: stable self-signed identity

**codesign: stopped.** Identity created in a dedicated keychain file (`setup-signing.sh`: `openssl req -x509` CN "Switchyard S2 Local Signing", EKU codeSigning, 10 y; `security create-keychain` / `import -T /usr/bin/codesign` / `set-key-partition-list` on that file only). Search list and default keychain snapshotted before and after: unchanged (login keychain only).

```
$ security find-identity -p codesigning signing/s2-signing.keychain-db
  DEC9D6F4… "Switchyard S2 Local Signing" (CSSMERR_TP_NOT_TRUSTED)   0 valid
$ codesign --force --keychain signing/s2-signing.keychain-db --sign DEC9D6F40F3D1EF309887045103EAD5E846BBE2A --options runtime --timestamp=none claude-open
DEC9D6F40F3D1EF309887045103EAD5E846BBE2A: no identity found
```

codesign won't use an identity that is untrusted and off the search list; fixing that needs a trust or search-list change (off limits). Which of the two it needs wasn't isolated, since testing either means making the change.

**Used instead: rcodesign, no keychain** (`sign-bundle.sh`): one pass over the bundle with `signing/key.pem` + `cert.pem`, hardened runtime and the same entitlements on app and sidecar, no timestamp. `codesign --verify --deep --strict`: valid on disk, satisfies its DR. The signed app launches normally.

| | build A | build B (same source, different `S2_BUILD_TAG`) |
|---|---|---|
| app DR | `identifier "com.artcar12.switchyard.s2spike" and certificate root = H"dec9d6f40f3d1ef309887045103ead5e846bbe2a"` | identical |
| app CDHash | `d60990d8…1c72` | `ae155c19…9578` |
| sidecar DR | `identifier "com.arthurcarroll.SessionTiles.claude-open" and certificate root = H"dec9d6…be2a"` | identical |

`codesign --verify -R '=<A's DR>' out/B/…app` → explicit requirement satisfied. Same DR, different cdhash: TCC (which stores the DR) should not re-prompt. ARTHUR-RUN confirms or refutes.

### Measured without any Apple Event (signed build A, `open -n -W …app --args --s2 …`)

| op | result |
|---|---|
| `info` | pid 17756, ppid 1 (launchd), **responsible pid = itself**: the bundle is its own TCC-responsible process |
| `probe` | Claude Work main pid: **-1744 `errAEEventWouldRequireUserConsent`** (not determined; an open would prompt) |
| `usage` (no args, env set) | exit 2, 18 ms: sidecar spawns from the bundle |
| `resolve` live work session | exit 0, 24 ms, `{"instance":"Claude","pid":<main>,"sessionPid":<pid>}` (ppid walk) |
| `resolve` personal record | exit 0, 25 ms, `{"instance":"Claude-personal","pid":null}` (Personal not running) |
| `resolve-dir` each data dir | exit 0, 20 ms each |
| `resolve-fallback` (no env: disclaim re-spawn) | exit 0, 37 ms, same routing; re-spawn costs ~13 ms |

Only Claude Work was running; the agent didn't start Claude Personal. Routing to a running Personal instance is in ARTHUR-RUN.

### `tauri dev` (unsigned), measured from the agent shell

- `target/debug/switchyard-s2` is unsigned; the sidecar is copied to `target/debug/claude-open`. Embedded `__info_plist` has `CFBundleName` and the usage string but **no `CFBundleIdentifier`**.
- Its responsible process is whatever launched `tauri dev` (here the Claude Code CLI, so the probe said allowed, which proves nothing).
- Expected from Terminal.app: a prompt naming the terminal, not Switchyard. ARTHUR.md has him press **Don't Allow** on that one, so his terminal doesn't gain control of Claude.

### Results of Arthur's run (ARTHUR-RUN)

| check | result |
|---|---|
| A, first open (work): prompt appeared? | ARTHUR-RUN |
| Prompt wording, verbatim (title, body, buttons) | ARTHUR-RUN |
| App the prompt names | ARTHUR-RUN (pass = "Switchyard S2") |
| A routes to Claude Work | ARTHUR-RUN |
| A, personal: second prompt? routed to Claude Personal? | ARTHUR-RUN |
| B (rebuild, same DR): probe before open; prompt? | ARTHUR-RUN |
| B routes both | ARTHUR-RUN |
| `tauri dev` from Terminal: responsible exe, probe, prompt, app named | ARTHUR-RUN |
| Fallback (only if A named the wrong app or B re-prompted) | ARTHUR-RUN / not needed |

### Findings so far

1. **Spec §7's `setup-signing.sh` + Tauri signing conflicts with "never change security settings".** Tauri's identity path calls `codesign -s` (needs the identity on the search list, probably trusted); its `APPLE_CERTIFICATE` path rewrites the search list. Options: (a) `tauri build` unsigned, then a post-build `rcodesign` step with a PEM key (works here, no keychain); (b) a one-time search-list and/or trust change on Arthur's machine. Decision for Arthur.
2. **The fallback prompt would carry session-tiles text.** claude-open's embedded Info.plist: `CFBundleName claude-open`, `CFBundleIdentifier com.arthurcarroll.SessionTiles.claude-open`, usage string about Session Tiles. If the fallback ever became primary, the sidecar identity and wording come from session-tiles.
3. **`tauri dev` can't measure the release consent flow**: it inherits the launching terminal's responsibility.
