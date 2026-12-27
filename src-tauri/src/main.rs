// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V" || a == "-v") {
        println!("proofread {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    proofread_lib::run()
}
