#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app;
mod cli;
mod config;
mod dns;
mod hosts;
mod i18n;
mod models;
mod services;
mod theme;
#[cfg(target_os = "windows")]
mod tray;

use clap::Parser;

/// Application version (read from Cargo.toml at compile time)
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// GitHub repository that hosts this project's releases
pub const REPO: &str = "ShmilyStar/fetch-github-hosts-gpui";

/// Release builds use the Windows GUI subsystem so launching the app never
/// opens a console window. CLI mode still needs stdout, so re-attach to the
/// parent console when there is one (cmd / PowerShell / bash); when there is
/// no parent console the call fails silently and no window is created.
#[cfg(all(target_os = "windows", not(debug_assertions)))]
fn attach_parent_console() {
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    #[cfg(all(target_os = "windows", not(debug_assertions)))]
    attach_parent_console();

    let args = cli::CliArgs::parse();
    if args.mode.is_some() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to create tokio runtime");
        rt.block_on(cli::run_cli(args));
    } else {
        app::run();
    }
}
