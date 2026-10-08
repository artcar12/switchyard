//! The shared `opencode.log` (R1 opencode.md §1, §4 step 3.7): the only place a permission prompt
//! for a tool other than bash shows (decided 2026-10-08: storage plus the log).
//!
//! One append log for every opencode process, `key=value` lines, `run=<8 hex>` per process and no
//! pid. What the rules read from it:
//! - a line with `session.id=S` ties its `run` to S (the latest such line wins);
//! - `message=loop session.id=S` is a new agent-loop step of S (it ends any prompt before it);
//! - `message=asking id=per_…` in S's run is a permission prompt shown (no line is written when
//!   it is answered).
//!
//! The file is read only when a rule needs it (a non-bash tool running ≥ 2 s in a live session),
//! at most once per live poll, and only the bytes appended since the last read. The first read
//! starts `FIRST_READ` bytes before the end.

use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::MetadataExt as _;
use std::path::PathBuf;

use crate::providers::claude_code::pytext;

/// How far back the first read (and a read after rotation, or after a long gap) starts.
const FIRST_READ: u64 = 4 << 20;

/// The `asking` line follows the part's `time.start` by 3–6 ms; this absorbs clock and ordering
/// skew (R1 `ASK_SKEW_MS`).
pub(crate) const ASK_SKEW_MS: i64 = 50;

/// A line's place in the file and its timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mark {
    line: u64,
    at: i64,
}

#[derive(Debug, Clone, Default)]
struct State {
    lines: u64,
    /// session id → the run of its latest line.
    run_of: HashMap<String, String>,
    /// session id → its latest `loop` line.
    last_loop: HashMap<String, Mark>,
    /// run → its latest permission `asking` line.
    last_ask: HashMap<String, Mark>,
}

impl State {
    fn feed(&mut self, line: &str) {
        self.lines += 1;
        if !line.contains("session.id=") && !line.contains("message=asking") {
            return;
        }
        let kv = fields(line);
        let get = |k: &str| kv.iter().find(|(key, _)| *key == k).map(|(_, v)| *v);
        let Some(at) = get("timestamp").and_then(iso_ms) else {
            return;
        };
        let mark = Mark {
            line: self.lines,
            at,
        };
        let run = get("run");
        let message = get("message");
        if let Some(sid) = get("session.id") {
            if let Some(run) = run {
                self.run_of.insert(sid.to_owned(), run.to_owned());
            }
            if message == Some("loop") {
                self.last_loop.insert(sid.to_owned(), mark);
            }
        } else if message == Some("asking")
            && get("id").is_some_and(|id| id.starts_with("per_"))
            && let Some(run) = run
        {
            self.last_ask.insert(run.to_owned(), mark);
        }
    }

    /// R1 `oc_log_waiting`: S's run asked for a permission at or after `since − ASK_SKEW_MS`, and
    /// no `loop` line of S at or after `since` came after that ask.
    fn asked(&self, sid: &str, since: i64) -> bool {
        let Some(ask) = self.run_of.get(sid).and_then(|run| self.last_ask.get(run)) else {
            return false;
        };
        if ask.at < since - ASK_SKEW_MS {
            return false;
        }
        !self
            .last_loop
            .get(sid)
            .is_some_and(|l| l.at >= since && l.line > ask.line)
    }
}

/// The log as far as it has been read.
#[derive(Debug, Clone, Default)]
pub struct LogTail {
    /// `None`: lines are fed by hand (fixtures) or there is no log.
    path: Option<PathBuf>,
    /// The file read so far: (dev, ino), and the offset after the last complete line.
    file: Option<(u64, u64)>,
    pos: u64,
    /// Whether this poll has read the file already.
    fresh: bool,
    state: State,
}

impl LogTail {
    /// The log at `path` (it may not exist).
    pub fn file(path: PathBuf) -> LogTail {
        LogTail {
            path: Some(path),
            ..LogTail::default()
        }
    }

    /// No file: only the lines given (fixtures).
    pub fn lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> LogTail {
        let mut tail = LogTail::default();
        for l in lines {
            tail.state.feed(l);
        }
        tail
    }

    /// A new live poll: the next question reads what was appended since the last one.
    pub(crate) fn new_poll(&mut self) {
        self.fresh = false;
    }

    /// Whether the log shows a permission prompt for session `sid` since `since` (epoch ms) with
    /// no agent-loop step after it.
    pub fn asked(&mut self, sid: &str, since: i64) -> bool {
        if !self.fresh {
            self.fresh = true;
            // An unreadable log only costs the inferred waits (R1 §4 option (a), residual 2).
            let _ = self.refresh();
        }
        self.state.asked(sid, since)
    }

    fn refresh(&mut self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut f = match crate::providers::open_regular(path) {
            Ok(f) => f,
            Err(e) => {
                self.file = None;
                self.state = State::default();
                return Err(e);
            }
        };
        let md = f.metadata()?;
        let id = (md.dev(), md.ino());
        let len = md.len();
        if self.file != Some(id) || len < self.pos {
            // A new or truncated file: start over.
            self.file = Some(id);
            self.state = State::default();
            self.pos = 0;
        }
        let mut skip_partial = false;
        if len - self.pos > FIRST_READ {
            self.pos = len - FIRST_READ;
            skip_partial = true;
        }
        f.seek(SeekFrom::Start(self.pos))?;
        let mut buf = Vec::new();
        f.take(len - self.pos).read_to_end(&mut buf)?;
        let mut start = 0;
        if skip_partial {
            match buf.iter().position(|&b| b == b'\n') {
                Some(i) => start = i + 1,
                None => return Ok(()),
            }
        }
        // Only complete lines; a line still being written is read next time.
        let end = match buf.iter().rposition(|&b| b == b'\n') {
            Some(i) if i + 1 > start => i + 1,
            _ => {
                self.pos += start as u64;
                return Ok(());
            }
        };
        for line in buf[start..end].split(|&b| b == b'\n') {
            if !line.is_empty() {
                self.state.feed(&String::from_utf8_lossy(line));
            }
        }
        self.pos += end as u64;
        Ok(())
    }
}

/// `key=value` pairs; a value may be double-quoted (with `\"` inside).
fn fields(line: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = line;
    loop {
        rest = rest.trim_start_matches(' ');
        if rest.is_empty() {
            break;
        }
        let Some(eq) = rest.find('=') else { break };
        let key = &rest[..eq];
        if key.contains(' ') {
            // Not a pair: skip the word.
            rest = rest.split_once(' ').map_or("", |(_, r)| r);
            continue;
        }
        let after = &rest[eq + 1..];
        let (value, next) = if let Some(q) = after.strip_prefix('"') {
            let mut i = 0;
            let bytes = q.as_bytes();
            while i < bytes.len() && bytes[i] != b'"' {
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
            let i = i.min(q.len());
            (&q[..i], q.get(i + 1..).unwrap_or(""))
        } else {
            let i = after.find(' ').unwrap_or(after.len());
            (&after[..i], &after[i..])
        };
        out.push((key, value));
        rest = next;
    }
    out
}

/// `2026-10-07T20:16:02.497Z` → epoch ms (the fraction to the millisecond).
pub(crate) fn iso_ms(ts: &str) -> Option<i64> {
    let secs = pytext::iso_ms(Some(ts))?;
    let frac = match ts.get(19..20) {
        Some(".") => {
            let digits: String = ts[20..]
                .chars()
                .take_while(char::is_ascii_digit)
                .take(3)
                .collect();
            let n: i64 = digits.parse().ok()?;
            n * 10_i64.pow(3 - u32::try_from(digits.len()).ok()?)
        }
        _ => 0,
    };
    Some(secs + frac)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SID: &str = "ses_a";

    fn line(ts: &str, run: &str, rest: &str) -> String {
        format!("timestamp={ts} level=INFO run={run} {rest}")
    }

    #[test]
    fn fields_take_quoted_values() {
        let kv = fields(r#"a=1 message="exiting loop" p="[\"x y\"]" b=2"#);
        assert_eq!(
            kv,
            [
                ("a", "1"),
                ("message", "exiting loop"),
                ("p", r#"[\"x y\"]"#),
                ("b", "2")
            ]
        );
    }

    #[test]
    fn timestamps_keep_milliseconds() {
        assert_eq!(iso_ms("1970-01-01T00:00:01.250Z"), Some(1250));
        assert_eq!(iso_ms("1970-01-01T00:00:01.5Z"), Some(1500));
        assert_eq!(iso_ms("1970-01-01T00:00:01Z"), Some(1000));
        assert_eq!(iso_ms("nope"), None);
    }

    #[test]
    fn an_ask_in_the_sessions_run_counts_until_the_next_loop() {
        let loop0 = line(
            "1970-01-01T00:00:10.000Z",
            "r1",
            "message=loop session.id=ses_a step=0",
        );
        let ask = line(
            "1970-01-01T00:00:20.000Z",
            "r1",
            "message=asking id=per_1 permission=edit",
        );
        let other = line(
            "1970-01-01T00:00:20.000Z",
            "r2",
            "message=asking id=per_2 permission=edit",
        );
        let question = line(
            "1970-01-01T00:00:20.000Z",
            "r1",
            "message=asking id=que_1 questions=1",
        );
        let loop1 = line(
            "1970-01-01T00:00:30.000Z",
            "r1",
            "message=loop session.id=ses_a step=1",
        );
        assert!(LogTail::lines([loop0.as_str(), ask.as_str()]).asked(SID, 19_990));
        // Before the part started (beyond the skew): not this part's ask.
        assert!(!LogTail::lines([loop0.as_str(), ask.as_str()]).asked(SID, 20_100));
        assert!(!LogTail::lines([loop0.as_str(), other.as_str()]).asked(SID, 19_990));
        assert!(!LogTail::lines([loop0.as_str(), question.as_str()]).asked(SID, 19_990));
        assert!(!LogTail::lines([loop0.as_str(), ask.as_str(), loop1.as_str()]).asked(SID, 19_990));
        assert!(!LogTail::lines([ask.as_str()]).asked(SID, 19_990), "no run");
    }

    #[test]
    fn the_file_is_read_incrementally_and_from_its_tail() {
        let dir = std::env::temp_dir().join(format!("switchyard-oclog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("opencode.log");
        let filler = "x".repeat(200) + "\n";
        let mut text = filler.repeat(usize::try_from(FIRST_READ / 200 + 10).unwrap());
        text += &line(
            "1970-01-01T00:00:10.000Z",
            "r1",
            "message=loop session.id=ses_a step=0\n",
        );
        std::fs::write(&path, &text).unwrap();
        let mut tail = LogTail::file(path.clone());
        assert!(!tail.asked(SID, 19_990));
        assert!(tail.pos == text.len() as u64);
        // Appended, half a line first.
        let ask = line(
            "1970-01-01T00:00:20.000Z",
            "r1",
            "message=asking id=per_1 permission=edit\n",
        );
        let (a, b) = ask.split_at(30);
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(&mut f, a.as_bytes()).unwrap();
        tail.new_poll();
        assert!(!tail.asked(SID, 19_990));
        // Not read again within the same poll.
        std::io::Write::write_all(&mut f, b.as_bytes()).unwrap();
        assert!(!tail.asked(SID, 19_990));
        tail.new_poll();
        assert!(tail.asked(SID, 19_990));
        // Replaced (rotated): read from the start of the new file.
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, "").unwrap();
        tail.new_poll();
        assert!(!tail.asked(SID, 19_990));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
