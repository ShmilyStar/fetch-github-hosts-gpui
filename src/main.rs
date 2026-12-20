mod app;
mod cli;
mod config;
mod dns;
mod hosts;
mod i18n;
mod models;
mod services;

use clap::Parser;

/// Application version (read from Cargo.toml at compile time)
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// GitHub repository that hosts this project's releases
pub const REPO: &str = "ShmilyStar/fetch-github-hosts-gpui";

fn main() {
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
