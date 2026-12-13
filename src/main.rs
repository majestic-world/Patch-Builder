#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod build;
mod comparison;
mod deploy;
mod desktop;
mod error;
mod format;
mod manifest;
mod preview;
mod scan;
mod session;
mod settings;
mod tree;
mod workbench;
mod workers;

fn main() {
    workbench::run(std::env::args().skip(1).any(|arg| arg == "--preview"));
}
