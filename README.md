<h1 align="center">My Monitor</h1>

<p align="center">Controla el monitor <b>AOC 24G2</b> desde el escritorio, sin pelearte con sus botones. Escrito en Rust con GPUI, la librería de Zed.</p>

<p align="center">
  <a href="https://github.com/termal73/my-monitor/releases/latest"><img src="https://img.shields.io/github/v/release/termal73/my-monitor" alt="Versión"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux-blue" alt="Windows y Linux">
  <img src="https://img.shields.io/badge/license-GPL--3.0-green" alt="GPL-3.0">
</p>

<p align="center"><b>Español</b> · <a href="README.en.md">English</a></p>

<p align="center"><img src="docs/imagen.png" alt="Sección Imagen de My Monitor, con la carta de negros, gamma y blancos" width="820"></p>

- **Todo en una ventana:** brillo, contraste, gamma, color, modos de juego, sombras, overdrive, punto de mira, marco brillante, volumen e idioma.
- **Fuera del menú:** el nivel de negro de cada color, que el monitor admite pero no enseña.
- **Dice la verdad:** tras cada cambio vuelve a leer el monitor, y avisa si no lo aceptó.
- **Marcha atrás:** guarda los valores que tenías la primera vez y puedes volver a ellos.
- **Ligera:** un solo archivo, de 6 MB en Windows y 14 MB en Linux. En Windows reserva unos 27 MB de memoria.

## Instalación

Descarga el archivo de tu sistema en [la última versión](https://github.com/termal73/my-monitor/releases/latest). No necesita instalador. Comprueba la descarga con `SHA256SUMS`.

| Sistema | Requisitos |
|---|---|
| Windows 10 u 11 | Monitor conectado a una tarjeta NVIDIA |
| Linux x86_64 | glibc 2.35 o posterior, Vulkan, X11 o Wayland, y acceso a `/dev/i2c-*` |

En Linux, carga el módulo y da permiso a tu usuario:

```sh
sudo modprobe i2c-dev
sudo usermod -aG i2c "$USER"   # cierra la sesión y vuelve a entrar
```

DDC/CI tiene que estar activado en el menú del monitor. Con `--demo` la app usa un monitor simulado.

## Qué está probado

En Windows, cada ajuste se ha escrito, releído y restaurado en un AOC 24G2 real, salvo cambiar de entrada y restablecer todo el monitor. El tamaño de imagen no funciona a la resolución nativa: lo bloquea el propio monitor.

**La versión de Linux está probada solo con el monitor simulado.** La app acepta otros monitores AOC, pero no se han probado: sus códigos pueden ser distintos.

## Cómo funciona

Los ajustes viajan por DDC/CI, sobre el bus I2C del cable de vídeo. La API de Windows solo admite códigos de un byte y los propios de AOC usan tres, así que en Windows se usa NVAPI y en Linux `/dev/i2c`.

| Operación | Trama |
|---|---|
| Leer | `01 código` |
| Escribir | `03 código alto bajo` |
| Ajustes propios de AOC | el código lleva delante `F8 E1` |

La lista completa está en [`src/catalog.rs`](src/catalog.rs). El 24G2 anuncia gamma hasta 7 y modo Eco hasta 15, pero rechaza los que no están en su menú.

Los valores originales se guardan en `%APPDATA%\mymonitor` o `~/.config/mymonitor`. La app no se conecta a internet.

## Compilar

```sh
cargo build --release
cargo test
cargo test --features hw -- --ignored --nocapture everything   # escribe en el monitor real y lo restaura
MYMONITOR_SHOTS=capturas cargo run --features e2e --target-dir target/e2e   # prueba la interfaz sin mostrarla
```

`vendor/gpui_renderer_d3d11` es la versión 0.3.0 con un cambio: dibuja con la CPU (WARP) para no cargar el controlador de la gráfica. Hay que rehacerlo al actualizar GPUI.

## Licencia

[GPL-3.0](LICENSE). `vendor/gpui_renderer_d3d11` es Apache-2.0 y los iconos de Linux salen de Fluent UI System Icons (MIT). Proyecto independiente, sin relación con AOC.
