//! Bounded reads of a session's turns for the drawer (`ProseSource::read_tail`): the newest turns
//! only, each clipped, and how many there are in all.
//!
//! A transcript can run to tens of megabytes, and the drawer asks again whenever its session
//! moves. So the JSONL reader keeps, per transcript, where it stopped and the newest turns so far,
//! and reads on from there the next time. It reads from the start instead when the transcript was
//! replaced (another inode), cut shorter, or rewritten in place: the bytes it last saw at the
//! start of the file and just before where it stopped (`Seen`) must still be there.
//!
//! What it holds is bounded: `TailLimits::turns` turns of at most `turn_chars + 1` characters each
//! (the extra one tells the caller the turn was longer), one line of at most `line_bytes`, and
//! `CACHED` transcripts. A longer line is skipped as it streams past, never held; it counts as one
//! turn left out (it may be a pasted prompt; it may be a tool result, which isn't a turn). The
//! cache's lock is held only to take a transcript's state out and put it back, not while reading.
//!
//! A last line with no newline yet (being written) is read each time but not kept, so the next
//! read sees it whole. A missing transcript has no turns.

use std::collections::VecDeque;
use std::fs::File;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::{self, BufRead, BufReader, Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::{FileExt as _, MetadataExt as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use super::ProseEntry;

/// How much a tail read keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TailLimits {
    /// The newest turns kept.
    pub turns: usize,
    /// Characters kept per turn; a longer turn keeps one more, so the caller can tell.
    pub turn_chars: usize,
    /// A longer transcript line is skipped.
    pub line_bytes: usize,
}

/// The newest turns (oldest first, each clipped) and how many turns were read in all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProseTail {
    pub entries: Vec<ProseEntry>,
    pub total: usize,
}

impl ProseTail {
    /// The tail of `all` (every turn, oldest first) within `limits`: the newest `turns`, each
    /// clipped to `turn_chars` (a plugin's `prose` answers every turn).
    pub fn of(all: Vec<ProseEntry>, limits: TailLimits) -> ProseTail {
        let total = all.len();
        let entries = all
            .into_iter()
            .skip(total.saturating_sub(limits.turns))
            .map(|e| clip(e, limits.turn_chars))
            .collect();
        ProseTail { entries, total }
    }
}

/// Turns of one line of a transcript, handed to `out` in order.
pub(crate) type ParseLine = fn(&[u8], &mut dyn FnMut(ProseEntry));

/// Transcripts whose read state is kept.
const CACHED: usize = 4;

/// Bytes checked at the start of a transcript, and just before where the last read stopped.
const HEAD_CHECK: u64 = 4096;
const TAIL_CHECK: u64 = 256;

static SCANS: Mutex<Vec<Scan>> = Mutex::new(Vec::new());

/// The newest turns so far and the count of every turn.
#[derive(Debug, Clone, Default)]
struct Ring {
    entries: VecDeque<ProseEntry>,
    total: usize,
}

impl Ring {
    fn push(&mut self, e: ProseEntry, limits: TailLimits) {
        self.total += 1;
        if limits.turns == 0 {
            return;
        }
        if self.entries.len() == limits.turns {
            self.entries.pop_front();
        }
        self.entries.push_back(clip(e, limits.turn_chars));
    }
}

/// A turn cut to `chars + 1` characters at most.
pub(crate) fn clip(mut e: ProseEntry, chars: usize) -> ProseEntry {
    if let Some((i, _)) = e.text.char_indices().nth(chars + 1) {
        e.text.truncate(i);
    }
    e
}

/// One transcript's read so far.
struct Scan {
    path: PathBuf,
    ino: u64,
    /// Bytes read, up to the end of the last whole line.
    offset: u64,
    /// What the read saw of the bytes before `offset`.
    seen: Seen,
    limits: TailLimits,
    ring: Ring,
}

/// The bytes a resumed read expects to find again: a hash of the first `HEAD_CHECK` bytes (or all
/// of them, when fewer), and the last `TAIL_CHECK` bytes before the offset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Seen {
    head: u64,
    tail: Vec<u8>,
}

impl Seen {
    /// What `f` holds before `offset` now.
    fn of(f: &File, offset: u64) -> io::Result<Seen> {
        let mut head = vec![0; HEAD_CHECK.min(offset) as usize];
        f.read_exact_at(&mut head, 0)?;
        let mut h = DefaultHasher::new();
        head.hash(&mut h);
        let n = TAIL_CHECK.min(offset);
        let mut tail = vec![0; n as usize];
        f.read_exact_at(&mut tail, offset - n)?;
        Ok(Seen {
            head: h.finish(),
            tail,
        })
    }
}

/// The newest turns of a JSONL transcript, each line's turns from `parse`.
pub(crate) fn jsonl_tail(
    path: &Path,
    limits: TailLimits,
    parse: ParseLine,
) -> io::Result<ProseTail> {
    let f = match super::open_regular(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(ProseTail::default()),
        Err(e) => return Err(e),
    };
    let md = f.metadata()?;
    let held = {
        let mut scans = SCANS.lock().unwrap_or_else(PoisonError::into_inner);
        let at = scans.iter().position(|s| s.path == path);
        at.map(|i| scans.remove(i))
    };
    let resumable = |s: &Scan| {
        s.ino == md.ino()
            && s.offset <= md.len()
            && s.limits == limits
            && Seen::of(&f, s.offset).is_ok_and(|seen| seen == s.seen)
    };
    let mut scan = match held {
        Some(s) if resumable(&s) => s,
        _ => Scan {
            path: path.to_owned(),
            ino: md.ino(),
            offset: 0,
            seen: Seen::default(),
            limits,
            ring: Ring::default(),
        },
    };
    let tail = scan.read_on(&f, md.len(), parse)?;
    scan.seen = Seen::of(&f, scan.offset)?;
    let mut scans = SCANS.lock().unwrap_or_else(PoisonError::into_inner);
    // Another read of the same transcript may have put its state back meanwhile: this one is newer.
    scans.retain(|s| s.path != path);
    scans.insert(0, scan);
    scans.truncate(CACHED);
    Ok(tail)
}

impl Scan {
    /// Reads the whole lines past `offset` (up to `len`) into the ring, and answers the ring with
    /// the unfinished last line's turns on top.
    fn read_on(&mut self, mut f: &File, len: u64, parse: ParseLine) -> io::Result<ProseTail> {
        f.seek(SeekFrom::Start(self.offset))?;
        let mut r = BufReader::new(f.take(len - self.offset));
        let mut line = Vec::new();
        let mut unfinished = Vec::new();
        let mut skipped = 0;
        let limits = self.limits;
        while let Some(read) = read_line(&mut r, &mut line, limits.line_bytes)? {
            if !read.ended {
                if read.kept {
                    parse(&line, &mut |e| unfinished.push(e));
                } else {
                    skipped += 1;
                }
                break;
            }
            self.offset += read.len;
            if read.kept {
                let ring = &mut self.ring;
                parse(&line, &mut |e| ring.push(e, limits));
            } else {
                self.ring.total += 1;
            }
        }
        let mut ring = self.ring.clone();
        for e in unfinished {
            ring.push(e, limits);
        }
        Ok(ProseTail {
            entries: ring.entries.into(),
            total: ring.total + skipped,
        })
    }
}

/// One line as `read_line` found it.
struct Line {
    /// Bytes consumed, the newline included.
    len: u64,
    /// It ended in a newline (else the input ended first).
    ended: bool,
    /// It fit in the cap, and `buf` holds it (without the newline); else `buf` is empty.
    kept: bool,
}

/// The next line into `buf`, holding at most `cap` bytes of it: a longer line is consumed but not
/// kept. None at the end of the input.
fn read_line(r: &mut impl BufRead, buf: &mut Vec<u8>, cap: usize) -> io::Result<Option<Line>> {
    buf.clear();
    let mut line = Line {
        len: 0,
        ended: false,
        kept: true,
    };
    loop {
        let avail = r.fill_buf()?;
        if avail.is_empty() {
            return Ok((line.len > 0).then_some(line));
        }
        let (take, ended) = match avail.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (avail.len(), false),
        };
        if line.kept {
            let body = &avail[..take - usize::from(ended)];
            if buf.len() + body.len() > cap {
                line.kept = false;
                *buf = Vec::new();
            } else {
                buf.extend_from_slice(body);
            }
        }
        r.consume(take);
        line.len += take as u64;
        if ended {
            line.ended = true;
            return Ok(Some(line));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write as _;

    use super::*;
    use crate::providers::ProseRole;

    /// Each line is one turn: its text as it is.
    fn whole(raw: &[u8], out: &mut dyn FnMut(ProseEntry)) {
        if !raw.is_empty() {
            out(ProseEntry {
                role: ProseRole::User,
                text: String::from_utf8_lossy(raw).into_owned(),
                at: None,
            });
        }
    }

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("switchyard-tail-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{tag}.jsonl"));
        let _ = fs::remove_file(&p);
        p
    }

    fn append(p: &Path, text: &str) {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
            .unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    const LIMITS: TailLimits = TailLimits {
        turns: 10,
        turn_chars: 50,
        line_bytes: 1024,
    };

    fn texts(t: &ProseTail) -> Vec<String> {
        t.entries.iter().map(|e| e.text.clone()).collect()
    }

    #[test]
    fn a_large_transcript_keeps_only_the_newest_turns_clipped() {
        let p = temp("large");
        // Every seventh turn is long; every thousandth line is over the line cap.
        let text = |n: usize| match n {
            n if n % 1000 == 999 => "z".repeat(3 * LIMITS.line_bytes),
            n if n % 7 == 0 => format!("{n} {}", "é".repeat(500)),
            n => format!("turn {n}"),
        };
        let mut body = String::new();
        for n in 0..5_000 {
            body.push_str(&text(n));
            body.push('\n');
        }
        append(&p, &body);
        let t = jsonl_tail(&p, LIMITS, whole).unwrap();
        // The five over-cap lines are skipped, and counted as left out.
        assert_eq!(t.total, 5_000);
        assert_eq!(t.entries.len(), LIMITS.turns);
        let held: usize = t.entries.iter().map(|e| e.text.len()).sum();
        assert!(held <= LIMITS.turns * (LIMITS.turn_chars + 1) * 4);
        // 4999 is over the cap: the newest ten are 4989..=4998, long ones cut to 51 characters.
        let want: Vec<String> = (4989..4999)
            .map(|n| text(n).chars().take(LIMITS.turn_chars + 1).collect())
            .collect();
        assert_eq!(texts(&t), want);
        assert_eq!(t.entries[2].text.chars().count(), LIMITS.turn_chars + 1);
        fs::remove_file(&p).unwrap();
    }

    #[test]
    fn reads_on_from_where_it_stopped_and_again_from_the_start_when_cut() {
        let p = temp("grow");
        append(&p, "a\nb\nhalf");
        let t = jsonl_tail(&p, LIMITS, whole).unwrap();
        // The unfinished line shows, but is read again once whole.
        assert_eq!(
            (texts(&t), t.total),
            (vec!["a".into(), "b".into(), "half".into()], 3)
        );
        append(&p, "-done\nc\n");
        let t = jsonl_tail(&p, LIMITS, whole).unwrap();
        assert_eq!(texts(&t), ["a", "b", "half-done", "c"]);
        assert_eq!(t.total, 4);
        // Cut shorter: read from the start.
        fs::write(&p, "x\n").unwrap();
        let t = jsonl_tail(&p, LIMITS, whole).unwrap();
        assert_eq!((texts(&t), t.total), (vec!["x".to_owned()], 1));
        // Rewritten in place, longer: the same inode, read from the start.
        fs::write(&p, "a\nb\n").unwrap();
        assert_eq!(texts(&jsonl_tail(&p, LIMITS, whole).unwrap()), ["a", "b"]);
        fs::write(&p, "new1\nnew2\nnew3\n").unwrap();
        let t = jsonl_tail(&p, LIMITS, whole).unwrap();
        assert_eq!(
            (texts(&t), t.total),
            (vec!["new1".into(), "new2".into(), "new3".into()], 3)
        );
        // Rewritten past the head check, the same up to it: the bytes before the offset differ.
        let head = "h".repeat(HEAD_CHECK as usize);
        fs::write(&p, format!("{head}\nold\n")).unwrap();
        jsonl_tail(&p, LIMITS, whole).unwrap();
        fs::write(&p, format!("{head}\nnew\nmore\n")).unwrap();
        let t = jsonl_tail(&p, LIMITS, whole).unwrap();
        // (The long first line is over the cap: skipped, counted.)
        assert_eq!((texts(&t), t.total), (vec!["new".into(), "more".into()], 3));
        // Replaced by a longer file: another inode, read from the start.
        let q = temp("grow-new");
        fs::write(&q, "p\nq\nr\ns\n").unwrap();
        fs::rename(&q, &p).unwrap();
        let t = jsonl_tail(&p, LIMITS, whole).unwrap();
        assert_eq!(texts(&t), ["p", "q", "r", "s"]);
        fs::remove_file(&p).unwrap();
    }

    #[test]
    fn a_claude_transcript_the_index_has_not_seen_is_looked_for_by_id() {
        let projects = temp("search").with_extension("").join("projects");
        fs::create_dir_all(projects.join("-a")).unwrap();
        fs::create_dir_all(projects.join("-b")).unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/api/transcript.jsonl");
        fs::copy(&fixture, projects.join("-b/s-new.jsonl")).unwrap();
        let source = |id: &str| super::super::ProseSource {
            provider: crate::providers::claude_code::ID,
            path: projects.clone(),
            id: id.into(),
            search: true,
        };
        let t = source("s-new").read_tail(LIMITS).unwrap();
        assert_eq!(t.total, 4);
        assert_eq!(t.entries.len(), 4);
        for id in ["s-none", "../-b/s-new", ""] {
            assert_eq!(source(id).read_tail(LIMITS).unwrap(), ProseTail::default());
        }
        fs::remove_dir_all(projects.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_missing_transcript_has_no_turns() {
        let t = jsonl_tail(&temp("missing"), LIMITS, whole).unwrap();
        assert_eq!(t, ProseTail::default());
    }

    #[test]
    fn a_line_over_the_cap_is_skipped_however_it_is_buffered() {
        let long = "w".repeat(20_000);
        let input = format!("a\n{long}\nb\n{long}");
        let mut r = BufReader::with_capacity(7, input.as_bytes());
        let mut buf = Vec::new();
        let mut got = Vec::new();
        while let Some(l) = read_line(&mut r, &mut buf, 1024).unwrap() {
            got.push((l.len, l.ended, l.kept, buf.len()));
        }
        assert_eq!(
            got,
            [
                (2, true, true, 1),
                (20_001, true, false, 0),
                (2, true, true, 1),
                (20_000, false, false, 0),
            ]
        );
    }
}
