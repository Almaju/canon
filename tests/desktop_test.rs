//! A web or fullstack package as a desktop app. `canon build` writes the
//! app beside the bundle (a copy of `canon` named after the package), and
//! the window's requests are answered in process by `runtime::App`: the
//! bundle's paths from memory, everything else by the server component.
//! The window itself needs a display; what it shows is pinned here.

use std::path::PathBuf;
use std::process::Command;

#[test]
fn build_writes_an_app_that_answers_the_window_in_process() {
    let workdir = std::env::temp_dir().join(format!("canon_desktop_{}", std::process::id()));
    let src = workdir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(
        src.join("web.can"),
        r#"Init = Model

Model = String

Model => Html {
    <p>{Model}</p>
}

Unit => Init {
    Model("hello") -> Init
}

Model * Msg => Model {
    Msg -> Model
}
"#,
    )
    .unwrap();
    std::fs::write(
        src.join("server.can"),
        r#"Request => Response {
    Request.path() -> (
        * None { Body("missing") -> Response(Headers() * Status(404)) }
        * Some<String> {
            String -> (
                * "/api" { Body("api: ok") -> Response(Headers() * Status(200)) }
                * String { Body("missing") -> Response(Headers() * Status(404)) }
            )
        }
    )
}
"#,
    )
    .unwrap();

    let out = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_canon")))
        .arg("build")
        .arg(&workdir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let build = workdir.join("build");
    let stem = workdir.file_name().unwrap().to_str().unwrap().to_string();
    let app = build.join(format!("{stem}{}", std::env::consts::EXE_SUFFIX));
    assert!(app.is_file(), "no desktop app at {}", app.display());

    let web = canon::webhost::WebAssets::new(
        &stem,
        std::fs::read(build.join(format!("{stem}.wasm"))).unwrap(),
    );
    let server = std::fs::read(build.join("server.wasm")).unwrap();
    let app = canon::runtime::App::new(web, Some(&server)).unwrap();
    let ask = |path: &str, accept: &str| {
        let (tx, rx) = std::sync::mpsc::channel();
        let request = http::Request::get(path)
            .header("accept", accept)
            .body(Vec::new())
            .unwrap();
        app.respond(request, move |response| tx.send(response).unwrap());
        let response = rx.recv().unwrap();
        (
            response.status().as_u16(),
            String::from_utf8_lossy(response.body()).into_owned(),
        )
    };

    let (status, body) = ask("/", "text/html");
    assert_eq!(status, 200);
    assert!(body.contains("canonWebStart"), "{body}");
    let (status, body) = ask(&format!("/{stem}.wasm"), "*/*");
    assert_eq!(status, 200);
    assert!(body.starts_with("\0asm"));
    assert_eq!(ask("/api", "*/*"), (200, "api: ok".to_string()));
    assert_eq!(ask("/nowhere", "*/*"), (404, "missing".to_string()));
    let (status, body) = ask("/nowhere", "text/html");
    assert_eq!(
        status, 200,
        "a navigation the backend misses gets the shell"
    );
    assert!(body.contains("canonWebStart"), "{body}");

    let _ = std::fs::remove_dir_all(&workdir);
}
