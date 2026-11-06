//! Archive (spec §3 Archive): set or clear a desktop record's `isArchived` flag, ported from
//! ccsession v0.5.1 `daemon.set_archived` and its `ARCHIVED_FLAG` regex, unchanged in behaviour:
//!
//! - the record must hold exactly one `"isArchived" : true|false` (any whitespace around the
//!   colon), else it is refused (`not_single_flag`) and left alone;
//! - only the flag's value is swapped; every other byte stays as it was;
//! - the new bytes must parse as JSON, else it is refused (`unreadable_record`);
//! - they are written to a temp file in the record's dir (`.switchyard-*.tmp`; ccsession's prefix
//!   is `.ccsession-`), fsynced, given the record's mode and renamed over the record. A failure
//!   on the way removes the temp file.
//!
//! An already-set flag is no write at all (`Ok(false)`). Two differences. Claude desktop may
//! rewrite the record while it is being archived (a turn ends); ccsession would rename the old
//! bytes over that update. Here the record's identity (device, inode, size, mtime) is taken before
//! the read and again just before the rename; if it changed, the whole swap starts again from the
//! new bytes (up to 3 times, then `record_changed`, 409). A small window remains between that last
//! check and the rename. As in ccsession, a symlinked record is replaced by a regular file (the
//! link's target keeps the old flag). And the new bytes are decoded
//! as the reader decodes records, UTF-8 only, where Python's `json.loads` of bytes also takes a
//! UTF-8 BOM or UTF-16/32; such a record is refused as `unreadable_record`.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

/// A refusal, as ccsession's `Refused`: an HTTP-style status, a code and a detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub status: u16,
    pub code: &'static str,
    pub detail: String,
}

#[derive(Debug)]
pub enum ArchiveError {
    Refused(Refused),
    /// Reading or writing the record failed (`NotFound`: the record is gone).
    Io(std::io::Error),
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArchiveError::Refused(r) => write!(f, "{}: {}", r.code, r.detail),
            ArchiveError::Io(e) => write!(f, "i/o error: {e}"),
        }
    }
}

impl std::error::Error for ArchiveError {}

impl From<std::io::Error> for ArchiveError {
    fn from(e: std::io::Error) -> Self {
        ArchiveError::Io(e)
    }
}

fn refused(status: u16, code: &'static str, detail: String) -> ArchiveError {
    ArchiveError::Refused(Refused {
        status,
        code,
        detail,
    })
}

/// How many times the swap starts again when the record changes under it.
const ATTEMPTS: usize = 3;

/// ccsession `set_archived`: swap the record's one `isArchived` flag to `archived` in place and
/// rename a complete copy over it. `Ok(true)` when the file changed.
pub fn set_archived(path: &Path, archived: bool) -> Result<bool, ArchiveError> {
    set_flag(path, "isArchived", archived)
}

/// `set_archived` for any JSON key a plugin names for its record (SY-44.7.1): the record must
/// hold exactly one `"<key>" : true|false`; only that value is swapped, as for `isArchived`.
/// It is generic so the plugin-served archive (`plugins::serve`) outlives the Claude reader; P6
/// moves it out of this module when it deletes the reader.
pub fn set_flag(path: &Path, key: &str, archived: bool) -> Result<bool, ArchiveError> {
    for _ in 0..ATTEMPTS {
        match swap(path, key, archived)? {
            Some(changed) => return Ok(changed),
            None => continue,
        }
    }
    Err(refused(
        409,
        "record_changed",
        "the record kept changing while it was archived".to_owned(),
    ))
}

/// The record's identity, to notice a rewrite: device, inode, size, mtime.
fn identity(path: &Path) -> std::io::Result<(u64, u64, u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt as _;
    let m = fs::metadata(path)?;
    Ok((m.dev(), m.ino(), m.size(), m.mtime(), m.mtime_nsec()))
}

/// One attempt: `None` when the record changed since it was read (nothing written).
fn swap(path: &Path, key: &str, archived: bool) -> Result<Option<bool>, ArchiveError> {
    let before = identity(path)?;
    let data = super::super::read_regular(path)?;
    if identity(path)? != before {
        return Ok(None);
    }
    let hits = flags(&data, key);
    let [(start, end)] = hits[..] else {
        return Err(refused(
            409,
            "not_single_flag",
            format!("{} {key} flags in the record", hits.len()),
        ));
    };
    let value: &[u8] = if archived { b"true" } else { b"false" };
    let mut new = Vec::with_capacity(data.len() + 1);
    new.extend_from_slice(&data[..start]);
    new.extend_from_slice(value);
    new.extend_from_slice(&data[end..]);
    if new == data {
        return Ok(Some(false));
    }
    // `json.loads(new)`, decoded as the reader decodes records (UTF-8 only).
    let parses = std::str::from_utf8(&new).is_ok_and(|t| super::pyjson::loads(t).is_ok());
    if !parses {
        return Err(refused(
            409,
            "unreadable_record",
            "the record isn't valid JSON".to_owned(),
        ));
    }
    let mode = fs::metadata(path)?.permissions().mode() & 0o7777;
    let dir = path.parent().unwrap_or(Path::new("."));
    let (tmp, mut file) = temp_file(dir)?;
    let written = (|| {
        file.write_all(&new)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
        if identity(path)? != before {
            return Ok(false);
        }
        fs::rename(&tmp, path).map(|()| true)
    })();
    match written {
        Ok(true) => Ok(Some(true)),
        Ok(false) => {
            let _ = fs::remove_file(&tmp);
            Ok(None)
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e.into())
        }
    }
}

/// A new, empty temp file in `dir` (Python's `tempfile.mkstemp`: created exclusively, mode 0600).
fn temp_file(dir: &Path) -> std::io::Result<(PathBuf, fs::File)> {
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let mut last = None;
    for _ in 0..100 {
        let n = N.fetch_add(1, Ordering::Relaxed);
        let name = format!(".switchyard-{}-{nanos:x}-{n}.tmp", std::process::id());
        let tmp = dir.join(name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
        {
            Ok(f) => return Ok((tmp, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no temp file name left")))
}

/// The value spans of every match of ccsession's `ARCHIVED_FLAG`,
/// `rb'"isArchived"\s*:\s*(true|false)'`: group 1's (start, end), non-overlapping, left to right.
/// Python's bytes `\s` is `[ \t\n\r\x0b\x0c]`.
#[cfg(test)]
fn archived_flags(data: &[u8]) -> Vec<(usize, usize)> {
    flags(data, "isArchived")
}

/// Where each `"<key>" : true|false` value is (`key` is written as is, between quotes).
fn flags(data: &[u8], key: &str) -> Vec<(usize, usize)> {
    let quoted = format!("\"{key}\"");
    let key: &[u8] = quoted.as_bytes();
    let space = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(at) = find(&data[i..], key) {
        let mut j = i + at + key.len();
        while j < data.len() && space(data[j]) {
            j += 1;
        }
        let matched = (data.get(j) == Some(&b':')).then(|| {
            let mut k = j + 1;
            while k < data.len() && space(data[k]) {
                k += 1;
            }
            [b"true".as_slice(), b"false"]
                .into_iter()
                .find(|v| data[k..].starts_with(v))
                .map(|v| (k, k + v.len()))
        });
        match matched.flatten() {
            Some((start, end)) => {
                out.push((start, end));
                i = end;
            }
            // No match here: the scan goes on from the next byte after the key's start.
            None => i += at + 1,
        }
    }
    out
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt as _;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A temp dir, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "switchyard-archive-{}-{}-{tag}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }

        fn names(&self) -> Vec<String> {
            let mut out: Vec<String> = fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            out.sort();
            out
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The desktop records of the `archived` reader fixture, as ccsession's `run_case` writes
    /// them (`json.dump`: `", "` and `": "` separators, keys in the fixture's order).
    fn fixture_records() -> Vec<Vec<u8>> {
        let case = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/claude/reader/archived.json");
        let text = fs::read_to_string(case).unwrap();
        let case = super::super::pyjson::loads(&text).unwrap();
        let super::super::pyjson::Json::Obj(files) = case.get("files").unwrap() else {
            panic!("files is an object");
        };
        files
            .iter()
            .filter(|(k, _)| k.ends_with(".json"))
            .map(|(_, v)| super::super::pyjson::dumps(v).into_bytes())
            .collect()
    }

    fn swapped(data: &[u8], from: &str, to: &str) -> Vec<u8> {
        let text = String::from_utf8(data.to_vec()).unwrap();
        assert_eq!(text.matches(from).count(), 1, "{text}");
        text.replace(from, to).into_bytes()
    }

    #[test]
    fn flips_a_fixture_record_and_keeps_every_other_byte() {
        let dir = Dir::new("flip");
        for (i, data) in fixture_records().into_iter().enumerate() {
            let path = dir.0.join(format!("local_{i}.json"));
            fs::write(&path, &data).unwrap();
            let was_archived = String::from_utf8_lossy(&data).contains("\"isArchived\": true");
            // Setting the value it already has writes nothing.
            let ino = fs::metadata(&path).unwrap().ino();
            assert!(!set_archived(&path, was_archived).unwrap());
            assert_eq!(fs::metadata(&path).unwrap().ino(), ino);
            assert_eq!(fs::read(&path).unwrap(), data);
            // The flip: only the value changes.
            assert!(set_archived(&path, !was_archived).unwrap());
            let (from, to) = if was_archived {
                ("\"isArchived\": true", "\"isArchived\": false")
            } else {
                ("\"isArchived\": false", "\"isArchived\": true")
            };
            assert_eq!(fs::read(&path).unwrap(), swapped(&data, from, to));
            assert_ne!(fs::metadata(&path).unwrap().ino(), ino, "renamed over");
            // And back: the original bytes.
            assert!(set_archived(&path, was_archived).unwrap());
            assert_eq!(fs::read(&path).unwrap(), data);
        }
        assert_eq!(
            dir.names(),
            ["local_0.json", "local_1.json"],
            "no temp files"
        );
    }

    #[test]
    fn swaps_one_flag_atomically_and_keeps_the_mode() {
        // ccsession tests/test_daemon.py TestArchive.test_swaps_one_flag_atomically.
        let dir = Dir::new("mode");
        let path = dir.0.join("local_x.json");
        let text = "{\n  \"title\": \"x\",\n  \"isArchived\" : false,\n  \"n\": 1\n}\n";
        fs::write(&path, text).unwrap();
        for mode in [0o640, 0o604, 0o600] {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            let ino = fs::metadata(&path).unwrap().ino();
            assert!(set_archived(&path, true).unwrap());
            let after = fs::read_to_string(&path).unwrap();
            assert_eq!(
                after,
                text.replace("\"isArchived\" : false", "\"isArchived\" : true")
            );
            let md = fs::metadata(&path).unwrap();
            assert_ne!(md.ino(), ino);
            assert_eq!(md.mode() & 0o7777, mode);
            assert!(!set_archived(&path, true).unwrap());
            assert!(set_archived(&path, false).unwrap());
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        assert_eq!(dir.names(), ["local_x.json"]);
    }

    #[test]
    fn refuses_unless_exactly_one_flag() {
        // ccsession TestArchive.test_refuses_unless_exactly_one_flag, plus nested and repeated
        // flags and spellings the regex doesn't match.
        let dir = Dir::new("refuse");
        let path = dir.0.join("local_x.json");
        let cases = [
            ("{\"title\": \"x\"}", 0),
            (
                "{\"isArchived\": false, \"copy\": {\"isArchived\": true}}",
                2,
            ),
            (
                "{\"isArchived\": false, \"a\": [{\"isArchived\"  :  false}], \"isArchived\":true}",
                3,
            ),
            ("{\"isArchived\": null}", 0),
            ("{\"isArchived\": \"true\"}", 0),
            ("{\"isarchived\": true}", 0),
        ];
        for (text, flags) in cases {
            fs::write(&path, text).unwrap();
            match set_archived(&path, true) {
                Err(ArchiveError::Refused(r)) => {
                    assert_eq!((r.status, r.code), (409, "not_single_flag"), "{text}");
                    assert_eq!(r.detail, format!("{flags} isArchived flags in the record"));
                }
                other => panic!("{text}: {other:?}"),
            }
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        assert_eq!(dir.names(), ["local_x.json"]);
    }

    #[test]
    fn refuses_a_record_that_does_not_parse() {
        let dir = Dir::new("unreadable");
        let path = dir.0.join("local_x.json");
        let text = "{\"isArchived\": false, \"title\": ";
        fs::write(&path, text).unwrap();
        match set_archived(&path, true) {
            Err(ArchiveError::Refused(r)) => {
                assert_eq!((r.status, r.code), (409, "unreadable_record"));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert_eq!(dir.names(), ["local_x.json"]);
    }

    #[test]
    fn a_missing_record_is_not_found() {
        let dir = Dir::new("missing");
        match set_archived(&dir.0.join("local_gone.json"), true) {
            Err(ArchiveError::Io(e)) => assert_eq!(e.kind(), std::io::ErrorKind::NotFound),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_flag_regex_matches_as_python_does() {
        let spans = |s: &str| archived_flags(s.as_bytes());
        // Spans as Python's `[m.span(1) for m in ARCHIVED_FLAG.finditer(s)]` gives them.
        assert_eq!(spans("\"isArchived\":true"), [(13, 17)]);
        assert_eq!(spans("\"isArchived\" \t\r\n:\x0b\x0cfalse"), [(19, 24)]);
        assert_eq!(spans("\"isArchived\"\"isArchived\": true"), [(26, 30)]);
        assert_eq!(spans("\"isArchived\": truest"), [(14, 18)]);
        assert!(spans("\"isArchived\": True").is_empty());
        assert!(spans("isArchived: true").is_empty());
        assert!(spans("\"isArchived\" ; true").is_empty());
    }
}
