use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::Value;

pub const LANGS: [&str; 3] = ["zh-CN", "en-US", "ja-JP"];

const ZH: &str = include_str!("../assets/locales/zh-CN.json");
const EN: &str = include_str!("../assets/locales/en-US.json");
const JA: &str = include_str!("../assets/locales/ja-JP.json");

fn tables() -> &'static HashMap<&'static str, Value> {
    static TABLES: OnceLock<HashMap<&'static str, Value>> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut map = HashMap::new();
        for (lang, raw) in [("zh-CN", ZH), ("en-US", EN), ("ja-JP", JA)] {
            map.insert(lang, serde_json::from_str(raw).unwrap_or(Value::Null));
        }
        map
    })
}

/// Detect the system language and map it onto a supported locale code.
pub fn detect_system_lang() -> &'static str {
    let lang = sys_locale::get_locale().unwrap_or_else(|| "en-US".to_string());
    if lang.starts_with("zh") {
        "zh-CN"
    } else if lang.starts_with("ja") {
        "ja-JP"
    } else {
        "en-US"
    }
}

/// Translate a dotted i18n key, interpolating `{name}` placeholders from params.
pub fn translate(lang: &str, key: &str, params: Option<&Value>) -> String {
    let all = tables();
    let table = all
        .get(lang)
        .or_else(|| all.get("zh-CN"))
        .unwrap_or(&Value::Null);

    let mut node = table;
    for part in key.split('.') {
        match node.get(part) {
            Some(next) => node = next,
            None => return key.to_string(),
        }
    }

    let template = match node.as_str() {
        Some(s) => s.to_string(),
        None => return key.to_string(),
    };

    let Some(Value::Object(map)) = params else {
        return template;
    };

    let mut out = template;
    for (name, value) in map {
        let text = match value {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        out = out.replace(&format!("{{{}}}", name), &text);
    }
    out
}

/// The next supported locale in the language cycle.
pub fn next_lang(current: &str) -> &'static str {
    match current {
        "zh-CN" => "en-US",
        "en-US" => "ja-JP",
        _ => "zh-CN",
    }
}
