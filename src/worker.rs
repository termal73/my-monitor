//! Un solo hilo habla con el monitor. La interfaz le manda órdenes y recibe lo que el monitor confirma.
//!
//! Cada vuelta hace una sola operación I2C y antes vacía el canal, así que lo que toca el usuario nunca
//! espera a que acabe una lectura larga. Cada orden lleva un número: las lecturas dicen cuál fue la última
//! orden vista para ese ajuste y la interfaz descarta las que ya nacieron viejas.
use crate::{
    catalog::{affects_others, all_codes, allowed, restore_rank},
    ddc::{Code, Error, Link, Reading},
};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    thread::sleep,
    time::Duration,
};

pub type Values = BTreeMap<Code, u16>;

pub enum Cmd {
    Set {
        code: Code,
        value: u16,
        seq: u64,
    },
    /// Restablecer: no tiene valor que comprobar.
    Trigger(Code),
    /// Deja el monitor con estos valores, repasando hasta que coincidan.
    Restore(Values),
    ReadAll,
    /// Acaba lo pendiente y avisa.
    Quit(Sender<()>),
}

pub enum Event {
    Connected,
    Lost(Error),
    Value {
        code: Code,
        reading: Reading,
        seq: u64,
    },
    Unsupported(Code),
    /// Se pidió un valor y el monitor sigue en otro.
    Refused {
        code: Code,
        asked: u16,
        seq: u64,
    },
    Restored,
    /// Terminó una lectura completa.
    Synced,
}

pub type Opener = Box<dyn Fn() -> Result<Box<dyn Link>, Error> + Send>;

const fn ms(real: u64) -> Duration {
    Duration::from_millis(if cfg!(all(any(test, feature = "e2e"), not(feature = "hw"))) { real / 10 } else { real })
}
/// Pausa sin tocar nada antes de comprobar lo escrito.
const QUIET: Duration = ms(180);
/// Lo que tarda el monitor en recolocar otros ajustes tras cambiar de modo.
const MODE_SETTLE: Duration = ms(300);
const RESET_SETTLE: Duration = ms(2500);

pub fn start(open: Opener) -> (Sender<Cmd>, async_channel::Receiver<Event>) {
    let (tx, rx) = channel();
    let (etx, erx) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("ddc".into())
        .spawn(move || Worker::new(open, etx).run(rx))
        .expect("crear el hilo del monitor");
    (tx, erx)
}

enum Op {
    Set(Code, u16),
    Trigger(Code),
    Restore(Values),
}

struct Worker {
    open: Opener,
    tx: async_channel::Sender<Event>,
    link: Option<Box<dyn Link>>,
    queue: VecDeque<Op>,
    verify: VecDeque<(Code, u16)>,
    reread: VecDeque<Code>,
    /// Hay una lectura completa en marcha que debe terminar en `Synced`.
    syncing: bool,
    seen: HashMap<Code, u64>,
    quit: Option<Sender<()>>,
}

/// Repite una orden que falla: un NACK suelto en el bus es normal.
fn retry<T>(mut f: impl FnMut() -> Result<T, Error>) -> Result<T, Error> {
    let mut wait = ms(80);
    for _ in 0..2 {
        match f() {
            Err(Error::Bus(_) | Error::BadReply) => {
                sleep(wait);
                wait *= 4;
            }
            r => return r,
        }
    }
    f()
}

impl Worker {
    fn new(open: Opener, tx: async_channel::Sender<Event>) -> Self {
        Worker {
            open,
            tx,
            link: None,
            queue: VecDeque::new(),
            verify: VecDeque::new(),
            reread: VecDeque::new(),
            syncing: false,
            seen: HashMap::new(),
            quit: None,
        }
    }

    fn send(&self, e: Event) {
        // Si la interfaz ya no está, las escrituras pendientes se acaban igual.
        self.tx.send_blocking(e).ok();
    }

    fn read_all(&mut self) {
        self.reread = all_codes().collect();
        self.syncing = true;
    }

    fn accept(&mut self, c: Cmd) {
        match c {
            Cmd::Set { code, value, seq } => {
                self.seen.insert(code, seq);
                self.verify.retain(|v| v.0 != code);
                // De un control arrastrado solo cuenta el último valor.
                let same = self.queue.iter().rposition(|o| matches!(o, Op::Set(c, _) if *c == code));
                if let Some(i) = same {
                    self.queue.remove(i);
                }
                self.queue.push_back(Op::Set(code, value));
            }
            Cmd::Trigger(code) => {
                self.queue.clear();
                self.verify.clear();
                self.queue.push_back(Op::Trigger(code));
            }
            Cmd::Restore(v) => {
                self.queue.clear();
                self.verify.clear();
                self.queue.push_back(Op::Restore(v));
            }
            Cmd::ReadAll => self.read_all(),
            Cmd::Quit(done) => self.quit = Some(done),
        }
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        self.read_all();
        loop {
            // Con algo escrito y nada en cola se espera un momento, por si sigue el arrastre.
            let first = if !self.queue.is_empty() || self.quit.is_some() {
                rx.try_recv().ok()
            } else if !self.verify.is_empty() {
                match rx.recv_timeout(QUIET) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else if !self.reread.is_empty() {
                rx.try_recv().ok()
            } else {
                match rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                }
            };
            if let Some(c) = first {
                self.accept(c);
                while let Ok(c) = rx.try_recv() {
                    self.accept(c);
                }
            }
            if let Some(done) = &self.quit
                && self.queue.is_empty()
            {
                done.send(()).ok();
                return;
            }
            if let Err(e) = self.step() {
                // Sin monitor no se guarda nada para más tarde: aplicarlo luego sorprendería.
                self.link = None;
                self.queue.clear();
                self.verify.clear();
                self.reread.clear();
                self.syncing = false;
                self.send(Event::Lost(e));
            }
        }
    }

    fn value(&self, code: Code, reading: Reading) -> Event {
        Event::Value { code, reading, seq: self.seen.get(&code).copied().unwrap_or(0) }
    }

    fn step(&mut self) -> Result<(), Error> {
        if self.queue.is_empty() && self.verify.is_empty() && self.reread.is_empty() {
            return Ok(());
        }
        if self.link.is_none() {
            self.link = Some((self.open)()?);
            self.send(Event::Connected);
            self.read_all();
        }
        let link = self.link.as_mut().expect("abierto arriba");
        if let Some(op) = self.queue.pop_front() {
            match op {
                Op::Set(code, v) => {
                    retry(|| link.set(code, v))?;
                    self.verify.push_back((code, v));
                }
                Op::Trigger(code) => {
                    retry(|| link.set(code, 1))?;
                    sleep(RESET_SETTLE);
                    self.read_all();
                }
                Op::Restore(v) => {
                    self.restore(&v)?;
                    self.send(Event::Restored);
                    self.read_all();
                }
            }
        } else if let Some((code, asked)) = self.verify.pop_front() {
            if affects_others(code) {
                sleep(MODE_SETTLE);
            }
            match retry(|| link.get(code)) {
                Ok(r) => {
                    self.send(self.value(code, r));
                    if r.cur != asked {
                        let seq = self.seen.get(&code).copied().unwrap_or(0);
                        self.send(Event::Refused { code, asked, seq });
                    }
                }
                Err(Error::Unsupported) => self.send(Event::Unsupported(code)),
                Err(e) => return Err(e),
            }
            if affects_others(code) {
                self.read_all();
            }
        } else if let Some(code) = self.reread.pop_front() {
            match retry(|| link.get(code)) {
                Ok(r) => self.send(self.value(code, r)),
                Err(Error::Unsupported) => self.send(Event::Unsupported(code)),
                Err(e) => return Err(e),
            }
            if self.reread.is_empty() && std::mem::take(&mut self.syncing) {
                self.send(Event::Synced);
            }
        }
        Ok(())
    }

    /// Un modo puede mover ajustes que ya estaban bien, así que tras escribir se vuelve a comparar todo.
    fn restore(&mut self, want: &Values) -> Result<(), Error> {
        let link = self.link.as_mut().expect("abierto por step");
        for _ in 0..3 {
            let mut diff = vec![];
            for (&code, &v) in want {
                match retry(|| link.get(code)) {
                    // Nunca se escribe un valor que el monitor dice no tener.
                    Ok(r) if r.cur != v && allowed(code, v, r.max) => diff.push((code, v)),
                    Ok(_) | Err(Error::Unsupported) => {}
                    Err(e) => return Err(e),
                }
            }
            if diff.is_empty() {
                break;
            }
            diff.sort_by_key(|(c, v)| restore_rank(*c, *v));
            for (code, v) in diff {
                retry(|| link.set(code, v))?;
                if affects_others(code) {
                    sleep(MODE_SETTLE);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ddc::Fake;
    use std::sync::{Arc, Mutex};

    type Shared = Arc<Mutex<State>>;
    #[derive(Default)]
    struct State {
        fake: Fake,
        writes: Vec<(Code, u16)>,
        /// Fallos seguidos que dará el bus.
        fail: usize,
    }
    struct Spy(Shared);
    impl Link for Spy {
        fn get(&mut self, c: Code) -> Result<Reading, Error> {
            self.0.lock().unwrap().fake.get(c)
        }
        fn set(&mut self, c: Code, v: u16) -> Result<(), Error> {
            let mut s = self.0.lock().unwrap();
            if s.fail > 0 {
                s.fail -= 1;
                return Err(Error::Bus(-1));
            }
            s.writes.push((c, v));
            // Como el monitor real: un modo de juego pisa otros ajustes.
            if c == Code::Std(0xDC) {
                s.fake.set(Code::Tpv(0x58), 70)?;
                s.fake.set(Code::Tpv(0x11), 3)?;
            }
            s.fake.set(c, v)
        }
    }
    fn spy() -> (Shared, Sender<Cmd>, async_channel::Receiver<Event>) {
        let s = Shared::default();
        let s2 = s.clone();
        let (tx, rx) = start(Box::new(move || Ok(Box::new(Spy(s2.clone())))));
        (s, tx, rx)
    }
    fn until(rx: &async_channel::Receiver<Event>, stop: impl Fn(&Event) -> bool) -> Vec<Event> {
        let mut v = vec![];
        loop {
            v.push(rx.recv_blocking().unwrap());
            if stop(v.last().unwrap()) {
                return v;
            }
        }
    }
    fn synced(e: &Event) -> bool {
        matches!(e, Event::Synced)
    }
    fn quit(tx: &Sender<Cmd>) {
        let (d, done) = channel();
        tx.send(Cmd::Quit(d)).unwrap();
        done.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    const BRIGHT: Code = Code::Std(0x10);

    #[test]
    fn first_read_covers_everything() {
        let (_, _tx, rx) = spy();
        let v = until(&rx, synced);
        assert!(matches!(v[0], Event::Connected));
        assert_eq!(v.iter().filter(|e| matches!(e, Event::Value { .. })).count(), all_codes().count());
    }

    #[test]
    fn drag_ends_on_last_value_and_reports_its_seq() {
        let (s, tx, rx) = spy();
        until(&rx, synced);
        for v in 0..=30 {
            tx.send(Cmd::Set { code: BRIGHT, value: v, seq: v as u64 + 1 }).unwrap();
        }
        let v = until(&rx, |e| matches!(e, Event::Value { seq: 31, .. }));
        assert!(matches!(v.last(), Some(Event::Value { code: BRIGHT, reading: Reading { cur: 30, .. }, .. })));
        assert_eq!(s.lock().unwrap().writes.last(), Some(&(BRIGHT, 30)));
    }

    #[test]
    fn refusal() {
        let (_, tx, rx) = spy();
        until(&rx, synced);
        tx.send(Cmd::Set { code: Code::Tpv(0x12), value: 7, seq: 1 }).unwrap();
        until(&rx, |e| matches!(e, Event::Refused { asked: 7, .. }));
    }

    #[test]
    fn one_nack_is_retried_and_many_are_lost() {
        let (s, tx, rx) = spy();
        until(&rx, synced);
        s.lock().unwrap().fail = 2;
        tx.send(Cmd::Set { code: BRIGHT, value: 7, seq: 1 }).unwrap();
        let v = until(&rx, |e| matches!(e, Event::Value { .. } | Event::Lost(_)));
        assert!(matches!(v.last(), Some(Event::Value { .. })));
        s.lock().unwrap().fail = 3;
        tx.send(Cmd::Set { code: BRIGHT, value: 9, seq: 2 }).unwrap();
        until(&rx, |e| matches!(e, Event::Lost(Error::Bus(_))));
        // Reintentar vuelve a conectar y no aplica la orden perdida.
        tx.send(Cmd::ReadAll).unwrap();
        until(&rx, synced);
        assert_eq!(s.lock().unwrap().fake.get(BRIGHT).unwrap().cur, 7);
    }

    #[test]
    fn restore_survives_modes_that_move_other_settings() {
        let (s, tx, rx) = spy();
        until(&rx, synced);
        let want: Values = all_codes().map(|c| (c, s.lock().unwrap().fake.get(c).unwrap().cur)).collect();
        for (i, (c, v)) in [(Code::Std(0xDC), 11), (Code::Tpv(0x22), 1), (BRIGHT, 20)].into_iter().enumerate() {
            tx.send(Cmd::Set { code: c, value: v, seq: i as u64 + 1 }).unwrap();
        }
        tx.send(Cmd::ReadAll).unwrap();
        until(&rx, synced);
        tx.send(Cmd::Restore(want.clone())).unwrap();
        until(&rx, |e| matches!(e, Event::Restored));
        for (c, v) in want {
            assert_eq!(s.lock().unwrap().fake.get(c).unwrap().cur, v, "{c}");
        }
    }

    #[test]
    fn restore_skips_values_out_of_range() {
        let (s, tx, rx) = spy();
        until(&rx, synced);
        tx.send(Cmd::Restore(Values::from([(BRIGHT, 60000), (Code::Std(0x12), 40)]))).unwrap();
        until(&rx, |e| matches!(e, Event::Restored));
        assert_eq!(s.lock().unwrap().writes, [(Code::Std(0x12), 40)]);
    }

    #[test]
    fn reset_discards_older_writes() {
        let s = Shared::default();
        let mut w = Worker::new(Box::new(|| Err(Error::NoMonitor)), async_channel::unbounded().0);
        w.link = Some(Box::new(Spy(s.clone())));
        w.accept(Cmd::Set { code: BRIGHT, value: 5, seq: 1 });
        w.accept(Cmd::Trigger(Code::Std(0x05)));
        assert!(matches!(w.queue.make_contiguous(), [Op::Trigger(_)]));
    }

    #[test]
    fn quitting_finishes_pending_writes() {
        let (s, tx, rx) = spy();
        until(&rx, synced);
        tx.send(Cmd::Set { code: BRIGHT, value: 33, seq: 1 }).unwrap();
        tx.send(Cmd::Restore(Values::from([(BRIGHT, 44)]))).unwrap();
        quit(&tx);
        assert_eq!(s.lock().unwrap().fake.get(BRIGHT).unwrap().cur, 44);
    }
}

/// Recorre todos los ajustes en el monitor real con el mismo hilo que usa la app y lo deja como estaba.
/// `cargo test --features hw -- --ignored --nocapture everything`
#[cfg(all(test, feature = "hw"))]
mod hardware {
    use super::*;
    use crate::catalog::{BOOST, Kind, RESETS, SETTINGS, snap};
    use crate::ddc::Monitor;
    use std::time::Instant;

    struct App {
        tx: Sender<Cmd>,
        rx: async_channel::Receiver<Event>,
        seq: u64,
        failed: usize,
    }
    impl App {
        fn wait(&self, stop: impl Fn(&Event) -> bool) -> Event {
            let end = Instant::now() + Duration::from_secs(40);
            while Instant::now() < end {
                match self.rx.try_recv() {
                    Ok(Event::Lost(e)) => println!("CONEXION PERDIDA: {e}"),
                    Ok(e) if stop(&e) => return e,
                    Ok(_) => {}
                    Err(_) => sleep(Duration::from_millis(5)),
                }
            }
            panic!("sin respuesta en 40 s");
        }
        fn set(&mut self, name: &str, code: Code, value: u16, label: &str) {
            self.seq += 1;
            let n = self.seq;
            self.tx.send(Cmd::Set { code, value, seq: n }).unwrap();
            let got = loop {
                match self.wait(|e| matches!(e, Event::Value { code: c, seq, .. } | Event::Refused { code: c, seq, .. } if *c == code && *seq == n)) {
                    Event::Refused { .. } => break Err(()),
                    Event::Value { reading, .. } if reading.cur == value => break Ok(()),
                    _ => {}
                }
            };
            self.failed += usize::from(got.is_err());
            println!("{} {name}: {value} {label}", if got.is_ok() { "ok   " } else { "FALLA" });
        }
        fn restore(&self, v: &Values) {
            self.tx.send(Cmd::Restore(v.clone())).unwrap();
            self.wait(|e| matches!(e, Event::Restored));
        }
    }

    #[test]
    #[ignore]
    fn everything() {
        let (tx, rx) = start(Box::new(|| Ok(Box::new(Monitor::open()?) as Box<dyn Link>)));
        let mut first = BTreeMap::new();
        let mut app = App { tx, rx, seq: 0, failed: 0 };
        while let Event::Value { code, reading, .. } = app.wait(|e| matches!(e, Event::Value { .. } | Event::Synced)) {
            first.insert(code, reading);
        }
        assert_eq!(first.len(), all_codes().count(), "se leen todos");
        let original: Values = first.iter().map(|(c, r)| (*c, r.cur)).collect();
        for s in SETTINGS {
            // Cambiar de entrada dejaria la pantalla sin imagen.
            if s.code == Code::Std(0x60) {
                continue;
            }
            // Ajustes que solo responden con otro encendido.
            match s.code {
                Code::Std(0x16 | 0x18 | 0x1A) => app.set("(previo) Temperatura", Code::Std(0x14), 11, ""),
                Code::Tpv(0x31..=0x37) => app.set("(previo) Marco", Code::Tpv(0x38), 1, ""),
                Code::Tpv(0x26) => app.set("(previo) Realce", Code::Tpv(0x21), 1, ""),
                _ => {}
            }
            match s.kind {
                Kind::Slider => {
                    let max = first[&s.code].max;
                    for v in [max / 4, max * 3 / 4] {
                        app.set(s.name, s.code, snap(s.code, v), "");
                    }
                }
                Kind::Toggle => {
                    let v = original[&s.code];
                    app.set(s.name, s.code, 1 - v, "");
                    app.set(s.name, s.code, v, "");
                }
                Kind::Choice(l) => {
                    for o in l {
                        app.set(s.name, s.code, o.0, o.1);
                    }
                }
            }
            app.restore(&original);
        }
        for (code, name) in BOOST {
            app.set("Realce", *code, 1, name);
            app.set("Realce", *code, 0, name);
        }
        // El restablecimiento total borraria ajustes que no se pueden leer ni reponer.
        for r in RESETS.iter().filter(|r| r.0 != Code::Std(0x04)) {
            app.tx.send(Cmd::Trigger(r.0)).unwrap();
            app.wait(|e| matches!(e, Event::Synced));
            println!("ok    Restablecer: {}", r.1);
            app.restore(&original);
        }
        app.restore(&original);
        let (done, end) = channel();
        app.tx.send(Cmd::Quit(done)).unwrap();
        end.recv_timeout(Duration::from_secs(20)).unwrap();
        let mut m = Monitor::open().unwrap();
        let after: Values = all_codes().map(|c| (c, retry(|| m.get(c)).unwrap().cur)).collect();
        assert_eq!(after, original, "queda como estaba");
        println!("TOTAL: {} ordenes, {} fallan, todo restaurado", app.seq, app.failed);
    }
}
