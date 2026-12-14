//! `spin:postgres@4.2.0` over the Postgres wire protocol, for any WASI
//! host that grants TCP. `open` takes `postgres://user:password@host:port/db`
//! or `host=… port=… user=… password=… dbname=…`, and authenticates with
//! SCRAM-SHA-256, MD5 or a cleartext password. No TLS.
//!
//! Values travel as Postgres text, read and written by column type: the
//! session runs in UTC with ISO dates and intervals, so each type has one
//! spelling.
use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::TcpStream;

use bytes::BytesMut;
use exports::spin::postgres::postgres::{
    Column, DbDataType, DbError, DbValue, Error, Guest, GuestConnection, Interval, ParameterValue,
    QueryError, RangeBoundKind, RowSet,
};
use fallible_iterator::FallibleIterator;
use postgres_protocol::authentication::{md5_hash, sasl};
use postgres_protocol::message::backend::{ErrorResponseBody, Message};
use postgres_protocol::message::frontend;
use postgres_protocol::IsNull;

wit_bindgen::generate!({
    world: "canon:postgres-provider/postgres",
    path: ["../../packages/canon/postgres/wit", "wit"],
    generate_all,
});

struct Component;

struct Connection(RefCell<Session>);

struct Session {
    buffer: BytesMut,
    stream: TcpStream,
}

impl Guest for Component {
    type Connection = Connection;
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::ConnectionFailed(e.to_string())
}

fn other(e: impl std::fmt::Display) -> Error {
    Error::Other(e.to_string())
}

fn db_error(body: &ErrorResponseBody) -> DbError {
    let (mut severity, mut code, mut message, mut detail) =
        (String::new(), String::new(), String::new(), None);
    let mut extras = Vec::new();
    let mut fields = body.fields();
    while let Ok(Some(f)) = fields.next() {
        let value = String::from_utf8_lossy(f.value_bytes()).into_owned();
        match f.type_() {
            b'S' => severity = value,
            b'V' => {}
            b'C' => code = value,
            b'M' => message = value,
            b'D' => detail = Some(value),
            t => extras.push(((t as char).to_string(), value)),
        }
    }
    DbError {
        as_text: format!("{severity}: {message}"),
        code,
        detail,
        extras,
        message,
        severity,
    }
}

/// `%XX` escapes in a URL part.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (b[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Address {
    database: String,
    host: String,
    password: String,
    port: String,
    user: String,
}

fn address(s: &str) -> Result<Address, Error> {
    let mut a = Address {
        database: String::new(),
        host: "localhost".into(),
        password: String::new(),
        port: "5432".into(),
        user: "postgres".into(),
    };
    if let Some(rest) = s
        .strip_prefix("postgres://")
        .or_else(|| s.strip_prefix("postgresql://"))
    {
        let rest = rest.split('?').next().unwrap_or_default();
        let (credentials, rest) = rest.rsplit_once('@').unwrap_or(("", rest));
        let (user, password) = credentials.split_once(':').unwrap_or((credentials, ""));
        let (server, database) = rest.split_once('/').unwrap_or((rest, ""));
        let (host, port) = server.split_once(':').unwrap_or((server, ""));
        for (field, value) in [
            (&mut a.user, unescape(user)),
            (&mut a.password, unescape(password)),
            (&mut a.host, host.to_string()),
            (&mut a.port, port.to_string()),
            (&mut a.database, unescape(database)),
        ] {
            if !value.is_empty() {
                *field = value;
            }
        }
    } else {
        for pair in s.split_whitespace() {
            let (key, value) = pair
                .split_once('=')
                .ok_or_else(|| failed(format!("`{pair}` is not key=value")))?;
            let value = value.trim_matches('\'').to_string();
            match key {
                "dbname" => a.database = value,
                "host" => a.host = value,
                "password" => a.password = value,
                "port" => a.port = value,
                "user" => a.user = value,
                _ => {}
            }
        }
    }
    if a.database.is_empty() {
        a.database = a.user.clone();
    }
    Ok(a)
}

impl Session {
    fn send(&mut self, out: &BytesMut) -> Result<(), Error> {
        self.stream.write_all(out).map_err(other)
    }

    fn next(&mut self) -> Result<Message, Error> {
        loop {
            if let Some(m) = Message::parse(&mut self.buffer).map_err(other)? {
                return Ok(m);
            }
            let mut chunk = [0u8; 8192];
            match self.stream.read(&mut chunk).map_err(other)? {
                0 => return Err(other("the server closed the connection")),
                n => self.buffer.extend_from_slice(&chunk[..n]),
            }
        }
    }

    fn authenticate(&mut self, a: &Address) -> Result<(), Error> {
        let mut out = BytesMut::new();
        let params = [
            ("user", a.user.as_str()),
            ("database", a.database.as_str()),
            ("TimeZone", "UTC"),
            ("DateStyle", "ISO"),
            ("IntervalStyle", "iso_8601"),
        ];
        frontend::startup_message(params.into_iter(), &mut out).map_err(failed)?;
        self.send(&out)?;
        let password = a.password.as_bytes();
        let mut scram = None;
        loop {
            out.clear();
            match self.next()? {
                Message::AuthenticationCleartextPassword => {
                    frontend::password_message(password, &mut out).map_err(failed)?;
                    self.send(&out)?;
                }
                Message::AuthenticationMd5Password(body) => {
                    let hash = md5_hash(a.user.as_bytes(), password, body.salt());
                    frontend::password_message(hash.as_bytes(), &mut out).map_err(failed)?;
                    self.send(&out)?;
                }
                Message::AuthenticationSasl(body) => {
                    let mut mechanisms = body.mechanisms();
                    let mut offered = false;
                    while let Some(m) = mechanisms.next().map_err(failed)? {
                        offered |= m == sasl::SCRAM_SHA_256;
                    }
                    if !offered {
                        return Err(failed("the server offers no SCRAM-SHA-256"));
                    }
                    let s = sasl::ScramSha256::new(password, sasl::ChannelBinding::unsupported());
                    frontend::sasl_initial_response(sasl::SCRAM_SHA_256, s.message(), &mut out)
                        .map_err(failed)?;
                    self.send(&out)?;
                    scram = Some(s);
                }
                Message::AuthenticationSaslContinue(body) => {
                    let s = scram
                        .as_mut()
                        .ok_or_else(|| failed("unexpected SASL step"))?;
                    s.update(body.data()).map_err(failed)?;
                    frontend::sasl_response(s.message(), &mut out).map_err(failed)?;
                    self.send(&out)?;
                }
                Message::AuthenticationSaslFinal(body) => {
                    let s = scram
                        .as_mut()
                        .ok_or_else(|| failed("unexpected SASL step"))?;
                    s.finish(body.data()).map_err(failed)?;
                }
                Message::ErrorResponse(body) => return Err(failed(db_error(&body).as_text)),
                Message::ReadyForQuery(_) => return Ok(()),
                _ => {}
            }
        }
    }

    /// Runs `statement` with `params`: its columns, its rows as text
    /// (`None` for NULL), and the row count its command tag reports.
    #[allow(clippy::type_complexity)]
    fn run(
        &mut self,
        statement: &str,
        params: &[ParameterValue],
    ) -> Result<(Vec<(String, u32)>, Vec<Vec<Option<Vec<u8>>>>, u64), Error> {
        let mut out = BytesMut::new();
        let texts = params
            .iter()
            .map(parameter)
            .collect::<Result<Vec<_>, _>>()?;
        frontend::parse("", statement, texts.iter().map(|(oid, _)| *oid), &mut out)
            .map_err(other)?;
        frontend::bind(
            "",
            "",
            texts.iter().map(|(oid, _)| i16::from(*oid == BYTEA)),
            texts.iter(),
            |(_, text), out| {
                Ok::<_, Box<dyn std::error::Error + Sync + Send>>(match text {
                    Some(t) => {
                        out.extend_from_slice(t);
                        IsNull::No
                    }
                    None => IsNull::Yes,
                })
            },
            Some(0),
            &mut out,
        )
        .map_err(|e| match e {
            frontend::BindError::Conversion(e) => other(e),
            frontend::BindError::Serialization(e) => other(e),
        })?;
        frontend::describe(b'P', "", &mut out).map_err(other)?;
        frontend::execute("", 0, &mut out).map_err(other)?;
        frontend::sync(&mut out);
        self.send(&out)?;

        let (mut columns, mut rows, mut count, mut failure) = (Vec::new(), Vec::new(), 0, None);
        loop {
            match self.next()? {
                Message::RowDescription(body) => {
                    let mut fields = body.fields();
                    while let Some(f) = fields.next().map_err(other)? {
                        columns.push((f.name().to_string(), f.type_oid()));
                    }
                }
                Message::DataRow(body) => {
                    let mut ranges = body.ranges();
                    let mut row = Vec::new();
                    while let Some(range) = ranges.next().map_err(other)? {
                        row.push(range.map(|r| body.buffer()[r].to_vec()));
                    }
                    rows.push(row);
                }
                Message::CommandComplete(body) => {
                    let tag = body.tag().map_err(other)?;
                    count = tag
                        .rsplit(' ')
                        .next()
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(0);
                }
                Message::ErrorResponse(body) => {
                    failure = Some(Error::QueryFailed(QueryError::DbError(db_error(&body))))
                }
                Message::ReadyForQuery(_) => break,
                _ => {}
            }
        }
        match failure {
            Some(e) => Err(e),
            None => Ok((columns, rows, count)),
        }
    }
}

const BOOL: u32 = 16;
const BYTEA: u32 = 17;
const INT8: u32 = 20;
const INT2: u32 = 21;
const INT4: u32 = 23;
const TEXT: u32 = 25;
const JSONB: u32 = 3802;
const FLOAT4: u32 = 700;
const FLOAT8: u32 = 701;
const BPCHAR: u32 = 1042;
const VARCHAR: u32 = 1043;
const DATE: u32 = 1082;
const TIME: u32 = 1083;
const TIMESTAMP: u32 = 1114;
const TIMESTAMPTZ: u32 = 1184;
const INTERVAL: u32 = 1186;
const NUMERIC: u32 = 1700;
const UUID: u32 = 2950;
const INT4RANGE: u32 = 3904;
const NUMRANGE: u32 = 3906;
const INT8RANGE: u32 = 3926;
const INT4_ARRAY: u32 = 1007;
const INT8_ARRAY: u32 = 1016;
const TEXT_ARRAY: u32 = 1009;
const VARCHAR_ARRAY: u32 = 1015;
const NUMERIC_ARRAY: u32 = 1231;

fn data_type(oid: u32) -> DbDataType {
    match oid {
        BOOL => DbDataType::Boolean,
        INT2 => DbDataType::Int16,
        INT4 => DbDataType::Int32,
        INT8 => DbDataType::Int64,
        FLOAT4 => DbDataType::Floating32,
        FLOAT8 => DbDataType::Floating64,
        TEXT | VARCHAR | BPCHAR => DbDataType::Str,
        BYTEA => DbDataType::Binary,
        DATE => DbDataType::Date,
        TIME => DbDataType::Time,
        TIMESTAMP | TIMESTAMPTZ => DbDataType::Datetime,
        UUID => DbDataType::Uuid,
        JSONB => DbDataType::Jsonb,
        NUMERIC => DbDataType::Decimal,
        INT4RANGE => DbDataType::RangeInt32,
        INT8RANGE => DbDataType::RangeInt64,
        NUMRANGE => DbDataType::RangeDecimal,
        INT4_ARRAY => DbDataType::ArrayInt32,
        INT8_ARRAY => DbDataType::ArrayInt64,
        NUMERIC_ARRAY => DbDataType::ArrayDecimal,
        TEXT_ARRAY | VARCHAR_ARRAY => DbDataType::ArrayStr,
        INTERVAL => DbDataType::Interval,
        oid => DbDataType::Other(format!("oid {oid}")),
    }
}

/// `YYYY-MM-DD`.
fn date(s: &str) -> Option<(i32, u8, u8)> {
    let (s, bc) = match s.strip_suffix(" BC") {
        Some(s) => (s, true),
        None => (s, false),
    };
    let mut parts = s.splitn(3, '-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    Some((if bc { 1 - year } else { year }, month, day))
}

/// `HH:MM:SS[.ffffff]`, ignoring any zone (the session is UTC).
fn time(s: &str) -> Option<(u8, u8, u8, u32)> {
    let s = s.split(['+', '-']).next()?;
    let (hms, fraction) = s.split_once('.').unwrap_or((s, ""));
    let mut parts = hms.splitn(3, ':');
    let hour = parts.next()?.parse().ok()?;
    let minute = parts.next()?.parse().ok()?;
    let second = parts.next()?.parse().ok()?;
    let nanos = if fraction.is_empty() {
        0
    } else {
        format!("{fraction:0<9}")[..9].parse().ok()?
    };
    Some((hour, minute, second, nanos))
}

fn datetime(s: &str) -> Option<(i32, u8, u8, u8, u8, u8, u32)> {
    let (d, t) = s.split_once(' ')?;
    let (y, mo, da) = date(d)?;
    let (h, mi, se, ns) = time(t)?;
    Some((y, mo, da, h, mi, se, ns))
}

/// ISO 8601 `P…Y…M…DT…H…M…S`.
fn interval(s: &str) -> Option<Interval> {
    let mut iv = Interval {
        micros: 0,
        days: 0,
        months: 0,
    };
    let mut in_time = false;
    let mut number = String::new();
    for c in s.strip_prefix('P')?.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' | '.' | '-' => number.push(c),
            unit => {
                let n: f64 = number.parse().ok()?;
                number.clear();
                match (in_time, unit) {
                    (false, 'Y') => iv.months += 12 * n as i32,
                    (false, 'M') => iv.months += n as i32,
                    (false, 'W') => iv.days += 7 * n as i32,
                    (false, 'D') => iv.days += n as i32,
                    (true, 'H') => iv.micros += (n * 3_600_000_000.0) as i64,
                    (true, 'M') => iv.micros += (n * 60_000_000.0) as i64,
                    (true, 'S') => iv.micros += (n * 1_000_000.0).round() as i64,
                    _ => return None,
                }
            }
        }
    }
    Some(iv)
}

/// `{a,"b c",NULL}` into its elements.
fn array(s: &str) -> Option<Vec<Option<String>>> {
    let inner = s.strip_prefix('{')?.strip_suffix('}')?;
    let mut out = Vec::new();
    if inner.is_empty() {
        return Some(out);
    }
    let mut chars = inner.chars().peekable();
    loop {
        if chars.peek() == Some(&'"') {
            chars.next();
            let mut item = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => item.push(chars.next()?),
                    '"' => break,
                    c => item.push(c),
                }
            }
            out.push(Some(item));
        } else {
            let item: String = std::iter::from_fn(|| chars.next_if(|c| *c != ',')).collect();
            out.push((item != "NULL").then_some(item));
        }
        match chars.next() {
            Some(',') => {}
            None => return Some(out),
            Some(_) => return None,
        }
    }
}

/// `[lo,hi)`, `(,hi]`, `empty`: each bound and whether it is inclusive.
#[allow(clippy::type_complexity)]
fn range(
    s: &str,
) -> Option<(
    Option<(String, RangeBoundKind)>,
    Option<(String, RangeBoundKind)>,
)> {
    if s == "empty" {
        return Some((None, None));
    }
    let kind = |inclusive: bool| {
        if inclusive {
            RangeBoundKind::Inclusive
        } else {
            RangeBoundKind::Exclusive
        }
    };
    let lower = kind(s.starts_with('['));
    let upper = kind(s.ends_with(']'));
    let (lo, hi) = s.get(1..s.len() - 1)?.split_once(',')?;
    let bound = |b: &str, k| (!b.is_empty()).then(|| (b.trim_matches('"').to_string(), k));
    Some((bound(lo, lower), bound(hi, upper)))
}

fn bounds<T>(
    r: (
        Option<(String, RangeBoundKind)>,
        Option<(String, RangeBoundKind)>,
    ),
    parse: impl Fn(&str) -> Option<T>,
) -> Option<(Option<(T, RangeBoundKind)>, Option<(T, RangeBoundKind)>)> {
    let each = |b: Option<(String, RangeBoundKind)>| match b {
        Some((v, k)) => parse(&v).map(|v| Some((v, k))),
        None => Some(None),
    };
    Some((each(r.0)?, each(r.1)?))
}

fn numbers<T: std::str::FromStr>(items: Vec<Option<String>>) -> Option<Vec<Option<T>>> {
    items
        .into_iter()
        .map(|i| match i {
            Some(v) => v.parse().ok().map(Some),
            None => Some(None),
        })
        .collect()
}

/// A column's text as the value its type reads as.
fn value(oid: u32, bytes: &[u8]) -> DbValue {
    let s = String::from_utf8_lossy(bytes).into_owned();
    let read = || -> Option<DbValue> {
        Some(match oid {
            BOOL => DbValue::Boolean(s == "t"),
            INT2 => DbValue::Int16(s.parse().ok()?),
            INT4 => DbValue::Int32(s.parse().ok()?),
            INT8 => DbValue::Int64(s.parse().ok()?),
            FLOAT4 => DbValue::Floating32(s.parse().ok()?),
            FLOAT8 => DbValue::Floating64(s.parse().ok()?),
            TEXT | VARCHAR | BPCHAR => DbValue::Str(s.clone()),
            BYTEA => {
                let hex = s.strip_prefix("\\x")?;
                DbValue::Binary(
                    (0..hex.len() / 2)
                        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok())
                        .collect::<Option<_>>()?,
                )
            }
            DATE => DbValue::Date(date(&s)?),
            TIME => DbValue::Time(time(&s)?),
            TIMESTAMP | TIMESTAMPTZ => DbValue::Datetime(datetime(&s)?),
            UUID => DbValue::Uuid(s.clone()),
            JSONB => DbValue::Jsonb(bytes.to_vec()),
            NUMERIC => DbValue::Decimal(s.clone()),
            INT4RANGE => DbValue::RangeInt32(bounds(range(&s)?, |b| b.parse().ok())?),
            INT8RANGE => DbValue::RangeInt64(bounds(range(&s)?, |b| b.parse().ok())?),
            NUMRANGE => DbValue::RangeDecimal(range(&s)?),
            INT4_ARRAY => DbValue::ArrayInt32(numbers(array(&s)?)?),
            INT8_ARRAY => DbValue::ArrayInt64(numbers(array(&s)?)?),
            NUMERIC_ARRAY => DbValue::ArrayDecimal(array(&s)?),
            TEXT_ARRAY | VARCHAR_ARRAY => DbValue::ArrayStr(array(&s)?),
            INTERVAL => DbValue::Interval(interval(&s)?),
            _ => return None,
        })
    };
    read().unwrap_or_else(|| DbValue::Unsupported(bytes.to_vec()))
}

/// Days since 1970-01-01 as a civil date (Howard Hinnant's algorithm).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

fn ymd(y: i32, m: u8, d: u8) -> String {
    if y <= 0 {
        format!("{:04}-{m:02}-{d:02} BC", 1 - y)
    } else {
        format!("{y:04}-{m:02}-{d:02}")
    }
}

fn hms(h: u8, m: u8, s: u8, ns: u32) -> String {
    format!("{h:02}:{m:02}:{s:02}.{ns:09}")
}

fn quoted(items: impl Iterator<Item = Option<String>>) -> String {
    let items: Vec<String> = items
        .map(|i| match i {
            Some(v) => format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\"")),
            None => "NULL".into(),
        })
        .collect();
    format!("{{{}}}", items.join(","))
}

fn range_text<T: ToString>(
    (lo, hi): &(Option<(T, RangeBoundKind)>, Option<(T, RangeBoundKind)>),
) -> String {
    let open = match lo {
        Some((_, RangeBoundKind::Inclusive)) => '[',
        _ => '(',
    };
    let close = match hi {
        Some((_, RangeBoundKind::Inclusive)) => ']',
        _ => ')',
    };
    let text = |b: &Option<(T, RangeBoundKind)>| b.as_ref().map(|(v, _)| v.to_string());
    format!(
        "{open}{},{}{close}",
        text(lo).unwrap_or_default(),
        text(hi).unwrap_or_default()
    )
}

/// A parameter's type and its text (raw bytes for `binary`); text the
/// server types from the statement goes as unknown (0), so a `str`
/// fills a varchar, a uuid or a date column alike.
fn parameter(p: &ParameterValue) -> Result<(u32, Option<Vec<u8>>), Error> {
    use ParameterValue as P;
    let text = |oid: u32, s: String| Ok((oid, Some(s.into_bytes())));
    match p {
        P::Boolean(b) => text(BOOL, if *b { "t" } else { "f" }.into()),
        P::Int8(i) => text(INT2, i.to_string()),
        P::Int16(i) => text(INT2, i.to_string()),
        P::Int32(i) => text(INT4, i.to_string()),
        P::Int64(i) => text(INT8, i.to_string()),
        P::Floating32(f) => text(FLOAT4, f.to_string()),
        P::Floating64(f) => text(FLOAT8, f.to_string()),
        P::Str(s) => text(0, s.clone()),
        P::Binary(b) => Ok((BYTEA, Some(b.clone()))),
        P::Date((y, m, d)) => text(DATE, ymd(*y, *m, *d)),
        P::Time((h, mi, s, ns)) => text(TIME, hms(*h, *mi, *s, *ns)),
        P::Datetime((y, mo, d, h, mi, s, ns)) => text(
            TIMESTAMP,
            format!("{} {}", ymd(*y, *mo, *d), hms(*h, *mi, *s, *ns)),
        ),
        P::Timestamp(seconds) => {
            let (y, m, d) = civil(seconds.div_euclid(86_400));
            let s = seconds.rem_euclid(86_400);
            let date = ymd(y as i32, m as u8, d as u8);
            let time = hms((s / 3600) as u8, (s / 60 % 60) as u8, (s % 60) as u8, 0);
            text(TIMESTAMPTZ, format!("{date} {time}+00"))
        }
        P::Uuid(u) => text(UUID, u.clone()),
        P::Jsonb(j) => text(
            JSONB,
            String::from_utf8(j.clone())
                .map_err(|e| Error::BadParameter(format!("jsonb is not UTF-8: {e}")))?,
        ),
        P::Decimal(d) => text(NUMERIC, d.clone()),
        P::RangeInt32(r) => text(INT4RANGE, range_text(r)),
        P::RangeInt64(r) => text(INT8RANGE, range_text(r)),
        P::RangeDecimal(r) => text(NUMRANGE, range_text(r)),
        P::ArrayInt32(a) => text(
            INT4_ARRAY,
            quoted(a.iter().map(|i| i.map(|i| i.to_string()))),
        ),
        P::ArrayInt64(a) => text(
            INT8_ARRAY,
            quoted(a.iter().map(|i| i.map(|i| i.to_string()))),
        ),
        P::ArrayDecimal(a) => text(NUMERIC_ARRAY, quoted(a.iter().cloned())),
        P::ArrayStr(a) => text(TEXT_ARRAY, quoted(a.iter().cloned())),
        P::Interval(i) => text(
            INTERVAL,
            format!(
                "{} months {} days {} microseconds",
                i.months, i.days, i.micros
            ),
        ),
        P::DbNull => Ok((0, None)),
    }
}

impl GuestConnection for Connection {
    fn open(address_: String) -> Result<exports::spin::postgres::postgres::Connection, Error> {
        let a = address(&address_)?;
        let stream = TcpStream::connect(format!("{}:{}", a.host, a.port)).map_err(failed)?;
        let mut session = Session {
            buffer: BytesMut::new(),
            stream,
        };
        session.authenticate(&a)?;
        Ok(exports::spin::postgres::postgres::Connection::new(
            Connection(RefCell::new(session)),
        ))
    }

    fn query(&self, statement: String, params: Vec<ParameterValue>) -> Result<RowSet, Error> {
        let (columns, rows, _) = self.0.borrow_mut().run(&statement, &params)?;
        let rows = rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .zip(&columns)
                    .map(|(cell, (_, oid))| match cell {
                        Some(bytes) => value(*oid, &bytes),
                        None => DbValue::DbNull,
                    })
                    .collect()
            })
            .collect();
        let columns = columns
            .into_iter()
            .map(|(name, oid)| Column {
                name,
                data_type: data_type(oid),
            })
            .collect();
        Ok(RowSet { columns, rows })
    }

    fn execute(&self, statement: String, params: Vec<ParameterValue>) -> Result<u64, Error> {
        Ok(self.0.borrow_mut().run(&statement, &params)?.2)
    }
}

export!(Component);
