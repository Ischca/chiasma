use std::collections::BTreeMap;
use std::fmt::Write as _;

const MAX_JSON_DEPTH: usize = 128;
const MAX_SAFE_INT_U64: u64 = 9_007_199_254_740_991;
const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

/// Lightweight, zero-dependency JSON value representation for parsing NDJSON (`stream-json`),
/// JSON-RPC 2.0 (`codex app-server`), MCP requests, and `gh` CLI JSON outputs.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    Uint(u64),
    Int(i64),
    Str(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

/// Fluent builder for constructing JSON objects without manual string-escaping boilerplate.
#[derive(Debug, Default, Clone)]
pub struct JsonObjectBuilder {
    map: BTreeMap<String, JsonValue>,
}

impl JsonObjectBuilder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn str(mut self, key: &str, val: &str) -> Self {
        self.map.insert(key.to_string(), JsonValue::Str(val.to_string()));
        self
    }

    #[must_use]
    pub fn num_u64(mut self, key: &str, val: u64) -> Self {
        self.map.insert(key.to_string(), JsonValue::Uint(val));
        self
    }

    #[must_use]
    pub fn num_i64(mut self, key: &str, val: i64) -> Self {
        self.map.insert(key.to_string(), JsonValue::Int(val));
        self
    }

    #[must_use]
    pub fn bool_val(mut self, key: &str, val: bool) -> Self {
        self.map.insert(key.to_string(), JsonValue::Bool(val));
        self
    }

    #[must_use]
    pub fn val(mut self, key: &str, val: JsonValue) -> Self {
        self.map.insert(key.to_string(), val);
        self
    }

    #[must_use]
    pub fn build(self) -> JsonValue {
        JsonValue::Object(self.map)
    }

    #[must_use]
    pub fn build_string(self) -> String {
        self.build().to_json_string()
    }
}

impl JsonValue {
    pub fn parse(input: &str) -> Result<Self, String> {
        let bytes = input.as_bytes();
        let mut pos = 0;
        skip_ws(bytes, &mut pos);
        let val = parse_value(input, bytes, &mut pos, 0)?;
        skip_ws(bytes, &mut pos);
        if pos < bytes.len() {
            return Err(format!("trailing characters at {}", pos));
        }
        Ok(val)
    }

    pub fn parse_prefix(input: &str) -> Result<Self, String> {
        let bytes = input.as_bytes();
        let mut pos = 0;
        parse_value(input, bytes, &mut pos, 0)
    }

    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(map) => map.get(key),
            _ => None,
        }
    }

    pub fn pointer(&self, path: &str) -> Option<&JsonValue> {
        let mut cur = self;
        for seg in path.split('/').filter(|s| !s.is_empty()) {
            let unescaped = seg.replace("~1", "/").replace("~0", "~");
            match cur {
                JsonValue::Object(map) => {
                    cur = map.get(&unescaped)?;
                }
                JsonValue::Array(arr) => {
                    let idx = unescaped.parse::<usize>().ok()?;
                    cur = arr.get(idx)?;
                }
                _ => return None,
            }
        }
        Some(cur)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            JsonValue::Uint(u) => Some(*u),
            JsonValue::Int(i) if *i >= 0 => Some(*i as u64),
            // 2^64 == 18446744073709551616.0; `u64::MAX as f64` rounds up to 2^64.
            JsonValue::Number(n)
                if n.is_finite()
                    && *n >= 0.0
                    && *n < 18446744073709551616.0
                    && n.fract() == 0.0 =>
            {
                Some(*n as u64)
            }
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonValue::Int(i) => Some(*i),
            JsonValue::Uint(u) if *u <= i64::MAX as u64 => Some(*u as i64),
            // -2^63 is exact in f64; `i64::MAX as f64` rounds up to 2^63 (9223372036854775808.0).
            JsonValue::Number(n)
                if n.is_finite()
                    && *n >= -9223372036854775808.0
                    && *n < 9223372036854775808.0
                    && n.fract() == 0.0 =>
            {
                Some(*n as i64)
            }
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsonValue::Number(n) if n.is_finite() => Some(*n),
            JsonValue::Uint(u) => Some(*u as f64),
            JsonValue::Int(i) => Some(*i as f64),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(arr) => Some(arr.as_slice()),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_object_mut(&mut self) -> Option<&mut BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn write_json_to(&self, out: &mut String) {
        match self {
            JsonValue::Null => out.push_str("null"),
            JsonValue::Bool(true) => out.push_str("true"),
            JsonValue::Bool(false) => out.push_str("false"),
            JsonValue::Number(n) => {
                if !n.is_finite() {
                    out.push_str("null");
                } else if *n == 0.0 {
                    out.push('0');
                } else if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0 {
                    let _ = write!(out, "{:.0}", n);
                } else {
                    let _ = write!(out, "{}", n);
                }
            }
            JsonValue::Uint(u) => {
                let _ = write!(out, "{}", u);
            }
            JsonValue::Int(i) => {
                let _ = write!(out, "{}", i);
            }
            JsonValue::Str(s) => {
                out.push('"');
                escape_json_str_to(s, out);
                out.push('"');
            }
            JsonValue::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_json_to(out);
                }
                out.push(']');
            }
            JsonValue::Object(map) => {
                out.push('{');
                for (i, (k, v)) in map.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push('"');
                    escape_json_str_to(k, out);
                    out.push_str("\":");
                    v.write_json_to(out);
                }
                out.push('}');
            }
        }
    }

    pub fn estimated_json_len(&self) -> usize {
        self.estimated_json_len_bounded(0)
    }

    fn estimated_json_len_bounded(&self, depth: usize) -> usize {
        if depth >= 16 {
            return 32;
        }
        match self {
            JsonValue::Null => 4,
            JsonValue::Bool(true) => 4,
            JsonValue::Bool(false) => 5,
            JsonValue::Number(_) | JsonValue::Uint(_) | JsonValue::Int(_) => 12,
            JsonValue::Str(s) => s.len() + 2,
            JsonValue::Array(items) => {
                let mut total = 2 + items.len();
                for item in items {
                    total += item.estimated_json_len_bounded(depth + 1);
                }
                total
            }
            JsonValue::Object(map) => {
                let mut total = 2 + map.len() * 2;
                for (k, v) in map {
                    total += k.len() + 3 + v.estimated_json_len_bounded(depth + 1);
                }
                total
            }
        }
    }

    pub fn to_json_string(&self) -> String {
        let mut out = String::with_capacity(self.estimated_json_len());
        self.write_json_to(&mut out);
        out
    }
}

pub fn escape_json_str_to(s: &str, out: &mut String) {
    let bytes = s.as_bytes();
    let mut chunk_start = 0;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let esc = match b {
            b'"' => Some("\\\""),
            b'\\' => Some("\\\\"),
            0x08 => Some("\\b"),
            0x0C => Some("\\f"),
            b'\n' => Some("\\n"),
            b'\r' => Some("\\r"),
            b'\t' => Some("\\t"),
            0..=0x1F => None,
            _ => {
                i += 1;
                continue;
            }
        };
        if chunk_start < i {
            out.push_str(&s[chunk_start..i]);
        }
        if let Some(seq) = esc {
            out.push_str(seq);
        } else {
            out.push_str("\\u00");
            out.push(HEX_LOWER[(b >> 4) as usize] as char);
            out.push(HEX_LOWER[(b & 0x0f) as usize] as char);
        }
        i += 1;
        chunk_start = i;
    }
    if chunk_start < bytes.len() {
        out.push_str(&s[chunk_start..]);
    }
}

pub fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    escape_json_str_to(s, &mut out);
    out
}

fn skip_ws(bytes: &[u8], pos: &mut usize) {
    while *pos < bytes.len() && matches!(bytes[*pos], b' ' | b'\t' | b'\r' | b'\n') {
        *pos += 1;
    }
}

fn parse_value(
    input: &str,
    bytes: &[u8],
    pos: &mut usize,
    depth: usize,
) -> Result<JsonValue, String> {
    if depth > MAX_JSON_DEPTH {
        return Err("json nesting depth exceeded".into());
    }
    skip_ws(bytes, pos);
    if *pos >= bytes.len() {
        return Err("unexpected end of json".into());
    }
    match bytes[*pos] {
        b'{' => parse_object(input, bytes, pos, depth + 1),
        b'[' => parse_array(input, bytes, pos, depth + 1),
        b'"' => parse_string(input, bytes, pos).map(JsonValue::Str),
        b't' | b'f' => parse_bool(bytes, pos),
        b'n' => parse_null(bytes, pos),
        b'-' | b'0'..=b'9' => parse_number(input, bytes, pos),
        b => {
            let ch = input[*pos..].chars().next().unwrap_or(b as char);
            Err(format!("unexpected char '{}' at {}", ch, *pos))
        }
    }
}

fn parse_object(
    input: &str,
    bytes: &[u8],
    pos: &mut usize,
    depth: usize,
) -> Result<JsonValue, String> {
    *pos += 1; // skip '{'
    let mut map = BTreeMap::new();
    skip_ws(bytes, pos);
    if *pos < bytes.len() && bytes[*pos] == b'}' {
        *pos += 1;
        return Ok(JsonValue::Object(map));
    }
    loop {
        skip_ws(bytes, pos);
        let key = parse_string(input, bytes, pos)?;
        skip_ws(bytes, pos);
        if *pos >= bytes.len() || bytes[*pos] != b':' {
            return Err("expected ':' in object".into());
        }
        *pos += 1;
        let val = parse_value(input, bytes, pos, depth)?;
        map.insert(key, val);
        skip_ws(bytes, pos);
        if *pos < bytes.len() && bytes[*pos] == b',' {
            *pos += 1;
            continue;
        } else if *pos < bytes.len() && bytes[*pos] == b'}' {
            *pos += 1;
            break;
        } else {
            return Err("expected ',' or '}' in object".into());
        }
    }
    Ok(JsonValue::Object(map))
}

fn parse_array(
    input: &str,
    bytes: &[u8],
    pos: &mut usize,
    depth: usize,
) -> Result<JsonValue, String> {
    *pos += 1; // skip '['
    let mut arr = Vec::new();
    skip_ws(bytes, pos);
    if *pos < bytes.len() && bytes[*pos] == b']' {
        *pos += 1;
        return Ok(JsonValue::Array(arr));
    }
    loop {
        let val = parse_value(input, bytes, pos, depth)?;
        arr.push(val);
        skip_ws(bytes, pos);
        if *pos < bytes.len() && bytes[*pos] == b',' {
            *pos += 1;
            continue;
        } else if *pos < bytes.len() && bytes[*pos] == b']' {
            *pos += 1;
            break;
        } else {
            return Err("expected ',' or ']' in array".into());
        }
    }
    Ok(JsonValue::Array(arr))
}

fn parse_hex4(bytes: &[u8], pos: &mut usize) -> Result<u32, String> {
    if *pos + 4 > bytes.len() {
        return Err("unterminated unicode escape".into());
    }
    let slice = &bytes[*pos..*pos + 4];
    *pos += 4;
    let mut val = 0u32;
    for &b in slice {
        let digit = match b {
            b'0'..=b'9' => (b - b'0') as u32,
            b'a'..=b'f' => (b - b'a' + 10) as u32,
            b'A'..=b'F' => (b - b'A' + 10) as u32,
            _ => {
                let hex = String::from_utf8_lossy(slice);
                return Err(format!("invalid unicode escape '{}'", hex));
            }
        };
        val = (val << 4) | digit;
    }
    Ok(val)
}

fn parse_string(input: &str, bytes: &[u8], pos: &mut usize) -> Result<String, String> {
    if *pos >= bytes.len() || bytes[*pos] != b'"' {
        return Err("expected '\"'".into());
    }
    *pos += 1;
    let mut out = String::new();
    let mut chunk_start = *pos;
    while *pos < bytes.len() {
        let b = bytes[*pos];
        if b == b'"' {
            let result = if out.is_empty() {
                input[chunk_start..*pos].to_string()
            } else {
                out.push_str(&input[chunk_start..*pos]);
                out
            };
            *pos += 1;
            return Ok(result);
        } else if b == b'\\' {
            out.push_str(&input[chunk_start..*pos]);
            *pos += 1;
            if *pos >= bytes.len() {
                return Err("unterminated escape".into());
            }
            let esc = bytes[*pos];
            *pos += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000C}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let code = parse_hex4(bytes, pos)?;
                    if (0xD800..=0xDBFF).contains(&code) {
                        if *pos + 2 <= bytes.len() && bytes[*pos] == b'\\' && bytes[*pos + 1] == b'u' {
                            let saved = *pos;
                            *pos += 2;
                            if let Ok(low) = parse_hex4(bytes, pos) {
                                if (0xDC00..=0xDFFF).contains(&low) {
                                    let combined =
                                        0x10000 + (((code - 0xD800) << 10) | (low - 0xDC00));
                                    if let Some(c) = char::from_u32(combined) {
                                        out.push(c);
                                        chunk_start = *pos;
                                        continue;
                                    }
                                }
                            }
                            *pos = saved;
                        }
                        out.push('\u{FFFD}');
                    } else if (0xDC00..=0xDFFF).contains(&code) {
                        out.push('\u{FFFD}');
                    } else if let Some(c) = char::from_u32(code) {
                        out.push(c);
                    }
                }
                _ => {
                    let ch = input[*pos - 1..].chars().next().unwrap_or(esc as char);
                    return Err(format!("invalid string escape '\\{}'", ch));
                }
            }
            chunk_start = *pos;
        } else if b < 0x20 {
            return Err("unescaped control character in string".into());
        } else {
            *pos += 1;
        }
    }
    Err("unterminated string".into())
}

fn parse_bool(bytes: &[u8], pos: &mut usize) -> Result<JsonValue, String> {
    if bytes[*pos..].starts_with(b"true") {
        *pos += 4;
        Ok(JsonValue::Bool(true))
    } else if bytes[*pos..].starts_with(b"false") {
        *pos += 5;
        Ok(JsonValue::Bool(false))
    } else {
        Err("invalid boolean".into())
    }
}

fn parse_null(bytes: &[u8], pos: &mut usize) -> Result<JsonValue, String> {
    if bytes[*pos..].starts_with(b"null") {
        *pos += 4;
        Ok(JsonValue::Null)
    } else {
        Err("invalid null".into())
    }
}

fn parse_number(input: &str, bytes: &[u8], pos: &mut usize) -> Result<JsonValue, String> {
    let start = *pos;
    let mut is_negative = false;
    if *pos < bytes.len() && bytes[*pos] == b'-' {
        is_negative = true;
        *pos += 1;
    }
    match bytes.get(*pos) {
        Some(b'0') => {
            *pos += 1;
            if bytes.get(*pos).is_some_and(u8::is_ascii_digit) {
                return Err("invalid number".into());
            }
        }
        Some(b'1'..=b'9') => {
            *pos += 1;
            while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
                *pos += 1;
            }
        }
        _ => return Err("invalid number".into()),
    }
    let mut has_dot = false;
    if bytes.get(*pos) == Some(&b'.') {
        has_dot = true;
        *pos += 1;
        if !bytes.get(*pos).is_some_and(u8::is_ascii_digit) {
            return Err("invalid number".into());
        }
        while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
            *pos += 1;
        }
    }
    let mut has_exp = false;
    if matches!(bytes.get(*pos), Some(b'e' | b'E')) {
        has_exp = true;
        *pos += 1;
        if matches!(bytes.get(*pos), Some(b'+' | b'-')) {
            *pos += 1;
        }
        if !bytes.get(*pos).is_some_and(u8::is_ascii_digit) {
            return Err("invalid number".into());
        }
        while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
            *pos += 1;
        }
    }
    let raw = &input[start..*pos];
    if !has_dot && !has_exp {
        if is_negative {
            if let Ok(i) = raw.parse::<i64>() {
                if i < -(MAX_SAFE_INT_U64 as i64) {
                    return Ok(JsonValue::Int(i));
                }
            }
        } else if let Ok(u) = raw.parse::<u64>() {
            if u > MAX_SAFE_INT_U64 {
                return Ok(JsonValue::Uint(u));
            }
        }
    }
    let num = raw.parse::<f64>().map_err(|_| "invalid number")?;
    if !num.is_finite() {
        return Err("non-finite number".into());
    }
    Ok(JsonValue::Number(num))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_control_chars_and_surrogate_pairs_roundtrip() {
        let raw = "\x1b[32mOK\x1b[0m\x08\x0c\0🚀";
        let escaped = escape_json_str(raw);
        assert!(!escaped.contains('\x1b'));
        assert!(escaped.contains("\\u001b"));
        assert!(escaped.contains("\\b\\f\\u0000"));

        let json_str = format!(r#"{{"text":"{}","emoji":"\uD83D\uDE80"}}"#, escaped);
        let parsed = JsonValue::parse(&json_str).expect("should parse escaped control chars and surrogate pair");
        assert_eq!(parsed.get("text").and_then(|v| v.as_str()), Some(raw));
        assert_eq!(parsed.get("emoji").and_then(|v| v.as_str()), Some("🚀"));
    }

    #[test]
    fn test_trailing_garbage_and_depth_limit() {
        assert!(JsonValue::parse(r#"{"a":1} trailing"#).is_err());
        let deep = format!("{}{}", "[".repeat(140), "]".repeat(140));
        assert!(JsonValue::parse(&deep).is_err());
    }

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn test_byte_slice_utf8_parse_prefix_and_exact_int_bounds() {
        let obj = JsonValue::parse(r#"{"msg":"日本語テスト\"引用\"🚀","arr":[1,-2.5,0,true,null]}"#)
            .expect("should parse utf8 and escapes");
        assert_eq!(
            obj.get("msg").and_then(JsonValue::as_str),
            Some("日本語テスト\"引用\"🚀")
        );
        let mut buf = String::new();
        obj.write_json_to(&mut buf);
        assert_eq!(buf, obj.to_json_string());
        assert_eq!(JsonValue::parse(&buf).unwrap(), obj);

        assert_eq!(JsonValue::parse_prefix("123-456").unwrap(), JsonValue::Number(123.0));
        assert_eq!(JsonValue::parse_prefix("1.5e2+9").unwrap(), JsonValue::Number(150.0));
        assert!(JsonValue::parse("123-456").is_err());
        assert!(JsonValue::parse("1.").is_err());
        assert!(JsonValue::parse("1e+").is_err());
        assert!(JsonValue::parse("01").is_err());

        assert_eq!(JsonValue::Number(1.9).as_u64(), None);
        assert_eq!(JsonValue::Number(1.9).as_i64(), None);
        assert_eq!(JsonValue::Number(18446744073709551616.0).as_u64(), None);
        assert_eq!(JsonValue::Number(9223372036854775808.0).as_i64(), None);
        assert_eq!(JsonValue::Number(-9223372036854775808.0).as_i64(), Some(i64::MIN));
        assert_eq!(JsonValue::Number(42.0).as_u64(), Some(42));
    }

    #[test]
    #[expect(
        clippy::cognitive_complexity,
        reason = "テストケース：段階的分割対象"
    )]
    fn test_exact_64bit_uint_and_int_precision() {
        // <= 2^53 - 1 stays Number(f64)
        let safe = JsonValue::parse("9007199254740991").unwrap();
        assert_eq!(safe, JsonValue::Number(9007199254740991.0));
        assert_eq!(safe.as_u64(), Some(9_007_199_254_740_991));

        // > 2^53 - 1 without '.' / 'e' / 'E' becomes Uint(u64)
        let big_u = JsonValue::parse("9007199254740993").unwrap();
        assert_eq!(big_u, JsonValue::Uint(9_007_199_254_740_993));
        assert_eq!(big_u.as_u64(), Some(9_007_199_254_740_993));
        assert_eq!(big_u.as_i64(), Some(9_007_199_254_740_993));
        assert_eq!(big_u.to_json_string(), "9007199254740993");

        let max_u = JsonValue::parse("18446744073709551615").unwrap();
        assert_eq!(max_u, JsonValue::Uint(u64::MAX));
        assert_eq!(max_u.as_u64(), Some(u64::MAX));
        assert_eq!(max_u.as_i64(), None);
        assert!(max_u.as_f64().is_some());
        assert_eq!(max_u.to_json_string(), "18446744073709551615");

        // < -(2^53 - 1) without '.' / 'e' / 'E' becomes Int(i64)
        let big_neg = JsonValue::parse("-9007199254740993").unwrap();
        assert_eq!(big_neg, JsonValue::Int(-9_007_199_254_740_993));
        assert_eq!(big_neg.as_i64(), Some(-9_007_199_254_740_993));
        assert_eq!(big_neg.as_u64(), None);
        assert_eq!(big_neg.to_json_string(), "-9007199254740993");

        let min_i = JsonValue::parse("-9223372036854775808").unwrap();
        assert_eq!(min_i, JsonValue::Int(i64::MIN));
        assert_eq!(min_i.as_i64(), Some(i64::MIN));
        assert_eq!(min_i.to_json_string(), "-9223372036854775808");

        // Float / exponential notation stays Number(f64)
        let flt = JsonValue::parse("9007199254740993.0").unwrap();
        assert!(matches!(flt, JsonValue::Number(_)));
        let exp = JsonValue::parse("1e16").unwrap();
        assert!(matches!(exp, JsonValue::Number(_)));
    }
}
