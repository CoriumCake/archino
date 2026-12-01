use crate::core::{
    ArduinoCli, BoardInfo, HardwareInfo, PortInfo, SerialMonitor, UploadEvent, default_boards,
    open_serial,
};
use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Text};
use ratatui::widgets::{Block, Borders, Gauge, Paragraph, Wrap};
use std::io::{self, stdout};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::Duration;

pub fn run(initial_file: Option<String>) -> Result<()> {
    let mut terminal = setup_terminal()?;
    let result = TuiApp::new(initial_file).run(&mut terminal);
    restore_terminal(&mut terminal)?;
    result
}

fn setup_terminal() -> Result<Terminal<CrosstermBackend<io::Stdout>>> {
    enable_raw_mode().context("enabling terminal raw mode")?;
    let mut output = stdout();
    execute!(output, EnterAlternateScreen).context("entering alternate screen")?;
    Terminal::new(CrosstermBackend::new(output)).context("creating terminal")
}

fn restore_terminal(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> Result<()> {
    disable_raw_mode().context("restoring terminal mode")?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen).context("leaving alternate screen")?;
    terminal.show_cursor().context("showing cursor")
}

struct SerialSession {
    monitor: SerialMonitor,
    rx: Receiver<String>,
}

struct TuiApp {
    cli: Option<ArduinoCli>,
    sketch: String,
    ports: Vec<PortInfo>,
    boards: Vec<BoardInfo>,
    port_index: usize,
    board_index: usize,
    upload_rx: Option<Receiver<UploadEvent>>,
    serial: Option<SerialSession>,
    log: String,
    serial_log: String,
    status: String,
}

impl TuiApp {
    fn new(initial_file: Option<String>) -> Self {
        Self {
            cli: ArduinoCli::find().ok(),
            sketch: initial_file.unwrap_or_default(),
            ports: Vec::new(),
            boards: default_boards(),
            port_index: 0,
            board_index: 0,
            upload_rx: None,
            serial: None,
            log: String::new(),
            serial_log: String::new(),
            status: "Press r to scan hardware".into(),
        }
    }

    fn run(&mut self, terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> Result<()> {
        self.scan();
        loop {
            self.poll();
            terminal.draw(|frame| self.draw(frame))?;
            if event::poll(Duration::from_millis(100))? {
                if let Event::Key(key) = event::read()? {
                    if self.handle_key(key)? {
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    fn scan(&mut self) {
        if let Some(cli) = &self.cli {
            match cli.detect_hardware() {
                Ok(HardwareInfo { ports, boards }) => {
                    self.ports = ports;
                    self.boards = boards;
                    self.port_index = 0;
                    self.board_index = 0;
                    self.status = if self.ports.is_empty() {
                        "No serial port found".into()
                    } else {
                        "Ready".into()
                    };
                }
                Err(error) => self.status = error.to_string(),
            }
        } else {
            self.status = "arduino-cli not found".into();
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> Result<bool> {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Ok(true);
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Ok(true),
            KeyCode::Char('r') => self.scan(),
            KeyCode::Char('f') => self.prompt_file()?,
            KeyCode::Char('p') if !self.ports.is_empty() => {
                self.port_index = (self.port_index + 1) % self.ports.len()
            }
            KeyCode::Char('b') if !self.boards.is_empty() => {
                self.board_index = (self.board_index + 1) % self.boards.len()
            }
            KeyCode::Char('u') => self.start_upload(),
            KeyCode::Char('s') => self.toggle_serial(),
            KeyCode::Char('x') => self.serial_send()?,
            _ => {}
        }
        Ok(false)
    }

    fn prompt_file(&mut self) -> Result<()> {
        disable_raw_mode()?;
        println!("\nPath to .ino file: ");
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        self.sketch = input.trim().into();
        enable_raw_mode()?;
        Ok(())
    }

    fn start_upload(&mut self) {
        if self.upload_rx.is_some() {
            return;
        }
        let Some(cli) = &self.cli else {
            self.status = "arduino-cli not found".into();
            return;
        };
        let Some(port) = self
            .ports
            .get(self.port_index)
            .map(|port| port.address.clone())
        else {
            self.status = "No port selected".into();
            return;
        };
        let Some(board) = self
            .boards
            .get(self.board_index)
            .map(|board| board.fqbn.clone())
        else {
            self.status = "No board selected".into();
            return;
        };
        let path = PathBuf::from(self.sketch.trim());
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("ino"))
            != Some(true)
            || !path.is_file()
        {
            self.status = "Choose an existing .ino file with f".into();
            return;
        }
        self.serial = None;
        self.log
            .push_str(&format!("\n=== Uploading {} ===\n", path.display()));
        self.upload_rx = Some(cli.upload_async(path, port, board));
        self.status = "Compiling/uploading…".into();
    }

    fn toggle_serial(&mut self) {
        if self.serial.is_some() {
            self.serial = None;
            self.status = "Serial monitor disconnected".into();
            return;
        }
        let Some(port) = self
            .ports
            .get(self.port_index)
            .map(|port| port.address.clone())
        else {
            self.status = "No port selected".into();
            return;
        };
        match open_serial(&port, 115200) {
            Ok((monitor, rx)) => {
                self.serial = Some(SerialSession { monitor, rx });
                self.status = format!("Serial connected: {port}");
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    fn serial_send(&mut self) -> Result<()> {
        if let Some(session) = &self.serial {
            session.monitor.send_line("ping")?;
            self.serial_log.push_str("> ping\n");
        }
        Ok(())
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.upload_rx {
            let mut done = false;
            while let Ok(event) = rx.try_recv() {
                match event {
                    UploadEvent::Log(text) => self.log.push_str(&text),
                    UploadEvent::Finished(result) => {
                        done = true;
                        self.status = result
                            .map(|_| "Upload complete".into())
                            .unwrap_or_else(|error| format!("Upload failed: {error}"));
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

    fn draw(&self, frame: &mut ratatui::Frame) {
        let vertical = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(8),
                Constraint::Length(3),
                Constraint::Min(8),
                Constraint::Length(2),
            ])
            .split(frame.area());
        let controls = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(vertical[0]);
        let port = self
            .ports
            .get(self.port_index)
            .map(|port| format!("{} — {}", port.address, port.description))
            .unwrap_or_else(|| "none".into());
        let board = self
            .boards
            .get(self.board_index)
            .map(|board| format!("{} [{}]", board.name, board.fqbn))
            .unwrap_or_else(|| "none".into());
        frame.render_widget(
            Paragraph::new(vec![
                Line::from("Archino — Arduino CLI uploader"),
                Line::from(format!(
                    "File: {}",
                    if self.sketch.is_empty() {
                        "none"
                    } else {
                        &self.sketch
                    }
                )),
                Line::from(format!("Port: {port}")),
                Line::from(format!("Board: {board}")),
            ])
            .block(Block::default().borders(Borders::ALL).title("Controls")),
            controls[0],
        );
        frame.render_widget(
            Paragraph::new(
                "f file  p port  b board  r refresh  u upload  s serial  x send ping  q quit",
            )
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::ALL).title("Keys")),
            controls[1],
        );
        let gauge = if self.upload_rx.is_some() {
            Gauge::default()
                .gauge_style(Style::default().fg(Color::Yellow))
                .label("Working…")
                .ratio(0.5)
        } else {
            Gauge::default()
                .gauge_style(Style::default().fg(Color::Green))
                .label("Idle")
                .ratio(1.0)
        };
        frame.render_widget(gauge, vertical[1]);
        let logs = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(vertical[2]);
        frame.render_widget(
            Paragraph::new(Text::raw(self.log.as_str()))
                .scroll((
                    self.log
                        .lines()
                        .count()
                        .saturating_sub(logs[0].height as usize - 2) as u16,
                    0,
                ))
                .block(Block::default().borders(Borders::ALL).title("Upload log")),
            logs[0],
        );
        frame.render_widget(
            Paragraph::new(Text::raw(self.serial_log.as_str()))
                .scroll((
                    self.serial_log
                        .lines()
                        .count()
                        .saturating_sub(logs[1].height as usize - 2) as u16,
                    0,
                ))
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title("Serial monitor"),
                ),
            logs[1],
        );
        frame.render_widget(
            Paragraph::new(self.status.as_str())
                .style(Style::default().add_modifier(Modifier::BOLD)),
            vertical[3],
        );
    }
}
