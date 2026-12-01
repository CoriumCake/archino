use anyhow::{Context, Result, anyhow, bail};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_BOARDS: &[(&str, &str)] = &[
    ("ESP32 Dev Module", "esp32:esp32:esp32"),
    ("ESP32 Wrover Module", "esp32:esp32:esp32wrover"),
    ("ESP32-S2 Dev Module", "esp32:esp32:esp32s2"),
    ("ESP32-S3 Dev Module", "esp32:esp32:esp32s3"),
    ("ESP32-C3 Dev Module", "esp32:esp32:esp32c3"),
    ("ESP32-C6 Dev Module", "esp32:esp32:esp32c6"),
    ("XIAO ESP32C3", "esp32:esp32:XIAO_ESP32C3"),
    ("XIAO ESP32S3", "esp32:esp32:XIAO_ESP32S3"),
];

#[derive(Clone, Debug, Default)]
pub struct PortInfo {
    pub address: String,
    pub description: String,
    pub board_name: String,
    pub fqbn: String,
}

#[derive(Clone, Debug)]
pub struct BoardInfo {
    pub name: String,
    pub fqbn: String,
}

#[derive(Clone, Debug)]
pub enum UploadEvent {
    Log(String),
    Finished(Result<(), String>),
}

#[derive(Clone, Debug)]
pub struct HardwareInfo {
    pub ports: Vec<PortInfo>,
    pub boards: Vec<BoardInfo>,
}

#[derive(Clone, Debug)]
pub struct ArduinoCli {
    pub executable: PathBuf,
}

impl ArduinoCli {
    pub fn find() -> Result<Self> {
        if let Some(path) = find_in_path("arduino-cli") {
            return Ok(Self { executable: path });
        }
        let candidate = dirs_home().join(".local/bin/arduino-cli");
        if candidate.is_file() {
            return Ok(Self {
                executable: candidate,
            });
        }
        bail!("arduino-cli was not found in PATH or ~/.local/bin")
    }

    pub fn detect_hardware(&self) -> Result<HardwareInfo> {
        let ports = match self.json_command(&["board", "list", "--format", "json"]) {
            Ok(value) => parse_ports(&value),
            Err(_) => serialport::available_ports()
                .unwrap_or_default()
                .into_iter()
                .map(|port| PortInfo {
                    address: port.port_name,
                    description: format!("{:?}", port.port_type),
                    ..Default::default()
                })
                .collect(),
        };
        let boards = self
            .json_command(&["board", "listall", "esp32", "--format", "json"])
            .map(|value| parse_boards(&value))
            .unwrap_or_else(|_| default_boards());
        Ok(HardwareInfo { ports, boards })
    }

    pub fn upload_async(
        &self,
        sketch: PathBuf,
        port: String,
        fqbn: String,
    ) -> Receiver<UploadEvent> {
        let (tx, rx) = mpsc::channel();
        let cli = self.clone();
        thread::spawn(move || {
            let result = cli
                .upload(&sketch, &port, &fqbn, &tx)
                .map_err(|error| error.to_string());
            let _ = tx.send(UploadEvent::Finished(result));
        });
        rx
    }

    fn upload(
        &self,
        sketch: &Path,
        port: &str,
        fqbn: &str,
        tx: &Sender<UploadEvent>,
    ) -> Result<()> {
        if sketch
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("ino"))
            != Some(true)
        {
            bail!("The selected file must have an .ino extension");
        }
        if !sketch.is_file() {
            bail!("Sketch file does not exist: {}", sketch.display());
        }

        let stem = sketch
            .file_stem()
            .and_then(|value| value.to_str())
            .ok_or_else(|| anyhow!("Could not determine sketch name"))?;
        let temp_root = temp_root(stem);
        let sketch_dir = temp_root.join(stem);
        let build_dir = temp_root.join("build");
        fs::create_dir_all(&sketch_dir).context("creating temporary sketch directory")?;
        fs::copy(sketch, sketch_dir.join(sketch.file_name().unwrap()))
            .context("staging .ino file")?;

        let compile = [
            "compile",
            "--fqbn",
            fqbn,
            "--build-path",
            build_dir.to_str().unwrap(),
            sketch_dir.to_str().unwrap(),
        ];
        run_stream(&self.executable, &compile, tx).context("Arduino CLI compile failed")?;

        let upload = [
            "upload",
            "--port",
            port,
            "--fqbn",
            fqbn,
            "--input-dir",
            build_dir.to_str().unwrap(),
        ];
        run_stream(&self.executable, &upload, tx).context("Arduino CLI upload failed")?;
        let _ = fs::remove_dir_all(temp_root);
        Ok(())
    }

    fn json_command(&self, args: &[&str]) -> Result<serde_json::Value> {
        let output = Command::new(&self.executable)
            .args(args)
            .output()
            .with_context(|| format!("running {}", self.executable.display()))?;
        if !output.status.success() {
            bail!("Arduino CLI exited with {}", output.status);
        }
        serde_json::from_slice(&output.stdout).context("parsing Arduino CLI JSON")
    }
}

pub fn default_boards() -> Vec<BoardInfo> {
    DEFAULT_BOARDS
        .iter()
        .map(|(name, fqbn)| BoardInfo {
            name: (*name).into(),
            fqbn: (*fqbn).into(),
        })
        .collect()
}

pub fn open_serial(port_name: &str, baud: u32) -> Result<(SerialMonitor, Receiver<String>)> {
    let port = serialport::new(port_name, baud)
        .timeout(Duration::from_millis(200))
        .open()
        .with_context(|| format!("opening serial port {port_name}"))?;
    let writer = port.try_clone().context("cloning serial port")?;
    let writer = Arc::new(Mutex::new(writer));
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let thread_stop = Arc::clone(&stop);
    thread::spawn(move || read_serial(port, thread_stop, tx));
    Ok((SerialMonitor { writer, stop }, rx))
}

pub struct SerialMonitor {
    writer: Arc<Mutex<Box<dyn serialport::SerialPort>>>,
    stop: Arc<AtomicBool>,
}

impl SerialMonitor {
    pub fn send_line(&self, line: &str) -> Result<()> {
        let mut port = self
            .writer
            .lock()
            .map_err(|_| anyhow!("serial port lock poisoned"))?;
        port.write_all(format!("{line}\n").as_bytes())
            .context("writing to serial port")
    }
}

impl Drop for SerialMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn read_serial(
    mut port: Box<dyn serialport::SerialPort>,
    stop: Arc<AtomicBool>,
    tx: Sender<String>,
) {
    let mut buffer = [0u8; 1024];
    while !stop.load(Ordering::Relaxed) {
        match port.read(&mut buffer) {
            Ok(size) if size > 0 => {
                let _ = tx.send(String::from_utf8_lossy(&buffer[..size]).into_owned());
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::TimedOut => {}
            Err(error) => {
                let _ = tx.send(format!("\n[serial disconnected: {error}]\n"));
                break;
            }
        }
    }
}

fn run_stream(executable: &Path, args: &[&str], tx: &Sender<UploadEvent>) -> Result<()> {
    let command_line = std::iter::once(executable.display().to_string())
        .chain(args.iter().map(|arg| (*arg).to_string()))
        .collect::<Vec<_>>()
        .join(" ");
    let _ = tx.send(UploadEvent::Log(format!("$ {command_line}\n")));
    let child = Command::new(executable)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {}", executable.display()))?;
    let output = child
        .wait_with_output()
        .context("waiting for Arduino CLI")?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if !text.is_empty() {
        let _ = tx.send(UploadEvent::Log(text));
    }
    if !output.status.success() {
        bail!("Arduino CLI exited with {}", output.status);
    }
    Ok(())
}

fn parse_ports(value: &serde_json::Value) -> Vec<PortInfo> {
    value
        .get("detected_ports")
        .and_then(|ports| ports.as_array())
        .into_iter()
        .flatten()
        .filter_map(|record| {
            let port = record.get("port")?;
            let address = port.get("address")?.as_str()?.to_owned();
            let description = port
                .get("label")
                .and_then(|item| item.as_str())
                .unwrap_or("Serial port")
                .to_owned();
            let matches = record
                .get("matching_boards")
                .and_then(|item| item.as_array());
            let (board_name, fqbn) = matches
                .and_then(|items| items.first())
                .map(|item| {
                    (
                        item.get("name")
                            .and_then(|value| value.as_str())
                            .unwrap_or("Unknown board")
                            .to_owned(),
                        item.get("fqbn")
                            .and_then(|value| value.as_str())
                            .unwrap_or("")
                            .to_owned(),
                    )
                })
                .unwrap_or_else(|| ("Unknown board".into(), String::new()));
            Some(PortInfo {
                address,
                description,
                board_name,
                fqbn,
            })
        })
        .collect()
}

fn parse_boards(value: &serde_json::Value) -> Vec<BoardInfo> {
    let mut found = std::collections::BTreeMap::<String, String>::new();
    fn visit(value: &serde_json::Value, found: &mut std::collections::BTreeMap<String, String>) {
        match value {
            serde_json::Value::Object(map) => {
                if let (Some(name), Some(fqbn)) = (
                    map.get("name").and_then(|x| x.as_str()),
                    map.get("fqbn").and_then(|x| x.as_str()),
                ) {
                    found.insert(fqbn.into(), name.into());
                }
                map.values().for_each(|child| visit(child, found));
            }
            serde_json::Value::Array(items) => items.iter().for_each(|child| visit(child, found)),
            _ => {}
        }
    }
    visit(value, &mut found);
    let boards = found
        .into_iter()
        .map(|(fqbn, name)| BoardInfo { name, fqbn })
        .collect::<Vec<_>>();
    if boards.is_empty() {
        default_boards()
    } else {
        boards
    }
}

fn run_in_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    run_in_path(name)
}

fn dirs_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn temp_root(stem: &str) -> PathBuf {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    std::env::temp_dir().join(format!("archino-{stem}-{}-{millis}", std::process::id()))
}
