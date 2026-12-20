use std::time::Duration;

use clap::Parser;
use tokio::sync::watch;

use crate::{config, hosts, services};

#[derive(Parser, Debug)]
#[command(
    name = "fetch-github-hosts-gpui",
    version = env!("CARGO_PKG_VERSION"),
    about = "GitHub Hosts synchronization tool (Rust + GPUI)",
    long_about = "A tool to help researchers and learners access GitHub faster by syncing DNS hosts.\nRun without --mode to launch the GPUI desktop application."
)]
pub struct CliArgs {
    /// Start mode: client or server (omit for GUI mode)
    #[arg(short, long)]
    pub mode: Option<String>,

    /// Fetch interval in minutes
    #[arg(short, long, default_value = "60")]
    pub interval: u32,

    /// Server mode: listening port
    #[arg(short, long, default_value = "9898")]
    pub port: u16,

    /// Client mode: remote hosts URL
    #[arg(short, long, default_value = "https://hosts.gitcdn.top/hosts.txt")]
    pub url: String,

    /// Server mode: custom HTML template file path
    #[arg(short, long)]
    pub template: Option<String>,

    /// Interface language (zh-CN, en-US, ja-JP)
    #[arg(short, long)]
    pub lang: Option<String>,
}

fn cli_log(msg: &str) {
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    println!("[{}] {}", now, msg);
}

/// Run CLI mode (no GUI)
pub async fn run_cli(args: CliArgs) {
    let mode = args.mode.as_deref().unwrap_or("client");
    let mode = match mode {
        "client" | "server" => mode,
        other => {
            println!("⚠️  无效的启动模式: {}，已自动设置为 client", other);
            "client"
        }
    };

    let interval = if args.interval < 1 {
        println!("⚠️  获取间隔不可小于 1 分钟，已自动设置为 60 分钟");
        60
    } else {
        args.interval
    };

    println!("╔════════════════════════════════════════════════╗");
    println!("║     Fetch Github Hosts (GPUI)  V{}         ║", crate::APP_VERSION);
    println!("╚════════════════════════════════════════════════╝");
    println!();

    match mode {
        "server" => run_server_cli(args.port, interval, args.template).await,
        _ => run_client_cli(&args.url, interval).await,
    }
}

async fn run_client_cli(url: &str, interval_minutes: u32) {
    println!("🔄 客户端模式启动");
    println!("   远程地址: {}", url);
    println!("   更新间隔: {} 分钟", interval_minutes);
    println!("   请不要关闭此窗口以保持运行");
    println!();

    cli_log("开始获取 GitHub Hosts...");
    match services::client_fetch_hosts(url).await {
        Ok(_) => cli_log("✅ 更新 Github-Hosts 成功！"),
        Err(e) => cli_log(&format!("❌ 更新 Github-Hosts 失败: {}", e)),
    }

    let mut ticker = tokio::time::interval(Duration::from_secs(interval_minutes as u64 * 60));
    ticker.tick().await;

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        let _ = shutdown_tx.send(true);
    });

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                cli_log("开始获取 GitHub Hosts...");
                match services::client_fetch_hosts(url).await {
                    Ok(_) => cli_log("✅ 更新 Github-Hosts 成功！"),
                    Err(e) => cli_log(&format!("❌ 更新 Github-Hosts 失败: {}", e)),
                }
            }
            _ = shutdown_rx.changed() => {
                cli_log("🛑 收到停止信号，正在退出...");
                break;
            }
        }
    }

    #[cfg(target_os = "macos")]
    hosts::cleanup_privileges();
}

async fn run_server_cli(port: u16, interval_minutes: u32, template: Option<String>) {
    println!("🌐 服务端模式启动");
    println!("   监听端口: {}", port);
    println!("   更新间隔: {} 分钟", interval_minutes);
    if let Some(ref tpl) = template {
        println!("   HTML模板: {}", tpl);
        let mut cfg = config::load_config();
        cfg.server.template_path = tpl.clone();
        let _ = config::save_config(&cfg);
    }
    println!();

    cli_log("开始解析 GitHub DNS...");
    match services::server_fetch_hosts().await {
        Ok(_) => cli_log("✅ 解析 Github DNS 成功！"),
        Err(e) => cli_log(&format!("❌ 解析 Github DNS 失败: {}", e)),
    }

    let listener = match services::bind_http(port).await {
        Ok(l) => l,
        Err(e) => {
            cli_log(&format!("❌ HTTP 服务启动失败: {}", e));
            return;
        }
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let http_handle = tokio::spawn(services::serve_http(listener, shutdown_rx));

    let signal_tx = shutdown_tx.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        let _ = signal_tx.send(true);
    });

    cli_log(&format!("✅ HTTP 服务已启动: http://127.0.0.1:{}", port));
    cli_log(&format!("   hosts.txt → http://127.0.0.1:{}/hosts.txt", port));
    cli_log(&format!("   hosts.json → http://127.0.0.1:{}/hosts.json", port));

    let mut ticker = tokio::time::interval(Duration::from_secs(interval_minutes as u64 * 60));
    ticker.tick().await;

    let mut shutdown_main = shutdown_tx.subscribe();

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                cli_log("开始解析 GitHub DNS...");
                match services::server_fetch_hosts().await {
                    Ok(_) => cli_log("✅ 解析 Github DNS 成功！"),
                    Err(e) => cli_log(&format!("❌ 解析 Github DNS 失败: {}", e)),
                }
            }
            _ = shutdown_main.changed() => {
                cli_log("🛑 收到停止信号，正在退出...");
                let _ = shutdown_tx.send(true);
                let _ = tokio::time::timeout(Duration::from_secs(3), http_handle).await;
                break;
            }
        }
    }
}
