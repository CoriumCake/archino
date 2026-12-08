# Archino

Archino is a small desktop tool for compiling and uploading Arduino `.ino`
sketches to ESP32 boards, with a native GUI (egui) and a terminal UI (ratatui).
It wraps `arduino-cli`: it detects serial ports, lists the ESP32 boards known
to the installed `esp32` core (falling back to a built-in list: ESP32, ESP32
Wrover, ESP32-S2, ESP32-S3, ESP32-C3, ESP32-C6, XIAO ESP32C3 and XIAO ESP32S3),
stages the sketch in a temporary directory, compiles and uploads it, and
provides a simple serial monitor.

## Build

```bash
cargo build --release
```

Run the GUI (default):

```bash
cargo run --release
```

Run the TUI:

```bash
cargo run --release -- tui path/to/sketch.ino
```

TUI keys: `f` choose file, `p` cycle ports, `b` cycle boards, `r` refresh,
`u` upload, `s` connect/disconnect serial, `x` send `ping`, and `q` quit.

## Arch Linux dependencies

Build (the `serialport` crate links against libudev, found through `pkg-config`):

```bash
sudo pacman -S --needed rust pkgconf systemd-libs
```

The GUI (`eframe`/`winit`, OpenGL) needs the usual desktop libraries at run
time: `libxkbcommon`, Wayland or X11 (`libx11`, `libxcursor`, `libxrandr`,
`libxi`) and an OpenGL driver (`mesa`). The file picker (`rfd`) uses the XDG
desktop portal, so install `xdg-desktop-portal` plus a backend for your desktop
(for example `xdg-desktop-portal-gtk`). Most desktop installs already have these.

At run time Archino also needs `arduino-cli` (in `PATH` or `~/.local/bin`) with
the ESP32 core installed:

```bash
sudo pacman -S arduino-cli
arduino-cli core update-index --additional-urls https://espressif.github.io/arduino-esp32/package_esp32_index.json
arduino-cli core install esp32:esp32 --additional-urls https://espressif.github.io/arduino-esp32/package_esp32_index.json
```

## License

MIT, see [LICENSE](LICENSE).
