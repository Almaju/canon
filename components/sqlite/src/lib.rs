//! `spin:sqlite@3.1.0` over a real SQLite, for any WASI host: a database
//! named `name` is the file `name.db` in the host's preopened directory.
use std::cell::RefCell;

use exports::spin::sqlite::sqlite::{
    Error, Guest, GuestConnection, QueryResult, RowResult, Value,
};
use rusqlite::types::{ToSqlOutput, ValueRef};

wit_bindgen::generate!({
    world: "canon:sqlite/sqlite",
    path: ["../../packages/canon/sqlite/wit", "wit"],
    generate_all,
});

struct Component;

struct Connection(RefCell<rusqlite::Connection>);

impl Guest for Component {
    type Connection = Connection;
}

fn io(e: impl std::fmt::Display) -> Error {
    Error::Io(e.to_string())
}

impl rusqlite::ToSql for Value {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed(match self {
            Value::Integer(i) => ValueRef::Integer(*i),
            Value::Real(r) => ValueRef::Real(*r),
            Value::Text(t) => ValueRef::Text(t.as_bytes()),
            Value::Blob(b) => ValueRef::Blob(b),
            Value::Null => ValueRef::Null,
        }))
    }
}

fn value(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Integer(i) => Value::Integer(i),
        ValueRef::Real(r) => Value::Real(r),
        ValueRef::Text(t) => Value::Text(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::Blob(b.to_vec()),
        ValueRef::Null => Value::Null,
    }
}

impl GuestConnection for Connection {
    fn open(database: String) -> Result<exports::spin::sqlite::sqlite::Connection, Error> {
        if database.is_empty()
            || !database
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(Error::NoSuchDatabase);
        }
        let conn = rusqlite::Connection::open(format!("{database}.db")).map_err(io)?;
        Ok(exports::spin::sqlite::sqlite::Connection::new(Connection(
            RefCell::new(conn),
        )))
    }

    fn execute(&self, statement: String, parameters: Vec<Value>) -> Result<QueryResult, Error> {
        let conn = self.0.borrow();
        let mut stmt = conn.prepare(&statement).map_err(io)?;
        let columns: Vec<String> = stmt.column_names().iter().map(|c| c.to_string()).collect();
        let n = columns.len();
        let mut rows = stmt
            .query(rusqlite::params_from_iter(parameters.iter()))
            .map_err(io)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(io)? {
            let values = (0..n)
                .map(|i| row.get_ref(i).map(value).map_err(io))
                .collect::<Result<_, _>>()?;
            out.push(RowResult { values });
        }
        Ok(QueryResult { columns, rows: out })
    }

    fn last_insert_rowid(&self) -> i64 {
        self.0.borrow().last_insert_rowid()
    }

    fn changes(&self) -> u64 {
        self.0.borrow().changes()
    }
}

export!(Component);
