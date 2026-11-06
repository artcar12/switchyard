//! Test helpers for the plugin host: the test plugins in `plugins/test`, a Deno to run them, and
//! scratch data dirs. Tests that need Deno skip when there is none, unless
//! `SWITCHYARD_REQUIRE_DENO=1` (CI) makes that a failure.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};

use super::host::{Host, PluginEntry, Runtime};
use super::manifest::PluginManifest;

/// This tree's `plugins` dir.
pub fn plugins_dir() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins")).unwrap()
}

/// A test plugin's folder.
pub fn test_plugin(name: &str) -> PathBuf {
    plugins_dir().join("test").join(name)
}

/// The Deno to test with, or `None` (the test returns early) when there is none and it isn't
/// required.
pub fn deno() -> Option<PathBuf> {
    let found = Runtime::find_deno();
    if found.is_none() && std::env::var_os("SWITCHYARD_REQUIRE_DENO").is_some_and(|v| v == "1") {
        panic!("SWITCHYARD_REQUIRE_DENO=1 and no deno (run scripts/fetch-deno.sh)");
    }
    if found.is_none() {
        eprintln!("skipped: no deno (run scripts/fetch-deno.sh)");
    }
    found
}

/// A scratch dir, removed on drop.
pub struct Tmp(pub PathBuf);

impl Tmp {
    pub fn new(tag: &str) -> Tmp {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "sy-plugin-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(std::fs::canonicalize(&p).unwrap())
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn write(&self, rel: &str, text: &str) -> PathBuf {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        p
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A host entry for test plugin `name` reading `data` as its `data_dir`.
pub fn entry(name: &str, data: &Path) -> PluginEntry {
    let dir = test_plugin(name);
    let manifest = PluginManifest::read(&dir, false).unwrap();
    let hash = super::trust::permission_hash(&dir, &manifest).unwrap();
    let mut settings = Map::new();
    settings.insert("data_dir".into(), json!(data.display().to_string()));
    PluginEntry {
        manifest,
        dir,
        hash,
        settings,
    }
}

/// A host on the native platform whose log lines are kept.
pub fn host(cache: &Path) -> (Arc<Host>, Arc<Mutex<Vec<String>>>) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let keep = Arc::clone(&lines);
    let runtime = Runtime::find(cache.join("runtime"));
    let host = Host::new(
        runtime,
        Arc::new(crate::platform::native()),
        Arc::new(move |l: &str| keep.lock().unwrap().push(l.to_owned())),
    );
    (host, lines)
}

/// Copy fixture case `from` (under `plugins/test/fixtures`) to `to`, as `plugin test` stages it.
pub fn stage_case(from: &Path, to: &Path) {
    super::conformance::stage(from, to, to).unwrap();
}

/// `control.json` for `sy_test`.
pub fn control(data: &Path, v: Value) {
    std::fs::write(data.join("control.json"), v.to_string()).unwrap();
}
