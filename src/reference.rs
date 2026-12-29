//! Tira de referencia: valores sRGB fijos para ver en la propia pantalla qué hace cada ajuste.
use crate::theme::Theme;
use gpui::{Bounds, Hsla, IntoElement, ParentElement, Pixels, Styled, canvas, div, fill, point, px, rgb, size};

fn gray(v: u32) -> Hsla {
    rgb(v << 16 | v << 8 | v).into()
}

fn cells(b: Bounds<Pixels>, n: usize, mut f: impl FnMut(usize, Bounds<Pixels>)) {
    let w = b.size.width / n as f32;
    for i in 0..n {
        let (l, r) = ((b.left() + w * i as f32).round(), (b.left() + w * (i + 1) as f32).round());
        f(i, Bounds::new(point(l, b.top()), size(r - l, b.size.height)));
    }
}

/// Cuadros casi iguales al fondo.
fn steps(base: u32, values: &'static [u32]) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, w, _| {
            w.paint_quad(fill(b, gray(base)));
            cells(b, values.len(), |i, c| {
                let side = (c.size.width * 0.62).min(px(26.)).round();
                let o = point(
                    (c.left() + (c.size.width - side) / 2.).round(),
                    (c.top() + (c.size.height - side) / 2.).round(),
                );
                w.paint_quad(fill(Bounds::new(o, size(side, side)), gray(values[i])));
            });
        },
    )
    .size_full()
}

/// Rayas de un píxel, blancas y negras, dan la mitad de luz. El gris liso que se confunde con ellas
/// delata el gamma: 255 * 0,5^(1/gamma).
const GAMMAS: [(f32, &str); 5] = [(1.6, "1,6"), (1.8, "1,8"), (2.0, "2,0"), (2.2, "2,2"), (2.4, "2,4")];

fn gamma_chart() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |b, _, w, _| {
            w.paint_quad(fill(b, gray(0)));
            let line = px(1. / w.scale_factor());
            let mut y = b.top().round();
            while y < b.bottom() {
                w.paint_quad(fill(Bounds::new(point(b.left(), y), size(b.size.width, line)), gray(255)));
                y += line * 2.;
            }
            cells(b, GAMMAS.len(), |i, c| {
                let v = (255. * 0.5f32.powf(1. / GAMMAS[i].0)).round() as u32;
                let m = (c.size.width * 0.22).round();
                let r = Bounds::new(point(c.left() + m, c.top()), size(c.size.width - m * 2., c.size.height));
                w.paint_quad(fill(r, gray(v)));
            });
        },
    )
    .size_full()
}

fn block(t: &Theme, chart: impl IntoElement, title: impl IntoElement, text: &'static str) -> gpui::Div {
    div().flex().flex_col().gap(px(8.)).min_w_0().child(div().h(px(56.)).w_full().child(chart)).child(
        div()
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(t.dim)
            .child(div().text_color(t.text).child(title))
            .child(text),
    )
}

pub fn tone(t: &Theme) -> impl IntoElement {
    div()
        .flex()
        .gap(px(16.))
        .child(block(t, steps(0, &[3, 6, 10, 15, 21, 28]), "Negros", "Cuenta seis cuadros.").flex_1())
        .child(
            block(
                t,
                gamma_chart(),
                div().flex().children(GAMMAS.iter().map(|g| div().flex_1().text_center().child(g.1))),
                "Aléjate: el gris que se funde con las rayas es tu gamma. Lo normal es 2,2.",
            )
            .flex_grow(1.6)
            .flex_basis(px(0.)),
        )
        .child(block(t, steps(255, &[252, 249, 245, 240, 234, 227]), "Blancos", "Cuenta seis cuadros.").flex_1())
}

pub fn color(t: &Theme) -> impl IntoElement {
    let ramps = canvas(
        |_, _, _| {},
        |b, _, w, _| {
            let h = (b.size.height / 4.).floor();
            for (row, mask) in [0xff0000u32, 0x00ff00, 0x0000ff, 0xffffff].into_iter().enumerate() {
                let r = Bounds::new(point(b.left(), b.top() + h * row as f32), size(b.size.width, h));
                cells(r, 17, |i, c| {
                    let v = (i as u32 * 255) / 16;
                    w.paint_quad(fill(c, rgb((v << 16 | v << 8 | v) & mask)));
                });
            }
        },
    )
    .size_full();
    div().flex().flex_col().gap(px(8.)).child(div().h(px(80.)).child(ramps)).child(
        div()
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(t.dim)
            .child("La fila gris no debe tirar a ningún color. Si lo hace, corrige rojo, verde y azul."),
    )
}
