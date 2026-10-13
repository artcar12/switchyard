# Switchyard

One desktop app (Tauri 2, Rust core, Preact UI) that shows every coding-agent session on the machine it runs on: a glanceable panel and a dashboard. macOS and Linux, built from source.

Spec: [docs/switchyard-spec.md](docs/switchyard-spec.md). Work is tracked with Backlog.md (`backlog task list --plain`). Phase 1 (bootstrap: workspace, app shell, UI, CI) is in progress.

## Source tags on the panel

A panel tile can carry short coloured tags saying where its session comes from. A kind of tag shows when the sessions the panel counts have more than one value of it. The panel counts every session it could show as a tile, not only the tiles on screen: every running session, hidden by a filter or not; desktop sessions dormant within the STANDBY window (any age under SHOW ALL or ∞), whether DORMANT is on or off; and pinned sessions that ended. An archived session counts only while it runs. That is why every tile can show D while the only `Claude-personal` sessions are hidden. The kinds:

- **Desktop instance**, one character: the counted sessions come from more than one Claude desktop data folder. It is the first character of the folder's name after a leading "Claude" and any `-`, `_` or space, upper-cased (`Claude-personal` is P). The plain `Claude` folder is D, and a configured data folder whose name doesn't start with "Claude" gives its own first character.
- **Account**, two letters: the counted sessions come from more than one Claude desktop account. The tag is the first two characters of the account id (the account's folder under `claude-code-sessions`), upper-cased; Claude's data doesn't name its accounts, so there is no email or name to show.
- **Agent**, `OC` or `AGY`: the counted sessions come from more than one agent. OC is opencode, AGY is agy; Claude Code sessions get none.

Every tag value has its own colour, the same on every tile; the colours repeat only once the skin's run out (each skin has five).

To see what the tags stand for:

- hover a tile: its tooltip has a `Tags:` line;
- click **TAGS** in the panel's control strip (it shows whenever there are tags): it lists every tag the panel gives out, marks the ones no tile shows right now, and names the instances an account's sessions were found in;
- open **Settings > Appearance > Panel tags** in the dashboard. While the panel's report is there, this is the panel's own list, with the same colours and marks, and the time it was reported. The panel reports when its tags change, when it is shown or hidden, and every 2 minutes while it runs; a report more than 10 minutes old is shown as possibly out of date (the panel is closed, hidden or not running). Without a report, the list is worked out from the running sessions only: it has no "not on a tile" marks, misses tags only dormant or pinned sessions give, and its colours can differ from the panel's.

## Build from source

Layout: `crates/core` (no Tauri), `crates/cli` (the `switchyard` command), `app/` (Tauri 2 shell), `ui/` (Preact + TS).

### Prerequisites

**macOS:** Xcode Command Line Tools (`xcode-select --install`, also builds the Swift sidecar), [rustup](https://rustup.rs) (stable), Node 24, `git`, and once per Mac:

```sh
scripts/setup-signing.sh
```

It creates the local self-signed signing key as PEM files in `~/.local/share/switchyard-build/signing/` (outside the repo; `SWITCHYARD_BUILD_HOME` moves it) and installs `rcodesign` there if it isn't on `PATH` (`cargo install`, a few minutes). Nothing touches a keychain, trust setting or the keychain search list. Keep the key: the same key on every rebuild means macOS doesn't ask for Automation consent again.

**Linux (Ubuntu 24.04):** rustup (stable), Node 24, and:

```sh
sudo apt-get install -y build-essential pkg-config curl ca-certificates \
  libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev
```

`pkg-config`, `curl` and `ca-certificates` are missing on a bare 24.04 and the build fails without them. The tray needs nothing beyond Ubuntu's default AppIndicator extension.

### Build the app

```sh
npm ci && npm run tauri build
```

Run it from the repo root (the root `npm ci` also installs `ui/`). `npm run dev` runs a debug build against the Vite dev server, as "Switchyard Dev" with its own identifier (`com.artcar12.switchyard.dev`), so it never collides with an installed Switchyard and never changes start at login.

Install from the bundle in `target/release/bundle/` (macOS: `macos/Switchyard.app`; Linux: `deb/`). Autostart is off by default; turn it on in Settings.

**On macOS** `npm run tauri build` (and `npm run dev`) goes through `scripts/tauri.sh`, which also:

- builds the Open sidecar `claude-open` into `app/binaries/` when it is missing or stale (`scripts/build-claude-open.sh --if-stale`) and bundles it as `Contents/MacOS/claude-open`. It is session-tiles' `claude-open` at the tag pinned in `scripts/session-tiles.json`, exported from `~/Projects/session-tiles` (or `SESSION_TILES_REPO`) or cloned from the pinned URL, with its embedded Info.plist patched to Switchyard's own bundle id, name and usage string. Run `scripts/build-claude-open.sh` to rebuild it by hand. `SWITCHYARD_NO_SIDECAR=1` builds without it (Open won't work in that bundle);
- signs the bundle after it is built (`scripts/sign-macos-app.sh`, rcodesign with the local key): hardened runtime and the apple-events entitlement on the app and on `Contents/MacOS/claude-open`, then `codesign --verify`. Without a key it leaves the bundle unsigned and says so; run `scripts/setup-signing.sh` and build again.

A plain `cargo build` never needs the sidecar: it is added to the Tauri config only by `scripts/tauri.sh`.

### Checks (what CI runs)

```sh
(cd ui && npm ci && npm run build)   # typecheck and bundle the UI
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace
cargo test --workspace
npm ci && npm run tauri build -- --bundles app   # Linux: --bundles deb
```

CI runs these on every push to `main` and every PR, on Ubuntu 24.04 (GitHub-hosted) and on macOS (a self-hosted runner on the owner's Mac, which costs no Actions minutes; the macOS leg also builds the `claude-open` sidecar and checks the `.app` bundle). Changes that touch only `docs/`, `backlog/`, `spikes/`, `README.md`, `CLAUDE.md` or `LICENSE` skip CI. When the Mac is off the macOS job waits (GitHub fails it after 24 hours); `gh workflow run CI --ref <branch> -f macos_runner=github-hosted` runs a separate check of both legs with macOS on GitHub's arm64 `macos-latest`, at macOS minute rates and without a Rust cache.

### Self-hosted macOS runner

The runner runs this repo's code, including npm and crate build scripts, on the Mac as your user, so it is only for a private repo with no fork PRs. Its own HOME redirects default paths; it is not a boundary, and a job can still read anything your user can by absolute path. On an Intel Mac, per-PR macOS CI covers x86_64 only. To set it up again (or on another Mac):

1. Download the macOS runner for your architecture from [actions/runner releases](https://github.com/actions/runner/releases) into its own directory outside the repo (for example `~/actions-runner/switchyard`), check its SHA-256 against the release notes and unpack it.
2. Register it: `./config.sh --unattended --url https://github.com/<owner>/switchyard --token "$(gh api -X POST repos/<owner>/switchyard/actions/runners/registration-token --jq .token)" --name mac-switchyard --labels switchyard --work _work`.
3. Point jobs' default paths away from yours, so they don't use your Claude/opencode data, toolchains, Homebrew, Node default, SwiftPM cache or signing key (the bundle then stays unsigned, as on hosted CI). `mkdir <runner dir>/home`; put `LANG=en_US.UTF-8`, `HOME=<runner dir>/home` and `CFFIXED_USER_HOME=<runner dir>/home` in the runner's `.env` (Foundation, and so SwiftPM, ignores `HOME` but honours `CFFIXED_USER_HOME`); put `<runner dir>/home/.cargo/bin:/usr/bin:/bin:/usr/sbin:/sbin` in its `.path`. Jobs install their own rustup (kept in that HOME) and Node 24; git, swift and the other build tools come from Xcode in `/usr/bin`.
4. Start it at login: `./svc.sh install && ./svc.sh start` (a LaunchAgent; `./svc.sh status`, `./svc.sh stop`, `./svc.sh uninstall`). After editing `.env` or `.path`, `./svc.sh stop && ./svc.sh start`. It needs Xcode or its command-line tools for the sidecar's `swift build`.

To remove it: `./svc.sh uninstall`, then `./config.sh remove --token "$(gh api -X POST repos/<owner>/switchyard/actions/runners/remove-token --jq .token)"`.

A plain `cargo build` of `app/` doesn't need `ui/dist`: without Tauri's custom-protocol feature it is a dev build whose windows load the Vite dev server. `npm run tauri build` turns that feature on and embeds `ui/dist`.

### TS types

The UI's types in `ui/src/types/generated/` are generated from `crates/core` with ts-rs and checked in:

```sh
cargo test -p switchyard-core export_bindings
```

Any `cargo test` also regenerates them. Commit the result; CI fails if the folder differs from what the model generates.

### CLI

```sh
cargo run -p switchyard-cli -- --once --json   # one snapshot as JSON, then exit
cargo run -p switchyard-cli -- doctor          # check the config file and each provider's CLI
cargo run -p switchyard-cli -- classes migrate # counts of the stored flips and work_repos to move
                                               # into ~/.config/project-classes.json; --apply adds
                                               # them once (recorded; --again to rerun)
cargo run -p switchyard-cli -- hold <id> --note "CI run"  # hold a session (--clear to unhold)
```

The built binary is `target/debug/switchyard` (or `target/release/switchyard`). `cargo install --path crates/cli`
puts `switchyard` on your PATH, so an agent can run `switchyard hold --self --note "..."` to hold its
own Claude Code session. `hold` writes to the store in the app's data dir
(`~/Library/Application Support/com.artcar12.switchyard` on the Mac,
`~/.local/share/com.artcar12.switchyard` on Linux), so from a sandboxed Bash tool it has to run
outside the sandbox, or the sandbox has to allow that dir.
