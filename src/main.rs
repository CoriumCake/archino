mod core;
mod gui;
mod tui;

use anyhow::Result;

fn print_help() {
    println!(
        "Archino — Arduino CLI uploader\n\nUsage:\n  archino [gui]\n  archino tui [path/to/sketch.ino]\n\nThe GUI is the default mode."
    );
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None | Some("gui") => gui::run(),
        Some("tui") => tui::run(args.next()),
        Some("--help") | Some("-h") | Some("help") => {
            print_help();
            Ok(())
        }
        Some(other) => {
            eprintln!("Unknown mode: {other}\n");
            print_help();
            std::process::exit(2);
        }
    }
}
