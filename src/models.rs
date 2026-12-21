use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_lang")]
    pub lang: String,
    #[serde(default = "default_color_mode")]
    pub color_mode: String,
    #[serde(default = "default_close_to_tray")]
    pub close_to_tray: bool,
    #[serde(default)]
    pub client: ClientConfig,
    #[serde(default)]
    pub server: ServerConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientConfig {
    #[serde(default = "default_interval")]
    pub interval: u32,
    #[serde(default = "default_method")]
    pub method: String,
    #[serde(default = "default_select_origin")]
    pub select_origin: String,
    #[serde(default)]
    pub custom_url: String,
    #[serde(default)]
    pub auto_fetch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "default_interval")]
    pub interval: u32,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub template_path: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            lang: default_lang(),
            color_mode: default_color_mode(),
            close_to_tray: default_close_to_tray(),
            client: ClientConfig::default(),
            server: ServerConfig::default(),
        }
    }
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            interval: default_interval(),
            method: default_method(),
            select_origin: default_select_origin(),
            custom_url: String::new(),
            auto_fetch: false,
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            interval: default_interval(),
            port: default_port(),
            template_path: String::new(),
        }
    }
}

fn default_lang() -> String {
    crate::i18n::detect_system_lang().to_string()
}

fn default_color_mode() -> String {
    "system".to_string()
}

fn default_close_to_tray() -> bool {
    true
}

fn default_interval() -> u32 {
    60
}

fn default_method() -> String {
    "official".to_string()
}

fn default_select_origin() -> String {
    "FetchGithubHosts".to_string()
}

fn default_port() -> u16 {
    9898
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub has_update: bool,
    pub version: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogPayload {
    pub key: String,
    #[serde(default)]
    pub params: Option<serde_json::Value>,
    pub level: String,
}
