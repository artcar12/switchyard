//! `switchyard-plugin.json` (plugin design §5 Package): what a plugin declares, checked.
//!
//! [`PluginManifest::parse`] reads and checks a manifest. Within protocol 1, unknown fields are
//! ignored (a newer optional field), except under `strict`, which `switchyard plugin test` uses
//! and which rejects them. The checks that matter for trust:
//!
//! - the only program a plugin's files can name is `cli.program`, a bare program name; its
//!   `settings` can't use the host-owned names `program_path` and `summary_template` (§5
//!   Programs);
//! - `summary.args` is arguments only, under today's template rules (`summaries::template`), and
//!   the host always puts `cli.program` first;
//! - `native_open` deep links name the agent's own schemes: generic and system schemes (`http`,
//!   `file`, `mailto`, ...) are rejected (§7), and the host opens only links that start with a
//!   declared scheme ([`PluginManifest::link_allowed`]);
//! - a capability backed by a plugin method needs the reader input (§3);
//! - `node` and `bun` are the host's own process names (§2): a plugin can't declare them.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::model::ProviderId;
use crate::providers::registry::{Capability, ReplyFormat};

/// The manifest's file name in a plugin folder.
pub const MANIFEST_FILE: &str = "switchyard-plugin.json";

/// The protocol this host speaks (design §5 Protocol). Within a major version changes are
/// additive; a plugin declaring another one is incompatible.
pub const PROTOCOL: u32 = 1;

/// The largest manifest read, in bytes.
pub const MANIFEST_MAX: u64 = 256 * 1024;

/// Setting names the host owns (§5 Programs): a manifest can't declare them.
pub const HOST_OWNED_SETTINGS: [&str; 2] = ["program_path", "summary_template"];

/// Process names the host always looks at and owns (§2): no plugin declares them.
pub const HOST_PROCESS_NAMES: [&str; 2] = ["node", "bun"];

/// Deep-link schemes a plugin can never declare (§7 `native_open`): web, file, script, mail and
/// file-sharing schemes, and the system's own app and service schemes, so Open can't send session
/// text to a web page, run script, or launch something that isn't the agent's app.
pub const DENIED_SCHEMES: &[&str] = &[
    "about",
    "afp",
    "applescript",
    "blob",
    "callto",
    "chrome",
    "cifs",
    "data",
    "dav",
    "davs",
    "facetime",
    "facetime-audio",
    "feed",
    "file",
    "firefox",
    "ftp",
    "ftps",
    "googlechrome",
    "googlechromes",
    "gopher",
    "help",
    "http",
    "https",
    "imap",
    "irc",
    "ircs",
    "itms",
    "itms-apps",
    "jar",
    "javascript",
    "ldap",
    "ldaps",
    "macappstore",
    "magnet",
    "mailto",
    "message",
    "microsoft-edge",
    "ms-settings",
    "news",
    "nfs",
    "nntp",
    "opera",
    "pop",
    "rdp",
    "resource",
    "rtsp",
    "search-ms",
    "sftp",
    "shortcuts",
    "sip",
    "smb",
    "sms",
    "ssh",
    "tel",
    "telnet",
    "vbscript",
    "view-source",
    "vnc",
    "webcal",
    "ws",
    "wss",
    "x-apple-helpbook",
    "x-apple.systempreferences",
    "x-man-page",
    "x-safari-http",
    "x-safari-https",
    "x-web-search",
];

/// A plugin's inputs (§3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Reader,
    Events,
}

/// What a `grants_read` or `grants_write` gives (§5 Narrow roots).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Grant {
    /// `true`: the whole path; `false`: none.
    All(bool),
    /// Only these subpaths under it.
    Sub(Vec<String>),
}

impl Grant {
    pub fn any(&self) -> bool {
        match self {
            Grant::All(b) => *b,
            Grant::Sub(v) => !v.is_empty(),
        }
    }
}

/// The kind of a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingType {
    /// One path.
    Path,
    /// A list of paths.
    Paths,
}

/// A setting's default: one value, or one per OS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettingDefault {
    pub macos: Option<Value>,
    pub linux: Option<Value>,
}

impl SettingDefault {
    /// The default for this OS.
    pub fn here(&self) -> Option<&Value> {
        if cfg!(target_os = "linux") {
            self.linux.as_ref()
        } else {
            self.macos.as_ref()
        }
    }
}

/// One entry of `settings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Setting {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: SettingType,
    pub grants_read: Grant,
    pub grants_write: Grant,
    pub default: Option<SettingDefault>,
}

/// One entry of `processes` (§5): a process or executable name, or a name with an argv pattern
/// for agents whose process title is rewritten. The name is what the host's cheap pass matches
/// (the kernel's short name, argv[0]'s file name, or the Linux executable's); `argv`, a pattern
/// over the whole argv joined by spaces where `*` matches any run of characters, narrows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProcessMatch {
    pub name: String,
    pub argv: Option<String>,
}

/// `native_open` (§7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NativeOpen {
    /// Deep-link schemes, lowercase, without the `:`.
    pub schemes: Vec<String>,
}

/// A checked manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PluginManifest {
    pub id: ProviderId,
    pub name: String,
    pub tag: String,
    pub color: String,
    pub version: String,
    pub protocol: u32,
    /// The entry module, relative to the folder.
    pub entry: String,
    pub inputs: Vec<Input>,
    pub capabilities: Vec<Capability>,
    /// Fixed read roots, as written (`~`, `${VAR:-fallback}`).
    pub read: Vec<String>,
    /// Fixed write roots, as written.
    pub write: Vec<String>,
    pub processes: Vec<ProcessMatch>,
    /// `live` gets each matched process's open files.
    pub open_files: bool,
    /// `cli.program`: the one program the plugin can name.
    pub cli_program: Option<String>,
    /// `summary.args`: the default summary template's arguments.
    pub summary_args: Option<String>,
    pub summary_reply: ReplyFormat,
    pub native_open: Option<NativeOpen>,
    pub worktree_dirs: Vec<String>,
    /// Labels for row `ext` keys the drawer shows (§6).
    pub ext_labels: BTreeMap<String, String>,
    pub settings: Vec<Setting>,
}

/// Why a manifest was rejected: one line per problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestError(pub Vec<String>);

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.join("; "))
    }
}

const TOP_KEYS: &[&str] = &[
    "id",
    "name",
    "tag",
    "color",
    "version",
    "protocol",
    "entry",
    "inputs",
    "capabilities",
    "read",
    "write",
    "processes",
    "open_files",
    "cli",
    "summary",
    "native_open",
    "worktree_dirs",
    "ext_labels",
    "settings",
    "description",
];

/// Capabilities a plugin method serves, so they need the reader input (§3).
const METHOD_CAPABILITIES: [Capability; 7] = [
    Capability::NativeOpen,
    Capability::Archive,
    Capability::Instances,
    Capability::Accounts,
    Capability::Dormant,
    Capability::NeedsAction,
    Capability::Linked,
];

struct Check<'a> {
    errors: Vec<String>,
    strict: bool,
    obj: &'a Map<String, Value>,
}

impl<'a> Check<'a> {
    fn bad(&mut self, msg: impl Into<String>) {
        self.errors.push(msg.into());
    }

    fn unknown(&mut self, at: &str, obj: &Map<String, Value>, known: &[&str]) {
        if !self.strict {
            return;
        }
        for k in obj.keys() {
            if !known.contains(&k.as_str()) {
                self.bad(format!("{at}: unknown field `{k}`"));
            }
        }
    }

    fn string(&mut self, key: &str, required: bool) -> Option<String> {
        match self.obj.get(key) {
            None | Some(Value::Null) if !required => None,
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            Some(_) => {
                self.bad(format!("`{key}` must be a non-empty string"));
                None
            }
            None => {
                self.bad(format!("`{key}` is missing"));
                None
            }
        }
    }

    fn strings(&mut self, key: &str) -> Vec<String> {
        match self.obj.get(key) {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a))
                if a.iter().all(|v| v.as_str().is_some_and(|s| !s.is_empty())) =>
            {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            }
            Some(_) => {
                self.bad(format!("`{key}` must be a list of non-empty strings"));
                Vec::new()
            }
        }
    }
}

/// Whether `p` is a relative path that stays inside its base (no `..`, no root).
pub fn relative_inside(p: &str) -> bool {
    !p.is_empty()
        && Path::new(p)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Whether `p`, as written, is a path the host can expand to an absolute one: absolute, `~` or
/// `~/…`, or starting with `${VAR…}`.
fn expandable(p: &str) -> bool {
    p.starts_with('/') || p == "~" || p.starts_with("~/") || p.starts_with("${")
}

/// Programs a plugin can't name as its agent's CLI: shells, interpreters and launchers run
/// whatever their arguments say, and resume arguments come from the plugin at run time (not
/// hashed), so naming one would let a plugin run anything outside its Worker (design §5). A
/// denylist can't be complete: the approval screen naming the program is the real check.
pub const REFUSED_PROGRAMS: &[&str] = &[
    "alacritty",
    "arch",
    "asdf",
    "automator",
    "awk",
    "bash",
    "bb",
    "brew",
    "bun",
    "bundle",
    "bunx",
    "busybox",
    "caffeinate",
    "cargo",
    "chroot",
    "clojure",
    "cmd",
    "command",
    "conda",
    "corepack",
    "csh",
    "dart",
    "dash",
    "deno",
    "doas",
    "docker",
    "dotnet",
    "dtrace",
    "dtruss",
    "ed",
    "elixir",
    "elvish",
    "emacs",
    "env",
    "erl",
    "ex",
    "exec",
    "expect",
    "find",
    "fish",
    "flock",
    "gawk",
    "gdb",
    "gem",
    "ghci",
    "git",
    "go",
    "gpg",
    "gradle",
    "groovy",
    "gsed",
    "guile",
    "hyperfine",
    "iex",
    "ionice",
    "irb",
    "java",
    "jshell",
    "julia",
    "just",
    "kitty",
    "kotlin",
    "ksh",
    "launchctl",
    "less",
    "lldb",
    "lua",
    "luajit",
    "make",
    "mamba",
    "man",
    "mawk",
    "mise",
    "mksh",
    "mono",
    "more",
    "mvn",
    "nawk",
    "nice",
    "nix",
    "nix-shell",
    "node",
    "nodejs",
    "nodemon",
    "nohup",
    "npm",
    "npx",
    "nsenter",
    "nu",
    "nvim",
    "open",
    "osacompile",
    "osascript",
    "parallel",
    "perl",
    "php",
    "php-cli",
    "pip",
    "pip3",
    "pipenv",
    "pipx",
    "pnpm",
    "pnpx",
    "podman",
    "poetry",
    "powershell",
    "pwsh",
    "pypy",
    "pypy3",
    "python",
    "python2",
    "python3",
    "r",
    "racket",
    "rake",
    "rscript",
    "rsync",
    "ruby",
    "runghc",
    "runhaskell",
    "rustup",
    "sandbox-exec",
    "sbcl",
    "scala",
    "scp",
    "screen",
    "script",
    "sed",
    "setsid",
    "sftp",
    "sh",
    "shortcuts",
    "socat",
    "sqlite3",
    "ssh",
    "stdbuf",
    "strace",
    "su",
    "sudo",
    "swift",
    "systemd-run",
    "tar",
    "taskset",
    "tclsh",
    "tcsh",
    "time",
    "timeout",
    "tmux",
    "toybox",
    "ts-node",
    "tsx",
    "unbuffer",
    "unshare",
    "uv",
    "uvx",
    "vi",
    "view",
    "vim",
    "watch",
    "watchexec",
    "wezterm",
    "wine",
    "wish",
    "xargs",
    "xcrun",
    "xdg-open",
    "xonsh",
    "xterm",
    "yarn",
    "zellij",
    "zip",
    "zsh",
];

/// Whether `p` is one of `REFUSED_PROGRAMS`, a versioned one included (`python3.12`, `perl5`).
fn refused_program(p: &str) -> bool {
    // Lowercased: macOS finds `BASH` as bash on a case-insensitive volume.
    let p = p.to_ascii_lowercase();
    let base = p.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    REFUSED_PROGRAMS.contains(&p.as_str()) || REFUSED_PROGRAMS.contains(&base)
}

fn valid_program(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 64
        && p.as_bytes()[0].is_ascii_alphanumeric()
        && p.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
}

fn valid_scheme(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_lowercase()
        && b.iter().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.')
        })
}

/// Whether a deep-link scheme is a generic or system one no plugin may open (§7).
pub fn denied_scheme(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    DENIED_SCHEMES.contains(&s.as_str()) || s.starts_with("x-apple") || s.starts_with("com.apple")
}

fn capability(name: &str) -> Option<Capability> {
    serde_json::from_value(Value::String(name.to_owned())).ok()
}

fn grant(c: &mut Check<'_>, at: &str, v: Option<&Value>) -> Grant {
    match v {
        None | Some(Value::Null) => Grant::All(false),
        Some(Value::Bool(b)) => Grant::All(*b),
        Some(Value::Array(a)) => {
            let mut out = Vec::new();
            for s in a {
                match s.as_str() {
                    Some(s) if relative_inside(s) => out.push(s.to_owned()),
                    _ => c.bad(format!(
                        "{at}: each subpath must be a relative path inside the setting's path"
                    )),
                }
            }
            Grant::Sub(out)
        }
        Some(_) => {
            c.bad(format!("{at} must be true, false or a list of subpaths"));
            Grant::All(false)
        }
    }
}

fn default_value(c: &mut Check<'_>, at: &str, kind: SettingType, v: &Value) -> bool {
    let path_ok = |s: &Value| s.as_str().is_some_and(expandable);
    let ok = match kind {
        SettingType::Path => path_ok(v),
        SettingType::Paths => v.as_array().is_some_and(|a| a.iter().all(path_ok)),
    };
    if !ok {
        c.bad(format!(
            "{at}: a default must be {} (absolute, or starting with ~ or ${{VAR}})",
            match kind {
                SettingType::Path => "a path",
                SettingType::Paths => "a list of paths",
            }
        ));
    }
    ok
}

impl PluginManifest {
    /// Read and check `text`. `strict` also rejects unknown fields (`switchyard plugin test`).
    pub fn parse(text: &str, strict: bool) -> Result<PluginManifest, ManifestError> {
        let value: Value = serde_json::from_str(text)
            .map_err(|e| ManifestError(vec![format!("not JSON: {e}")]))?;
        let Value::Object(obj) = &value else {
            return Err(ManifestError(vec![
                "the manifest must be a JSON object".into(),
            ]));
        };
        let mut c = Check {
            errors: Vec::new(),
            strict,
            obj,
        };
        c.unknown("manifest", obj, TOP_KEYS);

        let id = c.string("id", true).and_then(|s| {
            let id = ProviderId::new(&s);
            if id.is_none() {
                c.bad(format!(
                    "`id` {s:?} must be 2 to 32 lowercase letters, digits and _, starting with a \
                     letter"
                ));
            }
            id
        });
        let name = c.string("name", true).unwrap_or_default();
        if name.chars().count() > 64 {
            c.bad("`name` is longer than 64 characters");
        }
        let tag = c.string("tag", true).unwrap_or_default();
        if !tag.is_empty()
            && !(tag.chars().count() <= 3 && tag.chars().all(|ch| ch.is_ascii_alphanumeric()))
        {
            c.bad("`tag` must be 1 to 3 letters or digits");
        }
        let color = c.string("color", true).unwrap_or_default();
        if !color.is_empty()
            && !(color.len() == 7
                && color.starts_with('#')
                && color[1..].bytes().all(|b| b.is_ascii_hexdigit()))
        {
            c.bad("`color` must be #rrggbb");
        }
        let version = c.string("version", true).unwrap_or_default();
        let protocol = match obj.get("protocol") {
            Some(Value::Number(n)) => match n.as_u64().and_then(|n| u32::try_from(n).ok()) {
                Some(p) if p > 0 => p,
                _ => {
                    c.bad("`protocol` must be a positive integer");
                    0
                }
            },
            _ => {
                c.bad("`protocol` must be a positive integer");
                0
            }
        };
        let entry = c.string("entry", true).unwrap_or_default();
        if !entry.is_empty()
            && !(relative_inside(&entry)
                && [".ts", ".js", ".mts", ".mjs"]
                    .iter()
                    .any(|e| entry.ends_with(e)))
        {
            c.bad("`entry` must be a .ts or .js file inside the plugin folder");
        }

        let mut inputs = Vec::new();
        for s in c.strings("inputs") {
            match s.as_str() {
                "reader" => inputs.push(Input::Reader),
                "events" => inputs.push(Input::Events),
                other => c.bad(format!("`inputs`: unknown input {other:?}")),
            }
        }
        inputs.sort();
        inputs.dedup();
        if inputs.is_empty() && obj.contains_key("inputs") {
            c.bad("`inputs` must name `reader`, `events` or both");
        } else if !obj.contains_key("inputs") {
            c.bad("`inputs` is missing");
        }

        let mut capabilities = Vec::new();
        for s in c.strings("capabilities") {
            match capability(&s) {
                Some(cap) if !capabilities.contains(&cap) => capabilities.push(cap),
                Some(_) => {}
                None => c.bad(format!("`capabilities`: unknown capability {s:?}")),
            }
        }
        if !inputs.contains(&Input::Reader) {
            for cap in &capabilities {
                if METHOD_CAPABILITIES.contains(cap) {
                    c.bad(format!(
                        "capability `{}` needs the reader input",
                        serde_json::to_value(cap)
                            .ok()
                            .and_then(|v| v.as_str().map(str::to_owned))
                            .unwrap_or_default()
                    ));
                }
            }
        }

        let read = c.strings("read");
        let write = c.strings("write");
        for (key, list) in [("read", &read), ("write", &write)] {
            for p in list {
                if !expandable(p) {
                    c.bad(format!(
                        "`{key}`: {p:?} must be absolute, or start with ~ or ${{VAR}}"
                    ));
                }
            }
        }

        let mut processes = Vec::new();
        match obj.get("processes") {
            None | Some(Value::Null) => {}
            Some(Value::Array(a)) => {
                for p in a {
                    let (name, argv) = match p {
                        Value::String(s) => (Some(s.clone()), None),
                        Value::Object(o) => {
                            c.unknown("`processes` entry", o, &["name", "argv"]);
                            let argv = match o.get("argv") {
                                None | Some(Value::Null) => None,
                                Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
                                Some(_) => {
                                    c.bad("`processes`: `argv` must be a non-empty string");
                                    None
                                }
                            };
                            (
                                o.get("name").and_then(Value::as_str).map(str::to_owned),
                                argv,
                            )
                        }
                        _ => (None, None),
                    };
                    match name {
                        Some(n) if !n.is_empty() && !n.contains('/') && n.len() <= 255 => {
                            if HOST_PROCESS_NAMES.contains(&n.as_str()) {
                                c.bad(format!(
                                    "`processes`: {n:?} is the host's own (node and bun are \
                                     looked at for every plugin; declare the agent's own name)"
                                ));
                            } else {
                                processes.push(ProcessMatch { name: n, argv });
                            }
                        }
                        _ => c.bad(
                            "`processes`: each entry is a process name, or {\"name\", \"argv\"}",
                        ),
                    }
                }
            }
            Some(_) => c.bad("`processes` must be a list"),
        }
        let open_files = match obj.get("open_files") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                c.bad("`open_files` must be true or false");
                false
            }
        };

        let mut cli_program = None;
        match obj.get("cli") {
            None | Some(Value::Null) => {}
            Some(Value::Object(o)) => {
                c.unknown("`cli`", o, &["program"]);
                match o.get("program").and_then(Value::as_str) {
                    Some(p) if refused_program(p) => c.bad(format!(
                        "`cli.program` {p:?} is a shell, interpreter or launcher, which would \
                         run whatever a plugin asks"
                    )),
                    Some(p) if valid_program(p) => cli_program = Some(p.to_owned()),
                    _ => c.bad(
                        "`cli.program` must be a bare program name (letters, digits, . _ + -), \
                         found as Open finds an agent",
                    ),
                }
            }
            Some(_) => c.bad("`cli` must be an object"),
        }

        let (mut summary_args, mut summary_reply) = (None, ReplyFormat::Text);
        match obj.get("summary") {
            None | Some(Value::Null) => {}
            Some(Value::Object(o)) => {
                c.unknown("`summary`", o, &["args", "reply"]);
                match o.get("args") {
                    None | Some(Value::Null) => {}
                    Some(Value::String(s)) => {
                        // The host puts the program first; the rest follows today's rules.
                        let line = format!("program {s}");
                        match crate::summaries::template::Template::parse(&line) {
                            Ok(_) => summary_args = Some(s.clone()),
                            Err(e) => c.bad(format!("`summary.args`: {e}")),
                        }
                    }
                    Some(_) => c.bad("`summary.args` must be a string"),
                }
                match o.get("reply").and_then(Value::as_str) {
                    None => {}
                    Some("text") => summary_reply = ReplyFormat::Text,
                    Some("json-envelope") => summary_reply = ReplyFormat::JsonEnvelope,
                    Some(r) => c.bad(format!(
                        "`summary.reply` {r:?} must be \"text\" or \"json-envelope\""
                    )),
                }
            }
            Some(_) => c.bad("`summary` must be an object"),
        }

        let mut native_open = None;
        match obj.get("native_open") {
            None | Some(Value::Null) => {}
            Some(Value::Object(o)) => {
                c.unknown("`native_open`", o, &["schemes"]);
                let mut schemes = Vec::new();
                for s in o
                    .get("schemes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    match s.as_str() {
                        Some(s) if !valid_scheme(s) => c.bad(format!(
                            "`native_open.schemes`: {s:?} is not a lowercase URL scheme"
                        )),
                        Some(s) if denied_scheme(s) => c.bad(format!(
                            "`native_open.schemes`: {s:?} is a generic or system scheme; declare \
                             the agent's own"
                        )),
                        Some(s) => schemes.push(s.to_owned()),
                        None => c.bad("`native_open.schemes` must be a list of schemes"),
                    }
                }
                if schemes.is_empty() {
                    c.bad("`native_open.schemes` must name at least one scheme");
                }
                native_open = Some(NativeOpen { schemes });
            }
            Some(_) => c.bad("`native_open` must be an object"),
        }
        let has = |cap| capabilities.contains(&cap);
        if has(Capability::NativeOpen) != native_open.is_some() {
            c.bad("the `native_open` capability and the `native_open` schemes go together");
        }
        if (has(Capability::Resume) || has(Capability::Summaries)) && cli_program.is_none() {
            c.bad("`resume` and `summaries` need `cli.program`");
        }

        let worktree_dirs = c.strings("worktree_dirs");
        for d in &worktree_dirs {
            if !relative_inside(d) {
                c.bad(format!("`worktree_dirs`: {d:?} must be a relative path"));
            }
        }
        let mut ext_labels = BTreeMap::new();
        match obj.get("ext_labels") {
            None | Some(Value::Null) => {}
            Some(Value::Object(o)) => {
                for (k, v) in o {
                    match v.as_str() {
                        Some(l) if !l.is_empty() => {
                            ext_labels.insert(k.clone(), l.to_owned());
                        }
                        _ => c.bad(format!("`ext_labels.{k}` must be a non-empty string")),
                    }
                }
            }
            Some(_) => c.bad("`ext_labels` must be an object"),
        }

        let mut settings = Vec::new();
        match obj.get("settings") {
            None | Some(Value::Null) => {}
            Some(Value::Object(o)) => {
                for (name, def) in o {
                    let at = format!("`settings.{name}`");
                    if HOST_OWNED_SETTINGS.contains(&name.as_str()) {
                        c.bad(format!(
                            "{at}: `{name}` is the user's, kept by the host; a manifest can't \
                             declare it"
                        ));
                        continue;
                    }
                    if !name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                        || !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                    {
                        c.bad(format!("{at}: names are lowercase letters, digits and _"));
                        continue;
                    }
                    let Value::Object(d) = def else {
                        c.bad(format!("{at} must be an object"));
                        continue;
                    };
                    c.unknown(&at, d, &["type", "grants_read", "grants_write", "default"]);
                    let kind = match d.get("type").and_then(Value::as_str) {
                        Some("path") => SettingType::Path,
                        Some("paths") => SettingType::Paths,
                        _ => {
                            c.bad(format!("{at}: `type` must be \"path\" or \"paths\""));
                            continue;
                        }
                    };
                    let grants_read =
                        grant(&mut c, &format!("{at}.grants_read"), d.get("grants_read"));
                    let grants_write =
                        grant(&mut c, &format!("{at}.grants_write"), d.get("grants_write"));
                    let default = match d.get("default") {
                        None | Some(Value::Null) => None,
                        Some(Value::Object(per_os))
                            if per_os.keys().all(|k| k == "macos" || k == "linux") =>
                        {
                            let mut each = |os: &str| {
                                per_os.get(os).filter(|v| {
                                    default_value(&mut c, &format!("{at}.default.{os}"), kind, v)
                                })
                            };
                            let (macos, linux) = (each("macos").cloned(), each("linux").cloned());
                            Some(SettingDefault { macos, linux })
                        }
                        Some(v) => {
                            default_value(&mut c, &format!("{at}.default"), kind, v).then(|| {
                                SettingDefault {
                                    macos: Some(v.clone()),
                                    linux: Some(v.clone()),
                                }
                            })
                        }
                    };
                    settings.push(Setting {
                        name: name.clone(),
                        kind,
                        grants_read,
                        grants_write,
                        default,
                    });
                }
            }
            Some(_) => c.bad("`settings` must be an object"),
        }
        // §7: the plugin names the record, Rust writes it, only inside the write roots. While a
        // first-party plugin shadows its Rust provider (P5), the Rust provider still archives.
        if capabilities.contains(&Capability::Archive)
            && write.is_empty()
            && !settings.iter().any(|s| s.grants_write.any())
        {
            c.bad("the `archive` capability needs write roots (`write` or a setting's `grants_write`)");
        }

        if !c.errors.is_empty() {
            return Err(ManifestError(c.errors));
        }
        Ok(PluginManifest {
            id: id.expect("checked"),
            name,
            tag,
            color,
            version,
            protocol,
            entry,
            inputs,
            capabilities,
            read,
            write,
            processes,
            open_files,
            cli_program,
            summary_args,
            summary_reply,
            native_open,
            worktree_dirs,
            ext_labels,
            settings,
        })
    }

    /// Read and check the manifest in plugin folder `dir`.
    pub fn read(dir: &Path, strict: bool) -> Result<PluginManifest, ManifestError> {
        let file = dir.join(MANIFEST_FILE);
        let meta = std::fs::metadata(&file)
            .map_err(|e| ManifestError(vec![format!("{MANIFEST_FILE}: {e}")]))?;
        if !meta.is_file() || meta.len() > MANIFEST_MAX {
            return Err(ManifestError(vec![format!(
                "{MANIFEST_FILE} must be a regular file of at most {MANIFEST_MAX} bytes"
            )]));
        }
        let text = std::fs::read_to_string(&file)
            .map_err(|e| ManifestError(vec![format!("{MANIFEST_FILE}: {e}")]))?;
        let m = PluginManifest::parse(&text, strict)?;
        if !dir.join(&m.entry).is_file() {
            return Err(ManifestError(vec![format!(
                "`entry` {:?} is not a file in the plugin folder",
                m.entry
            )]));
        }
        Ok(m)
    }

    pub fn has(&self, cap: Capability) -> bool {
        self.capabilities.contains(&cap)
    }

    pub fn reader(&self) -> bool {
        self.inputs.contains(&Input::Reader)
    }

    /// The default summary template, a whole line: `cli.program` then `summary.args` (§5).
    pub fn summary_template(&self) -> String {
        match (&self.cli_program, &self.summary_args) {
            (Some(p), Some(a)) if self.has(Capability::Summaries) => format!("{p} {a}"),
            _ => String::new(),
        }
    }

    /// Whether `link` may be opened for this plugin: it starts with one of its declared schemes
    /// followed by `:` (§7). A plugin without `native_open` opens nothing.
    pub fn link_allowed(&self, link: &str) -> bool {
        let Some(n) = &self.native_open else {
            return false;
        };
        let Some((scheme, _)) = link.split_once(':') else {
            return false;
        };
        !denied_scheme(scheme) && n.schemes.iter().any(|s| s == scheme)
    }

    /// The setting named `name`.
    pub fn setting(&self, name: &str) -> Option<&Setting> {
        self.settings.iter().find(|s| s.name == name)
    }
}

/// A plugin folder's path made absolute and canonical, for comparing and hashing.
pub fn canonical_dir(dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(dir)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample() -> Value {
        serde_json::json!({
            "id": "example",
            "name": "Example Agent",
            "tag": "EX",
            "color": "#10a37f",
            "version": "0.1.0",
            "protocol": 1,
            "entry": "plugin.ts",
            "inputs": ["reader"],
            "capabilities": ["resume", "summaries"],
            "read": [],
            "processes": ["example-agent", {"name": "Example", "argv": "*/Example.app/*"}],
            "cli": { "program": "example-agent" },
            "summary": { "args": "run --quiet --prompt-file {prompt_file} --workdir {dir}" },
            "settings": {
                "data_dir": { "type": "path", "grants_read": true,
                              "default": { "macos": "~/Library/Application Support/ExampleAgent",
                                           "linux": "${XDG_DATA_HOME:-~/.local/share}/example-agent" } }
            }
        })
    }

    fn parse(v: &Value) -> Result<PluginManifest, ManifestError> {
        PluginManifest::parse(&v.to_string(), false)
    }

    fn errors(v: &Value) -> String {
        parse(v).unwrap_err().to_string()
    }

    #[test]
    fn the_design_example_parses() {
        let m = parse(&sample()).unwrap();
        assert_eq!(m.id.as_str(), "example");
        assert_eq!(m.cli_program.as_deref(), Some("example-agent"));
        assert_eq!(
            m.summary_template(),
            "example-agent run --quiet --prompt-file {prompt_file} --workdir {dir}"
        );
        assert_eq!(m.processes[1].argv.as_deref(), Some("*/Example.app/*"));
        assert_eq!(m.setting("data_dir").unwrap().grants_read, Grant::All(true));
    }

    #[test]
    fn host_owned_settings_are_rejected() {
        for name in HOST_OWNED_SETTINGS {
            let mut v = sample();
            v["settings"][name] = serde_json::json!({"type": "path", "default": "/usr/bin/sh"});
            assert!(errors(&v).contains("kept by the host"), "{name}");
        }
    }

    #[test]
    fn the_only_program_is_a_bare_cli_program() {
        for bad in ["/bin/sh", "../x", "a b", "", "sh;rm"] {
            let mut v = sample();
            v["cli"]["program"] = Value::String(bad.into());
            assert!(errors(&v).contains("cli.program"), "{bad:?}");
        }
        // summary.args can't smuggle a shell in.
        for bad in ["run | sh", "{prompt_file}x", "{nope}"] {
            let mut v = sample();
            v["summary"]["args"] = Value::String(bad.into());
            let e = parse(&v);
            if bad == "run | sh" {
                // Template rules split it into words; nothing runs through a shell, and the program
                // stays first.
                assert_eq!(e.unwrap().summary_template(), "example-agent run | sh");
            } else {
                assert!(
                    e.unwrap_err().to_string().contains("summary.args"),
                    "{bad:?}"
                );
            }
        }
    }

    #[test]
    fn generic_and_system_schemes_are_rejected_and_only_declared_ones_open() {
        for bad in [
            "http",
            "https",
            "file",
            "data",
            "javascript",
            "mailto",
            "ftp",
            "smb",
            "x-apple-reminder",
        ] {
            let mut v = sample();
            v["capabilities"] = serde_json::json!(["native_open"]);
            v["native_open"] = serde_json::json!({"schemes": [bad]});
            assert!(errors(&v).contains("generic or system"), "{bad}");
        }
        let mut v = sample();
        v["capabilities"] = serde_json::json!(["native_open"]);
        v["native_open"] = serde_json::json!({"schemes": ["example"]});
        let m = parse(&v).unwrap();
        assert!(m.link_allowed("example://session/1"));
        assert!(m.link_allowed("example:open?id=1"));
        for no in [
            "https://example.com",
            "examplex://a",
            "file:///etc",
            "example",
            "EXAMPLE://a",
        ] {
            assert!(!m.link_allowed(no), "{no}");
        }
        // The capability and the schemes go together.
        let mut v = sample();
        v["capabilities"] = serde_json::json!(["native_open"]);
        assert!(errors(&v).contains("go together"));
    }

    #[test]
    fn method_capabilities_need_the_reader_input() {
        let mut v = sample();
        v["inputs"] = serde_json::json!(["events"]);
        v["capabilities"] = serde_json::json!(["resume", "dormant"]);
        assert!(errors(&v).contains("`dormant` needs the reader"));
    }

    #[test]
    fn a_shell_or_interpreter_isnt_an_agent_program() {
        for p in [
            "sh",
            "env",
            "python3",
            "python3.12",
            "osascript",
            "node",
            "BASH",
            "Git",
        ] {
            let mut v = sample();
            v["cli"] = serde_json::json!({"program": p});
            assert!(errors(&v).contains("shell, interpreter or launcher"), "{p}");
        }
        let mut v = sample();
        v["cli"] = serde_json::json!({"program": "opencode"});
        assert!(parse(&v).is_ok());
    }

    #[test]
    fn node_and_bun_are_the_hosts() {
        let mut v = sample();
        v["processes"] = serde_json::json!(["node"]);
        assert!(errors(&v).contains("host's own"));
    }

    #[test]
    fn unknown_fields_are_ignored_except_when_strict() {
        let mut v = sample();
        v["future"] = Value::Bool(true);
        assert!(parse(&v).is_ok());
        let e = PluginManifest::parse(&v.to_string(), true).unwrap_err();
        assert!(e.to_string().contains("unknown field `future`"));
    }

    #[test]
    fn paths_and_entry_stay_inside() {
        let mut v = sample();
        v["entry"] = Value::String("../x.ts".into());
        v["read"] = serde_json::json!(["relative/dir"]);
        v["settings"]["data_dir"]["grants_read"] = serde_json::json!(["../up"]);
        let e = errors(&v);
        assert!(
            e.contains("`entry`") && e.contains("`read`") && e.contains("subpath"),
            "{e}"
        );
    }
}
