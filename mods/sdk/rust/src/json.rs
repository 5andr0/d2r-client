//! Minimal zero-dependency RFC 8259 JSON parser and serializer for `wasm32` mods.

use std::fmt::Write as _;

/// Lightweight JSON DOM sufficient for `d2-gs` packet envelopes and `WorldUnitSnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    pub const fn from_i64(value: i64) -> Self {
        Self::Int(value)
    }

    pub const fn from_u64(value: u64) -> Self {
        Self::Uint(value)
    }

    pub fn as_object(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            Self::Object(entries) => Some(entries),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::Uint(v) => Some(v),
            Self::Int(v) if v >= 0 => Some(v as u64),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::Int(v) => Some(v),
            Self::Uint(v) => i64::try_from(v).ok(),
            _ => None,
        }
    }

    pub fn parse(input: &str) -> Result<Self, String> {
        let mut parser = Parser {
            bytes: input.as_bytes(),
            pos: 0,
        };
        let value = parser.parse_value()?;
        parser.skip_ws();
        if parser.pos != parser.bytes.len() {
            return Err(format!("trailing JSON bytes at offset {}", parser.pos));
        }
        Ok(value)
    }

    pub fn to_json_string(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    fn write_json(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(true) => out.push_str("true"),
            Self::Bool(false) => out.push_str("false"),
            Self::Int(v) => {
                let _ = write!(out, "{v}");
            }
            Self::Uint(v) => {
                let _ = write!(out, "{v}");
            }
            Self::Float(v) => {
                if v.is_finite() {
                    let _ = write!(out, "{v}");
                } else {
                    out.push_str("null");
                }
            }
            Self::String(s) => write_escaped_string(s, out),
            Self::Array(items) => {
                out.push('[');
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    item.write_json(out);
                }
                out.push(']');
            }
            Self::Object(entries) => {
                out.push('{');
                for (idx, (k, v)) in entries.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    write_escaped_string(k, out);
                    out.push(':');
                    v.write_json(out);
                }
                out.push('}');
            }
        }
    }
}

fn write_escaped_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0C' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn expect_bytes(&mut self, expected: &[u8]) -> Result<(), String> {
        let end = self.pos + expected.len();
        if self.bytes.get(self.pos..end) == Some(expected) {
            self.pos = end;
            Ok(())
        } else {
            Err(format!("unexpected token at offset {}", self.pos))
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let Some(b) = self.peek() else {
            return Err("unexpected end of JSON input".to_owned());
        };
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(JsonValue::String),
            b't' => {
                self.expect_bytes(b"true")?;
                Ok(JsonValue::Bool(true))
            }
            b'f' => {
                self.expect_bytes(b"false")?;
                Ok(JsonValue::Bool(false))
            }
            b'n' => {
                self.expect_bytes(b"null")?;
                Ok(JsonValue::Null)
            }
            b'-' | b'0'..=b'9' => self.parse_number(),
            other => Err(format!("unexpected byte 0x{other:02X} at offset {}", self.pos)),
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '{'
        self.skip_ws();
        let mut entries = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.next() != Some(b':') {
                return Err(format!("expected ':' at offset {}", self.pos));
            }
            let val = self.parse_value()?;
            entries.push((key, val));
            self.skip_ws();
            match self.next() {
                Some(b',') => continue,
                Some(b'}') => return Ok(JsonValue::Object(entries)),
                _ => return Err(format!("expected ',' or '}}' at offset {}", self.pos)),
            }
        }
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '['
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.next() {
                Some(b',') => continue,
                Some(b']') => return Ok(JsonValue::Array(items)),
                _ => return Err(format!("expected ',' or ']' at offset {}", self.pos)),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.next() != Some(b'"') {
            return Err(format!("expected '\"' at offset {}", self.pos));
        }
        let mut out = String::new();
        while let Some(b) = self.next() {
            match b {
                b'"' => return Ok(out),
                b'\\' => {
                    let Some(esc) = self.next() else {
                        return Err("unterminated JSON string escape".to_owned());
                    };
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\x08'),
                        b'f' => out.push('\x0C'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                self.expect_bytes(b"\\u")?;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err("invalid UTF-16 surrogate pair".to_owned());
                                }
                                let cp = 0x10000
                                    + ((u32::from(code) - 0xD800) << 10)
                                    + (u32::from(low) - 0xDC00);
                                let ch = char::from_u32(cp)
                                    .ok_or_else(|| "invalid Unicode scalar".to_owned())?;
                                out.push(ch);
                            } else {
                                let ch = char::from_u32(u32::from(code))
                                    .ok_or_else(|| "invalid Unicode scalar".to_owned())?;
                                out.push(ch);
                            }
                        }
                        other => return Err(format!("invalid string escape '\\x{other:02X}'")),
                    }
                }
                c if c < 0x80 => out.push(c as char),
                first => {
                    let start = self.pos - 1;
                    let width = if (first & 0xE0) == 0xC0 {
                        2
                    } else if (first & 0xF0) == 0xE0 {
                        3
                    } else if (first & 0xF8) == 0xF0 {
                        4
                    } else {
                        return Err("invalid UTF-8 lead byte in JSON string".to_owned());
                    };
                    let end = start + width;
                    let slice = self
                        .bytes
                        .get(start..end)
                        .ok_or_else(|| "truncated UTF-8 sequence in JSON string".to_owned())?;
                    let s = core::str::from_utf8(slice)
                        .map_err(|_| "invalid UTF-8 in JSON string".to_owned())?;
                    out.push_str(s);
                    self.pos = end;
                }
            }
        }
        Err("unterminated JSON string".to_owned())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| "truncated \\uXXXX escape".to_owned())?;
        self.pos += 4;
        let s = core::str::from_utf8(slice).map_err(|_| "invalid \\uXXXX escape".to_owned())?;
        u16::from_str_radix(s, 16).map_err(|_| "invalid hex digits in \\uXXXX escape".to_owned())
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        let negative = self.peek() == Some(b'-');
        if negative {
            self.pos += 1;
        }
        let mut is_float = false;
        while let Some(b) = self.peek() {
            match b {
                b'0'..=b'9' => self.pos += 1,
                b'.' | b'e' | b'E' => {
                    is_float = true;
                    self.pos += 1;
                    if matches!(b, b'e' | b'E') && matches!(self.peek(), Some(b'+' | b'-')) {
                        self.pos += 1;
                    }
                }
                _ => break,
            }
        }
        let raw = core::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "invalid number bytes".to_owned())?;
        if is_float {
            let v: f64 = raw.parse().map_err(|_| format!("invalid float '{raw}'"))?;
            return Ok(JsonValue::Float(v));
        }
        if negative {
            let v: i64 = raw.parse().map_err(|_| format!("invalid integer '{raw}'"))?;
            Ok(JsonValue::Int(v))
        } else {
            let v: u64 = raw.parse().map_err(|_| format!("invalid unsigned integer '{raw}'"))?;
            Ok(JsonValue::Uint(v))
        }
    }
}

pub fn get_field<'a>(obj: &'a [(String, JsonValue)], key: &str) -> Result<&'a JsonValue, String> {
    obj.iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
        .ok_or_else(|| format!("missing JSON field '{key}'"))
}

pub fn get_opt_field<'a>(obj: &'a [(String, JsonValue)], key: &str) -> Option<&'a JsonValue> {
    obj.iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
        .filter(|v| !matches!(v, JsonValue::Null))
}

pub fn get_i64(obj: &[(String, JsonValue)], key: &str) -> Result<i64, String> {
    get_field(obj, key)?
        .as_i64()
        .ok_or_else(|| format!("expected signed integer for '{key}'"))
}

pub fn get_string(obj: &[(String, JsonValue)], key: &str) -> Result<String, String> {
    get_field(obj, key)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("expected string for '{key}'"))
}

pub fn get_opt_u8(obj: &[(String, JsonValue)], key: &str) -> Result<Option<u8>, String> {
    match get_opt_field(obj, key) {
        None => Ok(None),
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| format!("expected unsigned integer for '{key}'"))?;
            u8::try_from(n)
                .map(Some)
                .map_err(|_| format!("value {n} out of range for u8 field '{key}'"))
        }
    }
}

pub fn get_opt_u16(obj: &[(String, JsonValue)], key: &str) -> Result<Option<u16>, String> {
    match get_opt_field(obj, key) {
        None => Ok(None),
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| format!("expected unsigned integer for '{key}'"))?;
            u16::try_from(n)
                .map(Some)
                .map_err(|_| format!("value {n} out of range for u16 field '{key}'"))
        }
    }
}

pub fn get_opt_u32(obj: &[(String, JsonValue)], key: &str) -> Result<Option<u32>, String> {
    match get_opt_field(obj, key) {
        None => Ok(None),
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| format!("expected unsigned integer for '{key}'"))?;
            u32::try_from(n)
                .map(Some)
                .map_err(|_| format!("value {n} out of range for u32 field '{key}'"))
        }
    }
}

pub fn get_opt_i64(obj: &[(String, JsonValue)], key: &str) -> Result<Option<i64>, String> {
    match get_opt_field(obj, key) {
        None => Ok(None),
        Some(v) => v
            .as_i64()
            .map(Some)
            .ok_or_else(|| format!("expected signed integer for '{key}'")),
    }
}

pub fn get_opt_string(obj: &[(String, JsonValue)], key: &str) -> Result<Option<String>, String> {
    match get_opt_field(obj, key) {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .map(|s| Some(s.to_owned()))
            .ok_or_else(|| format!("expected string for '{key}'")),
    }
}

pub fn get_opt_obj<T, F>(
    obj: &[(String, JsonValue)],
    key: &str,
    parse: F,
) -> Result<Option<T>, String>
where
    F: Fn(&JsonValue) -> Result<T, String>,
{
    match get_opt_field(obj, key) {
        None => Ok(None),
        Some(v) => parse(v).map(Some),
    }
}

pub fn get_opt_vec_obj<T, F>(
    obj: &[(String, JsonValue)],
    key: &str,
    parse_elem: F,
) -> Result<Option<Vec<T>>, String>
where
    F: Fn(&JsonValue) -> Result<T, String>,
{
    match get_opt_field(obj, key) {
        None => Ok(None),
        Some(v) => {
            let arr = v
                .as_array()
                .ok_or_else(|| format!("expected array for '{key}'"))?;
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(parse_elem(item)?);
            }
            Ok(Some(out))
        }
    }
}

pub fn get_nested_object<'a>(
    value: &'a JsonValue,
    path: &[&str],
) -> Result<&'a [(String, JsonValue)], String> {
    let mut current = value;
    for &segment in path {
        let obj = current
            .as_object()
            .ok_or_else(|| format!("expected JSON object while accessing '{segment}'"))?;
        current = get_field(obj, segment)?;
    }
    current
        .as_object()
        .ok_or_else(|| "expected JSON object at target envelope path".to_owned())
}

pub fn get_u8(obj: &[(String, JsonValue)], key: &str) -> Result<u8, String> {
    let v = get_field(obj, key)?
        .as_u64()
        .ok_or_else(|| format!("expected unsigned integer for '{key}'"))?;
    u8::try_from(v).map_err(|_| format!("value {v} out of range for u8 field '{key}'"))
}

pub fn get_u16(obj: &[(String, JsonValue)], key: &str) -> Result<u16, String> {
    let v = get_field(obj, key)?
        .as_u64()
        .ok_or_else(|| format!("expected unsigned integer for '{key}'"))?;
    u16::try_from(v).map_err(|_| format!("value {v} out of range for u16 field '{key}'"))
}

pub fn get_u32(obj: &[(String, JsonValue)], key: &str) -> Result<u32, String> {
    let v = get_field(obj, key)?
        .as_u64()
        .ok_or_else(|| format!("expected unsigned integer for '{key}'"))?;
    u32::try_from(v).map_err(|_| format!("value {v} out of range for u32 field '{key}'"))
}

pub fn get_i8(obj: &[(String, JsonValue)], key: &str) -> Result<i8, String> {
    let v = get_field(obj, key)?
        .as_i64()
        .ok_or_else(|| format!("expected signed integer for '{key}'"))?;
    i8::try_from(v).map_err(|_| format!("value {v} out of range for i8 field '{key}'"))
}

pub fn get_i16(obj: &[(String, JsonValue)], key: &str) -> Result<i16, String> {
    let v = get_field(obj, key)?
        .as_i64()
        .ok_or_else(|| format!("expected signed integer for '{key}'"))?;
    i16::try_from(v).map_err(|_| format!("value {v} out of range for i16 field '{key}'"))
}

pub fn get_i32(obj: &[(String, JsonValue)], key: &str) -> Result<i32, String> {
    let v = get_field(obj, key)?
        .as_i64()
        .ok_or_else(|| format!("expected signed integer for '{key}'"))?;
    i32::try_from(v).map_err(|_| format!("value {v} out of range for i32 field '{key}'"))
}

pub fn get_bool(obj: &[(String, JsonValue)], key: &str) -> Result<bool, String> {
    get_field(obj, key)?
        .as_bool()
        .ok_or_else(|| format!("expected boolean for '{key}'"))
}

pub fn get_vec_u8(obj: &[(String, JsonValue)], key: &str) -> Result<Vec<u8>, String> {
    let arr = get_field(obj, key)?
        .as_array()
        .ok_or_else(|| format!("expected array for '{key}'"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let v = item
            .as_u64()
            .ok_or_else(|| format!("expected u8 element in '{key}'"))?;
        out.push(u8::try_from(v).map_err(|_| format!("element {v} out of u8 range in '{key}'"))?);
    }
    Ok(out)
}

pub fn get_vec_u16(obj: &[(String, JsonValue)], key: &str) -> Result<Vec<u16>, String> {
    let arr = get_field(obj, key)?
        .as_array()
        .ok_or_else(|| format!("expected array for '{key}'"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let v = item
            .as_u64()
            .ok_or_else(|| format!("expected u16 element in '{key}'"))?;
        out.push(u16::try_from(v).map_err(|_| format!("element {v} out of u16 range in '{key}'"))?);
    }
    Ok(out)
}

pub fn get_vec_u32(obj: &[(String, JsonValue)], key: &str) -> Result<Vec<u32>, String> {
    let arr = get_field(obj, key)?
        .as_array()
        .ok_or_else(|| format!("expected array for '{key}'"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let v = item
            .as_u64()
            .ok_or_else(|| format!("expected u32 element in '{key}'"))?;
        out.push(u32::try_from(v).map_err(|_| format!("element {v} out of u32 range in '{key}'"))?);
    }
    Ok(out)
}

pub fn get_vec_obj<T, F>(
    obj: &[(String, JsonValue)],
    key: &str,
    parse_elem: F,
) -> Result<Vec<T>, String>
where
    F: Fn(&JsonValue) -> Result<T, String>,
{
    let arr = get_field(obj, key)?
        .as_array()
        .ok_or_else(|| format!("expected array for '{key}'"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(parse_elem(item)?);
    }
    Ok(out)
}
