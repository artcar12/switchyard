# Switchyard

One desktop app (Tauri 2, Rust core, Preact UI) that shows every coding-agent session on the machine it runs on: a glanceable panel and a dashboard. macOS and Linux, built from source.

Spec: [docs/switchyard-spec.md](docs/switchyard-spec.md). Work is tracked with Backlog.md (`backlog task list --plain`). Phase 1 (bootstrap: workspace, app shell, UI, CI) is in progress.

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

Pushes to `main` and PRs run these on Ubuntu 24.04 only; changes that touch only `docs/`, `backlog/`, `spikes/`, `README.md`, `CLAUDE.md` or `LICENSE` skip CI. The macOS leg (the same checks plus the `claude-open` sidecar build and the `.app` bundle check) costs several times the Actions minutes of Linux, so it runs by hand: `gh workflow run CI --ref <branch>` (or Actions > CI > Run workflow), which runs both legs. Run it before a release and after changes to macOS code, the sidecar or bundling. Until then, a green PR says nothing about macOS.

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
```

The built binary is `target/debug/switchyard` (or `target/release/switchyard`).
