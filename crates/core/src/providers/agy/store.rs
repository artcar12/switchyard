//! agy's records (R1 agy.md §2, §5): `conversation_summaries` rows, `steps` rows, the step
//! metadata's creation time (protobuf field 1), its text timestamps, `file://` workspace URIs and
//! `transcript.jsonl` lines.

use std::fs;
use std::io::{self, BufRead as _, BufReader, Read as _, Seek as _, SeekFrom};
use std::path::Path;

use rusqlite::Connection;
use rusqlite::types::Value;

/// `app_data_dir` of the CLI's rows (the desktop app writes `antigravity`).
pub(crate) const CLI_APP_DATA_DIR: &str = "antigravity-cli";

/// One `conversation_summaries` row, as the provider uses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SummaryRow {
    pub id: String,
    pub title: String,
    /// `workspace_uris[0]` as a path (`file://` stripped, percent-decoded).
    pub workspace: Option<String>,
    /// `last_modified_time`, epoch ms; `None` for the `0001-01-01` sentinel.
    pub last_modified: Option<i64>,
    pub last_user_input: Option<i64>,
    /// `CASCADE_RUN_STATUS_*` text.
    pub status: String,
    pub not_fully_idle: bool,
    /// A CLI conversation of its own: `app_data_dir` is the CLI's (desktop-app rows are out of
    /// scope) and it is no sub-agent's (`parent_conversation_id`, `nesting_depth`; R1 §4 item 5).
    /// Only these are sessions.
    pub top_level: bool,
}

const SUMMARIES: &str = "SELECT conversation_id, title, workspace_uris, last_modified_time, \
     last_user_input_time, status, not_fully_idle, app_data_dir, parent_conversation_id, \
     nesting_depth FROM conversation_summaries ORDER BY conversation_id";

pub(crate) fn read_summaries(c: &Connection) -> rusqlite::Result<Vec<SummaryRow>> {
    let mut st = c.prepare(SUMMARIES)?;
    let rows = st.query_map([], |r| {
        let nesting: Value = r.get(9)?;
        Ok(SummaryRow {
            id: text(r.get(0)?),
            title: text(r.get(1)?),
            workspace: first_workspace(&text(r.get(2)?)),
            last_modified: ts_ms(&text(r.get(3)?)),
            last_user_input: ts_ms(&text(r.get(4)?)),
            status: text(r.get(5)?),
            not_fully_idle: truthy(&r.get(6)?),
            top_level: text(r.get(7)?) == CLI_APP_DATA_DIR
                && text(r.get(8)?).is_empty()
                && !truthy(&nesting),
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        let r = r?;
        if valid_id(&r.id) {
            out.push(r);
        }
    }
    Ok(out)
}

/// A conversation id fit for a path component: a uuid's characters only.
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

fn text(v: Value) -> String {
    match v {
        Value::Text(s) => s,
        Value::Integer(i) => i.to_string(),
        Value::Real(f) => f.to_string(),
        Value::Blob(b) => String::from_utf8_lossy(&b).into_owned(),
        Value::Null => String::new(),
    }
}

/// A GORM `numeric` boolean: `1`/`0`, or `true`/`false` text.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Integer(i) => *i != 0,
        Value::Real(f) => *f != 0.0,
        Value::Text(s) => matches!(s.trim(), "1" | "true" | "TRUE" | "True"),
        _ => false,
    }
}

/// `workspace_uris` (a JSON array of `file://` URIs): the first one as a path.
fn first_workspace(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let uri = v.as_array()?.first()?.as_str()?;
    file_uri_path(uri)
}

/// `file:///a%20b` → `/a b`. Only local `file://` URIs (empty or `localhost` host).
pub(crate) fn file_uri_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let b = rest.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && let (Some(h), Some(l)) = (
                b.get(i + 1).copied().and_then(hex),
                b.get(i + 2).copied().and_then(hex),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    let p = String::from_utf8_lossy(&out).into_owned();
    let p = p.trim_end_matches('/');
    Some(if p.is_empty() {
        "/".to_owned()
    } else {
        p.to_owned()
    })
}

/// agy's timestamps, as epoch ms: Go's `2006-01-02 15:04:05.999999-07:00` (the summaries) or
/// RFC 3339 `2026-10-07T19:24:53Z` (the transcript). `None` for anything else and for years
/// before 1970 (the `0001-01-01` "unset" sentinel).
pub(crate) fn ts_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    let num = |t: &str| -> Option<i64> {
        (!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
            .then(|| t.parse().ok())
            .flatten()
    };
    let (date, time) = s.split_once([' ', 'T'])?;
    let mut d = date.splitn(3, '-');
    let (y, mo, da) = (num(d.next()?)?, num(d.next()?)?, num(d.next()?)?);
    // Offset: `Z`, or `+HH:MM` / `-HH:MM` after the clock.
    let (clock, off_min) = if let Some(c) = time.strip_suffix(['Z', 'z']) {
        (c, 0)
    } else {
        let i = time.rfind(['+', '-'])?;
        let (c, off) = time.split_at(i);
        let sign = if off.starts_with('-') { -1 } else { 1 };
        let (oh, om) = off[1..].split_once(':').unwrap_or((&off[1..], "0"));
        (c, sign * (num(oh)? * 60 + num(om)?))
    };
    let (hms, frac) = clock.split_once('.').unwrap_or((clock, ""));
    let mut t = hms.splitn(3, ':');
    let (h, mi, se) = (num(t.next()?)?, num(t.next()?)?, num(t.next()?)?);
    if y < 1970 || !(1..=12).contains(&mo) || !(1..=31).contains(&da) || h > 23 || mi > 59 {
        return None;
    }
    if se > 60 {
        return None;
    }
    let ms = if frac.is_empty() {
        0
    } else {
        num(frac)?;
        let f: String = frac.chars().chain(std::iter::repeat('0')).take(3).collect();
        f.parse::<i64>().ok()?
    };
    let days = days_from_civil(y, mo, da);
    Some(((days * 86_400 + h * 3600 + mi * 60 + se) - off_min * 60) * 1000 + ms)
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// One `steps` row, as the status rules use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Step {
    pub idx: i64,
    pub step_type: i64,
    pub status: i64,
    /// `metadata` field 1, epoch ms; decoded for the statuses the stale guard looks at only.
    pub created: Option<i64>,
}

pub(crate) fn read_steps(c: &Connection) -> rusqlite::Result<Vec<Step>> {
    let mut st = c.prepare("SELECT idx, step_type, status, metadata FROM steps ORDER BY idx")?;
    let rows = st.query_map([], |r| {
        let status: i64 = r.get(2)?;
        let created = if super::status::guarded(status) {
            match r.get_ref(3)? {
                rusqlite::types::ValueRef::Blob(b) => step_created_ms(b),
                _ => None,
            }
        } else {
            None
        };
        Ok(Step {
            idx: r.get(0)?,
            step_type: r.get(1)?,
            status,
            created,
        })
    })?;
    rows.collect()
}

/// A protobuf wire reader over one message: `(field, value)` pairs, stopping at the first
/// malformed byte. Only what the creation time needs: varints and length-delimited fields.
fn pb_fields(b: &[u8]) -> Vec<(u64, PbValue<'_>)> {
    fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
        let mut v: u64 = 0;
        for shift in (0..64).step_by(7) {
            let x = *b.get(*i)?;
            *i += 1;
            v |= u64::from(x & 0x7f) << shift;
            if x & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let Some(key) = varint(b, &mut i) else { break };
        let (field, wire) = (key >> 3, key & 7);
        let v = match wire {
            0 => match varint(b, &mut i) {
                Some(v) => PbValue::Int(v),
                None => break,
            },
            1 | 5 => {
                let n = if wire == 1 { 8 } else { 4 };
                if i + n > b.len() {
                    break;
                }
                i += n;
                PbValue::Other
            }
            2 => {
                let Some(n) = varint(b, &mut i).and_then(|n| usize::try_from(n).ok()) else {
                    break;
                };
                let Some(bytes) = i.checked_add(n).and_then(|end| b.get(i..end)) else {
                    break;
                };
                i += n;
                PbValue::Bytes(bytes)
            }
            _ => break,
        };
        out.push((field, v));
    }
    out
}

#[derive(Debug, Clone, Copy)]
enum PbValue<'a> {
    Int(u64),
    Bytes(&'a [u8]),
    Other,
}

/// `steps.metadata` field 1: the step's creation `Timestamp {1: seconds, 2: nanos}`, epoch ms.
pub(crate) fn step_created_ms(meta: &[u8]) -> Option<i64> {
    let ts = pb_fields(meta)
        .into_iter()
        .find_map(|(f, v)| match (f, v) {
            (1, PbValue::Bytes(b)) => Some(b),
            _ => None,
        })?;
    let (mut secs, mut nanos) = (0u64, 0u64);
    for (f, v) in pb_fields(ts) {
        match (f, v) {
            (1, PbValue::Int(s)) => secs = s,
            (2, PbValue::Int(n)) => nanos = n,
            _ => {}
        }
    }
    let secs = i64::try_from(secs).ok()?;
    secs.checked_mul(1000)?
        .checked_add(i64::try_from(nanos / 1_000_000).ok()?)
}

/// What the index takes from `transcript.jsonl`: one line per settled step, append-only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    /// The first line's `created_at`, epoch ms.
    pub created: Option<i64>,
    /// `USER_INPUT` lines.
    pub turns: u32,
    pub first_prompt: Option<String>,
    pub last_prompt: Option<String>,
    pub last_reply: Option<String>,
    /// The newest `USER_INPUT` or `PLANNER_RESPONSE` line's `created_at`, epoch ms.
    pub last_message: Option<i64>,
    /// The newest `USER_INPUT` line's `created_at`, epoch ms.
    pub last_prompt_at: Option<i64>,
}

/// One transcript line's prose: a user prompt (the text between `<USER_REQUEST>` tags) or a
/// model reply (`PLANNER_RESPONSE.content`). Anything else, or blank text, is `None`.
pub(crate) fn line_prose(v: &serde_json::Value) -> Option<(bool, String, Option<i64>)> {
    let content = v.get("content")?.as_str()?;
    let at = v.get("created_at").and_then(|t| t.as_str()).and_then(ts_ms);
    let (user, text) = match v.get("type")?.as_str()? {
        "USER_INPUT" => (true, user_request(content)),
        "PLANNER_RESPONSE" => (false, content.trim()),
        _ => return None,
    };
    (!text.is_empty()).then(|| (user, text.to_owned(), at))
}

/// The prompt inside `<USER_REQUEST>…</USER_REQUEST>`; the whole content when the tags are absent.
fn user_request(content: &str) -> &str {
    const OPEN: &str = "<USER_REQUEST>";
    const CLOSE: &str = "</USER_REQUEST>";
    match content.find(OPEN) {
        Some(i) => {
            let rest = &content[i + OPEN.len()..];
            rest[..rest.find(CLOSE).unwrap_or(rest.len())].trim()
        }
        None => content.trim(),
    }
}

/// An incremental read of one transcript: whole lines from `offset` on, folded into `facts`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TranscriptScan {
    pub ino: u64,
    /// The file's size when last looked at: unchanged means nothing to read.
    pub seen_len: u64,
    /// Bytes read, up to the last complete line.
    pub offset: u64,
    pub facts: Facts,
}

impl TranscriptScan {
    /// Read what was appended since the last read (from the start if the file was replaced or
    /// shrank). A missing file reads as no facts. True when the facts may have changed; a file
    /// whose inode and size are unchanged is only stat'ed.
    pub(crate) fn update(&mut self, path: &Path) -> io::Result<bool> {
        use std::os::unix::fs::MetadataExt as _;
        let md = match fs::metadata(path) {
            Ok(md) if md.is_file() => md,
            Ok(_) => return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let had = *self != TranscriptScan::default();
                *self = TranscriptScan::default();
                return Ok(had);
            }
            Err(e) => return Err(e),
        };
        if md.ino() == self.ino && md.len() == self.seen_len {
            return Ok(false);
        }
        let mut f = super::super::open_stated(path)?;
        let md = f.metadata()?;
        if md.ino() != self.ino || md.len() < self.offset {
            *self = TranscriptScan {
                ino: md.ino(),
                ..TranscriptScan::default()
            };
        }
        self.seen_len = md.len();
        if md.len() == self.offset {
            return Ok(true);
        }
        f.seek(SeekFrom::Start(self.offset))?;
        let mut r = BufReader::new(f.take(md.len() - self.offset));
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = r.read_until(b'\n', &mut line)?;
            // A line still being written: read it next time.
            if n == 0 || line.last() != Some(&b'\n') {
                break;
            }
            self.offset += n as u64;
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(&line) else {
                continue;
            };
            let facts = &mut self.facts;
            if facts.created.is_none() {
                facts.created = v.get("created_at").and_then(|t| t.as_str()).and_then(ts_ms);
            }
            let kind = v.get("type").and_then(|t| t.as_str());
            if kind == Some("USER_INPUT") {
                facts.turns += 1;
            }
            if matches!(kind, Some("USER_INPUT" | "PLANNER_RESPONSE"))
                && let Some(at) = v.get("created_at").and_then(|t| t.as_str()).and_then(ts_ms)
            {
                facts.last_message = facts.last_message.max(Some(at));
                if kind == Some("USER_INPUT") {
                    facts.last_prompt_at = facts.last_prompt_at.max(Some(at));
                }
            }
            if let Some((user, text, _)) = line_prose(&v) {
                if user {
                    if facts.first_prompt.is_none() {
                        facts.first_prompt = Some(text.clone());
                    }
                    facts.last_prompt = Some(text);
                } else {
                    facts.last_reply = Some(text);
                }
            }
        }
        Ok(true)
    }
}

/// Every prose line of a transcript, in order.
pub(crate) fn read_prose(path: &Path) -> io::Result<Vec<(bool, String, Option<i64>)>> {
    let f = match super::super::open_regular(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for line in BufReader::new(f).split(b'\n') {
        let line = line?;
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&line)
            && let Some(p) = line_prose(&v)
        {
            out.push(p);
        }
    }
    Ok(out)
}

/// Whether `path` exists as a directory.
pub(crate) fn is_dir(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_in_both_layouts() {
        let base = ts_ms("2026-10-07T19:24:53Z").unwrap();
        assert_eq!(base, 1_791_401_093_000);
        assert_eq!(ts_ms("2026-10-07 19:24:53+00:00"), Some(base));
        // Go drops trailing fraction zeros.
        assert_eq!(ts_ms("2026-10-07 19:24:53.91875+00:00"), Some(base + 918));
        assert_eq!(ts_ms("2026-10-07 19:24:53.5+00:00"), Some(base + 500));
        assert_eq!(ts_ms("2026-10-07 15:24:53-04:00"), Some(base));
        assert_eq!(ts_ms("0001-01-01 00:00:00+00:00"), None);
        for bad in [
            "",
            "yesterday",
            "2026-10-07",
            "2026-13-01 00:00:00Z",
            "2026-10-07 1:x:3Z",
        ] {
            assert_eq!(ts_ms(bad), None, "{bad}");
        }
    }

    #[test]
    fn workspace_uris_become_paths() {
        assert_eq!(
            first_workspace(r#"["file:///h/Projects/a%20b/", "file:///x"]"#).as_deref(),
            Some("/h/Projects/a b")
        );
        assert_eq!(file_uri_path("file://localhost/x").as_deref(), Some("/x"));
        assert_eq!(file_uri_path("file:///").as_deref(), Some("/"));
        assert_eq!(file_uri_path("file:///bad%zz").as_deref(), Some("/bad%zz"));
        assert_eq!(file_uri_path("https://example.org/x"), None);
        assert_eq!(file_uri_path("file://host/x"), None);
        assert_eq!(first_workspace("[]"), None);
        assert_eq!(first_workspace("not json"), None);
    }

    #[test]
    fn step_creation_time_from_metadata() {
        // Field 1 {1: 1791401094, 2: 182000000}, then field 3 = 2 (fixture waiting-permission
        // step 2, cut to its first two fields).
        let meta = [
            0x0a, 0x0b, 0x08, 0x86, 0xb9, 0x9a, 0xd6, 0x06, 0x10, 0xf0, 0xb7, 0xf2, 0x56, 0x18,
            0x02,
        ];
        assert_eq!(step_created_ms(&meta), Some(1_791_401_094_182));
        assert_eq!(step_created_ms(&[]), None);
        assert_eq!(step_created_ms(&[0x0a, 0x7f, 0x08]), None);
        assert_eq!(step_created_ms(&[0xff; 12]), None);
    }

    #[test]
    fn prose_lines() {
        let v = serde_json::json!({"type": "USER_INPUT", "created_at": "2026-10-07T19:24:53Z",
            "content": "<USER_REQUEST>\nhi there\n</USER_REQUEST>\n<ADDITIONAL_METADATA>x</ADDITIONAL_METADATA>"});
        assert_eq!(
            line_prose(&v),
            Some((true, "hi there".into(), Some(1_791_401_093_000)))
        );
        let v = serde_json::json!({"type": "PLANNER_RESPONSE", "content": " ok "});
        assert_eq!(line_prose(&v), Some((false, "ok".into(), None)));
        let v = serde_json::json!({"type": "PLANNER_RESPONSE", "tool_calls": []});
        assert_eq!(line_prose(&v), None);
        let v = serde_json::json!({"type": "GENERIC", "content": "out"});
        assert_eq!(line_prose(&v), None);
    }

    /// The last message is the newest user or model step, the last prompt the newest user step;
    /// tool and other steps leave them alone, and they move only as lines are appended.
    #[test]
    fn last_message_is_the_newest_user_or_model_step() {
        let dir = std::env::temp_dir().join(format!("switchyard-agy-last-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("transcript.jsonl");
        let line = |kind: &str, at: &str| {
            format!(
                "{}\n",
                serde_json::json!({"type": kind, "created_at": format!("2026-10-07T19:{at}Z"),
                                   "content": "x"})
            )
        };
        fs::write(
            &path,
            line("USER_INPUT", "00:00")
                + &line("PLANNER_RESPONSE", "00:05")
                + &line("RUN_COMMAND", "00:09"),
        )
        .unwrap();
        let base = ts_ms("2026-10-07T19:00:00Z").unwrap();
        let mut scan = TranscriptScan::default();
        scan.update(&path).unwrap();
        assert_eq!(scan.facts.last_message, Some(base + 5_000));
        assert_eq!(scan.facts.last_prompt_at, Some(base));
        // Nothing appended: unchanged.
        assert!(!scan.update(&path).unwrap());
        assert_eq!(scan.facts.last_message, Some(base + 5_000));
        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        io::Write::write_all(&mut f, line("USER_INPUT", "10:00").as_bytes()).unwrap();
        scan.update(&path).unwrap();
        assert_eq!(scan.facts.last_message, Some(base + 600_000));
        assert_eq!(scan.facts.last_prompt_at, Some(base + 600_000));
        io::Write::write_all(&mut f, line("PLANNER_RESPONSE", "10:07").as_bytes()).unwrap();
        scan.update(&path).unwrap();
        assert_eq!(scan.facts.last_message, Some(base + 607_000));
        assert_eq!(scan.facts.last_prompt_at, Some(base + 600_000));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ids_must_be_path_safe() {
        assert!(valid_id("556bfe30-006e-4e8c-aca8-3c06ee06f97e"));
        for bad in ["", "../x", "a/b", "ab cd", &"a".repeat(65)] {
            assert!(!valid_id(bad), "{bad}");
        }
    }
}
