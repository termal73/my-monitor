use crate::{
    catalog::{self, BOOST, Kind, Opt, RESETS, SETTINGS, Section, Setting},
    ddc::{Code, Error, Reading},
    reference, store,
    theme::Theme,
    worker::{Cmd, Event, Values},
};
use gpui::{
    AnyElement, App, Bounds, Context, FocusHandle, FontWeight, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Orientation, Pixels, Point, Role, ScrollHandle, SharedString, Stateful, Toggled,
    Window, WindowControlArea, actions, canvas, div, point, prelude::*, px,
};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::mpsc::Sender,
    time::{Duration, Instant},
};

actions!(mymonitor, [Next, Prev, Dismiss]);

#[cfg(windows)]
const ICONS: &str = "Segoe Fluent Icons";
/// Los mismos glifos y códigos, sacados de Fluent UI System Icons (MIT).
#[cfg(not(windows))]
const ICONS: &str = "MyMonitor Icons";
const TEXT: &str = if cfg!(windows) { "Segoe UI Variable Text" } else { ".SystemUIFont" };
const TITLE: &str = if cfg!(windows) { "Segoe UI Variable Display" } else { ".SystemUIFont" };
const FRAME_X: Code = Code::Tpv(0x36);
const FRAME_Y: Code = Code::Tpv(0x37);

#[derive(Clone, Copy)]
enum Drag {
    Slider(Code, Bounds<Pixels>),
    /// Recuadro del marco: libre para moverse en `room`, agarrado a `grab` de su esquina.
    Frame {
        origin: Point<Pixels>,
        room: gpui::Size<Pixels>,
        grab: Point<Pixels>,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Confirm {
    Restore,
    Reset(Code),
    Option(Code, u16),
}

pub struct Panel {
    tx: Sender<Cmd>,
    pub section: Section,
    values: HashMap<Code, Reading>,
    unsupported: HashSet<Code>,
    refused: HashMap<Code, u16>,
    lost: Option<Error>,
    connected: bool,
    /// Valores que tenía el monitor la primera vez que se abrió la app.
    original: Option<Values>,
    /// Dónde se guardan. Nada en modo demo o si el archivo está dañado.
    file: Option<PathBuf>,
    notice: Option<&'static str>,
    /// Restaurando o restableciendo: los controles esperan.
    busy: bool,
    seq: u64,
    /// Número de la última orden dada para cada ajuste.
    written: HashMap<Code, u64>,
    drag: Option<Drag>,
    confirm: Option<Confirm>,
    confirm_id: usize,
    confirm_at: Instant,
    focus: FocusHandle,
    slider_focus: HashMap<Code, FocusHandle>,
    scroll: ScrollHandle,
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", Next, None),
        KeyBinding::new("shift-tab", Prev, None),
        KeyBinding::new("escape", Dismiss, None),
    ]);
}

impl Panel {
    pub fn new(
        tx: Sender<Cmd>,
        rx: async_channel::Receiver<Event>,
        persist: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            while let Ok(e) = rx.recv().await {
                if this.update(cx, |p, cx| p.on_event(e, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        // Al volver a la app relee, por si se tocó el menú del monitor.
        cx.observe_window_activation(window, |p, window, _| {
            if window.is_window_active() && p.drag.is_none() {
                p.tx.send(Cmd::ReadAll).ok();
            }
        })
        .detach();
        let mut file = if persist { store::path() } else { None };
        let mut notice = None;
        let original = match file.as_deref().map(store::load) {
            Some(Ok(v)) => v,
            Some(Err(_)) => {
                // El archivo dañado se deja como está, por si se puede recuperar.
                file = None;
                notice = Some("No puedo leer los valores originales guardados. Uso los de ahora solo en esta sesión.");
                None
            }
            None => None,
        };
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let slider_focus = SETTINGS
            .iter()
            .filter(|s| matches!(s.kind, Kind::Slider))
            .map(|s| (s.code, cx.focus_handle().tab_stop(true)))
            .collect();
        Panel {
            tx,
            section: Section::Image,
            values: HashMap::new(),
            unsupported: HashSet::new(),
            refused: HashMap::new(),
            lost: None,
            connected: false,
            original,
            file,
            notice,
            busy: false,
            seq: 0,
            written: HashMap::new(),
            drag: None,
            confirm: None,
            confirm_id: 0,
            confirm_at: Instant::now(),
            focus,
            slider_focus,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn on_event(&mut self, e: Event, cx: &mut Context<Self>) {
        match e {
            Event::Connected => {
                self.lost = None;
                self.connected = true;
            }
            Event::Lost(e) => {
                self.lost = Some(e);
                self.connected = false;
                self.drag = None;
                self.busy = false;
            }
            Event::Value { code, reading, seq } => {
                let last = self.written.get(&code).copied().unwrap_or(0);
                // Una lectura anterior a la última orden ya no vale.
                if seq >= last {
                    self.values.insert(code, reading);
                    self.unsupported.remove(&code);
                    // Un ajuste que no contestó la primera vez y nunca se ha tocado.
                    if last == 0 && self.original.as_ref().is_some_and(|o| !o.contains_key(&code)) {
                        self.original.get_or_insert_default().insert(code, reading.cur);
                        self.save();
                    }
                }
            }
            Event::Restored => self.refused.clear(),
            Event::Unsupported(code) => {
                self.unsupported.insert(code);
            }
            Event::Refused { code, asked, seq } => {
                if seq >= self.written.get(&code).copied().unwrap_or(0) {
                    self.refused.insert(code, asked);
                }
            }
            Event::Synced => {
                self.busy = false;
                if self.original.is_none() {
                    self.original = Some(self.values.iter().map(|(c, r)| (*c, r.cur)).collect());
                    self.save();
                }
            }
        }
        cx.notify();
    }

    fn save(&mut self) {
        if let (Some(p), Some(o)) = (&self.file, &self.original)
            && store::save(p, o).is_err()
        {
            self.notice = Some("No he podido guardar los valores originales. Al cerrar la app se olvidarán.");
        }
    }

    /// Antes de tener los valores originales no se deja cambiar nada, o se guardarían ya cambiados.
    fn ready(&self) -> bool {
        self.connected && self.original.is_some() && !self.busy
    }

    fn write(&mut self, code: Code, value: u16) {
        self.seq += 1;
        self.written.insert(code, self.seq);
        self.refused.remove(&code);
        self.tx.send(Cmd::Set { code, value, seq: self.seq }).ok();
    }

    pub fn value(&self, code: Code) -> Option<Reading> {
        self.values.get(&code).copied()
    }

    fn original(&self, code: Code) -> Option<u16> {
        self.original.as_ref()?.get(&code).copied()
    }

    pub fn set(&mut self, code: Code, v: u16, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        let Some(r) = self.values.get_mut(&code) else { return };
        if r.cur == v || !catalog::allowed(code, v, r.max) {
            return;
        }
        r.cur = v;
        self.write(code, v);
        cx.notify();
    }

    pub fn set_boost(&mut self, chosen: Option<Code>, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        let mut list = vec![];
        for (code, _) in BOOST {
            let want = u16::from(Some(*code) == chosen);
            if let Some(r) = self.values.get_mut(code)
                && r.cur != want
            {
                r.cur = want;
                // Primero se apaga el que estaba y después se enciende el nuevo.
                if want == 0 { list.insert(0, (*code, 0)) } else { list.push((*code, 1)) }
            }
        }
        for (code, v) in list {
            self.write(code, v);
        }
        cx.notify();
    }

    /// Cuántos ajustes difieren de los valores originales.
    fn changes(&self) -> usize {
        catalog::all_codes()
            .filter(|c| catalog::restorable(*c))
            .filter(|c| matches!((self.original(*c), self.value(*c)), (Some(o), Some(r)) if o != r.cur))
            .count()
    }

    /// Primera pulsación pide confirmación; la segunda, dentro de 4 segundos, la da.
    fn confirmed(&mut self, what: Confirm, cx: &mut Context<Self>) -> bool {
        if !self.ready() {
            return false;
        }
        if self.confirm == Some(what) {
            // Un doble clic sin querer no cuenta como confirmar.
            if self.confirm_at.elapsed() < Duration::from_millis(500) {
                return false;
            }
            self.confirm = None;
            cx.notify();
            return true;
        }
        self.confirm = Some(what);
        self.confirm_id += 1;
        self.confirm_at = Instant::now();
        let id = self.confirm_id;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            this.update(cx, |p, cx| {
                if p.confirm_id == id {
                    p.confirm = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
        false
    }

    fn min(code: Code) -> u16 {
        catalog::steps(code).map_or(0, |l| l[0])
    }

    fn drag_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        match self.drag {
            Some(Drag::Slider(code, b)) => {
                let Some(r) = self.value(code) else { return };
                let lo = Self::min(code);
                let f = ((p.x - b.left()) / b.size.width).clamp(0., 1.);
                let v = lo + (f * f32::from(r.max.saturating_sub(lo))).round() as u16;
                self.set(code, catalog::snap(code, v), cx);
            }
            Some(Drag::Frame { origin, room, grab }) => {
                let f = |v: Pixels, room: Pixels| {
                    if room <= px(0.) { 0 } else { ((v / room).clamp(0., 1.) * 100.).round() as u16 }
                };
                self.set(FRAME_X, f(p.x - origin.x - grab.x, room.width), cx);
                self.set(FRAME_Y, f(p.y - origin.y - grab.y, room.height), cx);
            }
            None => {}
        }
    }

    // --- Piezas ---

    fn undo(&self, t: &Theme, code: Code, cx: &mut Context<Self>) -> AnyElement {
        let slot = div().size(px(28.)).flex_none();
        let changed = catalog::restorable(code)
            && matches!((self.original(code), self.value(code)), (Some(o), Some(r)) if o != r.cur);
        if !changed {
            return slot.into_any_element();
        }
        let o = self.original(code).unwrap_or(0);
        let hover = t.control;
        let ring = t.text;
        slot.id(SharedString::from(format!("undo-{code}")))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .hover(|s| s.bg(hover))
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.border_color(ring))
            .role(Role::Button)
            .aria_label("Volver al valor original")
            .on_click(cx.listener(move |p, _, _, cx| p.set(code, o, cx)))
            .child(icon("\u{E7A7}", 13.).text_color(t.dim))
            .into_any_element()
    }

    fn slider(
        &self,
        t: &Theme,
        s: &'static Setting,
        r: Reading,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (code, lo) = (s.code, Self::min(s.code));
        let frac = f32::from(r.cur.saturating_sub(lo)) / f32::from(r.max.saturating_sub(lo).max(1));
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let (seen, held) = (bounds.clone(), matches!(self.drag, Some(Drag::Slider(c, _)) if c == code));
        let thumb = if held { 18. } else { 14. };
        let focus = &self.slider_focus[&code];
        let ring = focus.is_focused(window) && window.last_input_was_keyboard();
        let fill = if s.hidden { t.hidden } else { t.text };
        let original = self.original(code);
        let step = move |p: &mut Panel, d: i32, cx: &mut Context<Panel>| {
            if let Some(r) = p.value(code) {
                let v = match catalog::steps(code) {
                    Some(l) => {
                        let at = l.iter().position(|s| *s >= r.cur).unwrap_or(l.len() - 1) as i32;
                        // RePag y AvPag avanzan dos escalones.
                        let d = if d.abs() == 10 { d.signum() * 2 } else { d };
                        l[(at + d).clamp(0, l.len() as i32 - 1) as usize]
                    }
                    None => (i32::from(r.cur) + d).clamp(lo.into(), r.max.max(lo).into()) as u16,
                };
                p.set(code, v, cx);
            }
        };
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .w_full()
            .max_w(px(480.))
            .ml(px(-8.))
            .child(
                div()
                    .id(SharedString::from(format!("slider-{code}")))
                    .track_focus(focus)
                    .role(Role::Slider)
                    .aria_label(s.name)
                    .aria_orientation(Orientation::Horizontal)
                    .aria_numeric_value(r.cur.into())
                    .aria_min_numeric_value(lo.into())
                    .aria_max_numeric_value(r.max.into())
                    .relative()
                    .flex_1()
                    .h(px(28.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |p, e: &MouseDownEvent, _, cx| {
                            if e.click_count == 2 {
                                p.drag = None;
                                if let Some(o) = original {
                                    p.set(code, o, cx);
                                }
                                return;
                            }
                            p.drag = Some(Drag::Slider(code, bounds.get()));
                            p.drag_to(e.position, cx);
                            cx.notify();
                        }),
                    )
                    .on_key_down(cx.listener(move |p, e: &KeyDownEvent, _, cx| {
                        let d = match e.keystroke.key.as_str() {
                            "left" | "down" => -1,
                            "right" | "up" => 1,
                            "pagedown" => -10,
                            "pageup" => 10,
                            "home" => -0xFFFF,
                            "end" => 0xFFFF,
                            _ => return,
                        };
                        cx.stop_propagation();
                        step(p, d, cx);
                    }))
                    // El recorrido deja 8 px a cada lado para que el tirador no se salga.
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(8.))
                            .right(px(8.))
                            .child(canvas(move |b, _, _| seen.set(b), |_, _, _, _| {}).absolute().size_full())
                            .child(div().absolute().top(px(12.)).h(px(4.)).w_full().rounded(px(2.)).bg(t.control))
                            .child(
                                div()
                                    .absolute()
                                    .top(px(12.))
                                    .h(px(4.))
                                    .w(gpui::relative(frac))
                                    .rounded(px(2.))
                                    .bg(fill),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top(px(14. - thumb / 2.))
                                    .left(gpui::relative(frac))
                                    .ml(px(-thumb / 2.))
                                    .size(px(thumb))
                                    .rounded_full()
                                    .bg(fill)
                                    .when(ring, |d| d.shadow(vec![ring_shadow(t.text)])),
                            ),
                    ),
            )
            .child(div().w(px(30.)).flex_none().text_right().child(r.cur.to_string()))
            .into_any_element()
    }

    fn toggle(&self, t: &Theme, s: &'static Setting, r: Reading, cx: &mut Context<Self>) -> AnyElement {
        let (code, on, ring) = (s.code, r.cur != 0, t.text);
        div()
            .id(SharedString::from(format!("toggle-{code}")))
            .focusable()
            .tab_stop(true)
            .role(Role::Switch)
            .aria_label(s.name)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .w(px(44.))
            .h(px(24.))
            .p(px(3.))
            .flex()
            .rounded_full()
            .border_1()
            .border_color(if on { t.text } else { t.dim })
            .focus_visible(|s| s.shadow(vec![ring_shadow(ring)]))
            .cursor_pointer()
            .when(on, |d| d.bg(t.text).justify_end())
            .on_click(cx.listener(move |p, _, _, cx| p.set(code, u16::from(!on), cx)))
            .child(div().size(px(16.)).rounded_full().bg(if on { t.bg } else { t.dim }))
            .into_any_element()
    }

    fn chips(
        &self,
        t: &Theme,
        id: String,
        label: &'static str,
        options: Vec<(Opt, bool, bool)>,
        pick: impl Fn(&mut Panel, u16, &mut Context<Panel>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pick = Rc::new(pick);
        let total = options.len();
        div()
            .id(SharedString::from(format!("group-{id}")))
            .role(Role::RadioGroup)
            .aria_label(label)
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .children(options.into_iter().enumerate().map(|(i, (Opt(v, name), selected, asking))| {
                let pick = pick.clone();
                let (hover, ring) = (t.control_hover, t.text);
                div()
                    .id(SharedString::from(format!("{id}-{v}")))
                    .focusable()
                    .tab_stop(true)
                    .role(Role::RadioButton)
                    .aria_label(name)
                    .aria_toggled(if selected { Toggled::True } else { Toggled::False })
                    .aria_position_in_set(i + 1)
                    .aria_size_of_set(total)
                    .h(px(30.))
                    .min_w(px(36.))
                    .px(px(11.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .text_size(px(13.))
                    .cursor_pointer()
                    .map(|d| match selected {
                        true => d.bg(t.text).text_color(t.bg).font_weight(FontWeight::SEMIBOLD),
                        false => d.bg(t.control).text_color(t.text).hover(|s| s.bg(hover)),
                    })
                    .focus_visible(|s| s.border_color(ring))
                    .on_click(cx.listener(move |p, _, _, cx| pick(p, v, cx)))
                    .child(if asking { "Pulsa otra vez" } else { name })
            }))
            .into_any_element()
    }

    fn control(&self, t: &Theme, s: &'static Setting, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.unsupported.contains(&s.code) {
            return div().text_color(t.dim).child("Tu monitor no lo admite ahora mismo.").into_any_element();
        }
        let Some(r) = self.value(s.code) else {
            return div().h(px(8.)).w(px(180.)).rounded(px(4.)).bg(t.control).into_any_element();
        };
        match s.kind {
            Kind::Slider => self.slider(t, s, r, window, cx),
            Kind::Toggle => self.toggle(t, s, r, cx),
            Kind::Choice(list) => {
                let (code, ask) = (s.code, s.confirm);
                let mut options: Vec<_> =
                    list.iter().map(|o| (*o, o.0 == r.cur, self.confirm == Some(Confirm::Option(code, o.0)))).collect();
                if !list.iter().any(|o| o.0 == r.cur) {
                    options.push((Opt(r.cur, "Otro"), true, false));
                }
                self.chips(
                    t,
                    code.to_string(),
                    s.name,
                    options,
                    move |p, v, cx| {
                        let same = p.value(code).is_some_and(|r| r.cur == v);
                        if !same && (!ask || p.confirmed(Confirm::Option(code, v), cx)) {
                            p.set(code, v, cx);
                        }
                    },
                    cx,
                )
            }
        }
    }

    fn row(&self, t: &Theme, s: &'static Setting, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let refused = self.refused.get(&s.code).map(|v| match s.kind {
            Kind::Choice(l) => l.iter().find(|o| o.0 == *v).map_or("ese valor".into(), |o| format!("«{}»", o.1)),
            Kind::Slider => v.to_string(),
            Kind::Toggle => "el cambio".into(),
        });
        let undo = self.undo(t, s.code, cx);
        // En su propia sección el aviso sobra.
        let tag = s.hidden && self.section != Section::Hidden;
        line(t, s.name, s.help, tag, refused, self.control(t, s, window, cx), undo)
    }

    fn boost_row(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let active = BOOST.iter().position(|(c, _)| self.value(*c).is_some_and(|r| r.cur != 0));
        let mut options = vec![(Opt(0, "No"), active.is_none(), false)];
        options.extend(BOOST.iter().enumerate().map(|(i, b)| (Opt(i as u16 + 1, b.1), active == Some(i), false)));
        let refused = BOOST.iter().find(|b| self.refused.contains_key(&b.0)).map(|b| format!("«{}»", b.1));
        let chips = self.chips(
            t,
            "boost".into(),
            "Realce de color",
            options,
            |p, v, cx| p.set_boost((v > 0).then(|| BOOST[v as usize - 1].0), cx),
            cx,
        );
        line(
            t,
            "Realce de color",
            "Satura unos tonos. Apaga el DCR y el marco brillante.",
            false,
            refused,
            chips,
            div().size(px(28.)).flex_none().into_any_element(),
        )
    }

    /// Miniatura de la pantalla: el recuadro se arrastra a su sitio.
    fn frame_map(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        const W: f32 = 352.;
        const H: f32 = 198.;
        let get = |c| self.value(c).map(|r| f32::from(r.cur)).unwrap_or(0.);
        let on = get(Code::Tpv(0x38)) > 0.;
        let k = get(Code::Tpv(0x31)).clamp(14., 100.) / 100.;
        let (w, h) = (W * k, H * k);
        let (room_w, room_h) = (W - w, H - h);
        let (x, y) = (room_w * get(FRAME_X) / 100., room_h * get(FRAME_Y) / 100.);
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let seen = bounds.clone();
        div()
            .flex()
            .items_end()
            .gap(px(20.))
            .pb(px(8.))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(W))
                    .h(px(H))
                    .bg(t.control)
                    .rounded(px(6.))
                    .child(canvas(move |b, _, _| seen.set(b), |_, _, _, _| {}).absolute().size_full())
                    .child(
                        div()
                            .id("frame-box")
                            .absolute()
                            .left(px(x))
                            .top(px(y))
                            .w(px(w))
                            .h(px(h))
                            .rounded(px(4.))
                            .bg(if on { t.text } else { t.dim })
                            .cursor_grab()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |p, e: &MouseDownEvent, _, cx| {
                                    let origin = bounds.get().origin;
                                    p.drag = Some(Drag::Frame {
                                        origin,
                                        room: gpui::size(px(room_w), px(room_h)),
                                        grab: point(e.position.x - origin.x - px(x), e.position.y - origin.y - px(y)),
                                    });
                                    cx.notify();
                                }),
                            ),
                    ),
            )
            .child(div().max_w(px(200.)).text_size(px(12.)).line_height(px(17.)).text_color(t.dim).child(if on {
                "Arrastra el recuadro para mover el marco en la pantalla."
            } else {
                "Enciende el marco y arrastra el recuadro para moverlo."
            }))
            .into_any_element()
    }

    fn button(
        &self,
        t: &Theme,
        id: &'static str,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
        click: impl Fn(&mut Panel, &mut Context<Panel>) + 'static,
    ) -> Stateful<gpui::Div> {
        let (hover, ring, label) = (t.control_hover, t.text, label.into());
        div()
            .id(id)
            .focusable()
            .tab_stop(true)
            .role(Role::Button)
            .aria_label(label.clone())
            .h(px(32.))
            .px(px(14.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .border_1()
            .border_color(gpui::transparent_black())
            .bg(t.control)
            .text_size(px(13.))
            .cursor_pointer()
            .hover(|s| s.bg(hover))
            .focus_visible(|s| s.border_color(ring))
            .on_click(cx.listener(move |p, _, _, cx| click(p, cx)))
            .child(label)
    }

    fn nav(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let changes = self.changes();
        let status = match (&self.lost, self.connected && !self.busy, self.original.is_some()) {
            (Some(_), ..) => "Sin conexión",
            (_, true, true) => "AOC 24G2 conectado",
            _ => "Leyendo el monitor",
        };
        div()
            .w(px(204.))
            .flex_none()
            .flex()
            .flex_col()
            .bg(t.nav)
            .px(px(8.))
            .pb(px(16.))
            .child(
                div()
                    .h(px(40.))
                    .pl(px(12.))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(t.dim)
                    .window_control_area(WindowControlArea::Drag)
                    .child("My Monitor"),
            )
            .child(div().flex().flex_col().gap(px(2.)).pt(px(8.)).children(Section::ALL.into_iter().map(|s| {
                let (on, hover, ring) = (s == self.section, t.control, t.text);
                let tint = if s == Section::Hidden { t.hidden } else { t.text };
                div()
                    .id(s.title())
                    .focusable()
                    .tab_stop(true)
                    .role(Role::Tab)
                    .aria_label(s.title())
                    .aria_selected(on)
                    .h(px(36.))
                    .px(px(11.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.control).font_weight(FontWeight::SEMIBOLD))
                    .hover(|s| s.bg(hover))
                    .focus_visible(|s| s.border_color(ring))
                    .on_click(cx.listener(move |p, _, _, cx| p.go(s, cx)))
                    .child(icon(s.icon(), 16.).text_color(tint))
                    .child(s.title())
            })))
            .child(div().flex_1())
            .child(
                div()
                    .px(px(4.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .when(changes > 0 && self.lost.is_none(), |d| {
                        let asking = self.confirm == Some(Confirm::Restore);
                        d.child(self.button(
                            t,
                            "restore",
                            if asking { "Pulsa otra vez" } else { "Valores originales" },
                            cx,
                            |p, cx| {
                                if p.confirmed(Confirm::Restore, cx) {
                                    let mut want = p.original.clone().unwrap_or_default();
                                    want.retain(|c, _| catalog::restorable(*c));
                                    p.busy = true;
                                    p.tx.send(Cmd::Restore(want)).ok();
                                }
                            },
                        ))
                    })
                    .child(
                        div().px(px(8.)).text_size(px(12.)).line_height(px(17.)).text_color(t.dim).child(status).when(
                            changes > 0 && self.lost.is_none(),
                            |d| {
                                d.child(div().child(if changes == 1 {
                                    "1 ajuste cambiado".to_string()
                                } else {
                                    format!("{changes} ajustes cambiados")
                                }))
                            },
                        ),
                    ),
            )
    }

    pub fn go(&mut self, s: Section, cx: &mut Context<Self>) {
        self.section = s;
        self.confirm = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn body(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(e) = &self.lost {
            return div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(16.))
                .pt(px(24.))
                .child(div().text_size(px(16.)).child(e.to_string()))
                .child(div().max_w(px(460.)).text_color(t.dim).line_height(px(21.)).child(
                    if cfg!(windows) {
                        "Comprueba que está encendido, que el cable va a la tarjeta NVIDIA y que DDC/CI está activado en su menú."
                    } else {
                        "Comprueba que está encendido, que DDC/CI está activado en su menú y que tienes cargado el módulo i2c-dev."
                    },
                ))
                .child(self.button(t, "retry", "Reintentar", cx, |p, _| {
                    p.tx.send(Cmd::ReadAll).ok();
                }))
                .into_any_element();
        }
        let s = self.section;
        let rows: Vec<_> =
            SETTINGS.iter().filter(|x| if s == Section::Hidden { x.hidden } else { x.section == s }).collect();
        let mut out: Vec<AnyElement> = vec![];
        for r in rows {
            if s == Section::Frame && r.code == Code::Tpv(0x31) {
                out.push(self.frame_map(t, cx));
            }
            if r.code == Code::Tpv(0x26) {
                out.push(self.boost_row(t, cx));
            }
            out.push(self.row(t, r, window, cx));
        }
        if s == Section::Screen {
            out.push(
                div()
                    .mt(px(12.))
                    .pt(px(20.))
                    .border_t_1()
                    .border_color(t.line)
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child("Valores de fábrica")
                    .child(div().flex().gap(px(8.)).children(RESETS.iter().map(|r| {
                        let code = r.0;
                        let asking = self.confirm == Some(Confirm::Reset(code));
                        self.button(t, r.1, if asking { "Pulsa otra vez" } else { r.1 }, cx, move |p, cx| {
                            if p.confirmed(Confirm::Reset(code), cx) {
                                p.refused.clear();
                                p.busy = true;
                                p.tx.send(Cmd::Trigger(code)).ok();
                            }
                        })
                    })))
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .when(!self.ready(), |d| d.opacity(0.5))
            .children(self.notice.map(|n| div().text_size(px(12.)).child(n)))
            .children(out)
            .into_any_element()
    }
}

fn ring_shadow(color: gpui::Hsla) -> gpui::BoxShadow {
    gpui::BoxShadow { color, offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(2.), inset: false }
}

fn icon(glyph: &'static str, size: f32) -> gpui::Div {
    div().font_family(ICONS).text_size(px(size)).line_height(px(size + 2.)).child(glyph)
}

fn line(
    t: &Theme,
    name: &'static str,
    help: &'static str,
    hidden: bool,
    refused: Option<String>,
    control: AnyElement,
    undo: AnyElement,
) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(px(24.))
        .child(
            div().w(px(208.)).flex_none().pt(px(4.)).child(div().line_height(px(20.)).child(name)).child(
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(t.dim)
                    .when(hidden, |d| d.child(div().text_color(t.hidden).child("No está en el menú del monitor.")))
                    .when(!help.is_empty(), |d| d.child(help)),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h(px(28.))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(8.))
                .child(control)
                .when_some(refused, |d, what| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(12.))
                            .child(icon("\u{E7BA}", 13.))
                            .child(format!("El monitor no aceptó {what}.")),
                    )
                }),
        )
        .child(undo)
        .into_any_element()
}

fn caption(t: &Theme, id: &'static str, glyph: &'static str, area: WindowControlArea) -> impl IntoElement {
    let (bg, fg) = match area {
        WindowControlArea::Close => (gpui::rgb(0xc42b1c).into(), gpui::rgb(0xffffff).into()),
        _ => (t.control, t.text),
    };
    div()
        .id(id)
        .w(px(46.))
        .h(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .window_control_area(area)
        .hover(move |s| s.bg(bg).text_color(fg))
        .child(icon(glyph, 10.))
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(window);
        let entity = cx.entity();
        let dragging = self.drag.is_some();
        let chart = match self.section {
            _ if self.lost.is_some() => None,
            Section::Image | Section::Hidden | Section::Game => Some(reference::tone(&t).into_any_element()),
            Section::Color => Some(reference::color(&t).into_any_element()),
            _ => None,
        };
        div()
            .id("root")
            .role(Role::Application)
            .aria_label("My Monitor")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &Next, w, cx| w.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Prev, w, cx| w.focus_prev(cx)))
            .on_action(cx.listener(|p, _: &Dismiss, _, cx| {
                p.confirm = None;
                cx.notify();
            }))
            .size_full()
            .flex()
            .bg(t.bg)
            .text_color(t.text)
            .font_family(TEXT)
            .text_size(px(14.))
            // Con el botón pulsado se sigue al ratón en toda la ventana.
            .when(dragging, |d| {
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            let e = entity.clone();
                            window.on_mouse_event(move |m: &MouseMoveEvent, phase, _, cx| {
                                if phase.capture() {
                                    e.update(cx, |p, cx| {
                                        if m.pressed_button == Some(MouseButton::Left) {
                                            p.drag_to(m.position, cx)
                                        } else {
                                            p.drag = None;
                                            cx.notify();
                                        }
                                    });
                                }
                            });
                            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                                if phase.capture() {
                                    entity.update(cx, |p, cx| {
                                        p.drag = None;
                                        cx.notify();
                                    });
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_full(),
                )
            })
            .child(self.nav(&t, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(40.))
                            .flex()
                            .items_start()
                            .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag))
                            .child(caption(&t, "min", "\u{E921}", WindowControlArea::Min))
                            .child(caption(
                                &t,
                                "max",
                                if window.is_maximized() { "\u{E923}" } else { "\u{E922}" },
                                WindowControlArea::Max,
                            ))
                            .child(caption(&t, "close", "\u{E8BB}", WindowControlArea::Close)),
                    )
                    .child(
                        div()
                            .px(px(32.))
                            .pb(px(20.))
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .child(
                                div()
                                    .font_family(TITLE)
                                    .text_size(px(22.))
                                    .line_height(px(28.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.section.title()),
                            )
                            .children(chart),
                    )
                    .child(
                        div()
                            .id("content")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .pl(px(32.))
                            .pr(px(20.))
                            .pt(px(4.))
                            .pb(px(32.))
                            .child(self.body(&t, window, cx)),
                    ),
            )
    }
}
