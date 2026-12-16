#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]
mod app;
mod bootscreen;
mod catalog;
mod cli;
mod compare;
mod dialogs;
mod downloader;
mod engine;
mod fido;
mod gpgverify;
mod health;
mod http;
mod icons;
mod i18n;
mod linkcheck;
mod mirrors;
mod notify;
mod persistence;
mod qemu;
mod rufus;
mod rufus_tab;
mod rx;
mod selfupdate;
mod settings;
mod sync;
mod theme;
mod usb;
mod util;
mod ventoy;
mod ventoyjson;
mod wipe;

use clap::Parser;

#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
#[cfg(not(windows))]
fn attach_console() {}

fn main() -> eframe::Result<()> {
    selfupdate::cleanup_old();
    if std::env::args().len() > 1 {
        attach_console();
        i18n::set(&settings::load().lang);
        let args = cli::Args::parse();
        if args.uses_engine() {
            std::process::exit(cli::run_engine(&args));
        }
        if args.check_catalog {
            std::process::exit(cli::run_check(&args));
        }
    }
    let ci = app::logo_image();
    let icon = egui::IconData { rgba: ci.pixels.iter().flat_map(|p| p.to_array()).collect(), width: ci.size[0] as u32, height: ci.size[1] as u32 };
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("RescueForge").with_inner_size([1260.0, 880.0]).with_min_inner_size([980.0, 640.0]).with_icon(std::sync::Arc::new(icon)),
        ..Default::default()
    };
    eframe::run_native("RescueForge", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}

use eframe::egui;
