//! Transporte DDC/CI. En Linux va por /dev/i2c. En Windows, por el bus I2C de la tarjeta NVIDIA (NVAPI), porque la API
//! de Windows (dxva2) solo admite códigos de un byte y los ajustes propios de AOC usan tres.
use std::{fmt, thread::sleep, time::Duration};

/// Código de un ajuste: estándar (MCCS) o del bloque propio de AOC/TPV.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Code {
    Std(u8),
    Tpv(u8),
}

impl Code {
    fn bytes(self) -> ([u8; 3], usize) {
        match self {
            Code::Std(c) => ([c, 0, 0], 1),
            Code::Tpv(c) => ([0xF8, 0xE1, c], 3),
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Code::Std(c) => write!(f, "{c:02X}"),
            Code::Tpv(c) => write!(f, "F8E1{c:02X}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Reading {
    pub cur: u16,
    pub max: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    #[cfg(windows)]
    NoNvidia,
    #[cfg(target_os = "linux")]
    Denied,
    NoMonitor,
    Bus(i32),
    BadReply,
    /// Contestó sobre otro código: o no admite este, o la respuesta llegó tarde.
    Mismatch,
    Unsupported,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            #[cfg(target_os = "linux")]
            Error::Denied => {
                write!(f, "Falta permiso para usar /dev/i2c. Añade tu usuario al grupo i2c y vuelve a entrar.")
            }
            #[cfg(windows)]
            Error::NoNvidia => write!(f, "No encuentro el controlador de NVIDIA."),
            Error::NoMonitor => write!(f, "No encuentro ningún monitor AOC."),
            Error::Bus(c) => write!(f, "El monitor no contesta (error {c})."),
            Error::BadReply => write!(f, "La respuesta del monitor llegó dañada."),
            Error::Mismatch | Error::Unsupported => write!(f, "El monitor no admite este ajuste."),
        }
    }
}

pub trait Link: Send {
    fn get(&mut self, code: Code) -> Result<Reading, Error>;
    fn set(&mut self, code: Code, value: u16) -> Result<(), Error>;
}

/// Envía y recibe tramas ya montadas. `Link` pone encima los reintentos y las esperas.
trait Bus: Send {
    fn send(&mut self, packet: &mut [u8]) -> Result<(), Error>;
    fn receive(&mut self, reply: &mut [u8]) -> Result<(), Error>;
}

const HOST: u8 = 0x51;
const DISPLAY: u8 = 0x6E;

fn packet(op: u8, code: Code, value: Option<u16>) -> Vec<u8> {
    let (bytes, n) = code.bytes();
    let mut p = vec![0, op];
    p.extend_from_slice(&bytes[..n]);
    if let Some(v) = value {
        p.extend_from_slice(&v.to_be_bytes());
    }
    p[0] = 0x80 | (p.len() - 1) as u8;
    p.push(p.iter().fold(DISPLAY ^ HOST, |a, b| a ^ b));
    p
}

fn parse(code: Code, r: &[u8]) -> Result<Reading, Error> {
    if r.len() < 11 || r[0] != DISPLAY || r[1] != 0x88 {
        return Err(Error::BadReply);
    }
    if r[..10].iter().fold(0x50, |a, b| a ^ b) != r[10] || r[2] != 0x02 {
        return Err(Error::BadReply);
    }
    // El monitor repite el código pedido. Si no coincide, la respuesta es la de una consulta anterior.
    let echo = match code {
        Code::Std(c) => r[4] == c,
        Code::Tpv(c) => r[4] == 0xF8 && r[5] == c,
    };
    if r[3] != 0 {
        return Err(Error::Unsupported);
    }
    if !echo {
        return Err(Error::Mismatch);
    }
    Ok(Reading { max: u16::from_be_bytes([r[6], r[7]]), cur: u16::from_be_bytes([r[8], r[9]]) })
}

#[cfg(target_os = "linux")]
pub use i2c::Dev as Monitor;
#[cfg(windows)]
pub use nv::Nvidia as Monitor;

#[cfg(windows)]
mod nv {
    use super::*;
    use std::ffi::{CString, c_void};
    use windows_sys::Win32::{
        Graphics::Gdi::{DISPLAY_DEVICEW, EnumDisplayDevicesW},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    };

    type Handle = *mut c_void;
    type Query = unsafe extern "C" fn(u32) -> *const c_void;
    type Init = unsafe extern "C" fn() -> i32;
    type ByName = unsafe extern "C" fn(*const i8, *mut Handle) -> i32;
    type Gpus = unsafe extern "C" fn(Handle, *mut Handle, *mut u32) -> i32;
    type Output = unsafe extern "C" fn(Handle, *mut u32) -> i32;
    type Transfer = unsafe extern "C" fn(Handle, *mut I2cInfo) -> i32;

    /// NV_I2C_INFO_V3
    #[repr(C)]
    struct I2cInfo {
        version: u32,
        display_mask: u32,
        is_ddc_port: u8,
        address: u8,
        reg: *mut u8,
        reg_len: u32,
        data: *mut u8,
        data_len: u32,
        speed: u32,
        speed_khz: u32,
        port: u8,
        port_set: u32,
    }

    pub struct Nvidia {
        gpu: Handle,
        mask: u32,
        read: Transfer,
        write: Transfer,
    }
    // SAFETY: NVAPI admite llamadas desde cualquier hilo y solo lo usa el hilo de trabajo.
    unsafe impl Send for Nvidia {}

    /// Nombres `\\.\DISPLAYn` de las pantallas activas cuyo monitor es de AOC.
    fn aoc_displays() -> Vec<String> {
        let text = |w: &[u16]| String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]);
        let mut out = vec![];
        for i in 0..32 {
            // SAFETY: estructura inicializada con su tamaño; Windows solo escribe dentro de ella.
            unsafe {
                let mut d: DISPLAY_DEVICEW = std::mem::zeroed();
                d.cb = size_of::<DISPLAY_DEVICEW>() as u32;
                if EnumDisplayDevicesW(std::ptr::null(), i, &mut d, 0) == 0 {
                    break;
                }
                let mut m: DISPLAY_DEVICEW = std::mem::zeroed();
                m.cb = size_of::<DISPLAY_DEVICEW>() as u32;
                if d.StateFlags & 1 != 0
                    && EnumDisplayDevicesW(d.DeviceName.as_ptr(), 0, &mut m, 0) != 0
                    && text(&m.DeviceID).starts_with("MONITOR\\AOC")
                {
                    out.push(text(&d.DeviceName));
                }
            }
        }
        out
    }

    impl Nvidia {
        pub fn open() -> Result<Self, Error> {
            let dll: Vec<u16> = "nvapi64.dll\0".encode_utf16().collect();
            // SAFETY: identificadores y firmas de la NVAPI pública; se comprueba cada puntero.
            unsafe {
                let lib = LoadLibraryExW(dll.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
                if lib.is_null() {
                    return Err(Error::NoNvidia);
                }
                let query: Query = std::mem::transmute(
                    GetProcAddress(lib, c"nvapi_QueryInterface".as_ptr().cast()).ok_or(Error::NoNvidia)?,
                );
                let f = |id| {
                    let p = query(id);
                    if p.is_null() { Err(Error::NoNvidia) } else { Ok(p) }
                };
                let init: Init = std::mem::transmute(f(0x0150_E828)?);
                let by_name: ByName = std::mem::transmute(f(0x35C2_9134)?);
                let gpus: Gpus = std::mem::transmute(f(0x34EF_9506)?);
                let output: Output = std::mem::transmute(f(0xD995_937E)?);
                let read: Transfer = std::mem::transmute(f(0x2FDE_12C5)?);
                let write: Transfer = std::mem::transmute(f(0xE812_EB07)?);
                if init() != 0 {
                    return Err(Error::NoNvidia);
                }
                for name in aoc_displays() {
                    let name = CString::new(name).map_err(|_| Error::NoMonitor)?;
                    let (mut h, mut list, mut n, mut mask) =
                        (std::ptr::null_mut(), [std::ptr::null_mut(); 64], 0u32, 0u32);
                    if by_name(name.as_ptr().cast(), &mut h) == 0
                        && gpus(h, list.as_mut_ptr(), &mut n) == 0
                        && n > 0
                        && output(h, &mut mask) == 0
                    {
                        return Ok(Nvidia { gpu: list[0], mask, read, write });
                    }
                }
            }
            Err(Error::NoMonitor)
        }

        fn transfer(&self, f: Transfer, reg: &mut [u8], data: &mut [u8]) -> Result<(), Error> {
            let mut info = I2cInfo {
                version: size_of::<I2cInfo>() as u32 | 3 << 16,
                display_mask: self.mask,
                is_ddc_port: 1,
                address: DISPLAY,
                reg: reg.as_mut_ptr(),
                reg_len: reg.len() as u32,
                data: data.as_mut_ptr(),
                data_len: data.len() as u32,
                speed: 0xFFFF,
                speed_khz: 0,
                port: 0,
                port_set: 0,
            };
            // SAFETY: los punteros y longitudes salen de los dos slices, vivos durante la llamada.
            match unsafe { f(self.gpu, &mut info) } {
                0 => Ok(()),
                e => Err(Error::Bus(e)),
            }
        }
    }

    impl Bus for Nvidia {
        fn send(&mut self, p: &mut [u8]) -> Result<(), Error> {
            self.transfer(self.write, &mut [HOST], p)
        }
        fn receive(&mut self, r: &mut [u8]) -> Result<(), Error> {
            self.transfer(self.read, &mut [], r)
        }
    }
}

/// Linux: `/dev/i2c-N` (módulo i2c-dev), con cualquier tarjeta gráfica.
#[cfg(target_os = "linux")]
mod i2c {
    use super::*;
    use std::{
        fs::{self, File, OpenOptions},
        io::{ErrorKind, Read, Write},
        os::fd::AsRawFd,
        path::Path,
    };

    const I2C_SLAVE: libc::c_ulong = 0x0703;
    const EDID: libc::c_ulong = 0x50;
    const DDC: libc::c_ulong = (DISPLAY >> 1) as libc::c_ulong;

    pub struct Dev(File);

    /// Cabecera fija y fabricante "AOC" en tres letras de 5 bits.
    pub(super) fn is_aoc(edid: &[u8]) -> bool {
        edid.len() >= 128 && edid[..8] == [0, 255, 255, 255, 255, 255, 255, 0] && edid[8..10] == [0x05, 0xE3]
    }

    fn address(f: &File, a: libc::c_ulong) -> std::io::Result<()> {
        // SAFETY: descriptor abierto; I2C_SLAVE recibe la dirección por valor.
        if unsafe { libc::ioctl(f.as_raw_fd(), I2C_SLAVE as _, a) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    fn bus_number(name: &str) -> Option<u32> {
        name.strip_prefix("i2c-")?.parse().ok()
    }

    fn names(dir: &Path) -> Vec<String> {
        fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).collect()
    }

    /// Buses de los conectores que tienen un AOC, según el kernel. No toca el bus.
    fn from_kernel() -> Vec<u32> {
        let drm = Path::new("/sys/class/drm");
        let mut out = vec![];
        for c in names(drm) {
            let dir = drm.join(c);
            if !fs::read(dir.join("edid")).is_ok_and(|e| is_aoc(&e)) {
                continue;
            }
            // En DisplayPort el bus cuelga del conector; en los demás lo señala el enlace `ddc`.
            out.extend(names(&dir).iter().filter_map(|n| bus_number(n)));
            let link = fs::canonicalize(dir.join("ddc")).ok();
            out.extend(link.as_deref().and_then(Path::file_name).and_then(|n| bus_number(n.to_str()?)));
        }
        out
    }

    /// El controlador de NVIDIA no enlaza conector y bus: se pregunta a los suyos, nunca a los de la placa.
    fn from_nvidia() -> Vec<u32> {
        let dir = Path::new("/sys/bus/i2c/devices");
        names(dir)
            .iter()
            .filter(|n| fs::read_to_string(dir.join(n).join("name")).is_ok_and(|t| t.starts_with("NVIDIA i2c adapter")))
            .filter_map(|n| bus_number(n))
            .collect()
    }

    fn has_aoc(mut f: &File) -> bool {
        let mut e = [0u8; 128];
        address(f, EDID).is_ok() && f.write_all(&[0]).is_ok() && f.read_exact(&mut e).is_ok() && is_aoc(&e)
    }

    impl Dev {
        pub fn open() -> Result<Self, Error> {
            let mut denied = false;
            // Un conector puede tener dos buses y solo uno llega al monitor: se confirma leyendo su EDID.
            for n in from_kernel().into_iter().chain(from_nvidia()) {
                match OpenOptions::new().read(true).write(true).open(format!("/dev/i2c-{n}")) {
                    Ok(f) if has_aoc(&f) && address(&f, DDC).is_ok() => return Ok(Dev(f)),
                    Ok(_) => {}
                    Err(e) => denied |= e.kind() == ErrorKind::PermissionDenied,
                }
            }
            Err(if denied { Error::Denied } else { Error::NoMonitor })
        }
    }

    fn check(r: std::io::Result<usize>, want: usize) -> Result<(), Error> {
        match r {
            Ok(n) if n == want => Ok(()),
            Ok(_) => Err(Error::BadReply),
            Err(e) => Err(Error::Bus(e.raw_os_error().unwrap_or(-1))),
        }
    }

    impl Bus for Dev {
        fn send(&mut self, p: &mut [u8]) -> Result<(), Error> {
            // Una sola escritura: cada una es una transacción I2C completa.
            let all = [&[HOST], &*p].concat();
            check(self.0.write(&all), all.len())
        }
        fn receive(&mut self, r: &mut [u8]) -> Result<(), Error> {
            check(self.0.read(r), r.len())
        }
    }
}

impl<B: Bus> Link for B {
    fn get(&mut self, code: Code) -> Result<Reading, Error> {
        let mut errors = vec![];
        for _ in 0..3 {
            let mut r = [0u8; 12];
            let res = self.send(&mut packet(0x01, code, None)).and_then(|_| {
                sleep(Duration::from_millis(50));
                self.receive(&mut r)?;
                parse(code, &r)
            });
            match res {
                Ok(v) => return Ok(v),
                Err(Error::Unsupported) => return Err(Error::Unsupported),
                Err(e) => errors.push(e),
            }
            sleep(Duration::from_millis(40));
        }
        // Solo si las tres veces habló de otro código es que este no existe.
        if errors.iter().all(|e| *e == Error::Mismatch) {
            return Err(Error::Unsupported);
        }
        Err(errors.into_iter().find(|e| *e != Error::Mismatch).unwrap_or(Error::BadReply))
    }

    fn set(&mut self, code: Code, value: u16) -> Result<(), Error> {
        let r = self.send(&mut packet(0x03, code, Some(value)));
        sleep(Duration::from_millis(60)); // el estándar pide 50 ms antes de la siguiente orden
        r
    }
}

/// Monitor simulado con los valores leídos de un 24G2 real. Para `--demo` y las pruebas.
pub struct Fake(std::collections::BTreeMap<Code, Reading>);

impl Default for Fake {
    fn default() -> Self {
        use Code::*;
        let v = [
            (Std(0x10), 100, 100),
            (Std(0x12), 50, 100),
            (Std(0x14), 11, 11),
            (Std(0x16), 50, 100),
            (Std(0x18), 50, 100),
            (Std(0x1A), 50, 100),
            (Std(0x6C), 80, 100),
            (Std(0x6E), 80, 100),
            (Std(0x70), 80, 100),
            (Std(0x87), 50, 100),
            (Std(0x62), 50, 100),
            (Std(0x86), 2, 17),
            (Std(0x60), 15, 18),
            (Std(0xCC), 10, 30),
            (Std(0xDC), 0, 16),
            (Tpv(0x11), 0, 15),
            (Tpv(0x12), 2, 7),
            (Tpv(0x13), 0, 1),
            (Tpv(0x21), 0, 1),
            (Tpv(0x22), 0, 1),
            (Tpv(0x23), 0, 1),
            (Tpv(0x24), 0, 1),
            (Tpv(0x25), 0, 1),
            (Tpv(0x26), 0, 1),
            (Tpv(0x31), 14, 100),
            (Tpv(0x32), 50, 100),
            (Tpv(0x33), 50, 100),
            (Tpv(0x36), 0, 100),
            (Tpv(0x37), 0, 100),
            (Tpv(0x38), 0, 1),
            (Tpv(0x51), 0, 3),
            (Tpv(0x55), 1, 1),
            (Tpv(0x57), 10, 20),
            (Tpv(0x58), 50, 100),
            (Tpv(0x59), 0, 3),
            (Tpv(0x5A), 0, 1),
            (Tpv(0x5B), 0, 4),
        ];
        Fake(v.into_iter().map(|(c, cur, max)| (c, Reading { cur, max })).collect())
    }
}

impl Link for Fake {
    fn get(&mut self, code: Code) -> Result<Reading, Error> {
        self.0.get(&code).copied().ok_or(Error::Unsupported)
    }
    fn set(&mut self, code: Code, value: u16) -> Result<(), Error> {
        // Como el monitor real: acepta la orden y no cambia el valor.
        if (code == Code::Tpv(0x12) && value > 2) || (code == Code::Tpv(0x11) && value > 5) {
            return Ok(());
        }
        self.0.get_mut(&code).ok_or(Error::Unsupported)?.cur = value;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn only_aoc_edids_are_accepted() {
        let mut e = [0u8; 128];
        e[..10].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0, 0x05, 0xE3]);
        assert!(i2c::is_aoc(&e));
        assert!(!i2c::is_aoc(&e[..64]));
        e[9] = 0xE4;
        assert!(!i2c::is_aoc(&e));
    }

    #[test]
    fn packets_match_the_ddc_ci_format() {
        // Ejemplo de la norma DDC/CI: leer el brillo.
        assert_eq!(packet(0x01, Code::Std(0x10), None), [0x82, 0x01, 0x10, 0xAC]);
        assert_eq!(packet(0x03, Code::Std(0x10), Some(50)), [0x84, 0x03, 0x10, 0x00, 0x32, 0x9A]);
        let p = packet(0x03, Code::Tpv(0x12), Some(2));
        assert_eq!(p[..7], [0x86, 0x03, 0xF8, 0xE1, 0x12, 0x00, 0x02]);
        assert_eq!(p.iter().fold(0x6E ^ 0x51, |a, b| a ^ b), 0);
    }

    fn reply(mut r: Vec<u8>) -> Vec<u8> {
        r.push(r.iter().fold(0x50, |a, b| a ^ b));
        r
    }

    #[test]
    fn replies() {
        let ok = reply(vec![0x6E, 0x88, 2, 0, 0xF8, 0x12, 0, 7, 0, 2]);
        assert_eq!(parse(Code::Tpv(0x12), &ok), Ok(Reading { cur: 2, max: 7 }));
        // Eco de otro código: respuesta atrasada, no un valor de este ajuste.
        assert_eq!(parse(Code::Tpv(0x52), &ok), Err(Error::Mismatch));
        let std = reply(vec![0x6E, 0x88, 2, 0, 0x10, 0, 0, 100, 0, 80]);
        assert_eq!(parse(Code::Std(0x10), &std), Ok(Reading { cur: 80, max: 100 }));
        let mut bad = std.clone();
        bad[9] = 81;
        assert_eq!(parse(Code::Std(0x10), &bad), Err(Error::BadReply));
        assert_eq!(parse(Code::Std(0x10), &std[..5]), Err(Error::BadReply));
    }
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod hardware {
    use super::*;

    /// Escribe en el monitor real: mueve un punto el control de sombras y lo deja como estaba.
    /// `cargo test -- --ignored hardware`
    #[test]
    #[ignore]
    fn write_and_restore() {
        let mut m = Monitor::open().unwrap();
        for code in [Code::Std(0x12), Code::Tpv(0x58)] {
            let before = m.get(code).unwrap();
            let other = if before.cur == 0 { 1 } else { before.cur - 1 };
            m.set(code, other).unwrap();
            let changed = m.get(code);
            m.set(code, before.cur).unwrap();
            let after = m.get(code);
            println!("{code}: {before:?} -> {changed:?} -> {after:?}");
            assert_eq!(changed.unwrap().cur, other);
            assert_eq!(after.unwrap(), before);
        }
    }
}
