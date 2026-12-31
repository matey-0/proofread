// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V" || a == "-v") {
        println!("proofread {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let initial_text = args
        .iter()
        .find(|arg| !arg.starts_with('-'))
        .and_then(|path| proofread_lib::commands::read_text_file_for_paste(Path::new(path)).ok());
    proofread_lib::run_with_initial_file(initial_text)
}
