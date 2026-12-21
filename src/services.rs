use std::time::Duration;

use async_channel::Sender;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::config;
use crate::dns;
use crate::hosts;
use crate::models::{LogPayload, UpdateInfo};

/// Actions requested from the Windows tray context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    StartClient,
    StopClient,
    StartServer,
    StopServer,
    FlushDns,
    CleanHosts,
    Quit,
}

/// Events sent from background tokio tasks to the GPUI foreground task.
pub enum UiEvent {
    Log {
        source: &'static str,
        payload: LogPayload,
        toast: bool,
    },
    ClientStarted(bool),
    ClientStopped,
    ServerStarted(Result<u16, String>),
    ServerStopped,
    UpdateChecked(Result<UpdateInfo, String>),
    Tray(TrayAction),
}

pub fn log_payload(
    key: &str,
    params: Option<serde_json::Value>,
    level: &str,
) -> LogPayload {
    LogPayload {
        key: key.to_string(),
        params,
        level: level.to_string(),
    }
}

async fn emit_log(
    tx: &Sender<UiEvent>,
    source: &'static str,
    key: &str,
    params: Option<serde_json::Value>,
    level: &str,
    toast: bool,
) {
    let _ = tx
        .send(UiEvent::Log {
            source,
            payload: log_payload(key, params, level),
            toast,
        })
        .await;
}

/// Fetch hosts from remote URL and write to system hosts file
pub async fn client_fetch_hosts(url: &str) -> Result<(), String> {
    let clean_hosts = hosts::get_clean_hosts()?;

    let resp = reqwest::get(url)
        .await
        .map_err(|e| format!("获取最新的hosts失败: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("获取最新的hosts失败: HTTP {}", resp.status()));
    }

    let fetch_hosts = resp
        .text()
        .await
        .map_err(|e| format!("读取最新的hosts失败: {}", e))?;

    let newline = hosts::newline_char();
    let mut result = clean_hosts;

    result.push_str("# fetch-github-hosts begin");
    result.push_str(newline);
    for line in fetch_hosts.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        result.push_str(line);
        result.push_str(newline);
    }
    result.push_str("# fetch-github-hosts end");
    result.push_str(newline);

    hosts::write_hosts(&result)?;

    let _ = hosts::flush_dns_cache();

    Ok(())
}

/// Server-side: resolve DNS for GitHub domains, save to files
pub async fn server_fetch_hosts() -> Result<(), String> {
    let domains = dns::get_github_domains();
    let hosts = tokio::task::spawn_blocking(move || dns::fetch_hosts(&domains))
        .await
        .map_err(|e| format!("解析域名失败: {}", e))?;
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    let hosts_json = serde_json::to_string(&hosts).map_err(|e| e.to_string())?;
    let hosts_text = dns::format_hosts_text(&hosts, &now);

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));

    std::fs::write(exe_dir.join("hosts.json"), &hosts_json)
        .map_err(|e| format!("写入hosts.json失败: {}", e))?;
    std::fs::write(exe_dir.join("hosts.txt"), &hosts_text)
        .map_err(|e| format!("写入hosts.txt失败: {}", e))?;

    Ok(())
}

/// Handle HTTP request and return (status, content_type, body)
pub fn handle_http_request(path: &str) -> (String, String, String) {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."));

    match path {
        "/hosts.txt" => {
            let content = std::fs::read_to_string(exe_dir.join("hosts.txt"))
                .unwrap_or_else(|_| "# no hosts yet".to_string());
            (
                "200 OK".to_string(),
                "text/plain".to_string(),
                content,
            )
        }
        "/hosts.json" => {
            let content = std::fs::read_to_string(exe_dir.join("hosts.json"))
                .unwrap_or_else(|_| "[]".to_string());
            (
                "200 OK".to_string(),
                "application/json".to_string(),
                content,
            )
        }
        _ => {
            let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
            let content = generate_server_html(&now);
            (
                "200 OK".to_string(),
                "text/html; charset=utf-8".to_string(),
                content,
            )
        }
    }
}

/// Generate the server HTML page content, supporting custom template
pub fn generate_server_html(now: &str) -> String {
    let cfg = config::load_config();
    let template_path = &cfg.server.template_path;

    if !template_path.is_empty() {
        if let Ok(template) = std::fs::read_to_string(template_path) {
            return template
                .replace("{{FGH_VERSION}}", crate::APP_VERSION)
                .replace("{{FGH_UPDATE_TIME}}", now);
        }
    }

    include_str!("../assets/server_template.html")
        .replace("{{FGH_VERSION}}", crate::APP_VERSION)
        .replace("{{FGH_UPDATE_TIME}}", now)
}

/// Get the built-in default template content
pub fn get_default_template() -> String {
    include_str!("../assets/server_template.html").to_string()
}

/// Export the default template into the config directory and return its path
pub fn export_default_template() -> Result<String, String> {
    let dir = config::config_dir();
    if !dir.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create config dir: {}", e))?;
    }
    let path = dir.join("server_template.html");
    std::fs::write(&path, get_default_template())
        .map_err(|e| format!("Failed to write template file: {}", e))?;
    Ok(path.to_string_lossy().to_string())
}

/// Bind the HTTP listener for server mode
pub async fn bind_http(port: u16) -> Result<TcpListener, String> {
    let addr = format!("0.0.0.0:{}", port);
    TcpListener::bind(&addr)
        .await
        .map_err(|e| e.to_string())
}

/// Serve hosts files over HTTP until the shutdown signal flips
pub async fn serve_http(listener: TcpListener, mut shutdown_rx: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            result = listener.accept() => {
                match result {
                    Ok((mut stream, _)) => {
                        let mut buf = [0u8; 4096];
                        let _ = stream.read(&mut buf).await;
                        let request = String::from_utf8_lossy(&buf);

                        let path = request
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/");

                        let (status, content_type, body) = handle_http_request(path);

                        let response = format!(
                            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\n\r\n{}",
                            status,
                            content_type,
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(response.as_bytes()).await;
                    }
                    Err(_) => break,
                }
            }
            _ = shutdown_rx.changed() => {
                break;
            }
        }
    }
}

/// GUI client mode: initial fetch, then periodic fetch until stopped
pub async fn run_client_task(
    url: String,
    interval_minutes: u32,
    mut stop_rx: watch::Receiver<bool>,
    tx: Sender<UiEvent>,
) {
    let first = client_fetch_hosts(&url).await;
    match &first {
        Ok(_) => emit_log(&tx, "client", "client.fetchSuccess", None, "success", false).await,
        Err(e) => {
            emit_log(
                &tx,
                "client",
                "client.fetchFail",
                Some(json!({ "error": e })),
                "error",
                false,
            )
            .await
        }
    }
    let _ = tx.send(UiEvent::ClientStarted(first.is_ok())).await;
    if first.is_err() {
        return;
    }

    let mut ticker = tokio::time::interval(Duration::from_secs(interval_minutes as u64 * 60));
    ticker.tick().await;

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                match client_fetch_hosts(&url).await {
                    Ok(_) => emit_log(&tx, "client", "client.fetchSuccess", None, "success", false).await,
                    Err(e) => emit_log(&tx, "client", "client.fetchFail", Some(json!({ "error": e })), "error", false).await,
                }
            }
            _ = stop_rx.changed() => {
                emit_log(&tx, "client", "client.fetchStop", None, "info", false).await;
                let _ = tx.send(UiEvent::ClientStopped).await;
                break;
            }
        }
    }
}

/// GUI server mode: bind HTTP, resolve DNS, serve + refresh until stopped
pub async fn run_server_task(
    port: u16,
    interval_minutes: u32,
    mut stop_rx: watch::Receiver<bool>,
    tx: Sender<UiEvent>,
) {
    let listener = match bind_http(port).await {
        Ok(l) => l,
        Err(e) => {
            emit_log(
                &tx,
                "server",
                "server.startFail",
                Some(json!({ "error": e })),
                "error",
                false,
            )
            .await;
            let _ = tx.send(UiEvent::ServerStarted(Err(e))).await;
            return;
        }
    };

    emit_log(
        &tx,
        "server",
        "server.httpStarted",
        Some(json!({ "port": port })),
        "success",
        false,
    )
    .await;
    let _ = tx.send(UiEvent::ServerStarted(Ok(port))).await;

    match server_fetch_hosts().await {
        Ok(_) => emit_log(&tx, "server", "server.fetchSuccess", None, "success", false).await,
        Err(e) => {
            emit_log(
                &tx,
                "server",
                "server.fetchFail",
                Some(json!({ "error": e })),
                "error",
                false,
            )
            .await
        }
    }

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let http_handle = tokio::spawn(serve_http(listener, shutdown_rx));

    let mut ticker = tokio::time::interval(Duration::from_secs(interval_minutes as u64 * 60));
    ticker.tick().await;

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                match server_fetch_hosts().await {
                    Ok(_) => emit_log(&tx, "server", "server.fetchSuccess", None, "success", false).await,
                    Err(e) => emit_log(&tx, "server", "server.fetchFail", Some(json!({ "error": e })), "error", false).await,
                }
            }
            _ = stop_rx.changed() => {
                let _ = shutdown_tx.send(true);
                let _ = tokio::time::timeout(Duration::from_secs(3), http_handle).await;
                emit_log(&tx, "server", "server.stopSuccess", None, "info", false).await;
                let _ = tx.send(UiEvent::ServerStopped).await;
                break;
            }
        }
    }
}

/// Compare two semver-like version strings: returns true if remote > local
pub fn version_gt(remote: &str, local: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.split('.')
            .filter_map(|p| p.parse::<u32>().ok())
            .collect()
    };
    let r = parse(remote);
    let l = parse(local);
    let max_len = r.len().max(l.len());
    for i in 0..max_len {
        let rv = r.get(i).copied().unwrap_or(0);
        let lv = l.get(i).copied().unwrap_or(0);
        if rv > lv {
            return true;
        }
        if rv < lv {
            return false;
        }
    }
    false
}

/// Check the upstream GitHub release feed for a newer version
pub async fn check_update() -> Result<UpdateInfo, String> {
    let client = reqwest::Client::new();
    let resp = client
        .get(format!(
            "https://api.github.com/repos/{}/releases/latest",
            crate::REPO
        ))
        .header(
            "User-Agent",
            format!("fetch-github-hosts-gpui/{}", env!("CARGO_PKG_VERSION")),
        )
        .header("Accept", "application/vnd.github.v3+json")
        .send()
        .await
        .map_err(|e| format!("网络请求错误: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("请求失败: HTTP {}", resp.status()));
    }

    let latest: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析响应失败: {}", e))?;

    let tag = latest["tag_name"]
        .as_str()
        .unwrap_or("0")
        .trim_start_matches('v')
        .trim_start_matches('V');

    let has_update = version_gt(tag, env!("CARGO_PKG_VERSION"));
    let html_url = latest["html_url"].as_str().unwrap_or("").to_string();

    Ok(UpdateInfo {
        has_update,
        version: tag.to_string(),
        url: html_url,
    })
}
