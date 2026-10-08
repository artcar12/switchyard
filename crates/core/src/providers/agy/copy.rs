//! Reading agy's SQLite through a private copy (R1 agy.md §6, spec §12).
//!
//! agy deletes `X.db-wal` and `X.db-shm` on a clean exit, and opening its DB in place (`mode=ro`)
//! with no `-wal` makes SQLite create both next to agy's files. So every read copies the pair into
//! a fresh private dir and opens the copy:
//!
//! 1. a new empty temp dir (a sidecar left from an earlier copy would be applied to the new one);
//! 2. stat `X.db` and `X.db-wal` (absent counts as a value);
//! 3. copy `X.db`, then `X.db-wal` if it was there; never `-shm` (SQLite rebuilds it);
//! 4. stat both again: any change means agy wrote or checkpointed during the copy and the pair may
//!    be torn, so start over;
//! 5. open the copy and read; `SQLITE_CORRUPT` or `SQLITE_NOTADB` also start over.
//!
//! The first read plus up to `RETRIES` retries; after that the caller keeps its previous state.
//! The temp dir is removed after every attempt. Nothing is ever created or locked next to agy's
//! files: they are only stat'ed and opened for reading.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode, OpenFlags};

/// Retries after the first attempt (R1: "retry up to 3 times").
pub(crate) const RETRIES: u32 = 3;

/// What a stat of one file says, for "did it change": size, mtime to the nanosecond, inode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileSig {
    pub len: u64,
    pub mtime_ns: i128,
    pub ino: u64,
}

impl FileSig {
    pub(crate) fn of(md: &fs::Metadata) -> FileSig {
        FileSig {
            len: md.len(),
            mtime_ns: i128::from(md.mtime()) * 1_000_000_000 + i128::from(md.mtime_nsec()),
            ino: md.ino(),
        }
    }
}

/// `X.db` and `X.db-wal`; `None` = absent.
pub(crate) type PairSig = (Option<FileSig>, Option<FileSig>);

/// The file operations a copy needs, so tests can interfere between the steps.
pub(crate) trait CopyFs: Send + Sync {
    /// `None` when the file doesn't exist. A non-regular file is an error.
    fn stat(&self, path: &Path) -> io::Result<Option<FileSig>>;
    /// Copy `from` into the new file `to`. `Ok(false)` when `from` is gone.
    fn copy(&self, from: &Path, to: &Path) -> io::Result<bool>;
}

/// The real file system.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RealFs;

impl CopyFs for RealFs {
    fn stat(&self, path: &Path) -> io::Result<Option<FileSig>> {
        match fs::metadata(path) {
            Ok(md) if md.is_file() => Ok(Some(FileSig::of(&md))),
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular file",
            )),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn copy(&self, from: &Path, to: &Path) -> io::Result<bool> {
        let mut src = match super::super::open_regular(from) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        let mut dst = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(to)?;
        io::copy(&mut src, &mut dst)?;
        Ok(true)
    }
}

/// The pair's signature now.
pub(crate) fn pair_sig(fs: &dyn CopyFs, db: &Path) -> io::Result<PairSig> {
    Ok((fs.stat(db)?, fs.stat(&wal_of(db))?))
}

pub(crate) fn wal_of(db: &Path) -> PathBuf {
    let mut s = db.as_os_str().to_owned();
    s.push("-wal");
    PathBuf::from(s)
}

#[derive(Debug)]
pub(crate) enum CopyError {
    /// `X.db` doesn't exist.
    Missing,
    /// Every attempt changed under the copy or read as corrupt.
    Torn {
        attempts: u32,
        corrupt: bool,
    },
    Io(io::Error),
    /// The copy opened but the read failed for another reason (a schema agy no longer has).
    Sql(rusqlite::Error),
}

impl std::fmt::Display for CopyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CopyError::Missing => write!(f, "missing"),
            CopyError::Torn { attempts, corrupt } => write!(
                f,
                "{} during each of {attempts} copies",
                if *corrupt {
                    "corrupt or changed"
                } else {
                    "changed"
                }
            ),
            CopyError::Io(e) => write!(f, "i/o error: {e}"),
            CopyError::Sql(e) => write!(f, "sqlite: {e}"),
        }
    }
}

/// A fresh private dir, removed (with whatever is in it) on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(parent: &Path) -> io::Result<TempDir> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        loop {
            let name = format!(
                "switchyard-agy-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            );
            let dir = parent.join(name);
            match fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => return Ok(TempDir(dir)),
                // Left by an earlier process with this pid: never reuse a dir.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn is_corrupt(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// One attempt's result.
enum Attempt<T> {
    Done(T, PairSig),
    /// Changed during the copy, or read as corrupt.
    Again {
        corrupt: bool,
    },
}

/// Copy `db` (and its `-wal`) into a fresh dir under `tmp`, open the copy and `read` it. Returns
/// what `read` returned and the pair's signature as it was copied.
pub(crate) fn read_copy<T>(
    fs: &dyn CopyFs,
    db: &Path,
    tmp: &Path,
    mut read: impl FnMut(&Connection) -> rusqlite::Result<T>,
) -> Result<(T, PairSig), CopyError> {
    let mut corrupt = false;
    for _ in 0..=RETRIES {
        match attempt(fs, db, tmp, &mut read)? {
            Attempt::Done(v, sig) => return Ok((v, sig)),
            Attempt::Again { corrupt: c } => corrupt = c,
        }
    }
    Err(CopyError::Torn {
        attempts: RETRIES + 1,
        corrupt,
    })
}

fn attempt<T>(
    fs: &dyn CopyFs,
    db: &Path,
    tmp: &Path,
    read: &mut impl FnMut(&Connection) -> rusqlite::Result<T>,
) -> Result<Attempt<T>, CopyError> {
    let wal = wal_of(db);
    let before = pair_sig(fs, db).map_err(CopyError::Io)?;
    if before.0.is_none() {
        return Err(CopyError::Missing);
    }
    let dir = TempDir::new(tmp).map_err(CopyError::Io)?;
    let copy_db = dir.0.join("x.db");
    if !fs.copy(db, &copy_db).map_err(CopyError::Io)? {
        return Ok(Attempt::Again { corrupt: false });
    }
    if before.1.is_some() && !fs.copy(&wal, &wal_of(&copy_db)).map_err(CopyError::Io)? {
        return Ok(Attempt::Again { corrupt: false });
    }
    let after = pair_sig(fs, db).map_err(CopyError::Io)?;
    if after != before {
        return Ok(Attempt::Again { corrupt: false });
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let out = Connection::open_with_flags(&copy_db, flags).and_then(|c| {
        // The copy is thrown away: don't checkpoint its WAL into it on close.
        c.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        read(&c)
    });
    match out {
        Ok(v) => Ok(Attempt::Done(v, before)),
        Err(e) if is_corrupt(&e) => Ok(Attempt::Again { corrupt: true }),
        Err(e) => Err(CopyError::Sql(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A temp dir for one test, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let d = std::env::temp_dir()
                .join(format!("switchyard-agy-copy-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(d.join("src")).unwrap();
            fs::create_dir_all(d.join("tmp")).unwrap();
            Scratch(d)
        }
        fn db(&self) -> PathBuf {
            self.0.join("src/x.db")
        }
        fn tmp(&self) -> PathBuf {
            self.0.join("tmp")
        }
        fn tmp_is_empty(&self) -> bool {
            fs::read_dir(self.tmp()).unwrap().next().is_none()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_db(path: &Path, rows: i64) {
        let c = Connection::open(path).unwrap();
        c.execute_batch("CREATE TABLE t (n INTEGER);").unwrap();
        for n in 0..rows {
            c.execute("INSERT INTO t VALUES (?1)", [n]).unwrap();
        }
    }

    /// A write that always changes the size (new pages), so the second stat sees it even within
    /// one mtime tick.
    fn grow(path: &Path) {
        let c = Connection::open(path).unwrap();
        c.execute("INSERT INTO t VALUES (zeroblob(8192))", [])
            .unwrap();
    }

    fn count(c: &Connection) -> rusqlite::Result<i64> {
        c.query_row("SELECT count(*) FROM t", [], |r| r.get(0))
    }

    /// The real file system, plus a hook run after each copy, and a log of what was copied.
    struct Hooked<F: Fn(&Path, &Path, u32) + Send + Sync> {
        after_copy: F,
        copies: Mutex<Vec<PathBuf>>,
    }

    impl<F: Fn(&Path, &Path, u32) + Send + Sync> Hooked<F> {
        fn new(after_copy: F) -> Self {
            Hooked {
                after_copy,
                copies: Mutex::new(Vec::new()),
            }
        }
        fn copied(&self) -> Vec<PathBuf> {
            self.copies.lock().unwrap().clone()
        }
    }

    impl<F: Fn(&Path, &Path, u32) + Send + Sync> CopyFs for Hooked<F> {
        fn stat(&self, path: &Path) -> io::Result<Option<FileSig>> {
            RealFs.stat(path)
        }
        fn copy(&self, from: &Path, to: &Path) -> io::Result<bool> {
            let ok = RealFs.copy(from, to)?;
            let n = {
                let mut c = self.copies.lock().unwrap();
                c.push(from.to_path_buf());
                c.iter().filter(|p| *p == from).count() as u32
            };
            (self.after_copy)(from, to, n);
            Ok(ok)
        }
    }

    #[test]
    fn a_quiet_db_is_read_once() {
        let s = Scratch::new("quiet");
        make_db(&s.db(), 3);
        let fs = Hooked::new(|_, _, _| {});
        let (n, sig) = read_copy(&fs, &s.db(), &s.tmp(), count).unwrap();
        assert_eq!(n, 3);
        assert_eq!(sig, pair_sig(&RealFs, &s.db()).unwrap());
        assert_eq!(fs.copied(), [s.db()]);
        assert!(s.tmp_is_empty());
    }

    #[test]
    fn a_change_between_the_stats_is_retried() {
        let s = Scratch::new("change");
        make_db(&s.db(), 3);
        // agy writes during the first two copies: the second stat differs, so both are thrown
        // away; the third copy is quiet.
        let fs = Hooked::new(|from: &Path, _: &Path, n| {
            if n <= 2 {
                grow(from);
            }
        });
        let (n, _) = read_copy(&fs, &s.db(), &s.tmp(), count).unwrap();
        assert_eq!(n, 5);
        assert_eq!(fs.copied().len(), 3);
        assert!(s.tmp_is_empty());
    }

    #[test]
    fn a_db_that_keeps_changing_gives_up_after_three_retries() {
        let s = Scratch::new("busy");
        make_db(&s.db(), 1);
        let fs = Hooked::new(|from: &Path, _: &Path, _| {
            grow(from);
        });
        let err = read_copy(&fs, &s.db(), &s.tmp(), count).unwrap_err();
        assert!(
            matches!(
                err,
                CopyError::Torn {
                    attempts: 4,
                    corrupt: false
                }
            ),
            "{err}"
        );
        assert_eq!(fs.copied().len(), 4);
        assert!(s.tmp_is_empty());
    }

    #[test]
    fn notadb_is_retried_then_given_up() {
        let s = Scratch::new("notadb");
        make_db(&s.db(), 2);
        // The first copy comes out as garbage (a torn copy SQLite can't read).
        let garbage = |_: &Path, to: &Path, n| {
            if n == 1 {
                fs::write(to, vec![0x5a; 8192]).unwrap();
            }
        };
        let fs1 = Hooked::new(garbage);
        let (n, _) = read_copy(&fs1, &s.db(), &s.tmp(), count).unwrap();
        assert_eq!(n, 2);
        assert_eq!(fs1.copied().len(), 2);

        // Every copy garbage: four attempts, then the caller keeps what it had.
        let always = Hooked::new(|_: &Path, to: &Path, _| fs::write(to, vec![0x5a; 8192]).unwrap());
        let err = read_copy(&always, &s.db(), &s.tmp(), count).unwrap_err();
        assert!(
            matches!(
                err,
                CopyError::Torn {
                    attempts: 4,
                    corrupt: true
                }
            ),
            "{err}"
        );
        assert!(s.tmp_is_empty());
    }

    #[test]
    fn the_wal_is_copied_and_the_shm_never() {
        let s = Scratch::new("wal");
        make_db(&s.db(), 1);
        // A writer that keeps its WAL (as agy does while it runs): the new rows are only there.
        let w = Connection::open(s.db()).unwrap();
        w.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        w.execute("INSERT INTO t VALUES (7)", []).unwrap();
        w.execute("INSERT INTO t VALUES (8)", []).unwrap();
        assert!(wal_of(&s.db()).exists());
        let fs = Hooked::new(|_, _, _| {});
        let (n, sig) = read_copy(&fs, &s.db(), &s.tmp(), count).unwrap();
        assert_eq!(n, 3);
        assert!(sig.1.is_some());
        assert_eq!(fs.copied(), [s.db(), wal_of(&s.db())]);
        assert!(s.tmp_is_empty());
        drop(w);
    }

    #[test]
    fn nothing_is_created_next_to_the_source() {
        let s = Scratch::new("clean");
        make_db(&s.db(), 1);
        let before: Vec<_> = fs::read_dir(s.0.join("src")).unwrap().collect();
        read_copy(&RealFs, &s.db(), &s.tmp(), count).unwrap();
        let after: Vec<_> = fs::read_dir(s.0.join("src")).unwrap().collect();
        assert_eq!(before.len(), after.len());
        assert_eq!(after.len(), 1);
    }

    #[test]
    fn a_missing_db_is_missing_and_other_sql_errors_pass_through() {
        let s = Scratch::new("missing");
        let err = read_copy(&RealFs, &s.db(), &s.tmp(), count).unwrap_err();
        assert!(matches!(err, CopyError::Missing), "{err}");
        make_db(&s.db(), 1);
        let err = read_copy(&RealFs, &s.db(), &s.tmp(), |c| {
            c.query_row("SELECT nope FROM t", [], |r| r.get::<_, i64>(0))
        })
        .unwrap_err();
        assert!(matches!(err, CopyError::Sql(_)), "{err}");
        assert!(s.tmp_is_empty());
    }
}
