# Archino

Archino is a Rust rewrite of the `.ino` uploader with both a native GUI and a
terminal UI. It wraps `arduino-cli`, detects serial ports, lists installed
ESP32 boards, stages sketches in a temporary directory, uploads them, and
provides a simple serial monitor.

## Build

```bash
cd archino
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

```bash
sudo pacman -S rust tk python-pyserial
```

The GUI uses the system windowing libraries pulled in by `eframe`. Ensure
`arduino-cli` is installed and that the desired ESP32 core is available, for
example:

```bash
arduino-cli core install esp32:esp32
```
