//! `canon-window <title>`: a native window (`tao`) holding the OS's own
//! web engine (`wry`). Every request the page makes on the `canon` scheme
//! goes to stdout as a frame; `canon` answers on stdin. Closing the
//! window ends the process; so does `canon` hanging up.

mod frame;

use frame::Frame;
use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::{RequestAsyncResponder, WebViewBuilder};

/// Where the window opens: wry serves a custom scheme as
/// `http://<scheme>.localhost` on Windows and Android.
#[cfg(any(windows, target_os = "android"))]
const HOME: &str = "http://canon.localhost/";
#[cfg(not(any(windows, target_os = "android")))]
const HOME: &str = "canon://localhost/";

type Waiting = Arc<Mutex<HashMap<u64, RequestAsyncResponder>>>;

fn main() {
    let title = std::env::args().nth(1).unwrap_or_default();
    let waiting: Waiting = Arc::default();
    let answers = waiting.clone();
    std::thread::spawn(move || {
        let mut stdin = BufReader::new(std::io::stdin());
        while let Some(frame) = Frame::read(&mut stdin) {
            let Some(responder) = answers.lock().unwrap().remove(&frame.id) else {
                continue;
            };
            let mut response = wry::http::Response::builder().status(frame.head[0].as_str());
            for (name, value) in &frame.headers {
                response = response.header(name, value);
            }
            match response.body(frame.body) {
                Ok(response) => responder.respond(response),
                Err(e) => fail(&e.to_string()),
            }
        }
        std::process::exit(0);
    });

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(title)
        .build(&event_loop)
        .unwrap_or_else(|e| fail(&e.to_string()));
    let next = AtomicU64::new(0);
    let stdout = Mutex::new(std::io::stdout());
    let builder = WebViewBuilder::new()
        .with_asynchronous_custom_protocol("canon".into(), move |_, request, responder| {
            let id = next.fetch_add(1, Ordering::Relaxed);
            waiting.lock().unwrap().insert(id, responder);
            let (parts, body) = request.into_parts();
            let headers = parts
                .headers
                .iter()
                .filter_map(|(name, value)| {
                    Some((name.to_string(), value.to_str().ok()?.to_string()))
                })
                .collect();
            let frame = Frame {
                body,
                head: [parts.method.to_string(), parts.uri.to_string()],
                headers,
                id,
            };
            let mut stdout = stdout.lock().unwrap();
            if frame
                .write(&mut *stdout)
                .and_then(|()| stdout.flush())
                .is_err()
            {
                std::process::exit(0);
            }
        })
        .with_url(HOME);
    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().unwrap_or_else(|| fail("no GTK box")))
    };
    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(&window);
    let webview = webview.unwrap_or_else(|e| fail(&e.to_string()));
    event_loop.run(move |event, _, flow| {
        let _ = &webview;
        *flow = match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => ControlFlow::Exit,
            _ => ControlFlow::Wait,
        };
    })
}

fn fail(why: &str) -> ! {
    eprintln!("error: could not open the window: {why}");
    std::process::exit(1);
}
