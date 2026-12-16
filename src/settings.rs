use crate::catalog::app_dir;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

fn yes() -> bool {
    true
}
fn two() -> usize {
    2
}
fn community() -> String {
    "https://raw.githubusercontent.com/TitouanRoger/RescueForge/main/catalog.json".into()
}
fn default_lang() -> String {
    crate::i18n::default_lang()
}
fn one() -> f32 {
    1.0
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct RufusRec {
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub date: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Settings {
    #[serde(default = "yes")]
    pub tofu: bool,
    #[serde(default)]
    pub gpg_required: bool,
    #[serde(default = "yes")]
    pub ventoy_json_auto: bool,
    #[serde(default)]
    pub last_linkcheck: f64,
    #[serde(default = "two")]
    pub parallel: usize,
    #[serde(default)]
    pub limit_mbps: f64,
    #[serde(default = "yes")]
    pub notify: bool,
    #[serde(default = "yes")]
    pub auto_iso: bool,
    #[serde(default = "one")]
    pub scale: f32,
    #[serde(default = "community")]
    pub community_url: String,
    #[serde(default = "default_lang")]
    pub lang: String,
    #[serde(default)]
    pub light: bool,
    #[serde(default)]
    pub rufus_installs: BTreeMap<String, RufusRec>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap()
    }
}

pub fn load() -> Settings {
    std::fs::read_to_string(app_dir().join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Settings>(t.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

pub fn save(s: &Settings) {
    if let Ok(t) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(app_dir().join("settings.json"), t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_and_extra() {
        let s: Settings = serde_json::from_str(r#"{"parallel":3,"autre":1}"#).unwrap();
        assert!(s.tofu && !s.gpg_required && s.ventoy_json_auto);
        assert_eq!(s.parallel, 3);
        assert!(s.extra.contains_key("autre"));
    }
}
