//! Prueba y captura la app desde dentro, con la ventana oculta y un monitor simulado.
use crate::{
    catalog::Section,
    ddc::{Code, Error},
    ui::Panel,
    worker::Event,
};
use gpui::{
    AppContext, AsyncApp, KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PlatformInput, WindowHandle, point, px, size,
};
use std::time::Duration;

pub async fn run(window: WindowHandle<Panel>, cx: &mut AsyncApp) {
    let dir = std::path::PathBuf::from(std::env::var_os("MYMONITOR_SHOTS").expect("MYMONITOR_SHOTS"));
    let timer = cx.background_executor().clone();
    let wait = |ms| timer.timer(Duration::from_millis(ms));
    let shot = |cx: &mut AsyncApp, name: &str| {
        let img = cx
            .update_window(window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
                window.render_to_image()
            })
            .unwrap()
            .unwrap();
        img.save(dir.join(format!("{name}.png"))).unwrap();
    };
    let send = |cx: &mut AsyncApp, e: PlatformInput| {
        cx.update_window(window.into(), |_, w, cx| {
            w.draw(cx).clear(cx);
            w.dispatch_event(e, cx);
            w.draw(cx).clear(cx);
        })
        .unwrap();
    };
    let brightness = |cx: &mut AsyncApp| window.update(cx, |p, _, _| p.value(Code::Std(0x10)).unwrap().cur).unwrap();

    cx.update_window(window.into(), |_, w, _| w.resize(size(px(960.), px(720.)))).unwrap();
    wait(700).await;
    for s in Section::ALL {
        window.update(cx, |p, _, cx| p.go(s, cx)).unwrap();
        wait(120).await;
        shot(cx, &format!("{s:?}"));
    }

    // Arrastre real por eventos: pulsar sobre la barra de brillo, mover fuera de ella y soltar.
    window.update(cx, |p, _, cx| p.go(Section::Image, cx)).unwrap();
    let y = std::env::var("MYMONITOR_Y").ok().and_then(|v| v.parse().ok()).unwrap_or(234.);
    let at = |x: f32, y: f32| point(px(x), px(y));
    send(
        cx,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at(600., y),
            click_count: 1,
            ..Default::default()
        }),
    );
    let pressed = brightness(cx);
    let mv = |x, y, b| {
        PlatformInput::MouseMove(MouseMoveEvent {
            position: at(x, y),
            pressed_button: b,
            modifiers: Modifiers::default(),
        })
    };
    send(cx, mv(520., y + 90., Some(MouseButton::Left)));
    let dragged = brightness(cx);
    send(
        cx,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at(520., y + 90.),
            click_count: 1,
            ..Default::default()
        }),
    );
    send(cx, mv(700., y, None));
    let released = brightness(cx);
    println!("arrastre: pulsa {pressed}, mueve {dragged}, suelta {released}");
    assert!(pressed < 100 && dragged < pressed && released == dragged);

    // Teclado: el control enfocado al pulsar responde a flechas, Re Pág, Inicio y Fin, con topes.
    let key = |k: &'static str| {
        PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke::parse(k).unwrap(),
            is_held: false,
            prefer_character_input: false,
        })
    };
    for (k, want) in
        [("right", 15), ("left", 14), ("pageup", 24), ("end", 100), ("right", 100), ("home", 0), ("left", 0)]
    {
        send(cx, key(k));
        assert_eq!(brightness(cx), want, "tecla {k}");
    }
    let click = |cx: &mut AsyncApp, x: f32, y: f32, n: usize| {
        let (button, position) = (MouseButton::Left, at(x, y));
        send(cx, PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: n, ..Default::default() }));
        send(cx, PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: n, ..Default::default() }));
    };
    let val = |cx: &mut AsyncApp, c: Code| window.update(cx, |p, _, _| p.value(c).unwrap().cur).unwrap();
    // Doble clic: vuelve al valor original.
    click(cx, 600., y, 2);
    assert_eq!(brightness(cx), 100, "doble clic");
    // Botones de lista e interruptor.
    click(cx, 526., 397., 1);
    assert_eq!(val(cx, Code::Tpv(0x12)), 1, "gamma 2");
    click(cx, 490., 526., 1);
    assert_eq!(val(cx, Code::Tpv(0x13)), 1, "DCR");
    // Valores originales pide dos pulsaciones y deja todo como estaba.
    click(cx, 100., 644., 1);
    assert_eq!(val(cx, Code::Tpv(0x12)), 1, "una pulsación no restaura");
    shot(cx, "z_confirmar");
    click(cx, 100., 644., 1);
    assert_eq!(val(cx, Code::Tpv(0x12)), 1, "un doble clic no confirma");
    wait(550).await;
    click(cx, 100., 644., 1);
    wait(600).await;
    assert_eq!((val(cx, Code::Tpv(0x12)), val(cx, Code::Tpv(0x13))), (2, 0), "restaurar");
    // Cambiar de entrada también pide confirmación.
    window.update(cx, |p, _, cx| p.go(Section::Screen, cx)).unwrap();
    click(cx, 596., 107., 1);
    assert_eq!(val(cx, Code::Std(0x60)), 15, "entrada sin confirmar");
    // El marco se arrastra y no se sale de la pantalla.
    window.update(cx, |p, _, cx| p.go(Section::Frame, cx)).unwrap();
    send(
        cx,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at(260., 180.),
            click_count: 1,
            ..Default::default()
        }),
    );
    send(cx, mv(950., 700., Some(MouseButton::Left)));
    assert_eq!((val(cx, Code::Tpv(0x36)), val(cx, Code::Tpv(0x37))), (100, 100), "marco");
    send(cx, mv(260., 180., Some(MouseButton::Left)));
    send(cx, mv(260., 180., None));
    wait(400).await;
    assert_eq!((val(cx, Code::Tpv(0x36)), val(cx, Code::Tpv(0x37))), (0, 0), "marco de vuelta");
    // Un solo realce a la vez.
    window.update(cx, |p, _, cx| p.set_boost(Some(Code::Tpv(0x22)), cx)).unwrap();
    window.update(cx, |p, _, cx| p.set_boost(Some(Code::Tpv(0x23)), cx)).unwrap();
    wait(600).await;
    assert_eq!((val(cx, Code::Tpv(0x22)), val(cx, Code::Tpv(0x23))), (0, 1), "realce");
    window.update(cx, |p, _, cx| p.set_boost(None, cx)).unwrap();
    window.update(cx, |p, _, cx| p.go(Section::Image, cx)).unwrap();
    // Todas las opciones de todos los ajustes llegan al monitor y vuelven confirmadas.
    let mut tried = 0;
    for s in crate::catalog::SETTINGS {
        let values: Vec<u16> = match s.kind {
            crate::catalog::Kind::Slider => [15, 5].map(|v| crate::catalog::snap(s.code, v)).to_vec(),
            crate::catalog::Kind::Toggle => vec![1, 0],
            crate::catalog::Kind::Choice(l) => l.iter().map(|o| o.0).collect(),
        };
        for v in values {
            window.update(cx, |p, _, cx| p.set(s.code, v, cx)).unwrap();
            wait(120).await;
            assert_eq!(val(cx, s.code), v, "{} = {v}", s.name);
            tried += 1;
        }
    }
    println!("ajustes: {tried} valores confirmados");
    println!("interfaz: todo correcto");

    window.update(cx, |p, _, cx| p.set(Code::Tpv(0x12), 7, cx)).unwrap();
    wait(700).await;
    shot(cx, "z_cambios_y_rechazo");
    cx.update_window(window.into(), |_, w, _| w.resize(size(px(820.), px(560.)))).unwrap();
    wait(200).await;
    shot(cx, "z_estrecha");
    window.update(cx, |p, _, cx| p.on_event(Event::Lost(Error::NoMonitor), cx)).unwrap();
    shot(cx, "z_sin_monitor");
    cx.update(|cx| cx.quit());
}
