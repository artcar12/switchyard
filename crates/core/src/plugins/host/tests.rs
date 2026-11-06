//! The plugin host against a real Deno and the test plugins (`plugins/test`).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{CallError, Ctx};
use crate::plugins::testkit::{Tmp, control, deno, entry, host};

const LONG: Duration = Duration::from_secs(60);

/// The plugin folders `deno info` ran for, in this test process (`Host::imports_checked`).
pub(super) static INFO_RUNS: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Tests that need a check run again for an unchanged folder copy the plugin to a folder of their
/// own: a pass is kept for the whole test process.
fn info_runs(dir: &std::path::Path) -> usize {
    super::lock(&INFO_RUNS).iter().filter(|d| *d == dir).count()
}

fn titles(v: &Value, key: &str) -> Vec<(String, String)> {
    v[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["id"].as_str().unwrap().to_owned(),
                r["title"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect()
}

#[test]
fn the_runtime_starts_on_the_first_call_and_serves_index_live_and_prose() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("ok");
    data.write("sessions/a.json", r#"{"id": "a", "title": "first"}"#);
    data.write("sessions/b.json", r#"{"id": "b", "title": "second"}"#);
    data.write("live.json", r#"[{"id": "a", "status": "busy"}]"#);
    data.write(
        "prose/a.jsonl",
        "{\"role\":\"user\",\"text\":\"hello\"}\n{\"role\":\"assistant\",\"text\":\"hi\"}\n{\"role\":\"user\",\"te",
    );
    let (h, _) = host(data.path());
    h.register(entry("sy_test", data.path()));
    assert_eq!(h.starts(), 0, "registering starts nothing");
    assert_eq!(h.pid(), None);

    let r = h
        .call(
            "sy_test",
            Ctx::Index,
            "index",
            json!({"scan": "full", "cursor": null}),
            LONG,
        )
        .unwrap();
    assert_eq!(h.starts(), 1);
    assert!(h.pid().is_some());
    assert_eq!(
        titles(&r, "upserts"),
        [("a".into(), "first".into()), ("b".into(), "second".into())]
    );
    assert_eq!(r["upserts"][0]["resume"]["args"], json!(["--resume", "a"]));
    assert_eq!(r["cursor"], 1);
    let r = h
        .call(
            "sy_test",
            Ctx::Index,
            "index",
            json!({"scan": "changed", "cursor": 1}),
            LONG,
        )
        .unwrap();
    assert_eq!(r["cursor"], 2, "the cursor comes back to the plugin");

    let r = h
        .call("sy_test", Ctx::Main, "live", json!({"procs": []}), LONG)
        .unwrap();
    assert_eq!(r["sessions"][0]["status"], "busy");
    assert_eq!(r["live_uses_procs"], true);

    let r = h
        .call("sy_test", Ctx::Main, "prose", json!({"id": "a"}), LONG)
        .unwrap();
    assert_eq!(
        r["entries"],
        json!([{"role": "user", "text": "hello"}, {"role": "assistant", "text": "hi"}]),
        "the unfinished last line is left out"
    );
    assert_eq!(h.starts(), 1, "one process serves both contexts");
    h.shutdown();
}

#[test]
fn a_large_read_arrives_whole_as_a_binary_frame() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("big");
    let bytes: Vec<u8> = (0..20 * 1024 * 1024u32)
        .map(|i| (i * 7 % 251) as u8)
        .collect();
    std::fs::write(data.path().join("big.bin"), &bytes).unwrap();
    let sum = bytes
        .iter()
        .fold(0u64, |s, &b| (s + u64::from(b)) % 1_000_000_007);
    let (h, _) = host(data.path());
    h.register(entry("sy_test", data.path()));
    let r = h
        .call(
            "sy_test",
            Ctx::Index,
            "index",
            json!({"scan": "full"}),
            LONG,
        )
        .unwrap();
    let big = titles(&r, "upserts")
        .into_iter()
        .find(|(id, _)| id == "big")
        .unwrap();
    assert_eq!(big.1, format!("{}:{sum}", bytes.len()));
    h.shutdown();
}

#[test]
fn a_plugin_error_is_an_rpc_error_and_restarts_nothing() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("err");
    control(data.path(), json!({"mode": "error"}));
    let (h, _) = host(data.path());
    h.register(entry("sy_test", data.path()));
    let e = h
        .call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap_err();
    assert!(
        matches!(&e, CallError::Rpc { message, .. } if message.contains("failed on purpose")),
        "{e:?}"
    );
    control(data.path(), json!({"mode": "ok"}));
    h.call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    assert_eq!(h.restarts("sy_test"), 0);
    h.shutdown();
}

#[test]
fn a_crashed_worker_waits_out_its_backoff_and_loads_again() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("crash");
    control(data.path(), json!({"mode": "crash"}));
    let (h, log) = host(data.path());
    h.register(entry("sy_test", data.path()));
    let e = h
        .call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap_err();
    assert!(
        matches!(&e, CallError::Crashed(m) if m.contains("crashed on purpose")),
        "{e:?}"
    );
    assert_eq!(h.restarts("sy_test"), 1);
    let e = h
        .call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap_err();
    assert!(matches!(e, CallError::Backoff { .. }), "{e:?}");
    // The other context and the process are untouched.
    control(data.path(), json!({"mode": "ok"}));
    h.call(
        "sy_test",
        Ctx::Index,
        "index",
        json!({"scan": "full"}),
        LONG,
    )
    .unwrap();
    std::thread::sleep(super::BACKOFF_START + Duration::from_millis(100));
    h.call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    assert_eq!(h.starts(), 1, "a Worker crash doesn't restart the process");
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("restarting in 1 s"))
    );
    h.shutdown();
}

#[test]
fn a_hung_call_times_out_and_live_keeps_running() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("hang");
    let (h, _) = host(data.path());
    h.register(entry("sy_test", data.path()));
    // Load the main context first: a Worker spinning in a loop holds up loading another Worker
    // (Deno loads Worker modules through the host's loader) until its deadline ends it, but not
    // the calls to Workers already loaded.
    h.call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    h.call(
        "sy_test",
        Ctx::Index,
        "index",
        json!({"scan": "full"}),
        LONG,
    )
    .unwrap();
    control(data.path(), json!({"mode": "hang"}));
    // The index context hangs; live on the main context still answers meanwhile.
    let h2 = std::sync::Arc::clone(&h);
    let scan = std::thread::spawn(move || {
        h2.call(
            "sy_test",
            Ctx::Index,
            "index",
            json!({"scan": "full"}),
            Duration::from_secs(3),
        )
    });
    std::thread::sleep(Duration::from_millis(500));
    // The index context is spinning by now: switch the main one back to ok.
    control(data.path(), json!({"mode": "ok"}));
    let t = Instant::now();
    h.call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "live waited {:?}",
        t.elapsed()
    );
    let e = scan.join().unwrap().unwrap_err();
    assert_eq!(e, CallError::Timeout("the call"));
    std::thread::sleep(super::BACKOFF_START + Duration::from_millis(100));
    let r = h.call(
        "sy_test",
        Ctx::Index,
        "index",
        json!({"scan": "full"}),
        LONG,
    );
    assert!(r.is_ok(), "the terminated Worker loads again: {r:?}");
    h.shutdown();
}

#[test]
fn a_plugin_can_do_nothing_but_call_the_host() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("probes");
    let outside = Tmp::new("outside");
    let secret = outside.write("secret.txt", "synthetic");
    {
        // A store inside the roots, for the ATTACH probe.
        let c = rusqlite::Connection::open(data.path().join("store.db")).unwrap();
        c.execute_batch("CREATE TABLE t(x); INSERT INTO t VALUES (1);")
            .unwrap();
    }
    control(
        data.path(),
        json!({"mode": "probes", "outside": secret.display().to_string()}),
    );
    let (h, _) = host(data.path());
    h.register(entry("sy_test", data.path()));
    let r = h
        .call(
            "sy_test",
            Ctx::Index,
            "index",
            json!({"scan": "full"}),
            LONG,
        )
        .unwrap();
    let probes = titles(&r, "upserts");
    assert_eq!(probes.len(), 8, "{probes:?}");
    for (id, title) in &probes {
        assert!(title.starts_with("refused"), "{id}: {title}");
    }
    let by = |id: &str| probes.iter().find(|(i, _)| i == id).unwrap().1.clone();
    assert_eq!(by("probe:host_read_outside"), "refused outside");
    assert_eq!(by("probe:deno_read"), "refused NotCapable");
    assert!(
        !secret.with_extension("txt.x").exists(),
        "nothing was written"
    );
    h.shutdown();
}

#[test]
fn an_import_from_outside_the_plugin_folder_is_refused_before_loading() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("escape");
    let (h, log) = host(data.path());
    h.register(entry("sy_escape", data.path()));
    let e = h
        .call("sy_escape", Ctx::Main, "live", json!({}), LONG)
        .unwrap_err();
    assert!(
        matches!(&e, CallError::Refused(m) if m.contains("sy_test/plugin.ts")),
        "{e:?}"
    );
    assert_eq!(h.starts(), 1);
    assert!(h.blocked("sy_escape").unwrap().starts_with("refused"));
    // Refused again at once, with no second check or load.
    let e = h
        .call("sy_escape", Ctx::Main, "live", json!({}), LONG)
        .unwrap_err();
    assert!(matches!(e, CallError::Refused(_)));
    assert_eq!(
        log.lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains("refused"))
            .count(),
        1
    );
    h.shutdown();
}

#[test]
fn another_protocol_is_incompatible_and_never_loaded() {
    let data = Tmp::new("future");
    let (h, _) = host(data.path());
    h.register(entry("sy_future", data.path()));
    let e = h
        .call("sy_future", Ctx::Main, "live", json!({}), LONG)
        .unwrap_err();
    assert!(
        matches!(&e, CallError::Incompatible(m) if m.contains("protocol 2")),
        "{e:?}"
    );
    assert_eq!(h.starts(), 0, "nothing started for it");
    assert!(h.blocked("sy_future").unwrap().starts_with("incompatible"));
}

#[test]
fn no_deno_is_a_clear_error_and_no_restart_loop() {
    let data = Tmp::new("nodeno");
    let h = super::Host::new(
        Err("no deno binary".into()),
        std::sync::Arc::new(crate::platform::native()),
        std::sync::Arc::new(|_: &str| {}),
    );
    h.register(entry("sy_test", data.path()));
    let e = h
        .call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap_err();
    assert_eq!(e, CallError::NoRuntime("no deno binary".into()));
    assert_eq!(h.starts(), 0);
}

#[test]
fn changed_settings_reload_only_that_plugin() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("settings");
    let other = Tmp::new("settings2");
    data.write("live.json", r#"[{"id": "one", "status": "idle"}]"#);
    other.write("live.json", r#"[{"id": "two", "status": "idle"}]"#);
    let (h, _) = host(data.path());
    h.register(entry("sy_test", data.path()));
    let r = h
        .call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    assert_eq!(r["sessions"][0]["id"], "one");
    let mut s = serde_json::Map::new();
    s.insert("data_dir".into(), json!(other.path().display().to_string()));
    h.update_settings("sy_test", s);
    let r = h
        .call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    assert_eq!(r["sessions"][0]["id"], "two");
    assert_eq!(h.starts(), 1);
    h.shutdown();
}

#[test]
fn a_plugin_cant_answer_or_end_another_plugins_calls_or_take_the_runtime_down() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("rogue");
    data.write("live.json", r#"[{"id": "real", "status": "idle"}]"#);
    let (h, _) = host(data.path());
    h.register(entry("sy_test", data.path()));
    h.register(entry("sy_rogue", data.path()));
    // Both loaded first, so the rogue's forgeries race a call really in flight.
    h.call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    h.call("sy_rogue", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    control(data.path(), json!({"delay_ms": 1500}));
    let h2 = std::sync::Arc::clone(&h);
    let victim = std::thread::spawn(move || h2.call("sy_test", Ctx::Main, "live", json!({}), LONG));
    std::thread::sleep(Duration::from_millis(300));
    h.call("sy_rogue", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    let v = victim
        .join()
        .unwrap()
        .expect("the real answer, not a forged one or a crash");
    assert_eq!(v["sessions"][0]["id"], "real", "{v}");
    assert_eq!(h.restarts("sy_test"), 0);

    // An answer JSON can't carry fails that call only.
    let e = h
        .call(
            "sy_rogue",
            Ctx::Index,
            "index",
            json!({"scan": "full"}),
            LONG,
        )
        .unwrap_err();
    assert!(matches!(e, CallError::Rpc { .. }), "{e:?}");
    control(data.path(), json!({}));
    h.call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    assert_eq!(h.starts(), 1, "the runtime never went down");
    h.shutdown();
}

#[test]
fn a_flood_of_large_reads_doesnt_wedge_the_runtime_for_other_plugins() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("flood");
    data.write("live.json", r#"[{"id": "real", "status": "idle"}]"#);
    let big = data.path().join("big.bin");
    std::fs::write(&big, vec![b'x'; 1024 * 1024]).unwrap();
    let (h, _) = host(data.path());
    h.register(entry("sy_test", data.path()));
    h.register(entry("sy_rogue", data.path()));
    h.call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    for _ in 0..2 {
        h.call(
            "sy_rogue",
            Ctx::Main,
            "prose",
            json!({"id": big.display().to_string()}),
            LONG,
        )
        .unwrap();
    }
    // While the flood drains, the other plugin's live calls are answered on time.
    for _ in 0..5 {
        let v = h
            .call("sy_test", Ctx::Main, "live", json!({}), LONG)
            .expect("live while another plugin floods the host");
        assert_eq!(v["sessions"][0]["id"], "real", "{v}");
    }
    h.shutdown();
}

#[test]
fn a_plugin_folder_named_with_url_characters_loads() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("urlchars");
    data.write("live.json", r#"[{"id": "real", "status": "idle"}]"#);
    let dir = data.path().join("my+plug@1 (x);=!$&'");
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["switchyard-plugin.json", "plugin.ts"] {
        std::fs::copy(
            crate::plugins::testkit::test_plugin("sy_test").join(f),
            dir.join(f),
        )
        .unwrap();
    }
    let mut e = entry("sy_test", data.path());
    e.dir = std::fs::canonicalize(&dir).unwrap();
    e.hash = crate::plugins::trust::permission_hash(&e.dir, &e.manifest).unwrap();
    let (h, _) = host(data.path());
    h.register(e);
    let v = h
        .call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    assert_eq!(v["sessions"][0]["id"], "real", "{v}");
    h.shutdown();
    // A comma can't be granted (Deno's `--allow-read` list has no escape): refused, with why.
    let comma = data.path().join("a,b");
    std::fs::rename(&dir, &comma).unwrap();
    let mut e = entry("sy_test", data.path());
    e.dir = std::fs::canonicalize(&comma).unwrap();
    e.hash = crate::plugins::trust::permission_hash(&e.dir, &e.manifest).unwrap();
    let (h, _) = host(data.path());
    h.register(e);
    let err = h
        .call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap_err();
    assert!(
        matches!(&err, CallError::Refused(m) if m.contains("comma")),
        "{err:?}"
    );
    h.shutdown();
}

#[test]
fn an_import_of_a_device_is_refused_without_reading_it() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("zero");
    let dir = data.path().join("plugin");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        crate::plugins::testkit::test_plugin("sy_escape").join("switchyard-plugin.json"),
        dir.join("switchyard-plugin.json"),
    )
    .unwrap();
    std::fs::write(
        dir.join("plugin.ts"),
        "import \"/dev/zero\";\nexport default {};\n",
    )
    .unwrap();
    let mut e = entry("sy_escape", data.path());
    e.dir = std::fs::canonicalize(&dir).unwrap();
    e.hash = crate::plugins::trust::permission_hash(&e.dir, &e.manifest).unwrap();
    let (h, _) = host(data.path());
    h.register(e);
    let err = h
        .call("sy_escape", Ctx::Main, "live", json!({}), LONG)
        .unwrap_err();
    // Refused because the import resolves nowhere, not because `deno info` ran out of time
    // reading the device (that refusal says it took over its deadline). How long it took isn't
    // checked: import checks take turns, so it includes the wait for the other tests' checks.
    assert!(
        matches!(&err, CallError::Refused(m) if !m.contains("took over")),
        "{err:?}"
    );
    h.shutdown();
}

/// A passing import check is run once per process for a folder as hashed: another context and
/// another host load without running `deno info` again; a changed folder is checked again.
#[test]
fn an_import_check_that_passed_isnt_run_again_for_the_same_folder() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("infoonce");
    let dir = data.path().join("plugin");
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["switchyard-plugin.json", "plugin.ts"] {
        std::fs::copy(
            crate::plugins::testkit::test_plugin("sy_test").join(f),
            dir.join(f),
        )
        .unwrap();
    }
    let dir = std::fs::canonicalize(&dir).unwrap();
    let entry_for = || {
        let mut e = entry("sy_test", data.path());
        e.dir = dir.clone();
        e.hash = crate::plugins::trust::permission_hash(&e.dir, &e.manifest).unwrap();
        e
    };
    let (h, _) = host(data.path());
    h.register(entry_for());
    for ctx in Ctx::ALL {
        h.call("sy_test", ctx, "live", json!({}), LONG).unwrap();
    }
    h.shutdown();
    let (h, _) = host(data.path());
    h.register(entry_for());
    h.call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    assert_eq!(info_runs(&dir), 1);
    let code = std::fs::read_to_string(dir.join("plugin.ts")).unwrap();
    std::fs::write(dir.join("plugin.ts"), format!("{code}\n// changed\n")).unwrap();
    h.register(entry_for());
    h.call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .unwrap();
    assert_eq!(info_runs(&dir), 2);
    h.shutdown();
}

#[test]
fn a_folder_caught_mid_change_is_refused_then_loads_once_it_is_back() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("midchange");
    let dir = data.path().join("plugin");
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["switchyard-plugin.json", "plugin.ts"] {
        std::fs::copy(
            crate::plugins::testkit::test_plugin("sy_test").join(f),
            dir.join(f),
        )
        .unwrap();
    }
    let mut e = entry("sy_test", data.path());
    e.dir = std::fs::canonicalize(&dir).unwrap();
    e.hash = crate::plugins::trust::permission_hash(&e.dir, &e.manifest).unwrap();
    let (h, _) = host(data.path());
    h.register(e);
    let code = std::fs::read_to_string(dir.join("plugin.ts")).unwrap();
    std::fs::write(dir.join("plugin.ts"), format!("{code}\n// mid-write\n")).unwrap();
    let r = h.call("sy_test", Ctx::Main, "live", json!({}), LONG);
    assert!(matches!(r, Err(CallError::Refused(_))), "{r:?}");
    std::fs::write(dir.join("plugin.ts"), code).unwrap();
    std::thread::sleep(super::REFUSED_FOR + Duration::from_millis(100));
    h.call("sy_test", Ctx::Main, "live", json!({}), LONG)
        .expect("checked again once the refusal's time is up");
    assert_eq!(h.blocked("sy_test"), None);
    h.shutdown();
}
