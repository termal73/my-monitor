<h1 align="center">My Monitor</h1>

<p align="center">Control the <b>AOC 24G2</b> monitor from your desktop, without fighting its buttons. Written in Rust with GPUI, Zed's UI library.</p>

<p align="center">
  <a href="https://github.com/termal73/my-monitor/releases/latest"><img src="https://img.shields.io/github/v/release/termal73/my-monitor" alt="Release"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux-blue" alt="Windows and Linux">
  <img src="https://img.shields.io/badge/license-GPL--3.0-green" alt="GPL-3.0">
</p>

<p align="center"><a href="README.md">Español</a> · <b>English</b></p>

<p align="center"><img src="docs/imagen.png" alt="The Image section of My Monitor, with the test chart for blacks, gamma and whites" width="820"></p>

- **Everything in one window:** brightness, contrast, gamma, color, game modes, shadows, overdrive, crosshair, bright frame, volume and language.
- **Beyond the menu:** the black level of each color, which the monitor supports but does not show.
- **Tells the truth:** it reads the monitor back after every change and warns you if the change was not accepted.
- **A way back:** it saves the values you had the first time, and you can return to them.
- **Lightweight:** a single file, 6 MB on Windows and 14 MB on Linux. On Windows it commits about 27 MB of memory.

The interface is in Spanish.

## Installation

Download the file for your system from [the latest release](https://github.com/termal73/my-monitor/releases/latest). There is no installer. Check the download against `SHA256SUMS`.

| System | Requirements |
|---|---|
| Windows 10 or 11 | Monitor connected to an NVIDIA card |
| Linux x86_64 | glibc 2.35 or later, Vulkan, X11 or Wayland, and access to `/dev/i2c-*` |

On Linux, load the module and give your user permission:

```sh
sudo modprobe i2c-dev
sudo usermod -aG i2c "$USER"   # log out and back in
```

DDC/CI must be enabled in the monitor's menu. With `--demo` the app uses a simulated monitor.

## What has been tested

On Windows, every setting has been written, read back and restored on a real AOC 24G2, except switching inputs and resetting the whole monitor. Image size does not work at the native resolution: the monitor itself locks it.

**The Linux version has only been tested with the simulated monitor.** The app accepts other AOC monitors, but they have not been tested: their codes may be different.

## How it works

Settings travel over DDC/CI, on the I2C bus of the video cable. The Windows API only supports one-byte codes and AOC's own codes use three, so the app uses NVAPI on Windows and `/dev/i2c` on Linux.

| Operation | Frame |
|---|---|
| Read | `01 code` |
| Write | `03 code high low` |
| AOC's own settings | the code is prefixed with `F8 E1` |

The full list is in [`src/catalog.rs`](src/catalog.rs). The 24G2 advertises gamma up to 7 and Eco mode up to 15, but rejects the values that are not in its menu.

The original values are saved in `%APPDATA%\mymonitor` or `~/.config/mymonitor`. The app does not connect to the internet.

## Building

```sh
cargo build --release
cargo test
cargo test --features hw -- --ignored --nocapture everything   # writes to the real monitor and restores it
MYMONITOR_SHOTS=capturas cargo run --features e2e --target-dir target/e2e   # tests the interface without showing it
```

`vendor/gpui_renderer_d3d11` is version 0.3.0 with one change: it draws on the CPU (WARP) to avoid loading the graphics driver. The change has to be redone when GPUI is updated.

## License

[GPL-3.0](LICENSE). `vendor/gpui_renderer_d3d11` is Apache-2.0, and the Linux icons come from Fluent UI System Icons (MIT). Independent project, not affiliated with AOC.
