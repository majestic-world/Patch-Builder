#[path = "../src/build.rs"]
mod build;
#[path = "../src/comparison.rs"]
mod comparison;
#[path = "../src/desktop.rs"]
mod desktop;
#[path = "../src/error.rs"]
mod error;
#[path = "../src/format.rs"]
mod format;
#[path = "../src/gpui_session.rs"]
mod gpui_session;
#[path = "../src/manifest.rs"]
mod manifest;
#[path = "../src/preview.rs"]
mod preview;
#[path = "../src/scan.rs"]
mod scan;
#[path = "../src/settings.rs"]
mod settings;
#[path = "../src/workbench.rs"]
mod workbench;

fn main() {
    workbench::run(std::env::args().skip(1).any(|arg| arg == "--preview"));
}
