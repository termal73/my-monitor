#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod catalog;
mod ddc;
#[cfg(feature = "e2e")]
mod e2e;
mod reference;
mod store;
mod theme;
mod ui;
mod worker;

use gpui::{AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};

fn main() {
    let demo = cfg!(feature = "e2e") || std::env::args().any(|a| a == "--demo");
    gpui_platform::application().run(move |cx| {
        #[cfg(not(windows))]
        cx.text_system()
            .add_fonts(vec![std::borrow::Cow::Borrowed(include_bytes!("../assets/icons.ttf"))])
            .expect("cargar los iconos");
        ui::bind_keys(cx);
        let (tx, rx) = worker::start(if demo {
            Box::new(|| Ok(Box::new(ddc::Fake::default())))
        } else {
            Box::new(|| Ok(Box::new(ddc::Monitor::open()?)))
        });
        // Para pruebas: abre en la pantalla secundaria y sin robar el foco.
        let second = std::env::var_os("MYMONITOR_TEST_MONITOR").is_some();
        let main = cx.primary_display().map(|d| d.id());
        let display = second.then(|| cx.displays().iter().map(|d| d.id()).find(|d| Some(*d) != main)).flatten();
        // Al cerrar se acaba lo que quede por escribir; la ventana ya no se ve.
        let last = tx.clone();
        cx.on_window_closed(move |cx, _| {
            let (done, wait) = std::sync::mpsc::channel();
            if last.send(worker::Cmd::Quit(done)).is_ok() {
                wait.recv_timeout(std::time::Duration::from_secs(40)).ok();
            }
            cx.quit();
        })
        .detach();
        let bounds = Bounds::centered(display, size(px(960.), px(720.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(820.), px(560.))),
            titlebar: Some(TitlebarOptions {
                title: Some("My Monitor".into()),
                appears_transparent: true,
                ..Default::default()
            }),
            show: !cfg!(feature = "e2e"),
            focus: !cfg!(feature = "e2e") && !second,
            display_id: display,
            ..Default::default()
        };
        let window = cx.open_window(options, move |window, cx| cx.new(|cx| ui::Panel::new(tx, rx, !demo, window, cx)));
        cx.spawn(async move |cx| {
            let window = window.await.expect("abrir la ventana");
            #[cfg(feature = "e2e")]
            e2e::run(window, cx).await;
            #[cfg(not(feature = "e2e"))]
            let _ = (window, cx);
        })
        .detach();
    });
}
