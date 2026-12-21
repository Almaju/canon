//! The desktop window: `canon-window`, the binary beside `canon`, shows
//! the page in the OS's own web engine and asks for every request it
//! makes over its stdin and stdout (`frame.rs`), which `App` answers in
//! this process. A separate binary so `canon` never links the GUI
//! libraries, which a server or a CI runner may not have.

#[path = "../window/src/frame.rs"]
mod frame;

use crate::runtime::App;
use frame::Frame;
use std::io::BufReader;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

/// Show `app` in a window titled `title`; exits when the window closes.
pub fn open(title: &str, app: App) -> ! {
    let name = format!("canon-window{}", std::env::consts::EXE_SUFFIX);
    let Some(window) = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(&name)))
        .filter(|path| path.is_file())
    else {
        fail(&format!("no `{name}` beside `canon` (`canon run … --addr <ip:port>` serves the app to a browser instead)"));
    };
    let mut child = Command::new(window)
        .arg(title)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| fail(&e.to_string()));
    let answers = Arc::new(Mutex::new(child.stdin.take().expect("piped")));
    let mut asks = BufReader::new(child.stdout.take().expect("piped"));
    let mut opened = false;
    while let Some(ask) = Frame::read(&mut asks) {
        opened = true;
        let [method, uri] = ask.head;
        let mut request = http::Request::builder()
            .method(method.as_str())
            .uri(uri.as_str());
        for (name, value) in &ask.headers {
            request = request.header(name, value);
        }
        let Ok(request) = request.body(ask.body) else {
            continue;
        };
        let answers = answers.clone();
        let id = ask.id;
        app.respond(request, move |response| {
            let (parts, body) = response.into_parts();
            let headers = parts
                .headers
                .iter()
                .filter_map(|(name, value)| {
                    Some((name.to_string(), value.to_str().ok()?.to_string()))
                })
                .collect();
            let answer = Frame {
                body,
                head: [parts.status.as_u16().to_string(), String::new()],
                headers,
                id,
            };
            let _ = answer.write(&mut *answers.lock().unwrap());
        });
    }
    match child.wait() {
        Ok(status) if status.success() || opened => std::process::exit(0),
        _ if cfg!(target_os = "linux") => fail(
            "the window needs WebKitGTK (libwebkit2gtk-4.1); `canon run … --addr <ip:port>` serves the app to a browser instead",
        ),
        _ => std::process::exit(1),
    }
}

fn fail(why: &str) -> ! {
    eprintln!("error: could not open the window: {why}");
    std::process::exit(1);
}
