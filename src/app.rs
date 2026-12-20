use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::radio::Radio;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Theme, ThemeMode};
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config;
use crate::hosts;
use crate::i18n;
use crate::models::{AppConfig, UpdateInfo};
use crate::services::{self, UiEvent};

const GITHUB520_URL: &str = "https://raw.hellogithub.com/hosts";
const FETCH_GITHUB_HOSTS_URL: &str = "https://hosts.gitcdn.top/hosts.txt";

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
    toast: Option<String>,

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
                .placeholder("Leave empty for built-in default template")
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
            tx,
            _rx_task: rx_task,
            rt,
        };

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
                let mut message = i18n::translate(&self.lang, &payload.key, payload.params.as_ref());
                if let Some(serde_json::Value::Object(map)) = &payload.params {
                    if let Some(serde_json::Value::String(error)) = map.get("error") {
                        if !message.contains(error.as_str()) {
                            message = format!("{}: {}", message, error);
                        }
                    }
                }
                if toast {
                    self.toast = Some(message.clone());
                }
                self.push_log(source, &message, &payload.level);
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
                        self.toast = Some(format!(
                            "{}: v{}",
                            self.t("about.updateTip"),
                            info.version
                        ));
                    } else {
                        self.toast = Some(self.t("about.currentNewest"));
                    }
                    self.update_info = Some(info);
                }
                Err(e) => {
                    self.toast = Some(format!("{}: {}", self.t("about.updateCheckFail"), e));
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
                self.toast = Some(self.t("common.intervalNeedInt"));
                cx.notify();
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
            self.toast = Some(self.t("client.remoteUrl"));
            cx.notify();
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
                self.toast = Some(self.t("common.intervalNeedInt"));
                cx.notify();
                return;
            }
        };
        let port_raw = self.server_port_input.read(cx).value().to_string();
        let port = match port_raw.trim().parse::<u16>() {
            Ok(v) if v >= 1 => v,
            _ => {
                self.toast = Some(self.t("common.portNeedInt"));
                cx.notify();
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
                self.toast = Some(self.t_params("server.templateExported", json!({ "path": path })));
            }
            Err(e) => {
                self.toast = Some(format!("{}: {}", self.t("server.templateExportFail"), e));
            }
        }
        cx.notify();
    }

    fn copy_text(&mut self, text: &str, cx: &mut Context<Self>) {
        match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
            Ok(()) => self.toast = Some(self.t("common.copied")),
            Err(e) => self.toast = Some(e.to_string()),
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
        self.toast = Some(self.t_params("about.langChange", json!({
            "lang": lang_display(next)
        })));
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

    fn render_top_bar(&self, cx: &mut Context<Self>) -> Div {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;

        div()
            .flex()
            .items_center()
            .justify_between()
            .px_5()
            .py_3()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .text_lg()
                    .child(self.t("app.title")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                    )
                    .child(
                        Button::new("lang_switch")
                            .ghost()
                            .label(lang_display(&self.lang))
                            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                this.cycle_lang(cx);
                            })),
                    ),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> Div {
        let tabs = [
            ("tab_client", Tab::Client, "tabs.client"),
            ("tab_server", Tab::Server, "tabs.server"),
            ("tab_about", Tab::About, "tabs.about"),
        ];

        let mut row = div().flex().items_center().gap_2().px_5().pt_3();
        for (id, tab, key) in tabs {
            let active = self.tab == tab;
            let label = self.t(key);
            let button = Button::new(id)
                .label(label)
                .when(active, |b| b.primary())
                .when(!active, |b| b.ghost())
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.tab = tab;
                    cx.notify();
                }));
            row = row.child(button);
        }
        row
    }

    fn render_logs(&self, source: &'static str, logs: &[LogEntry], cx: &mut Context<Self>) -> Div {
        let border = cx.theme().border;
        let card_bg = cx.theme().secondary;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let success = cx.theme().success;

        let rows: Vec<Div> = logs
            .iter()
            .rev()
            .take(200)
            .map(|log| {
                let color = match log.level.as_str() {
                    "error" => danger,
                    "success" => success,
                    _ => muted,
                };
                div()
                    .flex()
                    .gap_2()
                    .text_xs()
                    .text_color(color)
                    .child(div().flex_shrink_0().child(log.time.clone()))
                    .child(div().flex_1().child(log.message.clone()))
            })
            .collect();

        let list = if rows.is_empty() {
            div()
                .id(if source == "client" { "client_logs" } else { "server_logs" })
                .flex_1()
                .min_h(px(150.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(border)
                .bg(card_bg)
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(self.t("log.empty")),
                )
        } else {
            div()
                .id(if source == "client" { "client_logs" } else { "server_logs" })
                .flex_1()
                .min_h(px(150.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(border)
                .bg(card_bg)
                .children(rows)
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_sm().child(self.t("log.title")))
                    .child(
                        Button::new(if source == "client" {
                            "clear_client_logs"
                        } else {
                            "clear_server_logs"
                        })
                        .ghost()
                        .label(self.t("common.clear"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.clear_logs(source, cx);
                        })),
                    ),
            )
            .child(list)
    }

    fn render_client(&self, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().border;
        let card_bg = cx.theme().secondary;
        let muted = cx.theme().muted_foreground;
        let label_width = px(220.);
        let running = self.client_running;
        let method = self.config.client.method.clone();
        let origin = self.config.client.select_origin.clone();
        let auto_fetch = self.config.client.auto_fetch;

        let card = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(label_width)
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(muted)
                            .child(self.t("client.interval")),
                    )
                    .child(
                        Input::new(&self.interval_input)
                            .disabled(running)
                            .w_full(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(label_width)
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(muted)
                            .child(self.t("client.hostsOrigin")),
                    )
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
                                    .on_click(cx.listener(
                                        |this, _: &bool, _window, cx| {
                                            this.config.client.method = "official".to_string();
                                            this.persist();
                                            cx.notify();
                                        },
                                    )),
                            )
                            .child(
                                Radio::new("method_custom")
                                    .label(self.t("client.customOrigin"))
                                    .checked(method != "official")
                                    .disabled(running)
                                    .on_click(cx.listener(
                                        |this, _: &bool, _window, cx| {
                                            this.config.client.method = "custom".to_string();
                                            this.persist();
                                            cx.notify();
                                        },
                                    )),
                            ),
                    ),
            );

        let source_row = if method == "official" {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(label_width)
                        .flex_shrink_0()
                        .text_sm()
                        .text_color(muted)
                        .child(self.t("client.hostsOrigin")),
                )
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
                )
        } else {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(label_width)
                        .flex_shrink_0()
                        .text_sm()
                        .text_color(muted)
                        .child(self.t("client.remoteUrl")),
                )
                .child(
                    Input::new(&self.custom_url_input)
                        .disabled(running)
                        .w_full(),
                )
        };

        let card = card.child(source_row).child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(label_width)
                        .flex_shrink_0()
                        .text_sm()
                        .text_color(muted)
                        .child(self.t("client.autoFetch")),
                )
                .child(
                    Switch::new("auto_fetch")
                        .checked(auto_fetch)
                        .label(self.t("client.autoFetch"))
                        .on_click(cx.listener(|this, checked: &bool, _window, cx| {
                            this.config.client.auto_fetch = *checked;
                            this.persist();
                            this.toast = Some(this.t("client.autoFetchChanged"));
                            cx.notify();
                        })),
                ),
        );

        let actions = div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                Button::new("client_toggle")
                    .when(running, |b| b.danger())
                    .when(!running, |b| b.primary())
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
                    .ghost()
                    .label(self.t("client.clearHosts"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.clear_hosts(cx);
                    })),
            )
            .child(
                Button::new("client_flush_dns")
                    .ghost()
                    .label(self.t("client.flushDns"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.flush_dns(cx);
                    })),
            );

        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .flex_1()
            .min_h_0()
            .child(card)
            .child(actions)
            .child(self.render_logs("client", &self.client_logs, cx))
            .into_any_element()
    }

    fn render_server(&self, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().border;
        let card_bg = cx.theme().secondary;
        let muted = cx.theme().muted_foreground;
        let success = cx.theme().success;
        let label_width = px(220.);
        let running = self.server_running;

        let card = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(label_width)
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(muted)
                            .child(self.t("server.interval")),
                    )
                    .child(
                        Input::new(&self.server_interval_input)
                            .disabled(running)
                            .w_full(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(label_width)
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(muted)
                            .child(self.t("server.port")),
                    )
                    .child(
                        Input::new(&self.server_port_input)
                            .disabled(running)
                            .w_full(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(label_width)
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(muted)
                            .child(self.t("server.templatePath")),
                    )
                    .child(
                        Input::new(&self.template_input)
                            .disabled(running)
                            .w_full(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(label_width)
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(muted)
                            .child(self.t("server.templateVars")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .child("{{FGH_VERSION}}"),
                                    )
                                    .child(
                                        Button::new("copy_version_var")
                                            .ghost()
                                            .label(self.t("common.copy"))
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _window, cx| {
                                                    this.copy_text("{{FGH_VERSION}}", cx);
                                                },
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .child("{{FGH_UPDATE_TIME}}"),
                                    )
                                    .child(
                                        Button::new("copy_time_var")
                                            .ghost()
                                            .label(self.t("common.copy"))
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _window, cx| {
                                                    this.copy_text("{{FGH_UPDATE_TIME}}", cx);
                                                },
                                            )),
                                    ),
                            )
                            .child(
                                Button::new("export_template")
                                    .ghost()
                                    .label(self.t("server.exportTemplate"))
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, window, cx| {
                                            this.export_template(window, cx);
                                        },
                                    )),
                            ),
                    ),
            );

        let actions = div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                Button::new("server_toggle")
                    .when(running, |b| b.danger())
                    .when(!running, |b| b.primary())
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
            div().text_sm().text_color(success).child(self.t_params(
                "server.listeningAddr",
                json!({ "addr": format!("http://127.0.0.1:{}", port) }),
            ))
        } else {
            div()
                .text_sm()
                .text_color(muted)
                .child(self.t("server.listeningWait"))
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .flex_1()
            .min_h_0()
            .child(card)
            .child(actions)
            .child(div().flex().justify_center().child(status))
            .child(self.render_logs("server", &self.server_logs, cx))
            .into_any_element()
    }

    fn render_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().border;
        let card_bg = cx.theme().secondary;
        let muted = cx.theme().muted_foreground;

        let row = |label: String, value: String| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(160.))
                        .flex_shrink_0()
                        .text_sm()
                        .text_color(muted)
                        .child(label),
                )
                .child(div().text_sm().child(value))
        };

        let update_info = self.update_info.clone();

        let card = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(row(self.t("about.intro"), self.t("about.introContent")))
            .child(row(self.t("about.version"), env!("CARGO_PKG_VERSION").to_string()))
            .child(row(self.t("about.license"), self.t("about.licenseContent")))
            .child(row(
                "GitHub".to_string(),
                "https://github.com/Licoy/fetch-github-hosts".to_string(),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        Button::new("check_update")
                            .primary()
                            .label(self.t("about.checkUpdate"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                this.check_update(cx);
                            })),
                    )
                    .when(update_info.is_some(), |this| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child(self.t("about.currentNewest")),
                        )
                    }),
            );

        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .flex_1()
            .child(card)
            .child(
                div().flex().justify_end().child(
                    Button::new("quit_app")
                        .danger()
                        .label(self.t("about.quitApp"))
                        .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
                            cx.quit();
                        })),
                ),
            )
            .into_any_element()
    }
}

impl Render for FetchApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let border = cx.theme().border;
        let primary = cx.theme().primary;
        let danger = cx.theme().danger;

        let content = match self.tab {
            Tab::Client => self.render_client(cx),
            Tab::Server => self.render_server(cx),
            Tab::About => self.render_about(cx),
        };

        let toast = self.toast.clone().map(|message| {
            div()
                .mx_5()
                .mb_2()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(primary)
                .text_sm()
                .child(message)
        });

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .text_color(fg)
            .child(self.render_top_bar(cx))
            .child(self.render_tabs(cx))
            .child(div().h(px(8.)))
            .child(content)
            .children(toast)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_5()
                    .py_2()
                    .border_t_1()
                    .border_color(border)
                    .text_xs()
                    .text_color(danger)
                    .child("The hosts sync needs administrator/root privileges"),
            )
    }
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
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);

            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(980.), px(780.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Fetch Github Hosts".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(840.), px(620.))),
                app_id: Some("fetch-github-hosts-gpui".to_string()),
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
