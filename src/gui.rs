use crate::core::{
    ArduinoCli, BoardInfo, HardwareInfo, PortInfo, SerialMonitor, UploadEvent, default_boards,
    open_serial,
};
use anyhow::Result;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::thread;

pub fn run() -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([980.0, 700.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Archino",
        options,
        Box::new(|_cc| Ok(Box::new(ArchinoGui::new()))),
    )
    .map_err(|error| anyhow::anyhow!("starting GUI: {error}"))
}

struct SerialSession {
    monitor: SerialMonitor,
    rx: Receiver<String>,
}

struct ArchinoGui {
    cli: Option<ArduinoCli>,
    sketch: String,
    port: String,
    board: String,
    baud: String,
    ports: Vec<PortInfo>,
    boards: Vec<BoardInfo>,
    detected_board: String,
    upload_rx: Option<Receiver<UploadEvent>>,
    serial: Option<SerialSession>,
    serial_input: String,
    log: String,
    serial_log: String,
    status: String,
    hardware_rx: Option<Receiver<Result<HardwareInfo, String>>>,
}

impl ArchinoGui {
    fn new() -> Self {
        let cli = ArduinoCli::find().ok();
        let mut app = Self {
            cli,
            sketch: String::new(),
            port: String::new(),
            board: "esp32:esp32:esp32".into(),
            baud: "115200".into(),
            ports: Vec::new(),
            boards: default_boards(),
            detected_board: String::new(),
            upload_rx: None,
            serial: None,
            serial_input: String::new(),
            log: String::new(),
            serial_log: String::new(),
            status: "Ready".into(),
            hardware_rx: None,
        };
        app.scan_hardware();
        app
    }

    fn scan_hardware(&mut self) {
        let Some(cli) = self.cli.clone() else {
            self.status = "arduino-cli not found".into();
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.hardware_rx = Some(rx);
        self.status = "Detecting boards and ports…".into();
        thread::spawn(move || {
            let result = cli.detect_hardware().map_err(|error| error.to_string());
            let _ = tx.send(result);
        });
    }

    fn selected_port(&self) -> Option<String> {
        if self.port.is_empty() {
            None
        } else {
            Some(self.port.clone())
        }
    }

    fn selected_fqbn(&self) -> String {
        self.board.clone()
    }

    fn start_upload(&mut self) {
        if self.upload_rx.is_some() {
            return;
        }
        let Some(cli) = self.cli.clone() else {
            self.status = "arduino-cli not found".into();
            return;
        };
        let path = PathBuf::from(self.sketch.trim());
        let Some(port) = self.selected_port() else {
            self.status = "Select a serial port".into();
            return;
        };
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("ino"))
            != Some(true)
            || !path.is_file()
        {
            self.status = "Select an existing .ino file".into();
            return;
        }
        if self.serial.is_some() {
            self.serial = None;
        }
        self.log
            .push_str(&format!("\n=== Uploading {} ===\n", path.display()));
        self.status = "Compiling and uploading…".into();
        self.upload_rx = Some(cli.upload_async(path, port, self.selected_fqbn()));
    }

    fn poll_workers(&mut self) {
        if let Some(rx) = &self.hardware_rx {
            if let Ok(result) = rx.try_recv() {
                self.hardware_rx = None;
                match result {
                    Ok(info) => self.apply_hardware(info),
                    Err(error) => self.status = error,
                }
            }
        }
        if let Some(rx) = &self.upload_rx {
            let mut done = false;
            while let Ok(event) = rx.try_recv() {
                match event {
                    UploadEvent::Log(text) => self.log.push_str(&text),
                    UploadEvent::Finished(result) => {
                        done = true;
                        match result {
                            Ok(()) => self.status = "Upload complete".into(),
                            Err(error) => {
                                self.status = format!("Upload failed: {error}");
                                self.log.push_str(&format!("\n{error}\n"));
                            }
                        }
                    }
                }
            }
            if done {
                self.upload_rx = None;
            }
        }
        if let Some(session) = &self.serial {
            while let Ok(text) = session.rx.try_recv() {
                self.serial_log.push_str(&text);
            }
        }
    }

    fn apply_hardware(&mut self, info: HardwareInfo) {
        self.ports = info.ports;
        self.boards = info.boards;
        if let Some(first) = self.ports.first() {
            self.port = first.address.clone();
            self.detected_board = if first.board_name.is_empty() {
                "Unknown board".into()
            } else {
                first.board_name.clone()
            };
            if !first.fqbn.is_empty() {
                self.board = first.fqbn.clone();
            }
        }
        self.status = if self.ports.is_empty() {
            "No serial board found".into()
        } else {
            "Ready".into()
        };
    }

    fn serial_toggle(&mut self) {
        if self.serial.is_some() {
            self.serial = None;
            self.status = "Serial monitor disconnected".into();
            return;
        }
        let Some(port) = self.selected_port() else {
            self.status = "Select a serial port".into();
            return;
        };
        let baud = self.baud.parse::<u32>().unwrap_or(115200);
        match open_serial(&port, baud) {
            Ok((monitor, rx)) => {
                self.serial = Some(SerialSession { monitor, rx });
                self.status = format!("Serial monitor connected: {port}");
            }
            Err(error) => self.status = format!("Serial error: {error}"),
        }
    }
}

impl eframe::App for ArchinoGui {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_workers();
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Archino");
            ui.label("Arduino .ino uploader");
            ui.add_space(8.0);

            egui::Grid::new("controls")
                .num_columns(3)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    ui.label(".ino file");
                    ui.text_edit_singleline(&mut self.sketch);
                    if ui.button("Browse…").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Arduino sketch", &["ino"])
                            .pick_file()
                        {
                            self.sketch = path.display().to_string();
                        }
                    }
                    ui.end_row();

                    ui.label("Port");
                    egui::ComboBox::from_id_salt("port")
                        .selected_text(if self.port.is_empty() {
                            "Select port"
                        } else {
                            &self.port
                        })
                        .show_ui(ui, |ui| {
                            for port in self.ports.clone() {
                                ui.selectable_value(
                                    &mut self.port,
                                    port.address.clone(),
                                    format!("{} — {}", port.address, port.description),
                                );
                            }
                        });
                    if ui.button("Refresh").clicked() {
                        self.scan_hardware();
                    }
                    ui.end_row();

                    ui.label("Board");
                    egui::ComboBox::from_id_salt("board")
                        .selected_text(
                            self.boards
                                .iter()
                                .find(|board| board.fqbn == self.board)
                                .map(|board| board.name.as_str())
                                .unwrap_or("Manual board selection"),
                        )
                        .show_ui(ui, |ui| {
                            for board in self.boards.clone() {
                                ui.selectable_value(
                                    &mut self.board,
                                    board.fqbn.clone(),
                                    format!("{} [{}]", board.name, board.fqbn),
                                );
                            }
                        });
                    ui.label(if self.detected_board.is_empty() {
                        "Auto-detect on refresh"
                    } else {
                        &self.detected_board
                    });
                    ui.end_row();
                });

            ui.horizontal(|ui| {
                let uploading = self.upload_rx.is_some();
                if ui
                    .add_enabled(!uploading, egui::Button::new("Upload"))
                    .clicked()
                {
                    self.start_upload();
                }
                if uploading {
                    ui.spinner();
                    ui.label("Working…");
                }
                ui.separator();
                ui.label("Baud");
                ui.add(egui::TextEdit::singleline(&mut self.baud).desired_width(80.0));
                if ui
                    .button(if self.serial.is_some() {
                        "Disconnect serial"
                    } else {
                        "Connect serial"
                    })
                    .clicked()
                {
                    self.serial_toggle();
                }
            });
            ui.add_space(8.0);
            ui.separator();

            ui.columns(2, |columns| {
                columns[0].heading("Upload log");
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(&mut columns[0], |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut self.log)
                                .desired_rows(22)
                                .code_editor(),
                        );
                    });
                columns[1].heading("Serial monitor");
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(&mut columns[1], |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut self.serial_log)
                                .desired_rows(22)
                                .code_editor(),
                        );
                    });
            });
            ui.separator();
            ui.label(&self.status);
            if let Some(session) = &self.serial {
                ui.horizontal(|ui| {
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.serial_input)
                            .hint_text("Send text to serial monitor"),
                    );
                    if (response.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                        || ui.button("Send").clicked()
                    {
                        if let Err(error) = session.monitor.send_line(&self.serial_input) {
                            self.serial_log
                                .push_str(&format!("[send failed: {error}]\n"));
                        }
                        self.serial_input.clear();
                    }
                });
            }
        });
    }
}
