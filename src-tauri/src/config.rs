use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WebSearchStrategy {
    #[default]
    Native,
    ExaMcp,
    ParallelMcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    OpenAi,
    OpenAiResponses,
    Anthropic,
    Gemini,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCapabilities {
    pub thinking: bool,
    pub tools: bool,
    pub vision: bool,
    pub streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub provider_id: String,
    pub context_window: Option<u64>,
    pub capabilities: ModelCapabilities,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub base_url: String,
    pub api_key: String,
    pub enabled: bool,
    #[serde(default)]
    pub models: Vec<ModelInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelTarget {
    pub provider_id: String,
    pub model_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub providers: Vec<ProviderConfig>,
    #[serde(default)]
    pub mappings: HashMap<String, ModelTarget>,
    #[serde(default = "default_mitm_port")]
    pub mitm_port: u16,
    #[serde(default = "default_capture_full")]
    pub capture_full: bool,
    #[serde(default)]
    pub web_search_strategy: WebSearchStrategy,
}

fn default_mitm_port() -> u16 {
    443
}

fn default_capture_full() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            providers: Vec::new(),
            mappings: HashMap::new(),
            mitm_port: default_mitm_port(),
            capture_full: default_capture_full(),
            web_search_strategy: WebSearchStrategy::Native,
        }
    }
}

pub fn data_root_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
        && exe_dir.join("portable.txt").exists()
    {
        return exe_dir.join("data");
    }

    let resolved = resolve_os_data_dir();
    let cfg_path = resolved.join("config.json");
    if !cfg_path.exists() {
        migrate_legacy_config_if_present(&resolved, &cfg_path);
    }
    resolved
}

fn resolve_os_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA")
            && !local.is_empty()
        {
            return PathBuf::from(local).join("Celestial").join("data");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME")
            && !home.is_empty()
        {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Celestial")
                .join("data");
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("celestial").join("data");
        }
        if let Some(home) = std::env::var_os("HOME")
            && !home.is_empty()
        {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("celestial")
                .join("data");
        }
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("data")
}

fn migrate_legacy_config_if_present(target_dir: &Path, target_cfg: &Path) {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        candidates.push(exe_dir.join("data").join("config.json"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("data").join("config.json"));
    }
    for legacy in candidates {
        if legacy != target_cfg
            && legacy.is_file()
            && fs::create_dir_all(target_dir).is_ok()
            && fs::copy(&legacy, target_cfg).is_ok()
        {
            break;
        }
    }
}

pub fn config_file_path() -> PathBuf {
    data_root_dir().join("config.json")
}

pub fn load_config_from(path: &Path) -> Result<AppConfig, String> {
    if !path.exists() {
        return Ok(AppConfig::default());
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("failed reading config {}: {e}", path.display()))?;
    serde_json::from_str::<AppConfig>(&raw)
        .map_err(|e| format!("failed parsing config {}: {e}", path.display()))
}

pub fn save_config_to(path: &Path, cfg: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed creating config dir {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("failed serializing config: {e}"))?;
    fs::write(path, json).map_err(|e| format!("failed writing config {}: {e}", path.display()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_preserves_providers_and_mappings() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("celestial-cfg-{}-{nanos}", std::process::id()));
        let path = dir.join("config.json");
        let mut cfg = AppConfig::default();
        cfg.providers.push(ProviderConfig {
            id: "openai-local".to_owned(),
            name: "OpenAI (Local)".to_owned(),
            kind: ProviderKind::OpenAi,
            base_url: "http://127.0.0.1:8080".to_owned(),
            api_key: "sk_test".to_owned(),
            enabled: true,
            models: vec![ModelInfo {
                id: "zai-glm-5-3-flash".to_owned(),
                name: "GLM 5.3 Flash".to_owned(),
                provider_id: "openai-local".to_owned(),
                context_window: Some(131_072),
                capabilities: ModelCapabilities {
                    thinking: true,
                    tools: true,
                    vision: false,
                    streaming: true,
                },
            }],
        });
        cfg.mappings.insert(
            "gemini-4-hydrogen".to_owned(),
            ModelTarget {
                provider_id: "openai-local".to_owned(),
                model_id: "zai-glm-5-3-flash".to_owned(),
            },
        );
        save_config_to(&path, &cfg).unwrap();
        let loaded = load_config_from(&path).unwrap();
        assert_eq!(loaded.providers.len(), 1);
        assert_eq!(loaded.mappings.len(), 1);
        assert!(loaded.capture_full);
        let _ = fs::remove_dir_all(&dir);
    }
}
