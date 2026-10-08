//! The Python built-ins ccsession's rules lean on, with their exact semantics: `str.split()` and
//! `str.strip()` whitespace, code-point slicing, `time.strptime` for transcript timestamps and
//! `procStart`, `int(float(v))`, `os.path.normpath`, and `glob`'s listing rules.

use std::fs;
use std::path::{Path, PathBuf};

use super::pyjson::Json;

/// Python `str.isspace()` for one character: Unicode White_Space plus the information separators
/// U+001C..U+001F, which Python counts and Rust doesn't.
pub(crate) fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// `" ".join(text.split())`.
pub(crate) fn collapse(text: &str) -> String {
    text.split(is_py_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `text.strip()`.
pub(crate) fn strip(text: &str) -> &str {
    text.trim_matches(is_py_space)
}

/// ccsession `clip`: whitespace collapsed, then at most `n` code points (`n - 1` and an ellipsis).
/// `None` clips to `""`, as `clip(None)` does.
pub(crate) fn clip(text: Option<&str>, n: usize) -> String {
    let text = collapse(text.unwrap_or(""));
    if text.chars().count() <= n {
        return text;
    }
    let mut out: String = text.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Days since 1970-01-01 of a proleptic Gregorian date (month 1..=12); `day` may run past the
/// month's end, as `calendar.timegm` allows.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468 + d - 1
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// One `_strptime` field (C locale): the whole token between two separators, which is what the
/// full-match regex amounts to here. `one` checks a 1-character token, `pair` a 2-character one.
fn field(tok: &str, one: fn(u8) -> bool, pair: fn(u8, u8) -> bool) -> Option<i64> {
    let good = match tok.as_bytes() {
        [c] => one(*c),
        [a, c] => pair(*a, *c),
        _ => false,
    };
    if good {
        tok.trim_start().parse().ok()
    } else {
        None
    }
}

fn digit(c: u8) -> bool {
    c.is_ascii_digit()
}

fn nonzero(c: u8) -> bool {
    (b'1'..=b'9').contains(&c)
}

/// `1[0-2]|0[1-9]|[1-9]`
fn month(tok: &str) -> Option<i64> {
    field(tok, nonzero, |a, c| {
        (a == b'1' && (b'0'..=b'2').contains(&c)) || (a == b'0' && nonzero(c))
    })
}

/// `3[01]|[12]\d|0[1-9]|[1-9]| [1-9]`
fn day(tok: &str) -> Option<i64> {
    field(tok, nonzero, |a, c| {
        (a == b'3' && (c == b'0' || c == b'1'))
            || ((a == b'1' || a == b'2') && digit(c))
            || ((a == b'0' || a == b' ') && nonzero(c))
    })
}

/// `2[0-3]|[0-1]\d|\d`
fn hour(tok: &str) -> Option<i64> {
    field(tok, digit, |a, c| {
        (a == b'2' && (b'0'..=b'3').contains(&c)) || ((a == b'0' || a == b'1') && digit(c))
    })
}

/// `[0-5]\d|\d`
fn minute(tok: &str) -> Option<i64> {
    field(tok, digit, |a, c| (b'0'..=b'5').contains(&a) && digit(c))
}

/// `6[0-1]|[0-5]\d|\d`
fn second(tok: &str) -> Option<i64> {
    field(tok, digit, |a, c| {
        (a == b'6' && (c == b'0' || c == b'1')) || ((b'0'..=b'5').contains(&a) && digit(c))
    })
}

/// Epoch seconds (UTC) of a validated date and time; `None` for a date `datetime.date` refuses.
fn timegm(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> Option<i64> {
    if y < 1 || d > days_in_month(y, mo) {
        return None;
    }
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s)
}

/// ccsession `iso_ms`: `timegm(strptime(ts[:19], "%Y-%m-%dT%H:%M:%S")) * 1000`. Milliseconds and
/// any offset after the 19th code point are ignored; anything `strptime` refuses is `None`.
pub(crate) fn iso_ms(ts: Option<&str>) -> Option<i64> {
    let ts = ts.filter(|t| !t.is_empty())?;
    let head: String = ts.chars().take(19).collect();
    // %Y is exactly four digits, then '-'.
    let (y, rest) = (head.get(..4)?, head.get(4..)?);
    if !y.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let rest = rest.strip_prefix('-')?;
    let (mo, rest) = rest.split_once('-')?;
    let (d, rest) = rest.split_once(['T', 't'])?;
    let (h, rest) = rest.split_once(':')?;
    let (mi, s) = rest.split_once(':')?;
    timegm(
        y.parse().ok()?,
        month(mo)?,
        day(d)?,
        hour(h)?,
        minute(mi)?,
        second(s)?,
    )
    .map(|secs| secs * 1000)
}

/// `iso_ms` of a JSON value: only a string can be parsed (ccsession would raise on another type).
pub(crate) fn iso_ms_json(v: Option<&Json>) -> Option<i64> {
    iso_ms(v.and_then(Json::as_str))
}

const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];
const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// `time.strptime(" ".join(text.split()), "%a %b %d %H:%M:%S %Y")` read as UTC: the epoch
/// seconds of an asctime `procStart` (macOS). The weekday is checked for spelling only.
pub(crate) fn asctime_secs(text: &str) -> Option<i64> {
    let text = collapse(text);
    let toks: Vec<&str> = text.split(' ').collect();
    let [wd, mon, d, hms, y] = toks.as_slice() else {
        return None;
    };
    let name_ok = |tok: &str, names: &[&str]| {
        let t = tok.to_lowercase();
        names
            .iter()
            .any(|n| t == *n || (t.len() == 3 && n.starts_with(&t)))
    };
    if !name_ok(wd, &WEEKDAYS) {
        return None;
    }
    let t = mon.to_lowercase();
    let mo = MONTHS
        .iter()
        .position(|n| t == *n || (t.len() == 3 && n.starts_with(&t)))? as i64
        + 1;
    // "May" is both the full and short name; any other 3-letter prefix is the abbreviation.
    let (h, rest) = hms.split_once(':')?;
    let (mi, s) = rest.split_once(':')?;
    if y.len() != 4 || !y.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    timegm(
        y.parse().ok()?,
        mo,
        day(d)?,
        hour(h)?,
        minute(mi)?,
        second(s)?,
    )
}

/// ccsession `to_ms`: `int(float(v))`, for an int, a float, a bool or a numeric string; `None`
/// where Python raises TypeError or ValueError (and for infinities, where it raises
/// OverflowError, and values beyond i64).
pub(crate) fn to_ms(v: Option<&Json>) -> Option<i64> {
    let f = match v? {
        Json::Int(i) => return Some(*i),
        Json::Bool(b) => return Some(i64::from(*b)),
        Json::BigInt(s) => s.parse::<f64>().ok()?,
        Json::Float(f) => *f,
        Json::Str(s) => py_float(s)?,
        _ => return None,
    };
    if !f.is_finite() {
        return None;
    }
    let t = f.trunc();
    if t < -9.223_372_036_854_775e18 || t >= 9.223_372_036_854_775e18 {
        return None;
    }
    Some(t as i64)
}

/// Python `float(str)`: surrounding whitespace allowed, underscores only between digits,
/// `inf`/`infinity`/`nan` in any case with an optional sign.
fn py_float(s: &str) -> Option<f64> {
    let s = strip(s);
    if s.is_empty() || !s.is_ascii() {
        return None;
    }
    let b = s.as_bytes();
    let mut clean = String::with_capacity(s.len());
    for (i, &c) in b.iter().enumerate() {
        if c == b'_' {
            let ok =
                i > 0 && b[i - 1].is_ascii_digit() && b.get(i + 1).is_some_and(u8::is_ascii_digit);
            if !ok {
                return None;
            }
            continue;
        }
        clean.push(c as char);
    }
    let body = clean.trim_start_matches(['+', '-']);
    let lower = body.to_ascii_lowercase();
    if matches!(lower.as_str(), "inf" | "infinity" | "nan") {
        if clean.len() - body.len() > 1 {
            return None;
        }
        return clean.parse().ok();
    }
    // Rust accepts the same decimal forms ("1.", ".5", "1e5") and nothing Python refuses here,
    // once words and underscores are dealt with.
    if !body
        .bytes()
        .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return None;
    }
    clean.parse().ok()
}

/// `os.path.normpath` (posix).
pub(crate) fn normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let mut initial = usize::from(path.starts_with('/'));
    if path.starts_with("//") && !path.starts_with("///") {
        initial = 2;
    }
    let mut parts: Vec<&str> = Vec::new();
    for comp in path.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp != ".." || (initial == 0 && parts.is_empty()) || parts.last() == Some(&"..") {
            parts.push(comp);
        } else if !parts.is_empty() {
            parts.pop();
        }
    }
    let out = format!("{}{}", "/".repeat(initial), parts.join("/"));
    if out.is_empty() { ".".into() } else { out }
}

/// `os.path.basename`.
pub(crate) fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A path as text, as ccsession holds it.
pub(crate) fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// The names in `dir` that `glob` lists for a one-component pattern `<prefix>*<suffix>`: hidden
/// names (leading `.`) left out, `dirs_only` for a component with more pattern after it. Sorted
/// (Python's glob returns directory order, which no port can reproduce; sorting makes the
/// remaining order-dependent rules, like duplicate ids, deterministic).
///
/// Python's glob reads an unlistable dir as empty. Here only a missing dir (or a non-dir) is
/// empty: a dir that can't be listed, or an entry that can't be checked, goes to `failed`, so the
/// caller can keep what it had under it rather than take it as gone.
pub(crate) fn glob1(
    dir: &Path,
    prefix: &str,
    suffix: &str,
    dirs_only: bool,
    failed: &mut Vec<PathBuf>,
) -> Vec<PathBuf> {
    let absent = |e: &std::io::Error| {
        matches!(
            e.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        )
    };
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            if !absent(&e) {
                failed.push(dir.to_path_buf());
            }
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for e in rd {
        let Ok(e) = e else {
            failed.push(dir.to_path_buf());
            continue;
        };
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        let hit = !name.starts_with('.')
            && name.len() >= prefix.len() + suffix.len()
            && name.starts_with(prefix)
            && name.ends_with(suffix);
        if !hit {
            continue;
        }
        let p = e.path();
        if dirs_only {
            match fs::metadata(&p) {
                Ok(md) if md.is_dir() => {}
                Ok(_) => continue,
                Err(err) => {
                    if !absent(&err) {
                        failed.push(p);
                    }
                    continue;
                }
            }
        }
        out.push(p);
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_is_pythons() {
        assert_eq!(
            collapse("a\u{a0}b\u{3000}c\u{1c}d\u{1f}e\u{2028}f\u{200b}g"),
            "a b c d e f\u{200b}g"
        );
        assert_eq!(collapse(" \t\n "), "");
        assert_eq!(strip("\u{1d} x \u{85}"), "x");
    }

    #[test]
    fn clip_counts_code_points() {
        assert_eq!(clip(Some(&"é".repeat(300)), 280).chars().count(), 280);
        assert!(clip(Some(&"🌱".repeat(281)), 280).ends_with("🌱…"));
        assert_eq!(clip(Some(&"x".repeat(280)), 280), "x".repeat(280));
        assert_eq!(clip(None, 280), "");
        assert_eq!(clip(Some("  a \n b "), 120), "a b");
    }

    #[test]
    fn iso_ms_follows_strptime() {
        let base = 1_790_856_000_000; // 2026-10-01T12:00:00Z
        assert_eq!(iso_ms(Some("2026-10-01T12:00:00.000Z")), Some(base));
        assert_eq!(iso_ms(Some("2026-10-01T12:00:00.999Z")), Some(base));
        assert_eq!(
            iso_ms(Some("2026-10-01T14:00:00+02:00")),
            Some(base + 7_200_000)
        );
        assert_eq!(iso_ms(Some("2026-10-01t12:00:00")), Some(base));
        assert_eq!(iso_ms(Some("2026-10-01T12:00:60")), Some(base + 60_000));
        assert_eq!(iso_ms(Some("2026-13-45T99:99:99Z")), None);
        assert_eq!(iso_ms(Some("2026-02-30T00:00:00Z")), None);
        assert_eq!(
            iso_ms(Some("2024-02-29T00:00:00Z")),
            Some(1_709_164_800_000)
        );
        assert_eq!(iso_ms(Some("not a time")), None);
        assert_eq!(iso_ms(Some("2026-10-01")), None);
        assert_eq!(iso_ms(Some("0000-01-01T00:00:00")), None);
        assert_eq!(iso_ms(Some("2026-1-1T1:2:3")), Some(1_767_229_323_000));
        assert_eq!(iso_ms(Some("2026-10- 1T12:00:00")), Some(base));
        assert_eq!(iso_ms(Some("2026-10-01T12:00:00Z")), Some(base));
        assert_eq!(iso_ms(None), None);
        assert_eq!(iso_ms(Some("")), None);
    }

    #[test]
    fn asctime_parses_as_utc() {
        assert_eq!(
            asctime_secs("Thu Oct  1 12:00:00 2026"),
            Some(1_790_856_000)
        );
        assert_eq!(
            asctime_secs("thursday OCTOBER 01 12:00:00 2026"),
            Some(1_790_856_000)
        );
        assert_eq!(asctime_secs("Mon Jan  1 00:00:00 2001"), Some(978_307_200));
        assert_eq!(asctime_secs("Xyz Oct 1 12:00:00 2026"), None);
        assert_eq!(asctime_secs("Thu Oct 1 12:00 2026"), None);
        assert_eq!(asctime_secs("Thu Feb 30 12:00:00 2026"), None);
        assert_eq!(asctime_secs("12345"), None);
    }

    #[test]
    fn to_ms_is_int_of_float() {
        let j = |t: &str| super::super::pyjson::loads(t).unwrap();
        assert_eq!(to_ms(Some(&j("1790856062000.9"))), Some(1_790_856_062_000));
        assert_eq!(
            to_ms(Some(&j("\"1790856061000\""))),
            Some(1_790_856_061_000)
        );
        assert_eq!(to_ms(Some(&j("\" 1_000 \""))), Some(1000));
        assert_eq!(to_ms(Some(&j("\"1e3\""))), Some(1000));
        assert_eq!(to_ms(Some(&j("\"-2.7\""))), Some(-2));
        assert_eq!(to_ms(Some(&j("true"))), Some(1));
        for bad in [
            "null", "\"x\"", "\"nan\"", "\"inf\"", "[]", "{}", "\"1__0\"", "\"_1\"",
        ] {
            assert_eq!(to_ms(Some(&j(bad))), None, "{bad}");
        }
        assert_eq!(to_ms(None), None);
    }

    #[test]
    fn normpath_is_posixpath() {
        for (a, b) in [
            ("", "."),
            ("/", "/"),
            ("//", "//"),
            ("///", "/"),
            ("/a/b/", "/a/b"),
            ("/a/./b/../c", "/a/c"),
            ("a/../..", ".."),
            ("/..", "/"),
            ("//a//b", "//a/b"),
            ("x/", "x"),
        ] {
            assert_eq!(normpath(a), b, "{a}");
        }
    }
}
