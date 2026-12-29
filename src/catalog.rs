//! Qué ajustes hay, cómo se llaman y dónde se muestran.
use crate::ddc::Code::{self, Std, Tpv};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Image,
    Color,
    Game,
    Frame,
    Screen,
    Hidden,
}

impl Section {
    pub const ALL: [Section; 6] =
        [Section::Image, Section::Color, Section::Game, Section::Frame, Section::Screen, Section::Hidden];
    pub fn title(self) -> &'static str {
        match self {
            Section::Image => "Imagen",
            Section::Color => "Color",
            Section::Game => "Juego",
            Section::Frame => "Marco brillante",
            Section::Screen => "Pantalla",
            Section::Hidden => "Fuera del menú",
        }
    }
    /// Glifo de Segoe Fluent Icons.
    pub fn icon(self) -> &'static str {
        match self {
            Section::Image => "\u{E706}",
            Section::Color => "\u{E790}",
            Section::Game => "\u{E7FC}",
            Section::Frame => "\u{E7A8}",
            Section::Screen => "\u{E7F4}",
            Section::Hidden => "\u{E785}",
        }
    }
}

/// Opción de una lista: valor y nombre.
#[derive(Clone, Copy, Debug)]
pub struct Opt(pub u16, pub &'static str);

const fn o(v: u16, n: &'static str) -> Opt {
    Opt(v, n)
}

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Slider,
    Toggle,
    Choice(&'static [Opt]),
}

pub struct Setting {
    pub code: Code,
    pub section: Section,
    pub name: &'static str,
    pub help: &'static str,
    pub kind: Kind,
    /// Todo el ajuste falta en el menú del monitor.
    pub hidden: bool,
    /// Pide una segunda pulsación, porque puede dejar la pantalla sin imagen.
    pub confirm: bool,
}

const fn s(code: Code, section: Section, name: &'static str, help: &'static str, kind: Kind) -> Setting {
    Setting { code, section, name, help, kind, hidden: false, confirm: false }
}
const fn h(code: Code, section: Section, name: &'static str, help: &'static str, kind: Kind) -> Setting {
    Setting { code, section, name, help, kind, hidden: true, confirm: false }
}

use Kind::*;
use Section::*;

// Probado en el 24G2 el 2026-12-29: anuncia gamma hasta 7 y Eco hasta 15, pero rechaza gamma 3-7,
// Eco 6-15 y overdrive 4 (lo apaga), así que no se ofrecen.
pub static SETTINGS: &[Setting] = &[
    s(Std(0x10), Image, "Brillo", "Luz del panel.", Slider),
    s(Std(0x12), Image, "Contraste", "", Slider),
    s(Std(0x87), Image, "Nitidez", "En el menú va con los ajustes de VGA.", Slider),
    s(Tpv(0x12), Image, "Gamma", "", Choice(&[o(0, "1"), o(1, "2"), o(2, "3")])),
    s(
        Tpv(0x11),
        Image,
        "Modo Eco",
        "Combinaciones de brillo ya hechas.",
        Choice(&[o(0, "Estándar"), o(1, "Texto"), o(2, "Internet"), o(3, "Juego"), o(4, "Película"), o(5, "Deportes")]),
    ),
    s(Tpv(0x13), Image, "Contraste dinámico (DCR)", "Apaga el realce de color y el marco brillante.", Toggle),
    s(
        Std(0x14),
        Color,
        "Temperatura",
        "Usuario permite cambiar rojo, verde y azul.",
        Choice(&[o(5, "Cálida"), o(6, "Normal"), o(8, "Fría"), o(1, "sRGB"), o(11, "Usuario")]),
    ),
    s(Std(0x16), Color, "Rojo", "", Slider),
    s(Std(0x18), Color, "Verde", "", Slider),
    s(Std(0x1A), Color, "Azul", "", Slider),
    h(Std(0x6C), Color, "Negro, rojo", "Nivel de negro de cada color. Sin documentar.", Slider),
    h(Std(0x6E), Color, "Negro, verde", "", Slider),
    h(Std(0x70), Color, "Negro, azul", "", Slider),
    s(
        Tpv(0x59),
        Color,
        "Luz azul reducida",
        "",
        Choice(&[o(0, "No"), o(1, "Multimedia"), o(2, "Internet"), o(3, "Oficina"), o(4, "Lectura")]),
    ),
    s(Tpv(0x26), Color, "Comparar el realce", "Aplica el realce solo a media pantalla.", Toggle),
    s(
        Std(0xDC),
        Game,
        "Modo de juego",
        "Cambia varios ajustes a la vez.",
        Choice(&[
            o(0, "No"),
            o(11, "FPS"),
            o(12, "RTS"),
            o(13, "Carreras"),
            o(14, "Jugador 1"),
            o(15, "Jugador 2"),
            o(16, "Jugador 3"),
        ]),
    ),
    s(
        Tpv(0x51),
        Game,
        "Overdrive",
        "Acelera el cambio de los píxeles. Si ves halos, bájalo.",
        Choice(&[o(0, "No"), o(1, "Débil"), o(2, "Medio"), o(3, "Fuerte")]),
    ),
    s(Tpv(0x55), Game, "Baja latencia", "", Toggle),
    s(Tpv(0x58), Game, "Control de sombras", "Más de 50 aclara las zonas oscuras.", Slider),
    s(Tpv(0x57), Game, "Color de juego", "Saturación.", Slider),
    s(Tpv(0x5A), Game, "Punto de mira", "Lo dibuja el propio monitor.", Toggle),
    s(
        Tpv(0x5B),
        Game,
        "Contador de Hz",
        "",
        Choice(&[o(0, "No"), o(4, "Arriba izq."), o(1, "Arriba dcha."), o(3, "Abajo izq."), o(2, "Abajo dcha.")]),
    ),
    s(Tpv(0x38), Frame, "Encendido", "Una zona de la pantalla con su propio brillo y contraste.", Toggle),
    s(Tpv(0x31), Frame, "Tamaño", "", Slider),
    s(Tpv(0x32), Frame, "Brillo del marco", "", Slider),
    s(Tpv(0x33), Frame, "Contraste del marco", "", Slider),
    s(Tpv(0x36), Frame, "Posición horizontal", "", Slider),
    s(Tpv(0x37), Frame, "Posición vertical", "", Slider),
    Setting {
        confirm: true,
        ..s(
            Std(0x60),
            Screen,
            "Entrada",
            "Si eliges otra, vuelve con el botón del monitor.",
            Choice(&[o(15, "DisplayPort"), o(17, "HDMI 1"), o(18, "HDMI 2"), o(1, "VGA")]),
        )
    },
    s(
        Std(0x86),
        Screen,
        "Tamaño de imagen",
        "Imita pantallas más pequeñas. No funciona a la resolución nativa, 1920 x 1080.",
        Choice(&[
            o(2, "Completa"),
            o(5, "4:3"),
            o(1, "1:1"),
            o(11, "17\" 4:3"),
            o(12, "19\" 4:3"),
            o(13, "19\" 5:4"),
            o(14, "19\" 16:10"),
            o(15, "21,5\" 16:9"),
            o(16, "22\" 16:10"),
            o(17, "23\" 16:9"),
        ]),
    ),
    s(Std(0x62), Screen, "Volumen", "Salida de auriculares del monitor.", Slider),
    s(
        Std(0xCC),
        Screen,
        "Idioma del menú",
        "",
        Choice(&[
            o(10, "Español"),
            o(2, "Inglés"),
            o(3, "Francés"),
            o(4, "Alemán"),
            o(5, "Italiano"),
            o(14, "Portugués (Brasil)"),
        ]),
    ),
];

/// Realces de color (DCB). Son interruptores separados en el monitor, pero solo puede haber uno.
pub static BOOST: &[(Code, &str)] = &[
    (Tpv(0x21), "Completo"),
    (Tpv(0x22), "Piel"),
    (Tpv(0x24), "Verdes"),
    (Tpv(0x23), "Cielo"),
    (Tpv(0x25), "Automático"),
];

pub struct Reset(pub Code, pub &'static str);
pub static RESETS: &[Reset] =
    &[Reset(Std(0x05), "Brillo y contraste"), Reset(Std(0x08), "Color"), Reset(Std(0x04), "Todo el monitor")];

pub fn all_codes() -> impl Iterator<Item = Code> {
    SETTINGS.iter().map(|s| s.code).chain(BOOST.iter().map(|b| b.0))
}

/// Valores que el monitor acepta cuando no los admite todos. El tamaño del marco va en séptimos.
pub fn steps(code: Code) -> Option<&'static [u16]> {
    match code {
        Std(0x87) => Some(&[0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100]),
        Tpv(0x31) => Some(&[14, 29, 43, 57, 71, 86, 100]),
        _ => None,
    }
}

/// Un valor guardado solo se escribe si el monitor dice tenerlo o está en la lista del ajuste.
pub fn allowed(code: Code, v: u16, max: u16) -> bool {
    let listed = SETTINGS.iter().any(|s| s.code == code && matches!(s.kind, Choice(l) if l.iter().any(|o| o.0 == v)));
    v <= max || listed
}

/// El valor admitido más cercano.
pub fn snap(code: Code, v: u16) -> u16 {
    steps(code).and_then(|l| l.iter().copied().min_by_key(|s| s.abs_diff(v))).unwrap_or(v)
}

/// Cambiar uno de estos mueve otros ajustes, así que después se relee todo.
pub fn affects_others(code: Code) -> bool {
    matches!(code, Std(0x04 | 0x05 | 0x08 | 0x14 | 0xDC) | Tpv(0x11 | 0x13 | 0x21..=0x26 | 0x38 | 0x59))
}

/// Orden para restaurar: primero el modo de juego, que pisa casi todo; luego los demás modos, apagando antes
/// de encender porque algunos se excluyen; al final los valores sueltos.
pub fn restore_rank(code: Code, value: u16) -> u8 {
    match (code, value) {
        (Std(0xDC), _) => 0,
        (c, 0) if affects_others(c) => 1,
        (c, _) if affects_others(c) => 2,
        _ => 3,
    }
}

/// La entrada de vídeo no se restaura: cambiarla apagaría la imagen.
pub fn restorable(code: Code) -> bool {
    code != Std(0x60)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codes_are_unique() {
        let mut v: Vec<_> = all_codes().collect();
        let n = v.len();
        v.sort();
        v.dedup();
        assert_eq!(v.len(), n);
    }
}
