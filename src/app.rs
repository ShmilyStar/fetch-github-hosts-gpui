use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::radio::Radio;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config;
use crate::hosts;
use crate::i18n;
use crate::models::{AppConfig, UpdateInfo};
use crate::services::{self, TrayAction, UiEvent};
use crate::theme;

const GITHUB520_URL: &str = "https://raw.hellogithub.com/hosts";
const FETCH_GITHUB_HOSTS_URL: &str = "https://hosts.gitcdn.top/hosts.txt";
const PROJECT_URL: &str = "https://github.com/Licoy/fetch-github-hosts";
const ISSUES_URL: &str = "https://github.com/Licoy/fetch-github-hosts/issues";

/// Asset source: the original repo's logo plus the full GPUI Kit icon catalog.
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        match path {
            "logo.png" => Ok(Some(Cow::Borrowed(include_bytes!("../assets/logo.png")))),
            "icon.png" => Ok(Some(Cow::Borrowed(include_bytes!("../assets/icon.png")))),
            _ => gpui_kit::assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        gpui_kit::assets::AllAssets.list(path)
    }
}

#[cfg(target_os = "linux")]
fn window_icon() -> Option<Arc<image::RgbaImage>> {
    let image = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .ok()?
        .to_rgba8();
    Some(Arc::new(image))
}

#[cfg(not(target_os = "linux"))]
fn window_icon() -> Option<Arc<image::RgbaImage>> {
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Client,
    Server,
    About,
}

#[derive(Clone, Serialize, Deserialize)]
struct LogEntry {
    time: String,
    message: String,
    level: String,
}

#[derive(Clone)]
struct Toast {
    message: String,
    level: &'static str,
    version: u64,
}

pub struct FetchApp {
    lang: String,
    tab: Tab,
    config: AppConfig,

    interval_input: Entity<InputState>,
    custom_url_input: Entity<InputState>,
    client_running: bool,
    client_stop: Option<tokio::sync::watch::Sender<bool>>,

    server_interval_input: Entity<InputState>,
    server_port_input: Entity<InputState>,
    template_input: Entity<InputState>,
    server_running: bool,
    server_stop: Option<tokio::sync::watch::Sender<bool>>,
    server_port: Option<u16>,

    client_logs: Vec<LogEntry>,
    server_logs: Vec<LogEntry>,

    update_info: Option<UpdateInfo>,
    toast: Option<Toast>,
    toast_version: u64,
    tray_tip_shown: bool,

    tx: async_channel::Sender<UiEvent>,
    _rx_task: Task<()>,
    rt: tokio::runtime::Handle,
}

fn lang_display(lang: &str) -> &'static str {
    match lang {
        "zh-CN" => "简体中文",
        "ja-JP" => "日本語",
        _ => "English",
    }
}

fn lang_short(lang: &str) -> &'static str {
    match lang {
        "zh-CN" => "中文",
        "ja-JP" => "日本語",
        _ => "EN",
    }
}

fn color_mode_label(lang: &str, mode: &str) -> String {
    let key = match mode {
        "light" => "colorMode.light",
        "dark" => "colorMode.dark",
        _ => "colorMode.system",
    };
    i18n::translate(lang, key, None)
}

fn soft_variant(cx: &App, color: Hsla) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(color.opacity(0.12))
        .foreground(color)
        .hover(color.opacity(0.2))
        .active(color.opacity(0.28))
}

impl FetchApp {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        rt: tokio::runtime::Handle,
    ) -> Self {
        let mut cfg = config::load_config();
        if !i18n::LANGS.contains(&cfg.lang.as_str()) {
            cfg.lang = i18n::detect_system_lang().to_string();
        }

        let lang = cfg.lang.clone();
        let template_placeholder =
            i18n::translate(&lang, "server.templatePathPlaceholder", None);

        let interval_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("60")
                .default_value(cfg.client.interval.to_string())
        });
        let custom_url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(FETCH_GITHUB_HOSTS_URL)
                .default_value(cfg.client.custom_url.clone())
        });
        let server_interval_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("60")
                .default_value(cfg.server.interval.to_string())
        });
        let server_port_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("9898")
                .default_value(cfg.server.port.to_string())
        });
        let template_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(template_placeholder)
                .default_value(cfg.server.template_path.clone())
        });

        let (tx, rx) = async_channel::unbounded::<UiEvent>();
        let rx_task = cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                let result = this.update(cx, |app, cx| app.handle_event(event, cx));
                if result.is_err() {
                    break;
                }
            }
        });

        let client_logs = load_persisted_logs("client");
        let server_logs = load_persisted_logs("server");

        let mut app = Self {
            lang: cfg.lang.clone(),
            tab: Tab::Client,
            config: cfg,
            interval_input,
            custom_url_input,
            client_running: false,
            client_stop: None,
            server_interval_input,
            server_port_input,
            template_input,
            server_running: false,
            server_stop: None,
            server_port: None,
            client_logs,
            server_logs,
            update_info: None,
            toast: None,
            toast_version: 0,
            tray_tip_shown: false,
            tx,
            _rx_task: rx_task,
            rt,
        };

        #[cfg(target_os = "windows")]
        {
            crate::tray::set_main_window(window);
            crate::tray::start(app.tx.clone());
        }

        window.on_window_should_close(cx, |window, _cx| {
            if !config::load_config().close_to_tray {
                return true;
            }
            #[cfg(target_os = "windows")]
            {
                let _ = window;
                crate::tray::hide_main_window();
            }
            #[cfg(not(target_os = "windows"))]
            {
                window.minimize_window();
            }
            false
        });

        if app.config.client.auto_fetch {
            app.start_client(cx);
        }
        app
    }

    fn t(&self, key: &str) -> String {
        i18n::translate(&self.lang, key, None)
    }

    fn t_params(&self, key: &str, params: serde_json::Value) -> String {
        i18n::translate(&self.lang, key, Some(&params))
    }

    fn persist(&self) {
        let _ = config::save_config(&self.config);
    }

    fn set_toast(&mut self, message: impl Into<String>, level: &'static str, cx: &mut Context<Self>) {
        self.toast_version = self.toast_version.wrapping_add(1);
        let version = self.toast_version;
        self.toast = Some(Toast {
            message: message.into(),
            level,
            version,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(3500))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.toast.as_ref().map(|t| t.version) == Some(version) {
                    app.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn push_log(&mut self, source: &str, message: &str, level: &str) {
        let entry = LogEntry {
            time: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            message: message.to_string(),
            level: level.to_string(),
        };
        if source == "client" {
            self.client_logs.push(entry.clone());
        } else {
            self.server_logs.push(entry.clone());
        }
        if let Ok(line) = serde_json::to_string(&entry) {
            let _ = config::append_log(source, &line);
        }
    }

    fn handle_event(&mut self, event: UiEvent, cx: &mut Context<Self>) {
        match event {
            UiEvent::Log {
                source,
                payload,
                toast,
            } => {
                let mut message =
                    i18n::translate(&self.lang, &payload.key, payload.params.as_ref());
                if let Some(serde_json::Value::Object(map)) = &payload.params {
                    if let Some(serde_json::Value::String(error)) = map.get("error") {
                        if !message.contains(error.as_str()) {
                            message = format!("{}: {}", message, error);
                        }
                    }
                }
                let level: &'static str = match payload.level.as_str() {
                    "error" => "error",
                    "success" => "success",
                    _ => "info",
                };
                self.push_log(source, &message, &payload.level);
                if toast {
                    self.set_toast(message, level, cx);
                }
            }
            UiEvent::ClientStarted(ok) => {
                self.client_running = ok;
                if !ok {
                    self.client_stop = None;
                }
            }
            UiEvent::ClientStopped => {
                self.client_running = false;
                self.client_stop = None;
            }
            UiEvent::ServerStarted(result) => match result {
                Ok(port) => {
                    self.server_running = true;
                    self.server_port = Some(port);
                }
                Err(_) => {
                    self.server_running = false;
                    self.server_stop = None;
                    self.server_port = None;
                }
            },
            UiEvent::ServerStopped => {
                self.server_running = false;
                self.server_stop = None;
                self.server_port = None;
            }
            UiEvent::UpdateChecked(result) => match result {
                Ok(info) => {
                    if info.has_update {
                        let message = format!(
                            "{}: v{}",
                            self.t("about.updateTip"),
                            info.version
                        );
                        self.set_toast(message, "info", cx);
                    } else {
                        let message = self.t("about.currentNewest");
                        self.set_toast(message, "success", cx);
                    }
                    self.update_info = Some(info);
                }
                Err(e) => {
                    let message = format!("{}: {}", self.t("about.updateCheckFail"), e);
                    self.set_toast(message, "error", cx);
                }
            },
            UiEvent::Tray(action) => match action {
                TrayAction::StartClient => self.start_client(cx),
                TrayAction::StopClient => self.stop_client(cx),
                TrayAction::StartServer => self.start_server(cx),
                TrayAction::StopServer => self.stop_server(cx),
                TrayAction::FlushDns => self.flush_dns(cx),
                TrayAction::CleanHosts => self.clear_hosts(cx),
                TrayAction::Quit => {
                    shutdown_tray();
                    cx.quit();
                }
            },
        }
        cx.notify();
    }

    fn start_client(&mut self, cx: &mut Context<Self>) {
        self.toast = None;
        let interval_raw = self.interval_input.read(cx).value().to_string();
        let interval = match interval_raw.trim().parse::<u32>() {
            Ok(v) if v >= 1 => v,
            _ => {
                let message = self.t("common.intervalNeedInt");
                self.set_toast(message, "error", cx);
                return;
            }
        };

        let custom_url = self.custom_url_input.read(cx).value().trim().to_string();
        let url = if self.config.client.method == "custom" {
            custom_url.clone()
        } else if self.config.client.select_origin == "Github520" {
            GITHUB520_URL.to_string()
        } else {
            FETCH_GITHUB_HOSTS_URL.to_string()
        };

        if url.is_empty() {
            let message = self.t("client.remoteUrl");
            self.set_toast(message, "error", cx);
            return;
        }

        if let Some(stop) = self.client_stop.take() {
            let _ = stop.send(true);
        }

        self.config.client.interval = interval;
        self.config.client.custom_url = custom_url;
        self.persist();

        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        self.client_stop = Some(stop_tx);
        self.client_running = true;

        let log_message = self.t_params("client.remoteUrlLog", json!({ "url": url }));
        self.push_log("client", &log_message, "info");

        let tx = self.tx.clone();
        self.rt
            .spawn(services::run_client_task(url, interval, stop_rx, tx));
        cx.notify();
    }

    fn stop_client(&mut self, cx: &mut Context<Self>) {
        if let Some(stop) = self.client_stop.take() {
            let _ = stop.send(true);
        }
        cx.notify();
    }

    fn clear_hosts(&mut self, cx: &mut Context<Self>) {
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let event = match hosts::flush_clean_hosts() {
                Ok(()) => UiEvent::Log {
                    source: "client",
                    payload: services::log_payload("client.clearSuccess", None, "success"),
                    toast: true,
                },
                Err(e) => UiEvent::Log {
                    source: "client",
                    payload: services::log_payload(
                        "client.clearFail",
                        Some(json!({ "error": e })),
                        "error",
                    ),
                    toast: true,
                },
            };
            let _ = tx.send_blocking(event);
        });
        cx.notify();
    }

    fn flush_dns(&mut self, cx: &mut Context<Self>) {
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            let event = match hosts::flush_dns_cache() {
                Ok(_) => UiEvent::Log {
                    source: "client",
                    payload: services::log_payload("client.flushDnsSuccess", None, "success"),
                    toast: true,
                },
                Err(e) => UiEvent::Log {
                    source: "client",
                    payload: services::log_payload(
                        "client.flushDnsFail",
                        Some(json!({ "error": e })),
                        "error",
                    ),
                    toast: true,
                },
            };
            let _ = tx.send_blocking(event);
        });
        cx.notify();
    }

    fn start_server(&mut self, cx: &mut Context<Self>) {
        self.toast = None;
        let interval_raw = self.server_interval_input.read(cx).value().to_string();
        let interval = match interval_raw.trim().parse::<u32>() {
            Ok(v) if v >= 1 => v,
            _ => {
                let message = self.t("common.intervalNeedInt");
                self.set_toast(message, "error", cx);
                return;
            }
        };
        let port_raw = self.server_port_input.read(cx).value().to_string();
        let port = match port_raw.trim().parse::<u16>() {
            Ok(v) if v >= 1 => v,
            _ => {
                let message = self.t("common.portNeedInt");
                self.set_toast(message, "error", cx);
                return;
            }
        };

        if let Some(stop) = self.server_stop.take() {
            let _ = stop.send(true);
        }

        let template_path = self.template_input.read(cx).value().trim().to_string();
        self.config.server.interval = interval;
        self.config.server.port = port;
        self.config.server.template_path = template_path;
        self.persist();

        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        self.server_stop = Some(stop_tx);

        let log_start = self.t_params("server.startSuccess", json!({ "port": port }));
        let log_txt = self.t_params("server.hostsLink", json!({ "port": port }));
        let log_json = self.t_params("server.hostsJsonLink", json!({ "port": port }));
        self.push_log("server", &log_start, "success");
        self.push_log("server", &log_txt, "info");
        self.push_log("server", &log_json, "info");

        let tx = self.tx.clone();
        self.rt
            .spawn(services::run_server_task(port, interval, stop_rx, tx));
        cx.notify();
    }

    fn stop_server(&mut self, cx: &mut Context<Self>) {
        if let Some(stop) = self.server_stop.take() {
            let _ = stop.send(true);
        }
        cx.notify();
    }

    fn export_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match services::export_default_template() {
            Ok(path) => {
                self.template_input
                    .update(cx, |state, cx| state.set_value(path.clone(), window, cx));
                self.config.server.template_path = path.clone();
                self.persist();
                let message = self.t_params("server.templateExported", json!({ "path": path }));
                self.set_toast(message, "success", cx);
            }
            Err(e) => {
                let message = format!("{}: {}", self.t("server.templateExportFail"), e);
                self.set_toast(message, "error", cx);
            }
        }
        cx.notify();
    }

    fn copy_text(&mut self, text: &str, cx: &mut Context<Self>) {
        match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
            Ok(()) => {
                let message = self.t("common.copied");
                self.set_toast(message, "success", cx);
            }
            Err(e) => {
                let message = e.to_string();
                self.set_toast(message, "error", cx);
            }
        }
        cx.notify();
    }

    fn check_update(&mut self, cx: &mut Context<Self>) {
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let result = services::check_update().await;
            let _ = tx.send(UiEvent::UpdateChecked(result)).await;
        });
        cx.notify();
    }

    fn cycle_lang(&mut self, cx: &mut Context<Self>) {
        let next = i18n::next_lang(&self.lang);
        self.lang = next.to_string();
        self.config.lang = next.to_string();
        self.persist();
        let message = self.t_params(
            "about.langChange",
            json!({ "lang": lang_display(next) }),
        );
        self.set_toast(message, "info", cx);
    }

    fn cycle_color_mode(&mut self, cx: &mut Context<Self>) {
        let next = match self.config.color_mode.as_str() {
            "system" => "light",
            "light" => "dark",
            _ => "system",
        };
        self.config.color_mode = next.to_string();
        self.persist();
        let mode = theme::resolve_mode(cx, next);
        theme::apply_theme(cx, mode);
        cx.notify();
    }

    fn clear_logs(&mut self, source: &'static str, cx: &mut Context<Self>) {
        if source == "client" {
            self.client_logs.clear();
        } else {
            self.server_logs.clear();
        }
        let _ = config::clear_logs(source);
        cx.notify();
    }

    fn caption_button(
        &self,
        id: &'static str,
        icon: IconName,
        close: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let hover_bg = cx.theme().border;

        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .w(px(46.))
            .h_full()
            .cursor_pointer()
            .text_color(muted)
            .hover(move |s| {
                if close {
                    s.bg(rgb(0xe81123)).text_color(rgb(0xffffff))
                } else {
                    s.bg(hover_bg).text_color(fg)
                }
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                match id {
                    "win_min" => window.minimize_window(),
                    "win_max" => window.zoom_window(),
                    _ => this.close_window(window, cx),
                }
            }))
            .child(Icon::new(icon).with_size(px(14.)))
    }

    /// Close button / window close: hide to tray when enabled, quit otherwise.
    fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.config.close_to_tray {
            window.remove_window();
            return;
        }

        #[cfg(target_os = "windows")]
        {
            let _ = window;
            if !self.tray_tip_shown {
                self.tray_tip_shown = true;
                let message = self.t("window.closedToTray");
                self.set_toast(message, "info", cx);
                cx.spawn(async move |_this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(600))
                        .await;
                    crate::tray::hide_main_window();
                })
                .detach();
            } else {
                crate::tray::hide_main_window();
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            window.minimize_window();
        }
    }

    fn render_title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = cx.theme().secondary;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let hover = cx.theme().secondary_hover;
        let primary = cx.theme().primary;

        let is_macos = cfg!(target_os = "macos");
        let is_maximized = window.is_maximized();

        let mode_icon = match self.config.color_mode.as_str() {
            "light" => IconName::Sun,
            "dark" => IconName::Moon,
            _ => IconName::Monitor,
        };

        let title = format!(
            "{} - v{}",
            self.t("app.title"),
            env!("CARGO_PKG_VERSION")
        );

        let drag_area = div()
            .id("titlebar_drag")
            .flex_1()
            .h_full()
            .flex()
            .items_center()
            .gap_2()
            .when(is_macos, |d| d.pl(px(72.)))
            .on_mouse_down(MouseButton::Left, |event, window, _cx| {
                if event.click_count == 2 {
                    if cfg!(target_os = "macos") {
                        window.titlebar_double_click();
                    } else {
                        window.zoom_window();
                    }
                } else {
                    window.start_window_move();
                }
            })
            .child(
                img(SharedString::from("logo.png"))
                    .w(px(20.))
                    .h(px(20.))
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .opacity(0.9)
                    .child(title),
            );

        let github_button = div()
            .id("github_star")
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .h(px(26.))
            .rounded_md()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(|_event, _window, cx| {
                cx.open_url(PROJECT_URL);
            })
            .child(Icon::new(IconName::Github).with_size(px(16.)).text_color(fg))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .rounded_full()
                    .bg(primary)
                    .px(px(6.))
                    .text_size(px(10.))
                    .text_color(rgb(0xffffff))
                    .child(
                        Icon::new(IconName::Star)
                            .with_size(px(10.))
                            .text_color(rgb(0xffffff)),
                    )
                    .child("Star"),
            );

        let controls = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .h_full()
            .pr(px(4.))
            .when(is_macos, |d| d.pr(px(8.)))
            .child(
                Button::new("lang_switch")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Languages)
                    .label(lang_short(&self.lang))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.cycle_lang(cx);
                    })),
            )
            .child(
                Button::new("color_mode_switch")
                    .ghost()
                    .xsmall()
                    .icon(mode_icon)
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.cycle_color_mode(cx);
                    })),
            )
            .child(github_button);

        let caption = div()
            .flex()
            .items_center()
            .h_full()
            .child(self.caption_button("win_min", IconName::Minus, false, cx))
            .child(self.caption_button(
                "win_max",
                if is_maximized {
                    IconName::Copy
                } else {
                    IconName::Square
                },
                false,
                cx,
            ))
            .child(self.caption_button("win_close", IconName::X, true, cx));

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(36.))
            .flex_shrink_0()
            .border_b_1()
            .border_color(border)
            .bg(card)
            .text_color(fg)
            .child(drag_area)
            .child(controls)
            .when(!is_macos, |d| d.child(caption))
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let card = cx.theme().secondary;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let hover = cx.theme().secondary_hover;
        let primary = cx.theme().primary;

        let tabs = [
            ("tab_client", Tab::Client, "tabs.client"),
            ("tab_server", Tab::Server, "tabs.server"),
            ("tab_about", Tab::About, "tabs.about"),
        ];

        let mut list = div()
            .flex()
            .items_center()
            .w_full()
            .gap(px(2.))
            .p(px(4.))
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(card);

        for (id, tab, key) in tabs {
            let active = self.tab == tab;
            let label = self.t(key);
            let item = div()
                .id(id)
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .py(px(6.))
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .when(active, |d| d.bg(primary).text_color(rgb(0xffffff)))
                .when(!active, |d| d.text_color(fg.opacity(0.6)).hover(move |s| s.bg(hover)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.tab = tab;
                    cx.notify();
                }))
                .child(label);
            list = list.child(item);
        }

        let _ = muted;
        list
    }

    fn render_logs(
        &self,
        source: &'static str,
        logs: &[LogEntry],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let card = cx.theme().secondary;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let success = cx.theme().success;
        let mono = cx.theme().mono_font_family.clone();

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .text_xs()
                    .font_family(mono.clone())
                    .text_color(muted)
                    .child(self.t("log.title")),
            )
            .when(!logs.is_empty(), |d| {
                d.child(
                    Button::new(if source == "client" {
                        "clear_client_logs"
                    } else {
                        "clear_server_logs"
                    })
                    .ghost()
                    .xsmall()
                    .icon(IconName::Trash)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.clear_logs(source, cx);
                    })),
                )
            });

        let rows: Vec<Div> = logs
            .iter()
            .rev()
            .take(300)
            .map(|log| {
                let color = match log.level.as_str() {
                    "error" => danger,
                    "success" => success,
                    _ => fg.opacity(0.7),
                };
                div()
                    .py(px(2.))
                    .border_b_1()
                    .border_color(border.opacity(0.5))
                    .text_xs()
                    .font_family(mono.clone())
                    .text_color(color)
                    .child(format!("[{}] {}", log.time, log.message))
            })
            .collect();

        let body = div()
            .id(if source == "client" {
                "client_logs"
            } else {
                "server_logs"
            })
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col();
        let body = if rows.is_empty() {
            body.child(
                div()
                    .py(px(32.))
                    .flex()
                    .justify_center()
                    .text_xs()
                    .text_color(fg)
                    .opacity(0.2)
                    .child(self.t("log.empty")),
            )
        } else {
            body.children(rows)
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_h(px(180.))
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(card)
            .overflow_hidden()
            .child(header)
            .child(body)
    }

    fn render_client(&self, cx: &mut Context<Self>) -> AnyElement {
        let card_bg = cx.theme().secondary;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let label_width = px(144.);
        let running = self.client_running;
        let method = self.config.client.method.clone();
        let origin = self.config.client.select_origin.clone();
        let auto_fetch = self.config.client.auto_fetch;

        let label = |text: String| {
            div()
                .w(label_width)
                .flex_shrink_0()
                .text_sm()
                .text_color(fg)
                .opacity(0.7)
                .child(text)
        };

        let mut card = div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(label(self.t("client.interval")))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.interval_input)
                                .disabled(running)
                                .w_full(),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(label(self.t("client.hostsOrigin")))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                Radio::new("method_official")
                                    .label(self.t("client.officialOrigin"))
                                    .checked(method == "official")
                                    .disabled(running)
                                    .on_click(cx.listener(|this, _: &bool, _window, cx| {
                                        this.config.client.method = "official".to_string();
                                        this.persist();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Radio::new("method_custom")
                                    .label(self.t("client.customOrigin"))
                                    .checked(method != "official")
                                    .disabled(running)
                                    .on_click(cx.listener(|this, _: &bool, _window, cx| {
                                        this.config.client.method = "custom".to_string();
                                        this.persist();
                                        cx.notify();
                                    })),
                            ),
                    ),
            );

        if method == "official" {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(label(self.t("client.hostsOrigin")))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                Radio::new("origin_fgh")
                                    .label("FetchGithubHosts")
                                    .checked(origin == "FetchGithubHosts")
                                    .disabled(running)
                                    .on_click(cx.listener(|this, _: &bool, _window, cx| {
                                        this.config.client.select_origin =
                                            "FetchGithubHosts".to_string();
                                        this.persist();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Radio::new("origin_520")
                                    .label("Github520")
                                    .checked(origin == "Github520")
                                    .disabled(running)
                                    .on_click(cx.listener(|this, _: &bool, _window, cx| {
                                        this.config.client.select_origin = "Github520".to_string();
                                        this.persist();
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        } else {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(label(self.t("client.remoteUrl")))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.custom_url_input)
                                .disabled(running)
                                .w_full(),
                        ),
                    ),
            );
        }

        card = card.child(
            div()
                .flex()
                .items_center()
                .gap_4()
                .child(label(self.t("client.autoFetch")))
                .child(
                    Switch::new("auto_fetch")
                        .checked(auto_fetch)
                        .label(self.t("client.autoFetch"))
                        .on_click(cx.listener(|this, checked: &bool, _window, cx| {
                            this.config.client.auto_fetch = *checked;
                            this.persist();
                            let message = this.t("client.autoFetchChanged");
                            this.set_toast(message, "info", cx);
                        })),
                ),
        );

        let actions = div()
            .flex()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                Button::new("client_toggle")
                    .when(running, |b| b.danger())
                    .when(!running, |b| b.primary())
                    .icon(if running {
                        IconName::Square
                    } else {
                        IconName::Play
                    })
                    .label(if running {
                        self.t("common.stop")
                    } else {
                        self.t("common.start")
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        if this.client_running {
                            this.stop_client(cx);
                        } else {
                            this.start_client(cx);
                        }
                    })),
            )
            .child(
                Button::new("client_clear_hosts")
                    .custom(soft_variant(cx, danger))
                    .icon(IconName::Trash)
                    .label(self.t("client.clearHosts"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.clear_hosts(cx);
                    })),
            )
            .child(
                Button::new("client_open_hosts")
                    .custom(soft_variant(cx, fg))
                    .icon(IconName::FolderOpen)
                    .label(self.t("client.openHosts"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        if let Err(e) = hosts::open_hosts_file() {
                            let message = format!("{}: {}", this.t("client.openHostsFail"), e);
                            this.set_toast(message, "error", cx);
                        }
                    })),
            )
            .child(
                Button::new("client_flush_dns")
                    .custom(soft_variant(cx, fg))
                    .icon(IconName::RefreshCw)
                    .label(self.t("client.flushDns"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.flush_dns(cx);
                    })),
            );

        let _ = muted;
        div()
            .flex()
            .flex_col()
            .gap_4()
            .size_full()
            .child(card)
            .child(actions)
            .child(self.render_logs("client", &self.client_logs, cx))
            .into_any_element()
    }

    fn render_server(&self, cx: &mut Context<Self>) -> AnyElement {
        let card_bg = cx.theme().secondary;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let mono = cx.theme().mono_font_family.clone();
        let label_width = px(144.);
        let running = self.server_running;

        let label = |text: String| {
            div()
                .w(label_width)
                .flex_shrink_0()
                .text_sm()
                .text_color(fg)
                .opacity(0.7)
                .child(text)
        };

        let mut var_row = |code: &'static str, desc: String, id: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_family(mono.clone())
                        .text_color(fg)
                        .opacity(0.6)
                        .child(code),
                )
                .child(
                    Button::new(id)
                        .ghost()
                        .xsmall()
                        .icon(IconName::Copy)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.copy_text(code, cx);
                        })),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(fg)
                        .opacity(0.6)
                        .child(format!("— {}", desc)),
                )
        };

        let card = div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(label(self.t("server.interval")))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.server_interval_input)
                                .disabled(running)
                                .w_full(),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(label(self.t("server.port")))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.server_port_input)
                                .disabled(running)
                                .w_full(),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(label(self.t("server.templatePath")))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.template_input)
                                .disabled(running)
                                .w_full(),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .child(label(self.t("server.templateVars")))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(var_row(
                                "{{FGH_VERSION}}",
                                self.t("server.varVersion"),
                                "copy_version_var",
                            ))
                            .child(var_row(
                                "{{FGH_UPDATE_TIME}}",
                                self.t("server.varUpdateTime"),
                                "copy_time_var",
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(div().w(label_width).flex_shrink_0())
                    .child(
                        Button::new("export_template")
                            .custom(soft_variant(cx, fg))
                            .xsmall()
                            .icon(IconName::Download)
                            .label(self.t("server.exportTemplate"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.export_template(window, cx);
                            })),
                    ),
            );

        let actions = div()
            .flex()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                Button::new("server_toggle")
                    .when(running, |b| b.danger())
                    .when(!running, |b| b.primary())
                    .icon(if running {
                        IconName::Square
                    } else {
                        IconName::Play
                    })
                    .label(if running {
                        self.t("common.stop")
                    } else {
                        self.t("common.start")
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        if this.server_running {
                            this.stop_server(cx);
                        } else {
                            this.start_server(cx);
                        }
                    })),
            );

        let status = if let (true, Some(port)) = (self.server_running, self.server_port) {
            div().text_sm().text_color(primary).child(self.t_params(
                "server.listeningAddr",
                json!({ "addr": format!("http://127.0.0.1:{}", port) }),
            ))
        } else {
            div()
                .text_sm()
                .text_color(fg)
                .opacity(0.4)
                .child(self.t("server.listeningWait"))
        };

        let _ = muted;
        div()
            .flex()
            .flex_col()
            .gap_4()
            .size_full()
            .child(card)
            .child(actions)
            .child(div().flex().justify_center().child(status))
            .child(self.render_logs("server", &self.server_logs, cx))
            .into_any_element()
    }

    fn render_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let card_bg = cx.theme().secondary;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;

        let update_info = self.update_info.clone();
        let update_status = update_info.map(|info| {
            if info.has_update {
                format!("{}: v{}", self.t("about.updateTip"), info.version)
            } else {
                self.t("about.currentNewest")
            }
        });

        let info_block = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .w(px(448.))
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(fg)
                    .child(self.t("about.intro")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(fg)
                    .opacity(0.6)
                    .text_center()
                    .child(self.t("about.introContent")),
            )
            .child(
                div()
                    .w_full()
                    .my_3()
                    .border_t_1()
                    .border_color(border),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(fg)
                    .opacity(0.5)
                    .text_center()
                    .child(format!(
                        "{}: {}",
                        self.t("about.license"),
                        self.t("about.licenseContent")
                    )),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(fg)
                    .opacity(0.5)
                    .text_center()
                    .child(format!(
                        "{}: v{}",
                        self.t("about.version"),
                        env!("CARGO_PKG_VERSION")
                    )),
            )
            .when(update_status.is_some(), |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(update_status.clone().unwrap_or_default()),
                )
            });

        let actions = div()
            .flex()
            .items_center()
            .flex_wrap()
            .justify_center()
            .gap_3()
            .child(
                Button::new("about_github")
                    .outline()
                    .icon(IconName::Github)
                    .label("Github")
                    .on_click(|_event, _window, cx| cx.open_url(PROJECT_URL)),
            )
            .child(
                Button::new("about_feedback")
                    .outline()
                    .icon(IconName::MessageSquare)
                    .label(self.t("about.feedback"))
                    .on_click(|_event, _window, cx| cx.open_url(ISSUES_URL)),
            )
            .child(
                Button::new("about_check_update")
                    .outline()
                    .primary()
                    .icon(IconName::RefreshCw)
                    .label(self.t("about.checkUpdate"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.check_update(cx);
                    })),
            )
            .child(
                Button::new("about_quit")
                    .outline()
                    .icon(IconName::LogOut)
                    .label(self.t("about.quitApp"))
                    .on_click(|_event, _window, cx| {
                        shutdown_tray();
                        cx.quit();
                    }),
            );

        let content = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_6()
            .py_4()
            .w_full()
            .child(
                img(SharedString::from("logo.png"))
                    .w(px(128.))
                    .h(px(128.))
                    .rounded(px(16.)),
            )
            .child(info_block)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .w(px(448.))
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(border)
                    .bg(card_bg)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                div()
                                    .flex_1()
                                    .text_sm()
                                    .text_color(fg)
                                    .opacity(0.7)
                                    .child(self.t("window.closeToTray")),
                            )
                            .child(
                                Switch::new("close_to_tray")
                                    .checked(self.config.close_to_tray)
                                    .on_click(cx.listener(
                                        |this, checked: &bool, _window, cx| {
                                            this.config.close_to_tray = *checked;
                                            this.persist();
                                            let message = this.t("window.closeToTrayChanged");
                                            this.set_toast(message, "info", cx);
                                        },
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                div()
                                    .flex_1()
                                    .text_sm()
                                    .text_color(fg)
                                    .opacity(0.7)
                                    .child(self.t("colorMode.title")),
                            )
                            .child(
                                Button::new("about_color_mode")
                                    .outline()
                                    .label(color_mode_label(
                                        &self.lang,
                                        &self.config.color_mode,
                                    ))
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _window, cx| {
                                            this.cycle_color_mode(cx);
                                        },
                                    )),
                            ),
                    ),
            )
            .child(actions);

        div()
            .id("about_scroll")
            .size_full()
            .overflow_y_scroll()
            .child(content)
            .into_any_element()
    }

    fn resize_handles() -> impl IntoElement {
        div()
            .absolute()
            .size_full()
            .child(
                div()
                    .id("resize_top")
                    .absolute()
                    .top_0()
                    .left(px(8.))
                    .right(px(8.))
                    .h(px(5.))
                    .cursor(CursorStyle::ResizeUpDown)
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_resize(ResizeEdge::Top)
                    }),
            )
            .child(
                div()
                    .id("resize_bottom")
                    .absolute()
                    .bottom_0()
                    .left(px(8.))
                    .right(px(8.))
                    .h(px(5.))
                    .cursor(CursorStyle::ResizeUpDown)
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_resize(ResizeEdge::Bottom)
                    }),
            )
            .child(
                div()
                    .id("resize_left")
                    .absolute()
                    .left_0()
                    .top(px(8.))
                    .bottom(px(8.))
                    .w(px(5.))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_resize(ResizeEdge::Left)
                    }),
            )
            .child(
                div()
                    .id("resize_right")
                    .absolute()
                    .right_0()
                    .top(px(8.))
                    .bottom(px(8.))
                    .w(px(5.))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_resize(ResizeEdge::Right)
                    }),
            )
            .child(
                div()
                    .id("resize_top_left")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size(px(8.))
                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_resize(ResizeEdge::TopLeft)
                    }),
            )
            .child(
                div()
                    .id("resize_top_right")
                    .absolute()
                    .top_0()
                    .right_0()
                    .size(px(8.))
                    .cursor(CursorStyle::ResizeUpRightDownLeft)
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_resize(ResizeEdge::TopRight)
                    }),
            )
            .child(
                div()
                    .id("resize_bottom_left")
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .size(px(8.))
                    .cursor(CursorStyle::ResizeUpRightDownLeft)
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_resize(ResizeEdge::BottomLeft)
                    }),
            )
            .child(
                div()
                    .id("resize_bottom_right")
                    .absolute()
                    .bottom_0()
                    .right_0()
                    .size(px(8.))
                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_resize(ResizeEdge::BottomRight)
                    }),
            )
    }
}

impl Render for FetchApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let card = cx.theme().secondary;
        let border = cx.theme().border;
        let primary = cx.theme().primary;
        let danger = cx.theme().danger;
        let success = cx.theme().success;

        let content = match self.tab {
            Tab::Client => self.render_client(cx),
            Tab::Server => self.render_server(cx),
            Tab::About => self.render_about(cx),
        };

        let toast = self.toast.clone().map(|toast| {
            let accent = match toast.level {
                "error" => danger,
                "success" => success,
                _ => primary,
            };
            div()
                .absolute()
                .top(px(48.))
                .right(px(16.))
                .w(px(360.))
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(accent)
                .bg(card)
                .text_sm()
                .text_color(fg)
                .shadow_lg()
                .child(toast.message)
        });

        let is_client_decorations =
            matches!(window.window_decorations(), Decorations::Client { .. });

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .text_color(fg)
            .font_family(theme::FONT_FAMILY)
            .when(is_client_decorations, |d| {
                d.border_1().border_color(border)
            })
            .child(self.render_title_bar(window, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .child(self.render_tabs(cx))
                    .child(div().h(px(16.)).flex_shrink_0())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .child(content),
                    ),
            )
            .when(is_client_decorations, |d| d.child(Self::resize_handles()))
            .when(toast.is_some(), |d| d.children(toast))
    }
}

fn shutdown_tray() {
    #[cfg(target_os = "windows")]
    crate::tray::shutdown();
}

fn load_persisted_logs(source: &str) -> Vec<LogEntry> {
    config::load_logs(source)
        .into_iter()
        .filter_map(|line| serde_json::from_str::<LogEntry>(&line).ok())
        .collect()
}

pub fn run() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to create tokio runtime");
    let handle = rt.handle().clone();
    // Keep the runtime alive for the lifetime of the GUI process.
    std::mem::forget(rt);

    gpui_kit::application()
        .with_assets(AppAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            theme::load_fonts(cx);

            let cfg = config::load_config();
            let mode = theme::resolve_mode(cx, &cfg.color_mode);
            theme::apply_theme(cx, mode);

            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    shutdown_tray();
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(860.), px(640.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Fetch Github Hosts".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_decorations: Some(WindowDecorations::Client),
                app_owns_titlebar_drag: cfg!(target_os = "macos"),
                window_min_size: Some(size(px(700.), px(500.))),
                app_id: Some("top.gitcdn.fetch-github-hosts".to_string()),
                icon: window_icon(),
                ..Default::default()
            };

            let handle = handle.clone();
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| FetchApp::new(window, cx, handle.clone()))
            })
            .detach_and_log_err(cx);

            cx.activate(true);
        });
}
