//! JSON as a sandboxed call's values (`[method]component.called`): its
//! arguments arrive as a JSON array read against the function's
//! parameter types, its result leaves as JSON. A record is an object of
//! its fields, a list or tuple an array, an enum case a string, a
//! variant case `{"case": payload}` (a string when it carries none), an
//! option `null` or its value, a result `{"ok": …}` or `{"error": …}`,
//! flags an array of their names.

use wasmtime::component::{Type, Val};

/// A parsed JSON value.
pub(super) enum Json {
    Array(Vec<Json>),
    Bool(bool),
    Null,
    Number(f64),
    Object(Vec<(String, Json)>),
    String(String),
}

pub(super) fn parse(text: &str) -> Result<Json, String> {
    let mut reader = Reader {
        bytes: text.as_bytes(),
        at: 0,
    };
    let json = reader.value()?;
    reader.space();
    match reader.at == reader.bytes.len() {
        true => Ok(json),
        false => Err(format!(
            "not JSON: text after the value at byte {}",
            reader.at
        )),
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn space(&mut self) {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> bool {
        self.space();
        let found = self.bytes.get(self.at) == Some(&byte);
        self.at += usize::from(found);
        found
    }

    fn word(&mut self, word: &str, json: Json) -> Result<Json, String> {
        match self.bytes[self.at..].starts_with(word.as_bytes()) {
            true => {
                self.at += word.len();
                Ok(json)
            }
            false => Err(self.unexpected()),
        }
    }

    fn unexpected(&self) -> String {
        format!("not JSON: unexpected text at byte {}", self.at)
    }

    fn value(&mut self) -> Result<Json, String> {
        self.space();
        match self.bytes.get(self.at) {
            Some(b'[') => {
                self.at += 1;
                let mut items = Vec::new();
                if !self.eat(b']') {
                    loop {
                        items.push(self.value()?);
                        if self.eat(b']') {
                            break;
                        }
                        if !self.eat(b',') {
                            return Err(self.unexpected());
                        }
                    }
                }
                Ok(Json::Array(items))
            }
            Some(b'{') => {
                self.at += 1;
                let mut fields = Vec::new();
                if !self.eat(b'}') {
                    loop {
                        self.space();
                        let key = self.string()?;
                        if !self.eat(b':') {
                            return Err(self.unexpected());
                        }
                        fields.push((key, self.value()?));
                        if self.eat(b'}') {
                            break;
                        }
                        if !self.eat(b',') {
                            return Err(self.unexpected());
                        }
                    }
                }
                Ok(Json::Object(fields))
            }
            Some(b'"') => self.string().map(Json::String),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'n') => self.word("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => {
                let start = self.at;
                while matches!(
                    self.bytes.get(self.at),
                    Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                ) {
                    self.at += 1;
                }
                std::str::from_utf8(&self.bytes[start..self.at])
                    .ok()
                    .and_then(|text| text.parse().ok())
                    .map(Json::Number)
                    .ok_or_else(|| format!("not JSON: a bad number at byte {start}"))
            }
            _ => Err(self.unexpected()),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        if self.bytes.get(self.at) != Some(&b'"') {
            return Err(self.unexpected());
        }
        self.at += 1;
        let mut out = Vec::new();
        loop {
            match self.bytes.get(self.at) {
                None => return Err("not JSON: a string never ends".to_string()),
                Some(b'"') => {
                    self.at += 1;
                    return String::from_utf8(out).map_err(|_| self.unexpected());
                }
                Some(b'\\') => {
                    let escaped = self.bytes.get(self.at + 1).copied();
                    self.at += 2;
                    let decoded = match escaped {
                        Some(b'n') => '\n',
                        Some(b't') => '\t',
                        Some(b'r') => '\r',
                        Some(b'b') => '\u{8}',
                        Some(b'f') => '\u{c}',
                        Some(b'u') => self.unicode()?,
                        Some(byte @ (b'"' | b'\\' | b'/')) => byte as char,
                        _ => return Err(self.unexpected()),
                    };
                    out.extend(decoded.encode_utf8(&mut [0; 4]).as_bytes());
                }
                Some(&byte) => {
                    out.push(byte);
                    self.at += 1;
                }
            }
        }
    }

    /// The four hex digits after `\u`, joined with a following low
    /// surrogate when they are a high one.
    fn unicode(&mut self) -> Result<char, String> {
        let high = self.hex()?;
        let code =
            match (0xd800..0xdc00).contains(&high) && self.bytes[self.at..].starts_with(b"\\u") {
                true => {
                    self.at += 2;
                    0x10000 + ((high - 0xd800) << 10) + (self.hex()? - 0xdc00)
                }
                false => high,
            };
        char::from_u32(code).ok_or_else(|| self.unexpected())
    }

    fn hex(&mut self) -> Result<u32, String> {
        let digits = self
            .bytes
            .get(self.at..self.at + 4)
            .ok_or_else(|| self.unexpected())?;
        self.at += 4;
        std::str::from_utf8(digits)
            .ok()
            .and_then(|text| u32::from_str_radix(text, 16).ok())
            .ok_or_else(|| self.unexpected())
    }
}

/// `json` as a value of type `ty`.
pub(super) fn value(json: &Json, ty: &Type) -> Result<Val, String> {
    let number = |json: &Json| match json {
        Json::Number(n) => Ok(*n),
        _ => Err(mismatch(ty)),
    };
    let integer = |json: &Json, least: f64, most: f64| {
        let n = number(json)?;
        match n.fract() == 0.0 && (least..=most).contains(&n) {
            true => Ok(n),
            false => Err(format!("{n} is not a {}", name(ty))),
        }
    };
    Ok(match (ty, json) {
        (Type::Bool, Json::Bool(b)) => Val::Bool(*b),
        (Type::S8, _) => Val::S8(integer(json, i8::MIN.into(), i8::MAX.into())? as i8),
        (Type::U8, _) => Val::U8(integer(json, 0.0, u8::MAX.into())? as u8),
        (Type::S16, _) => Val::S16(integer(json, i16::MIN.into(), i16::MAX.into())? as i16),
        (Type::U16, _) => Val::U16(integer(json, 0.0, u16::MAX.into())? as u16),
        (Type::S32, _) => Val::S32(integer(json, i32::MIN.into(), i32::MAX.into())? as i32),
        (Type::U32, _) => Val::U32(integer(json, 0.0, u32::MAX.into())? as u32),
        (Type::S64, _) => Val::S64(integer(json, i64::MIN as f64, i64::MAX as f64)? as i64),
        (Type::U64, _) => Val::U64(integer(json, 0.0, u64::MAX as f64)? as u64),
        (Type::Float32, _) => Val::Float32(number(json)? as f32),
        (Type::Float64, _) => Val::Float64(number(json)?),
        (Type::Char, Json::String(s)) if s.chars().count() == 1 => {
            Val::Char(s.chars().next().unwrap_or_default())
        }
        (Type::String, Json::String(s)) => Val::String(s.clone()),
        (Type::List(list), Json::Array(items)) => Val::List(
            items
                .iter()
                .map(|item| value(item, &list.ty()))
                .collect::<Result<_, _>>()?,
        ),
        (Type::Tuple(tuple), Json::Array(items)) if items.len() == tuple.types().len() => {
            Val::Tuple(
                items
                    .iter()
                    .zip(tuple.types())
                    .map(|(item, ty)| value(item, &ty))
                    .collect::<Result<_, _>>()?,
            )
        }
        (Type::Record(record), Json::Object(fields)) => Val::Record(
            record
                .fields()
                .map(|field| {
                    let json = fields
                        .iter()
                        .find(|(key, _)| key == field.name)
                        .map(|(_, json)| json)
                        .ok_or_else(|| format!("missing field `{}`", field.name))?;
                    Ok((field.name.to_string(), value(json, &field.ty)?))
                })
                .collect::<Result<_, String>>()?,
        ),
        (Type::Enum(cases), Json::String(case)) if cases.names().any(|n| n == case) => {
            Val::Enum(case.clone())
        }
        (Type::Variant(variant), _) => {
            let (case, payload) = match json {
                Json::String(case) => (case, None),
                Json::Object(fields) if fields.len() == 1 => (&fields[0].0, Some(&fields[0].1)),
                _ => return Err(mismatch(ty)),
            };
            let declared = variant
                .cases()
                .find(|c| c.name == case)
                .ok_or_else(|| format!("no case `{case}` in {}", name(ty)))?;
            let payload = match (declared.ty, payload) {
                (Some(ty), Some(json)) => Some(Box::new(value(json, &ty)?)),
                (None, None | Some(Json::Null)) => None,
                _ => return Err(format!("case `{case}` takes a payload or not")),
            };
            Val::Variant(case.clone(), payload)
        }
        (Type::Option(_), Json::Null) => Val::Option(None),
        (Type::Option(option), _) => Val::Option(Some(Box::new(value(json, &option.ty())?))),
        (Type::Result(result), Json::Object(fields)) if fields.len() == 1 => {
            let (case, json) = (&fields[0].0, &fields[0].1);
            let payload = |ty: Option<Type>| match ty {
                Some(ty) => value(json, &ty).map(|v| Some(Box::new(v))),
                None => Ok(None),
            };
            match case.as_str() {
                "ok" => Val::Result(Ok(payload(result.ok())?)),
                "error" => Val::Result(Err(payload(result.err())?)),
                _ => return Err(mismatch(ty)),
            }
        }
        (Type::Flags(flags), Json::Array(items)) => Val::Flags(
            items
                .iter()
                .map(|item| match item {
                    Json::String(flag) if flags.names().any(|n| n == flag) => Ok(flag.clone()),
                    _ => Err(mismatch(ty)),
                })
                .collect::<Result<_, _>>()?,
        ),
        _ => return Err(mismatch(ty)),
    })
}

fn mismatch(ty: &Type) -> String {
    format!("expected {}", name(ty))
}

fn name(ty: &Type) -> &'static str {
    match ty {
        Type::Bool => "a bool",
        Type::S8 | Type::U8 | Type::S16 | Type::U16 | Type::S32 | Type::U32 => "an integer",
        Type::S64 | Type::U64 => "an integer",
        Type::Float32 | Type::Float64 => "a number",
        Type::Char => "a char",
        Type::String => "a string",
        Type::List(_) | Type::Tuple(_) | Type::Flags(_) => "an array",
        Type::Record(_) => "an object",
        Type::Enum(_) => "an enum case",
        Type::Variant(_) => "a variant case",
        Type::Option(_) => "an option",
        Type::Result(_) => "a result",
        _ => "a value JSON can carry",
    }
}

/// `val` as JSON text.
pub(super) fn text(val: &Val) -> Result<String, String> {
    let all = |vals: &mut dyn Iterator<Item = &Val>| {
        vals.map(text)
            .collect::<Result<Vec<_>, _>>()
            .map(|v| format!("[{}]", v.join(",")))
    };
    let tagged = |case: &str, payload: &Option<Box<Val>>| -> Result<String, String> {
        match payload {
            Some(payload) => Ok(format!("{{{}:{}}}", quoted(case), text(payload)?)),
            None => Ok(quoted(case)),
        }
    };
    Ok(match val {
        Val::Bool(b) => b.to_string(),
        Val::S8(n) => n.to_string(),
        Val::U8(n) => n.to_string(),
        Val::S16(n) => n.to_string(),
        Val::U16(n) => n.to_string(),
        Val::S32(n) => n.to_string(),
        Val::U32(n) => n.to_string(),
        Val::S64(n) => n.to_string(),
        Val::U64(n) => n.to_string(),
        Val::Float32(n) if n.is_finite() => n.to_string(),
        Val::Float64(n) if n.is_finite() => n.to_string(),
        Val::Float32(_) | Val::Float64(_) => "null".to_string(),
        Val::Char(c) => quoted(&c.to_string()),
        Val::String(s) => quoted(s),
        Val::List(items) | Val::Tuple(items) => all(&mut items.iter())?,
        Val::Record(fields) => format!(
            "{{{}}}",
            fields
                .iter()
                .map(|(key, val)| Ok(format!("{}:{}", quoted(key), text(val)?)))
                .collect::<Result<Vec<_>, String>>()?
                .join(",")
        ),
        Val::Variant(case, payload) => tagged(case, payload)?,
        Val::Enum(case) => quoted(case),
        Val::Option(None) => "null".to_string(),
        Val::Option(Some(val)) => text(val)?,
        Val::Result(Ok(payload)) => format!("{{\"ok\":{}}}", optional(payload)?),
        Val::Result(Err(payload)) => format!("{{\"error\":{}}}", optional(payload)?),
        Val::Flags(names) => format!(
            "[{}]",
            names
                .iter()
                .map(|n| quoted(n))
                .collect::<Vec<_>>()
                .join(",")
        ),
        _ => return Err("a result JSON cannot carry".to_string()),
    })
}

fn optional(payload: &Option<Box<Val>>) -> Result<String, String> {
    match payload {
        Some(val) => text(val),
        None => Ok("null".to_string()),
    }
}

fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
