//! Python's `json.loads` and `json.dumps` (defaults), as ccsession uses them.
//!
//! serde_json differs from Python in ways the reader can see: object keys come back sorted (the
//! mentions rule matches paths in `json.dumps(tool_use.input)`, so key order decides ties), and it
//! refuses `NaN`/`Infinity`, which Python reads. This parser keeps keys in source order (a
//! duplicate key keeps its first position and takes the last value, as a Python dict does) and
//! accepts what CPython's scanner accepts. `dumps` writes `ensure_ascii`, `", "` / `": "`
//! separators and Python's float repr.
//!
//! Differences left: a lone surrogate escape (`"\ud800"`) becomes U+FFFD (Rust strings can't hold
//! one); nesting deeper than `MAX_DEPTH` is an error (Python raises `RecursionError` near 1000,
//! which ccsession doesn't catch).

use std::fmt::Write as _;

const MAX_DEPTH: usize = 512;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    /// An integer beyond i64, as its decimal text (Python ints are unbounded).
    BigInt(String),
    Float(f64),
    Str(String),
    Arr(Vec<Json>),
    /// Keys in source order, each once.
    Obj(Vec<(String, Json)>),
}

impl Json {
    /// `d.get(key)` on an object; `None` for a missing key or a non-object.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn is_obj(&self) -> bool {
        matches!(self, Json::Obj(_))
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Python truthiness.
    pub fn truthy(&self) -> bool {
        match self {
            Json::Null => false,
            Json::Bool(b) => *b,
            Json::Int(i) => *i != 0,
            Json::BigInt(_) => true,
            Json::Float(f) => *f != 0.0,
            Json::Str(s) => !s.is_empty(),
            Json::Arr(a) => !a.is_empty(),
            Json::Obj(o) => !o.is_empty(),
        }
    }
}

/// `d.get(key)` where `d` may be absent.
pub(crate) fn get<'a>(d: Option<&'a Json>, key: &str) -> Option<&'a Json> {
    d.and_then(|d| d.get(key))
}

/// `d.get(key)` as a string, `None` when missing or not a string.
pub(crate) fn get_str<'a>(d: Option<&'a Json>, key: &str) -> Option<&'a str> {
    get(d, key).and_then(Json::as_str)
}

/// `d.get(key)` as a non-empty string (truthy string).
pub(crate) fn get_text<'a>(d: Option<&'a Json>, key: &str) -> Option<&'a str> {
    get_str(d, key).filter(|s| !s.is_empty())
}

/// `bool(d.get(key))`.
pub(crate) fn get_truthy(d: Option<&Json>, key: &str) -> bool {
    get(d, key).is_some_and(Json::truthy)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseError;

/// `json.loads(text)`.
pub fn loads(text: &str) -> Result<Json, ParseError> {
    loads_wanted(text, Want::All)
}

/// Which parts of a value to keep. Everything is still parsed and validated exactly as `loads`
/// does (a line `json.loads` refuses is refused here too); only what `want` leaves out isn't
/// built. For reading transcript lines, whose bulk (tool results, file contents) the reader never
/// looks at.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Want {
    /// The whole value.
    All,
    /// An object: only these keys, each kept as its `Want` says; other keys are dropped (so they
    /// read as missing). Any other value: the whole value.
    Keys(&'static [(&'static str, Want)]),
    /// An array: each element as this `Want`. Any other value: the whole value.
    Each(&'static Want),
}

/// Text that makes the parser panic, in unit tests only: how they reach the provider's panic
/// containment.
#[cfg(test)]
pub(crate) const TEST_PANIC: &str = "switchyard-test-panic";

/// `json.loads(text)`, keeping only what `want` asks for.
pub(crate) fn loads_wanted(text: &str, want: Want) -> Result<Json, ParseError> {
    #[cfg(test)]
    if text.contains(TEST_PANIC) {
        panic!("a test panic in the parser");
    }
    if text.starts_with('\u{feff}') {
        return Err(ParseError); // "Unexpected UTF-8 BOM"
    }
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
        depth: 0,
    };
    p.ws();
    let v = p.value(want)?;
    p.ws();
    if p.i != p.s.len() {
        return Err(ParseError); // "Extra data"
    }
    Ok(v)
}

/// The length of the run of string bytes that need no attention: up to a quote, a backslash or a
/// control character.
fn plain_run(s: &[u8]) -> usize {
    let mut i = 0;
    while let Some(&b) = s.get(i) {
        if b == b'"' || b == b'\\' || b < 0x20 {
            break;
        }
        i += 1;
    }
    i
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    depth: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.s.get(self.i) {
            self.i += 1;
        }
    }

    fn eat(&mut self, lit: &str) -> bool {
        if self.s[self.i..].starts_with(lit.as_bytes()) {
            self.i += lit.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self, want: Want) -> Result<Json, ParseError> {
        match self.s.get(self.i) {
            Some(b'{') => {
                self.enter()?;
                let v = self.object(want);
                self.depth -= 1;
                v
            }
            Some(b'[') => {
                self.enter()?;
                let v = self.array(want);
                self.depth -= 1;
                v
            }
            Some(b'"') => {
                self.i += 1;
                self.string().map(Json::Str)
            }
            Some(b'n') if self.eat("null") => Ok(Json::Null),
            Some(b't') if self.eat("true") => Ok(Json::Bool(true)),
            Some(b'f') if self.eat("false") => Ok(Json::Bool(false)),
            Some(b'N') if self.eat("NaN") => Ok(Json::Float(f64::NAN)),
            Some(b'I') if self.eat("Infinity") => Ok(Json::Float(f64::INFINITY)),
            Some(b'-') if self.s[self.i..].starts_with(b"-Infinity") => {
                self.i += "-Infinity".len();
                Ok(Json::Float(f64::NEG_INFINITY))
            }
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(ParseError),
        }
    }

    /// One level deeper (the caller steps back out); too deep is an error.
    fn enter(&mut self) -> Result<(), ParseError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(ParseError);
        }
        Ok(())
    }

    /// `value` without building it: the same grammar, the same errors.
    fn skip(&mut self) -> Result<(), ParseError> {
        match self.s.get(self.i) {
            Some(b'{') => {
                self.enter()?;
                self.skip_seq(b'}', true)?;
                self.depth -= 1;
                Ok(())
            }
            Some(b'[') => {
                self.enter()?;
                self.skip_seq(b']', false)?;
                self.depth -= 1;
                Ok(())
            }
            Some(b'"') => {
                self.i += 1;
                self.skip_string()
            }
            Some(b'n') if self.eat("null") => Ok(()),
            Some(b't') if self.eat("true") => Ok(()),
            Some(b'f') if self.eat("false") => Ok(()),
            Some(b'N') if self.eat("NaN") => Ok(()),
            Some(b'I') if self.eat("Infinity") => Ok(()),
            Some(b'-') if self.eat("-Infinity") => Ok(()),
            Some(b'-' | b'0'..=b'9') => self.number_end().map(|_| ()),
            _ => Err(ParseError),
        }
    }

    /// The members of an object (`"key": value`) or the elements of an array, skipped.
    fn skip_seq(&mut self, close: u8, keyed: bool) -> Result<(), ParseError> {
        self.i += 1; // { or [
        self.ws();
        if self.s.get(self.i) == Some(&close) {
            self.i += 1;
            return Ok(());
        }
        loop {
            if keyed {
                if self.s.get(self.i) != Some(&b'"') {
                    return Err(ParseError);
                }
                self.i += 1;
                self.skip_string()?;
                self.ws();
                if self.s.get(self.i) != Some(&b':') {
                    return Err(ParseError);
                }
                self.i += 1;
                self.ws();
            }
            self.skip()?;
            self.ws();
            match self.s.get(self.i) {
                Some(b',') => {
                    self.i += 1;
                    self.ws();
                }
                Some(&b) if b == close => {
                    self.i += 1;
                    return Ok(());
                }
                _ => return Err(ParseError),
            }
        }
    }

    /// `string` without building it: after the opening quote, the same checks.
    fn skip_string(&mut self) -> Result<(), ParseError> {
        loop {
            self.i += plain_run(&self.s[self.i..]);
            match self.s.get(self.i) {
                Some(b'"') => {
                    self.i += 1;
                    return Ok(());
                }
                Some(b'\\') => {
                    self.i += 1;
                    let c = *self.s.get(self.i).ok_or(ParseError)?;
                    self.i += 1;
                    match c {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                        // A low surrogate after a high one is the next escape, checked the same.
                        b'u' => {
                            self.hex4()?;
                        }
                        _ => return Err(ParseError),
                    }
                }
                _ => return Err(ParseError),
            }
        }
    }

    fn object(&mut self, want: Want) -> Result<Json, ParseError> {
        self.i += 1; // {
        let mut out: Vec<(String, Json)> = Vec::new();
        let mut index: Option<std::collections::HashMap<String, usize>> = None;
        self.ws();
        if self.s.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Ok(Json::Obj(out));
        }
        loop {
            if self.s.get(self.i) != Some(&b'"') {
                return Err(ParseError);
            }
            self.i += 1;
            let key = self.string()?;
            self.ws();
            if self.s.get(self.i) != Some(&b':') {
                return Err(ParseError);
            }
            self.i += 1;
            self.ws();
            let member = match want {
                Want::Keys(keys) => keys.iter().find(|(k, _)| *k == key).map(|(_, w)| *w),
                Want::All | Want::Each(_) => Some(Want::All),
            };
            let Some(member) = member else {
                self.skip()?;
                self.ws();
                match self.s.get(self.i) {
                    Some(b',') => {
                        self.i += 1;
                        self.ws();
                        continue;
                    }
                    Some(b'}') => {
                        self.i += 1;
                        return Ok(Json::Obj(out));
                    }
                    _ => return Err(ParseError),
                }
            };
            let v = self.value(member)?;
            // A Python dict: a repeated key keeps its first position and takes the last value.
            let at = match &index {
                Some(ix) => ix.get(&key).copied(),
                None => out.iter().position(|(k, _)| *k == key),
            };
            match at {
                Some(j) => out[j].1 = v,
                None => {
                    if let Some(ix) = index.as_mut() {
                        ix.insert(key.clone(), out.len());
                    }
                    out.push((key, v));
                    if index.is_none() && out.len() > 32 {
                        index = Some(
                            out.iter()
                                .enumerate()
                                .map(|(j, (k, _))| (k.clone(), j))
                                .collect(),
                        );
                    }
                }
            }
            self.ws();
            match self.s.get(self.i) {
                Some(b',') => {
                    self.i += 1;
                    self.ws();
                }
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Json::Obj(out));
                }
                _ => return Err(ParseError),
            }
        }
    }

    fn array(&mut self, want: Want) -> Result<Json, ParseError> {
        let elem = match want {
            Want::Each(w) => *w,
            Want::All | Want::Keys(_) => Want::All,
        };
        self.i += 1; // [
        let mut out = Vec::new();
        self.ws();
        if self.s.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(Json::Arr(out));
        }
        loop {
            out.push(self.value(elem)?);
            self.ws();
            match self.s.get(self.i) {
                Some(b',') => {
                    self.i += 1;
                    self.ws();
                }
                Some(b']') => {
                    self.i += 1;
                    return Ok(Json::Arr(out));
                }
                _ => return Err(ParseError),
            }
        }
    }

    /// After the opening quote. Strict, as Python's default: raw control characters are refused.
    fn string(&mut self) -> Result<String, ParseError> {
        let mut out = String::new();
        loop {
            let start = self.i;
            self.i += plain_run(&self.s[self.i..]);
            // The input is a &str, and the run stops only at ASCII bytes: a char boundary.
            out.push_str(std::str::from_utf8(&self.s[start..self.i]).map_err(|_| ParseError)?);
            match self.s.get(self.i) {
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.i += 1;
                    let c = *self.s.get(self.i).ok_or(ParseError)?;
                    self.i += 1;
                    match c {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            let ch = if (0xd800..0xdc00).contains(&hi)
                                && self.s[self.i..].starts_with(b"\\u")
                            {
                                let save = self.i;
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xdc00..0xe000).contains(&lo) {
                                    char::from_u32(0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00))
                                } else {
                                    self.i = save;
                                    None
                                }
                            } else {
                                char::from_u32(hi)
                            };
                            out.push(ch.unwrap_or('\u{fffd}'));
                        }
                        _ => return Err(ParseError),
                    }
                }
                _ => return Err(ParseError), // control character or end of input
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        let h = self.s.get(self.i..self.i + 4).ok_or(ParseError)?;
        let h = std::str::from_utf8(h).map_err(|_| ParseError)?;
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ParseError);
        }
        self.i += 4;
        u32::from_str_radix(h, 16).map_err(|_| ParseError)
    }

    /// `-?(0|[1-9]\d*)(\.\d+)?([eE][-+]?\d+)?`; an integer when there is neither part.
    fn number(&mut self) -> Result<Json, ParseError> {
        let start = self.i;
        let float = self.number_end()?;
        let text = std::str::from_utf8(&self.s[start..self.i]).map_err(|_| ParseError)?;
        if float {
            return text.parse::<f64>().map(Json::Float).map_err(|_| ParseError);
        }
        Ok(match text.parse::<i64>() {
            Ok(i) => Json::Int(i),
            Err(_) => Json::BigInt(text.to_owned()),
        })
    }

    /// Past a number's text (the grammar above); whether it has a fraction or exponent. Any text
    /// that matches converts (an f64 overflows to infinity, an int beyond i64 is a `BigInt`).
    fn number_end(&mut self) -> Result<bool, ParseError> {
        let digits = |p: &mut Self| {
            let d = p.i;
            while p.s.get(p.i).is_some_and(u8::is_ascii_digit) {
                p.i += 1;
            }
            p.i - d
        };
        if self.s.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        match self.s.get(self.i) {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                digits(self);
            }
            _ => return Err(ParseError),
        }
        let mut float = false;
        if self.s.get(self.i) == Some(&b'.')
            && self.s.get(self.i + 1).is_some_and(u8::is_ascii_digit)
        {
            self.i += 1;
            digits(self);
            float = true;
        }
        if let Some(b'e' | b'E') = self.s.get(self.i) {
            let save = self.i;
            self.i += 1;
            if let Some(b'+' | b'-') = self.s.get(self.i) {
                self.i += 1;
            }
            if digits(self) == 0 {
                self.i = save;
            } else {
                float = true;
            }
        }
        Ok(float)
    }
}

/// `json.dumps(v)` with Python's defaults.
pub fn dumps(v: &Json) -> String {
    let mut out = String::new();
    dump(v, &mut out);
    out
}

fn dump(v: &Json, out: &mut String) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Json::BigInt(s) => out.push_str(s),
        Json::Float(f) => out.push_str(&float_repr(*f)),
        Json::Str(s) => dump_str(s, out),
        Json::Arr(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                dump(x, out);
            }
            out.push(']');
        }
        Json::Obj(o) => {
            out.push('{');
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                dump_str(k, out);
                out.push_str(": ");
                dump(x, out);
            }
            out.push('}');
        }
    }
}

/// `ensure_ascii` string: printable ASCII as is, everything else escaped (astral characters as
/// surrogate pairs), lowercase hex.
fn dump_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
}

/// Python's `float.__repr__` as `json.dumps` writes it (`NaN`, `Infinity`, `-Infinity`).
pub(crate) fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    // Rust's `{:e}` is the shortest round-trip digit string, as Python's repr.
    let sci = format!("{:e}", f.abs());
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    let sign = if f < 0.0 { "-" } else { "" };
    if !(-4..16).contains(&exp) {
        let (first, rest) = digits.split_at(1);
        let frac = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        let esign = if exp < 0 { '-' } else { '+' };
        return format!("{sign}{first}{frac}e{esign}{:02}", exp.abs());
    }
    let decpt = exp + 1; // digits before the point
    let n = digits.len() as i32;
    let body = if decpt <= 0 {
        format!("0.{}{digits}", "0".repeat((-decpt) as usize))
    } else if decpt >= n {
        format!("{digits}{}.0", "0".repeat((decpt - n) as usize))
    } else {
        let (a, b) = digits.split_at(decpt as usize);
        format!("{a}.{b}")
    };
    format!("{sign}{body}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(text: &str) -> String {
        dumps(&loads(text).unwrap())
    }

    #[test]
    fn dumps_matches_python_defaults() {
        assert_eq!(
            rt(r#"{"b":1,"a":[true,false,null],"c":{"x":"y"}}"#),
            r#"{"b": 1, "a": [true, false, null], "c": {"x": "y"}}"#
        );
        assert_eq!(
            rt(r#""é🌱\u0001\u007f/\"\\""#),
            r#""\u00e9\ud83c\udf31\u0001\u007f/\"\\""#
        );
        assert_eq!(rt("[]"), "[]");
        assert_eq!(rt("{}"), "{}");
        assert_eq!(rt(r#""\n\r\t\b\f""#), r#""\n\r\t\b\f""#);
    }

    #[test]
    fn duplicate_keys_keep_first_position_and_last_value() {
        assert_eq!(rt(r#"{"a":1,"b":2,"a":3}"#), r#"{"a": 3, "b": 2}"#);
        let many: Vec<String> = (0..40).map(|i| format!("\"k{i}\":{i}")).collect();
        let text = format!("{{{},\"k3\":99}}", many.join(","));
        let v = loads(&text).unwrap();
        assert_eq!(v.get("k3"), Some(&Json::Int(99)));
        let Json::Obj(o) = v else { panic!() };
        assert_eq!(o.len(), 40);
        assert_eq!(o[3].0, "k3");
    }

    #[test]
    fn numbers_follow_python() {
        assert_eq!(
            rt("[1.0, 1e16, 1e15, 0.0001, 1e-5, -0, -0.0, 1.5e300, 1E400]"),
            "[1.0, 1e+16, 1000000000000000.0, 0.0001, 1e-05, 0, -0.0, 1.5e+300, Infinity]"
        );
        assert_eq!(
            rt("123456789012345678901234567890"),
            "123456789012345678901234567890"
        );
        assert_eq!(
            rt("[NaN, Infinity, -Infinity]"),
            "[NaN, Infinity, -Infinity]"
        );
        assert_eq!(float_repr(0.1), "0.1");
        assert_eq!(float_repr(123.456), "123.456");
        assert_eq!(float_repr(-2.5e-7), "-2.5e-07");
        assert_eq!(float_repr(1790856062000.9), "1790856062000.9");
    }

    #[test]
    fn python_rejects_what_this_rejects() {
        for bad in [
            "",
            "01",
            "1.",
            ".5",
            "[1,]",
            "{\"a\":1,}",
            "\"a\nb\"",
            "\u{feff}{}",
            "{} x",
            "nul",
            "\"\\x\"",
            "\"\\u12\"",
            "-",
            "1e",
            "+1",
            "{'a':1}",
        ] {
            assert!(loads(bad).is_err(), "{bad:?}");
        }
        assert!(loads(" \t\n{} \r\n").is_ok());
        let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert!(loads(&deep).is_err());
    }

    const INNER: Want = Want::Keys(&[("k", Want::All)]);
    const WANT: Want = Want::Keys(&[
        ("keep", Want::All),
        ("obj", INNER),
        ("arr", Want::Each(&INNER)),
    ]);

    #[test]
    fn wanted_parts_are_kept_and_the_rest_validated_the_same() {
        let v = loads_wanted(
            r#"{"drop": {"x": [1, "\u00e9\ud83c\udf31", null]}, "keep": [1, {"a": 2}],
                "obj": {"k": "v", "big": "zzz"}, "arr": [{"k": 1, "j": 2}, 3, "s"],
                "keep": "last"}"#,
            WANT,
        )
        .unwrap();
        assert_eq!(
            dumps(&v),
            r#"{"keep": "last", "obj": {"k": "v"}, "arr": [{"k": 1}, 3, "s"]}"#
        );
        // A value json.loads refuses makes the whole line fail, wherever it sits.
        for bad in [
            "01",
            "1.",
            ".5",
            "[1,]",
            "{\"a\":1,}",
            "\"a\nb\"",
            "nul",
            "\"\\x\"",
            "\"\\u12\"",
            "\"\\ud800\\uzzzz\"",
            "-",
            "+1",
            "{'a':1}",
            "{\"a\" 1}",
            "[1 2]",
            "\"open",
        ] {
            for at in ["drop", "keep", "obj", "arr"] {
                let text = format!("{{\"{at}\": {bad}}}");
                assert!(loads(&text).is_err(), "{text:?}");
                assert!(loads_wanted(&text, WANT).is_err(), "{text:?}");
            }
        }
        for good in [
            "-0.5e+3",
            "NaN",
            "-Infinity",
            "123456789012345678901234567890",
            "\"\\ud800\"",
            "\"\\ud800\\u0041\"",
            "{\"a\": [{}, []]}",
            "\"\\/\\b\\f\\n\\r\\t\\\"\\\\\"",
        ] {
            let text = format!("{{\"drop\": {good}}}");
            assert!(loads_wanted(&text, WANT).is_ok(), "{text:?}");
        }
        let deep = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(loads_wanted(&format!("{{\"drop\": {deep}}}"), WANT).is_err());
        assert!(loads(&format!("{{\"drop\": {deep}}}")).is_err());
        let ok = format!("{}{}", "[".repeat(MAX_DEPTH - 1), "]".repeat(MAX_DEPTH - 1));
        assert!(loads_wanted(&format!("{{\"drop\": {ok}}}"), WANT).is_ok());
        assert!(loads(&format!("{{\"drop\": {ok}}}")).is_ok());
    }

    #[test]
    fn surrogates() {
        assert_eq!(loads(r#""\ud83c\udf31""#).unwrap(), Json::Str("🌱".into()));
        assert_eq!(
            loads(r#""\ud83cx""#).unwrap(),
            Json::Str("\u{fffd}x".into())
        );
        assert_eq!(loads(r#""\udf31""#).unwrap(), Json::Str("\u{fffd}".into()));
        assert_eq!(
            loads(r#""\ud83c\u0041""#).unwrap(),
            Json::Str("\u{fffd}A".into())
        );
    }

    #[test]
    fn truthiness() {
        for (t, want) in [
            ("null", false),
            ("0", false),
            ("0.0", false),
            ("\"\"", false),
            ("[]", false),
            ("{}", false),
            ("false", false),
            ("1", true),
            ("NaN", true),
            ("\"x\"", true),
            ("[0]", true),
        ] {
            assert_eq!(loads(t).unwrap().truthy(), want, "{t}");
        }
    }
}
