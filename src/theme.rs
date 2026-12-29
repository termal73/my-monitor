//! Neutros sin tinte a propósito: la app se usa para juzgar el color de la pantalla.
use gpui::{Hsla, Window, WindowAppearance, rgb};

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Hsla,
    pub nav: Hsla,
    pub control: Hsla,
    pub control_hover: Hsla,
    pub line: Hsla,
    pub text: Hsla,
    pub dim: Hsla,
    /// Solo significa "no está en el menú del monitor".
    pub hidden: Hsla,
}

impl Theme {
    pub fn of(window: &Window) -> Self {
        let c = |h: u32| Hsla::from(rgb(h));
        #[cfg(feature = "e2e")]
        let appearance = if std::env::var_os("MYMONITOR_LIGHT").is_some() {
            WindowAppearance::Light
        } else {
            WindowAppearance::Dark
        };
        #[cfg(not(feature = "e2e"))]
        let appearance = window.appearance();
        #[cfg(feature = "e2e")]
        let _ = window;
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Theme {
                bg: c(0x212121),
                nav: c(0x1a1a1a),
                control: c(0x343434),
                control_hover: c(0x404040),
                line: c(0x3d3d3d),
                text: c(0xededed),
                dim: c(0xacacac),
                hidden: c(0xe9b949),
            },
            _ => Theme {
                bg: c(0xf3f3f3),
                nav: c(0xe8e8e8),
                control: c(0xdddddd),
                control_hover: c(0xd0d0d0),
                line: c(0xcccccc),
                text: c(0x1c1c1c),
                dim: c(0x565656),
                hidden: c(0x7d5200),
            },
        }
    }
}
