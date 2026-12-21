//! The desktop window: a native window (`tao`) holding the OS's own web
//! engine (`wry`), pointed at the app the runtime serves on this machine.

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

/// Open `url` in a window titled `title`; returns when the window closes.
pub fn open(title: &str, url: &str) -> ! {
    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(title)
        .build(&event_loop)
        .unwrap_or_else(|e| fail(&e.to_string()));
    let builder = WebViewBuilder::new().with_url(url);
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
