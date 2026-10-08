# Switchyard

One desktop app (Tauri 2, Rust core, Preact UI) that shows every coding-agent session on the machine it runs on: a glanceable panel and a dashboard. macOS and Linux, built from source.

Spec: [docs/switchyard-spec.md](docs/switchyard-spec.md). Work is tracked with Backlog.md (`backlog task list --plain`). Phase 1 (bootstrap: workspace, app shell, UI, CI) is in progress.

## Build from source

Layout: `crates/core` (no Tauri), `crates/cli` (the `switchyard` command), `app/` (Tauri 2 shell), `ui/` (Preact + TS).

### Prerequisites

**macOS:** Xcode Command Line Tools (`xcode-select --install`), [rustup](https://rustup.rs) (stable), Node 24.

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

The macOS build is unsigned for now. Signing (a post-build `rcodesign` step with a local key, no keychain change) arrives in phase 4.

### Checks (what CI runs)

```sh
(cd ui && npm ci && npm run build)   # typecheck and bundle the UI
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace
cargo test --workspace
npm ci && npm run tauri build -- --bundles app   # Linux: --bundles deb
```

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
