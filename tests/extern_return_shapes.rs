//! End-to-end pins for extern results the adapters read back
//! (`canonc/src/bound/readout.can`).
//!
//! Most pin the *build* half: the
//! program compiles to a component that passes wasmparser validation
//! (codegen aborts the process on invalid wasm, so a zero-exit
//! `canon build` subprocess is the assertion — this is exactly where
//! the old "type-checks but fails at build" gap used to bite). The
//! scalar-list decode and the database pin also run, on the real
//! wasmtime host or a test one.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use wasmtime::component::{
    Component, Linker, Resource, ResourceTable, ResourceType, TypedFunc, Val,
};
use wasmtime::{Engine, Store};
use wasmtime_wasi::p2::pipe::MemoryOutputPipe;
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

/// Build a unique tmpdir under `target/extern-shape-tmp/<name>` (same
/// pattern as `tests/install_test.rs` — `target/` is gitignored and a
/// per-test subdirectory avoids cross-process collisions).
fn tmpdir(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("target");
    p.push("extern-shape-tmp");
    p.push(name);
    if p.exists() {
        fs::remove_dir_all(&p).expect("could not clean tmpdir");
    }
    fs::create_dir_all(&p).expect("could not create tmpdir");
    p
}

/// Stand up a minimal project: one WIT interface under `wit/` (the
/// import declaration `canon build` installs bindings from) and a
/// `main.can`.
fn write_project(root: &Path, wit: &str, main_src: &str) {
    fs::create_dir_all(root.join("wit")).expect("create wit dir");
    fs::write(root.join("wit").join("demo.wit"), wit).expect("write wit");
    fs::write(root.join("main.can"), main_src).expect("write main");
}

fn assert_builds(root: &Path) {
    let out = common::run_canon_subcommand("build", &root.join("main.can"), &[]);
    assert_eq!(
        out.exit_code,
        Some(0),
        "`canon build` failed:\nstdout: {}\nstderr: {}",
        out.stdout,
        out.stderr
    );
    assert!(
        root.join("build").join("main").join("main.wasm").exists(),
        "build should produce main.wasm"
    );
}

/// A binding returning `option<s64>` compiles and the emitted component
/// validates: the `option<s64>` decodes into a Canon `Option` struct
/// that union dispatch can consume.
#[test]
fn option_scalar_return_builds() {
    let root = tmpdir("option_scalar");
    write_project(
        &root,
        "package demo:opt@0.1.0;\n\ninterface opt {\n    maybe-value: func() -> option<s64>;\n}\n",
        r#"MaybeValue & Opt from demo.opt.opt

Run -> Nothing ! Opt & Output
  ! new Output = old Output then "none" when MaybeValue(Opt) = Nothing
  ! new Output = old Output then Int when MaybeValue(Opt) = Int
"#,
    );
    assert_builds(&root);
}

/// `?` on a scalar-option binding return compiles: the decoded value is
/// a plain Canon `Option` struct, so the payload extraction reads the
/// i64 slot at +4 like any user-constructed Option.
#[test]
fn option_scalar_try_extraction_builds() {
    let root = tmpdir("option_scalar_try");
    write_project(
        &root,
        "package demo:opt@0.1.0;\n\ninterface opt {\n    maybe-value: func() -> option<s64>;\n}\n",
        r#"MaybeValue & Opt from demo.opt.opt

Opt -> Shown | Nothing
  ! Shown = MaybeValue(Opt)

Run -> Nothing ! Opt & Output
  ! new Output = old Output then "none" when Shown(Opt) = Nothing
  ! new Output = old Output then Shown when Shown(Opt) = Shown

Shown = Int
"#,
    );
    assert_builds(&root);
}

/// A binding returning `list<s64>` (a 64-bit element, the stride that
/// matches Canon's own list layout) compiles and validates — the list
/// is passed through as written.
#[test]
fn list_wide_scalar_return_builds() {
    let root = tmpdir("list_wide_scalar");
    write_project(
        &root,
        // Not named `values` — the stdlib map's `Values` would collide.
        "package demo:vals@0.1.0;\n\ninterface vals {\n    host-values: func() -> list<s64>;\n}\n",
        r"HostValues & Vals from demo.vals.vals

Run -> Nothing ! Output & Vals
  ! new Output = old Output then Length(HostValues(Vals))
",
    );
    assert_builds(&root);
}

/// The narrow-element path (`list<u8>`, stride read back per-width from
/// the vendored WIT): `get-random-bytes` resolves from the bundled
/// stdlib bindings, and the list the real host hands back decodes to
/// as many elements as were asked for.
#[test]
fn list_narrow_scalar_return_runs() {
    let root = tmpdir("list_narrow_scalar");
    fs::write(
        root.join("main.can"),
        r"Run -> Nothing ! Output & Random
  ! new Output = old Output then Length(GetRandomBytes(4))
",
    )
    .expect("write main");
    assert_builds(&root);
    assert_eq!(run_on_host(&root, |_| Ok(())), "4\n");
}

/// A WIT bare `result;` return (no ok/err payloads) compiles: the
/// single-i32 discriminant is boxed into a Canon `Result` struct, the
/// component-level import type is a real `result<_, _>`, and Err/Ok
/// dispatch consumes it like any user-constructed Result. Validation
/// would fail if the lowered core signature disagreed with the
/// component type — exactly the old gap.
#[test]
fn bare_result_return_builds() {
    let root = tmpdir("bare_result");
    write_project(
        &root,
        "package demo:sync@0.1.0;\n\ninterface sync {\n    sync-all: func() -> result;\n}\n",
        r#"Sync & SyncAll from demo.sync.sync

Run -> Nothing ! Output & Sync
  ! new Output = old Output then "failed" when SyncAll(Sync) = Nothing
  ! new Output = old Output then "synced" when SyncAll(Sync) = SyncAll
"#,
    );
    assert_builds(&root);
}

/// What a host-run program printed.
fn run_on_host(
    root: &Path,
    host: impl FnOnce(&mut Linker<Host>) -> wasmtime::Result<()>,
) -> String {
    let bytes =
        fs::read(root.join("build").join("main").join("main.wasm")).expect("read main.wasm");
    let stdout = MemoryOutputPipe::new(1 << 16);
    let engine = Engine::default();
    let mut linker = Linker::new(&engine);
    wasmtime_wasi::p3::add_to_linker(&mut linker).expect("link WASI");
    host(&mut linker).expect("link the host interface");
    let ctx = WasiCtxBuilder::new().stdout(stdout.clone()).build();
    let mut store = Store::new(
        &engine,
        Host {
            ctx,
            table: ResourceTable::new(),
        },
    );
    let component = Component::new(&engine, bytes).expect("valid component");
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio")
        .block_on(async {
            let instance = linker
                .instantiate_async(&mut store, &component)
                .await
                .expect("instantiate");
            let run = instance
                .get_export_index(&mut store, None, "wasi:cli/run@0.3.3")
                .and_then(|iface| instance.get_export_index(&mut store, Some(&iface), "run"))
                .expect("run export");
            let run: TypedFunc<(), (Result<(), ()>,)> =
                instance.get_typed_func(&mut store, run).expect("run type");
            let (outcome,) = store
                .run_concurrent(async move |store| run.call_concurrent(store, ()).await)
                .await
                .and_then(|inner| inner)
                .expect("run completes");
            assert_eq!(outcome, Ok(()), "the program failed");
        });
    String::from_utf8(stdout.contents().to_vec()).expect("utf-8 output")
}

struct Host {
    ctx: WasiCtx,
    table: ResourceTable,
}

impl WasiView for Host {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

struct Connection;
struct DbError;

/// Resources, records and variants, end to end: the shape of
/// `wasi:sql` — a static that opens a resource or fails with one, a
/// method on the failure, and a query taking a borrowed handle and a
/// `list<string>` that returns rows of a variant. The binding's inputs
/// are alphabetical (`Connection * List<String> * String`), the WIT's
/// are not; the host sees them in the WIT's order.
#[test]
fn resources_records_and_variants_round_trip() {
    let root = tmpdir("db");
    write_project(
        &root,
        "package demo:db@0.1.0;\n\ninterface db {\n    resource error {\n        trace: func() -> string;\n    }\n    resource connection {\n        open: static func(name: string) -> result<connection, error>;\n    }\n    variant value {\n        boolean(bool),\n        int32(s32),\n        null,\n        str(string),\n    }\n    record row {\n        field-name: string,\n        value: value,\n    }\n    type params = list<string>;\n    query: func(c: borrow<connection>, q: string, params: params) -> result<list<row>, error>;\n}\n",
        r#"Boolean & Int32 & Str from demo.db.db.value
Db & Error & Open & Params & Query & Trace from demo.db.db
Row from demo.db.db.row

Error -> Text
  Text = Trace(Error)

FirstLine = Text

Nothing -> FirstLine
  FirstLine = "opened" when Open("missing") = Open
  FirstLine = Trace(Error) when Open("missing") = Error

Nothing -> SecondLine | Error ! Db
  ! SecondLine = Json(Shown(Query(Open("demo") & Params("a" then "b") & "select")))

Row -> Shown
  Shown = "{FieldName(Row)}=null" when Value(Row) = Null
  Shown = "{FieldName(Row)}={Int32}" when Value(Row) = Int32
  Shown = "{FieldName(Row)}={Str}" when Value(Row) = Str
  Shown = "{FieldName(Row)}={Text(Boolean)}" when Value(Row) = Boolean

Run -> Nothing ! Db & Output
  ! new Output = old Output then FirstLine() then SecondLine()

SecondLine = Text
Shown = Text
"#,
    );
    assert_builds(&root);
    let printed = run_on_host(&root, |linker| {
        let mut db = linker.instance("demo:db/db@0.1.0")?;
        db.resource("connection", ResourceType::host::<Connection>(), |_, _| {
            Ok(())
        })?;
        db.resource("error", ResourceType::host::<DbError>(), |_, _| Ok(()))?;
        db.func_new(
            "[static]connection.open",
            |mut store, _, params, results| {
                let Val::String(name) = &params[0] else {
                    unreachable!()
                };
                let opened = if name == "demo" {
                    Ok(Val::Resource(
                        Resource::<Connection>::new_own(1).try_into_resource_any(&mut store)?,
                    ))
                } else {
                    Err(Val::Resource(
                        Resource::<DbError>::new_own(1).try_into_resource_any(&mut store)?,
                    ))
                };
                results[0] = Val::Result(
                    opened
                        .map(|v| Some(Box::new(v)))
                        .map_err(|e| Some(Box::new(e))),
                );
                Ok(())
            },
        )?;
        // A borrow lifted from the guest is the host's to release:
        // taking it as a typed handle does.
        db.func_new("[method]error.trace", |mut store, _, params, results| {
            let Val::Resource(error) = &params[0] else {
                unreachable!()
            };
            Resource::<DbError>::try_from_resource_any(*error, &mut store)?;
            results[0] = Val::String("no such database".into());
            Ok(())
        })?;
        db.func_new("query", |mut store, _, params, results| {
            let Val::Resource(connection) = &params[0] else {
                unreachable!()
            };
            Resource::<Connection>::try_from_resource_any(*connection, &mut store)?;
            let (Val::String(q), Val::List(args)) = (&params[1], &params[2]) else {
                panic!("query takes its inputs in the WIT's order: {params:?}");
            };
            let args: Vec<String> = args
                .iter()
                .map(|a| match a {
                    Val::String(s) => s.clone(),
                    other => panic!("{other:?}"),
                })
                .collect();
            let row = |name: &str, value: Val| {
                Val::Record(vec![
                    ("field-name".into(), Val::String(name.into())),
                    ("value".into(), value),
                ])
            };
            let case =
                |name: &str, payload: Option<Val>| Val::Variant(name.into(), payload.map(Box::new));
            let rows = vec![
                row(q, case("str", Some(Val::String(args.join(","))))),
                row("n", case("int32", Some(Val::S32(-7)))),
                row("flag", case("boolean", Some(Val::Bool(true)))),
                row("nothing", case("null", None)),
            ];
            results[0] = Val::Result(Ok(Some(Box::new(Val::List(rows)))));
            Ok(())
        })?;
        Ok(())
    });
    assert_eq!(
        printed,
        "no such database\n[\"select=a,b\",\"n=-7\",\"flag=True\",\"nothing=null\"]\n"
    );
}

/// A dependency carries the WIT its bindings import: copied in place with
/// its `wit/` (`<name>@<version>/wit/`), it gets bindings of its own,
/// imported in its sources as in its own repository, and the program
/// built from it imports the dependency's interface.
#[test]
fn a_dependency_brings_its_own_wit() {
    let root = tmpdir("dep-wit");
    fs::create_dir_all(root.join("wit")).expect("create the project's wit dir");
    let dep = root.join("greet@1.0.0");
    fs::create_dir_all(dep.join("wit")).expect("create dep wit dir");
    fs::write(
        dep.join("wit").join("greet.wit"),
        "package acme:greet@0.1.0;\n\ninterface greet {\n    hello: func(name: string) -> string;\n}\n",
    )
    .expect("write dep wit");
    fs::write(
        dep.join("greeting.can"),
        r"Greet & Hello from acme.greet.greet

Greeting = Hello

Text -> Greeting ! Greet
  ! Greeting = Hello(Text)
",
    )
    .expect("write dep source");
    fs::write(
        root.join("main.can"),
        r#"Greet from greet.acme.greet.greet
Greeting from greet

Run -> Nothing ! Greet & Output
  ! new Output = old Output then Greeting("Ada")
"#,
    )
    .expect("write main");
    assert_builds(&root);
    let printed = run_on_host(&root, |linker| {
        linker
            .instance("acme:greet/greet@0.1.0")?
            .func_new("hello", |_, _, params, results| {
                let Val::String(name) = &params[0] else {
                    unreachable!()
                };
                results[0] = Val::String(format!("hello, {name}"));
                Ok(())
            })
    });
    assert_eq!(printed, "hello, Ada\n");
}

/// A list parameter of compound values is written out in the WIT's
/// layout: the shape of `spin:sqlite` — a statement's parameters, a
/// variant of an integer, a float, text, bytes or nothing — echoed back
/// by the host as one row of a one-field record.
#[test]
fn list_of_variants_passes_as_a_parameter() {
    let root = tmpdir("sqlite");
    write_project(
        &root,
        "package demo:sqlite@0.1.0;\n\ninterface sqlite {\n    resource connection {\n        open: static func(database: string) -> result<connection, string>;\n        execute: func(statement: string, parameters: list<value>) -> result<query-result, string>;\n    }\n    record query-result {\n        columns: list<string>,\n        rows: list<row-result>,\n    }\n    record row-result {\n        values: list<value>,\n    }\n    variant value {\n        integer(s64),\n        real(f64),\n        text(string),\n        blob(list<u8>),\n        null,\n    }\n}\n",
        r#"Blob & Integer & Real & String & Value from demo.sqlite.sqlite.value
Execute & Open from demo.sqlite.sqlite
RowResult from demo.sqlite.sqlite.row-result

Line = Text

Nothing -> Line | Text
  Line = Folded(
    Rows(
      Execute(
        Open("default")
        & (Integer(7) then String("seven") then Real(1.5) then Blob(1 then 2 then 255) then Null)
        & "echo"
      )
    )
    & Line("")
    & (Line & RowResult -> Line
        = Folded(RowResult & Line & (Line & Value -> Line = "{Line}{Shown(Value)};"))
      )
  )

Run -> Nothing | Text ! Output
  ! new Output = old Output then Line()

Shown = Text

Value -> Shown
  Shown = "blob {Length(Blob)}" when Value = Blob
  Shown = "int {Integer}" when Value = Integer
  Shown = "null" when Value = Null
  Shown = "real {Real}" when Value = Real
  Shown = "text {String}" when Value = String
"#,
    );
    assert_builds(&root);
    let printed = run_on_host(&root, |linker| {
        let mut db = linker.instance("demo:sqlite/sqlite@0.1.0")?;
        db.resource("connection", ResourceType::host::<Connection>(), |_, _| {
            Ok(())
        })?;
        db.func_new("[static]connection.open", |mut store, _, _, results| {
            let connection =
                Resource::<Connection>::new_own(1).try_into_resource_any(&mut store)?;
            results[0] = Val::Result(Ok(Some(Box::new(Val::Resource(connection)))));
            Ok(())
        })?;
        db.func_new(
            "[method]connection.execute",
            |mut store, _, params, results| {
                let Val::Resource(connection) = &params[0] else {
                    unreachable!()
                };
                Resource::<Connection>::try_from_resource_any(*connection, &mut store)?;
                let Val::List(values) = &params[2] else {
                    panic!("execute takes its inputs in the WIT's order: {params:?}");
                };
                assert_eq!(
                    values[3],
                    Val::Variant(
                        "blob".into(),
                        Some(Box::new(Val::List(vec![
                            Val::U8(1),
                            Val::U8(2),
                            Val::U8(255)
                        ])))
                    )
                );
                let row = Val::Record(vec![("values".into(), Val::List(values.clone()))]);
                results[0] = Val::Result(Ok(Some(Box::new(Val::Record(vec![
                    ("columns".into(), Val::List(vec![Val::String("v".into())])),
                    ("rows".into(), Val::List(vec![row])),
                ])))));
                Ok(())
            },
        )?;
        Ok(())
    });
    assert_eq!(printed, "int 7;text seven;real 1.5;blob 3;null;\n");
}

/// The shapes left: records in a list, an enum as a refusal, a record that
/// may be missing, nested lists, narrow and wide numbers.
#[test]
fn records_enums_and_nested_lists_round_trip() {
    let root = tmpdir("wide");
    write_project(
        &root,
        "package demo:wide@0.1.0;\n\ninterface wide {\n    enum mood { calm, wild }\n    record spot { across: s32, name: string, up: u8 }\n    corner: func(turns: u8, scale: f64) -> option<spot>;\n    feeling: func() -> result<_, mood>;\n    names: func() -> list<list<string>>;\n    spread: func(spots: list<spot>) -> f32;\n}\n",
        r#"Across & Name & Spot & Up from demo.wide.wide.spot
Corner & Feeling & Names & Spread & Wide from demo.wide.wide
Mood from demo.wide.wide.mood

Cornered = Text
Felt = Text

Nothing -> Cornered ! Wide
  ! Cornered = "no corner" when Corner(2.5 & 3) = Nothing
  ! Cornered = Shown(Spot) when Corner(2.5 & 3) = Spot

Run -> Nothing ! Output & Wide
  ! new Output
    = old Output
        then Cornered()
        then Felt(Wide)
        then Json(Names(Wide))
        then Spread(
               Spot(Across = -1 & Name = "a" & Up = 255)
                 then Spot(Across = 2 & Name = "bc" & Up = 0)
             )

Shown = Text

Spot -> Shown
  Shown = "{Name(Spot)} {Across(Spot)} {Up(Spot)}"

Wide -> Felt
  ! Felt = "calm" when Feeling(Wide) = Mood & Mood = Calm
  ! Felt = "fine" when Feeling(Wide) = Feeling
  ! Felt = "wild" when Feeling(Wide) = Mood & Mood = Wild
"#,
    );
    assert_builds(&root);
    let printed = run_on_host(&root, |linker| {
        let mut wide = linker.instance("demo:wide/wide@0.1.0")?;
        wide.func_new("corner", |_, _, params, results| {
            assert_eq!(params, [Val::U8(3), Val::Float64(2.5)]);
            let spot = Val::Record(vec![
                ("across".into(), Val::S32(-40)),
                ("name".into(), Val::String("é".into())),
                ("up".into(), Val::U8(200)),
            ]);
            results[0] = Val::Option(Some(Box::new(spot)));
            Ok(())
        })?;
        wide.func_new("feeling", |_, _, _, results| {
            results[0] = Val::Result(Err(Some(Box::new(Val::Enum("wild".into())))));
            Ok(())
        })?;
        wide.func_new("names", |_, _, _, results| {
            let text = |s: &str| Val::String(s.into());
            results[0] = Val::List(vec![
                Val::List(vec![text("a"), text("bc")]),
                Val::List(vec![]),
                Val::List(vec![text("")]),
            ]);
            Ok(())
        })?;
        wide.func_new("spread", |_, _, params, results| {
            let spot = |across: i32, name: &str, up: u8| {
                Val::Record(vec![
                    ("across".into(), Val::S32(across)),
                    ("name".into(), Val::String(name.into())),
                    ("up".into(), Val::U8(up)),
                ])
            };
            assert_eq!(
                params,
                [Val::List(vec![spot(-1, "a", 255), spot(2, "bc", 0)])]
            );
            results[0] = Val::Float32(0.5);
            Ok(())
        })
    });
    assert_eq!(
        printed,
        "é -40 200\nwild\n[[\"a\",\"bc\"],[],[\"\"]]\n0.5\n"
    );
}
