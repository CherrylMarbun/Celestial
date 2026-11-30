use crate::config::ModelTarget;
use crate::traffic::now_hms;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Default)]
pub struct ActiveAccountInfo {
    pub email: Option<String>,
    pub name: Option<String>,
    pub plan_name: Option<String>,
    pub tier: Option<String>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuotaEntry {
    pub family: String,
    pub display_name: String,
    pub remaining_fraction: Option<f64>,
    pub reset_time: Option<String>,
    pub is_primary: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct QuotaSnapshot {
    pub entries: Vec<QuotaEntry>,
    pub summary_groups: Vec<QuotaEntry>,
    pub account: Option<ActiveAccountInfo>,
    pub raw_summary: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AntigravitySlotInfo {
    pub family: String,
    pub display_name: String,
    pub is_preset: bool,
    pub is_live: bool,
    pub is_primary: bool,
    pub raw_variants: Vec<String>,
    pub target: Option<ModelTarget>,
}

struct PresetDef {
    family: &'static str,
    display_name: &'static str,
}

const DEFAULT_PRESETS: &[PresetDef] = &[
    PresetDef {
        family: "gemini-4-hydrogen",
        display_name: "Gemini 4 Hydrogen",
    },
    PresetDef {
        family: "gemini-4-carbon",
        display_name: "Gemini 4 Carbon",
    },
    PresetDef {
        family: "gemini-4-argon",
        display_name: "Gemini 4 Argon",
    },
    PresetDef {
        family: "gemini-4-neon",
        display_name: "Gemini 4 Neon",
    },
    PresetDef {
        family: "claude-opus-5-5",
        display_name: "Claude Opus 5.5",
    },
    PresetDef {
        family: "claude-sonnet-5-5",
        display_name: "Claude Sonnet 5.5",
    },
    PresetDef {
        family: "gemini-3.5-flash-lite",
        display_name: "Gemini 3.5 Flash Lite",
    },
    PresetDef {
        family: "gemini-4-hydrogen-sonar",
        display_name: "Gemini 4 Hydrogen Sonar",
    },
    PresetDef {
        family: "gemini-flash-worker-agy",
        display_name: "Gemini 4 Hydrogen (Orchestrator)",
    },
    PresetDef {
        family: "gemini-pro-orchestrator",
        display_name: "Orchestrator (Carbon)",
    },
    PresetDef {
        family: "gemini-pro-orchestrator-argon",
        display_name: "Orchestrator (Argon)",
    },
    PresetDef {
        family: "gemini-pro-orchestrator-neon",
        display_name: "Orchestrator (Neon)",
    },
];

/// Normalizes Antigravity slot names into a single family key so `-low`, `-medium`, `-high`,
/// `-xhigh`, `-minimal`, `-tiered` (including stacked `-tiered-high`), and `models/` share one mapping.
#[must_use]
pub fn normalize_slot_family(raw: &str) -> String {
    let mut clean = raw.trim().to_ascii_lowercase();
    loop {
        if let Some(rest) = clean.strip_prefix("models/") {
            clean = rest.trim().to_owned();
        } else if let Some(rest) = clean.strip_prefix("antigravity/") {
            clean = rest.trim().to_owned();
        } else {
            break;
        }
    }
    loop {
        let mut stripped = false;
        for suffix in [
            "-tiered",
            "-minimal",
            "-xhigh",
            "-max",
            "-low",
            "-medium",
            "-high",
            "-thinking",
            "-preview-customtools",
            "-preview",
        ] {
            if let Some(stem) = clean.strip_suffix(suffix)
                && !stem.is_empty()
            {
                clean = stem.to_owned();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    clean
}

fn clean_display_name(raw: &str) -> String {
    let mut s = raw.trim().to_owned();
    loop {
        let lower = s.to_ascii_lowercase();
        let mut matched_len = None;
        for suffix in [
            " (high)",
            " (low)",
            " (medium)",
            " (minimal)",
            " (xhigh)",
            " (max)",
            " (tiered)",
        ] {
            if lower.ends_with(suffix) && s.len() > suffix.len() {
                matched_len = Some(suffix.len());
                break;
            }
        }
        let Some(len) = matched_len else {
            break;
        };
        s.truncate(s.len() - len);
        s = s.trim().to_owned();
    }
    s
}

#[must_use]
fn static_placeholder_family(raw: &str) -> Option<&'static str> {
    let lower = raw.trim().to_ascii_lowercase();
    let key = lower.strip_prefix("models/").unwrap_or(&lower);
    match key {
        "model_placeholder_m26" => Some("claude-opus-4-6"),
        "model_placeholder_m35" => Some("claude-sonnet-4-6"),
        "model_placeholder_m318" | "model_placeholder_m319" | "model_placeholder_m320" => {
            Some("gemini-3.8-flash")
        }
        "model_placeholder_m400"
        | "model_placeholder_m401"
        | "model_placeholder_m402"
        | "model_placeholder_m406" => Some("claude-opus-5-5"),
        "model_placeholder_m403"
        | "model_placeholder_m404"
        | "model_placeholder_m405"
        | "model_placeholder_m407" => Some("claude-sonnet-5-5"),
        "model_placeholder_m537" => Some("gemini-pro-orchestrator-neon"),
        "model_openai_gpt_oss_120b_medium" | "model_openai_gpt_oss_120b" => {
            Some("gpt-oss-120b")
        }
        _ => None,
    }
}

fn canonical_family_from_label(raw_model: &str, display_name: &str) -> String {
    let raw_lower = raw_model.trim().to_ascii_lowercase();
    let clean = clean_display_name(display_name).to_ascii_lowercase();
    match clean.as_str() {
        "orchestrator (carbon)" => return "gemini-pro-orchestrator".to_owned(),
        "orchestrator (argon)" => return "gemini-pro-orchestrator-argon".to_owned(),
        "orchestrator (neon)" => return "gemini-pro-orchestrator-neon".to_owned(),
        "gemini 4 hydrogen (orchestrator)" => return "gemini-flash-worker-agy".to_owned(),
        _ => {}
    }

    if !raw_lower.starts_with("model_placeholder_") && !raw_lower.starts_with("model_openai_") {
        return normalize_slot_family(raw_model);
    }

    match clean.as_str() {
        "gemini 4 hydrogen" => "gemini-4-hydrogen".to_owned(),
        "gemini 4 hydrogen sonar" => "gemini-4-hydrogen-sonar".to_owned(),
        "gemini 4 carbon" => "gemini-4-carbon".to_owned(),
        "gemini 4 argon" => "gemini-4-argon".to_owned(),
        "gemini 4 neon" => "gemini-4-neon".to_owned(),
        "claude opus 5.5" => "claude-opus-5-5".to_owned(),
        "claude sonnet 5.5" => "claude-sonnet-5-5".to_owned(),
        "claude opus 4.6" => "claude-opus-4-6".to_owned(),
        "claude sonnet 4.6" => "claude-sonnet-4-6".to_owned(),
        "gemini 3.5 flash lite" => "gemini-3.5-flash-lite".to_owned(),
        "gemini 3.1 flash lite" => "gemini-3.1-flash-lite".to_owned(),
        "gemini 2.5 flash lite" => "gemini-2.5-flash-lite".to_owned(),
        "gemini 3.8 flash" => "gemini-3.8-flash".to_owned(),
        "gpt-oss 120b" => "gpt-oss-120b".to_owned(),
        _ => {
            if let Some(known) = static_placeholder_family(&raw_lower) {
                return known.to_owned();
            }
            let mut slug = String::with_capacity(clean.len());
            let mut prev_dash = true;
            for ch in clean.chars() {
                if ch.is_ascii_alphanumeric() || ch == '.' {
                    slug.push(ch);
                    prev_dash = false;
                } else if !prev_dash {
                    slug.push('-');
                    prev_dash = true;
                }
            }
            while slug.ends_with('-') {
                slug.pop();
            }
            if slug.is_empty() {
                normalize_slot_family(raw_model)
            } else {
                slug
            }
        }
    }
}

fn is_secondary_family(family: &str, is_internal: bool) -> bool {
    let f = family.to_ascii_lowercase();
    if f.contains("orchestrator") || f.contains("worker") {
        return true;
    }
    if DEFAULT_PRESETS.iter().any(|p| p.family == family) {
        return false;
    }
    if is_internal {
        return true;
    }
    f == "gemini-3.8-flash"
        || f == "gpt-oss-120b"
        || f.contains("image")
        || f.starts_with("gemini-2.5")
        || f.starts_with("gemini-3.1")
        || f == "gemini-3-flash"
}

#[must_use]
pub fn is_tab_autocomplete(raw_model: &str, body: &Value) -> bool {
    let lower = raw_model.to_ascii_lowercase();
    if lower.starts_with("tab_") {
        return true;
    }
    body.get("requestType")
        .and_then(Value::as_str)
        .is_some_and(|rt| {
            let norm = rt.trim().to_ascii_lowercase();
            norm == "tab" || norm == "tab_jump"
        })
}

#[must_use]
pub fn is_web_search_or_sonar(raw_model: &str, body: &Value) -> bool {
    if raw_model.to_ascii_lowercase().contains("sonar") {
        return true;
    }
    if body
        .get("requestType")
        .and_then(Value::as_str)
        .is_some_and(|rt| rt.to_ascii_lowercase().contains("search"))
    {
        return true;
    }
    let inner = body
        .get("request")
        .filter(|v| v.is_object())
        .unwrap_or(body);
    inner
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|tools| {
            tools.iter().any(|t| {
                t.get("googleSearch").is_some()
                    || t.get("google_search").is_some()
                    || t.get("googleSearchRetrieval").is_some()
            })
        })
}

#[must_use]
pub fn extract_antigravity_model(path: &str, body: &Value) -> Option<String> {
    let url_model = path.split("/models/").nth(1).and_then(|rest| {
        let before_q = rest.split('?').next().unwrap_or(rest);
        let id = before_q.split(':').next().unwrap_or(before_q).trim();
        (!id.is_empty()).then_some(id)
    });

    let raw = url_model
        .or_else(|| {
            body.get("model")
                .or_else(|| body.pointer("/request/model"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    let mut clean = raw.trim();
    loop {
        if let Some(rest) = clean.strip_prefix("models/") {
            clean = rest.trim();
        } else if let Some(rest) = clean.strip_prefix("antigravity/") {
            clean = rest.trim();
        } else {
            break;
        }
    }
    if clean.is_empty() {
        return None;
    }

    if let Some(stem) = clean.strip_suffix("-tiered")
        && let Some(level) = body
            .pointer("/request/generationConfig/thinkingConfig/thinkingLevel")
            .or_else(|| body.pointer("/generationConfig/thinkingConfig/thinkingLevel"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return Some(format!("{stem}-{}", level.to_ascii_lowercase()));
    }

    Some(clean.to_owned())
}

#[derive(Debug, Clone)]
struct HarvestedFamily {
    display_name: String,
    is_internal: bool,
    raw_variants: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct QuotaState {
    entries: HashMap<String, QuotaEntry>,
    summary_groups: HashMap<String, QuotaEntry>,
    account: Option<ActiveAccountInfo>,
    raw_summary: Option<String>,
    updated_at: Option<String>,
}

#[derive(Clone, Default)]
pub struct SlotCatalog {
    harvested: Arc<RwLock<HashMap<String, HarvestedFamily>>>,
    quota: Arc<RwLock<QuotaState>>,
    auth_token: Arc<RwLock<Option<String>>>,
    alias_map: Arc<RwLock<HashMap<String, String>>>,
    alias_cache_path: Arc<RwLock<Option<PathBuf>>>,
    last_lazy_refresh: Arc<RwLock<Option<Instant>>>,
}

fn upsert_quota_entry(
    entries: &mut HashMap<String, QuotaEntry>,
    family: &str,
    display_name: &str,
    remaining_fraction: Option<f64>,
    reset_time: Option<&str>,
    stamp: &str,
) {
    let is_primary = !is_secondary_family(family, false);
    entries
        .entry(family.to_owned())
        .and_modify(|existing| {
            if !display_name.is_empty() {
                existing.display_name = display_name.to_owned();
            }
            if let Some(new_frac) = remaining_fraction {
                existing.remaining_fraction = Some(
                    existing
                        .remaining_fraction
                        .map_or(new_frac, |cur| cur.min(new_frac)),
                );
            }
            if let Some(rt) = reset_time {
                existing.reset_time = Some(rt.to_owned());
            }
            existing.is_primary = is_primary;
            existing.updated_at = stamp.to_owned();
        })
        .or_insert_with(|| QuotaEntry {
            family: family.to_owned(),
            display_name: display_name.to_owned(),
            remaining_fraction,
            reset_time: reset_time.map(str::to_owned),
            is_primary,
            updated_at: stamp.to_owned(),
        });
}

#[cfg(any(target_os = "windows", test))]
fn extract_cli_flag(cmdline: &str, flag: &str) -> Option<String> {
    let idx = cmdline.find(flag)?;
    let rest = cmdline[idx + flag.len()..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    if let Some(quoted) = rest.strip_prefix('"') {
        return quoted
            .split('"')
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
    }
    rest.split_whitespace()
        .next()
        .map(|s| s.trim_matches('"').trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn discover_daemon_json_servers() -> Vec<(String, Vec<( &'static str, u16 )>)> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from);
    let Some(daemon_dir) = home.map(|h| h.join(".gemini").join("antigravity").join("daemon")) else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(&daemon_dir) else {
        return Vec::new();
    };

    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .filter_map(|p| {
            let mtime = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
            Some((mtime, p))
        })
        .collect();
    files.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut out = Vec::new();
    for (_, path) in files.into_iter().take(12) {
        let Ok(raw) = std::fs::read(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_slice::<Value>(&raw) else {
            continue;
        };
        let Some(csrf) = val
            .get("csrfToken")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let mut endpoints = Vec::new();
        if let Some(hp) = val
            .get("httpsPort")
            .and_then(Value::as_u64)
            .and_then(|n| u16::try_from(n).ok())
            && hp > 0
        {
            endpoints.push(("https", hp));
        }
        if let Some(p) = val
            .get("httpPort")
            .and_then(Value::as_u64)
            .and_then(|n| u16::try_from(n).ok())
            && p > 0
        {
            endpoints.push(("http", p));
        }
        if !endpoints.is_empty() {
            out.push((csrf.to_owned(), endpoints));
        }
    }
    out
}

#[cfg(target_os = "windows")]
async fn discover_local_antigravity_servers() -> Vec<(String, Vec<u16>)> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let script = r#"
        $procs = Get-CimInstance Win32_Process -Filter "Name LIKE 'language_server%'" -ErrorAction SilentlyContinue | Select-Object ProcessId, CommandLine
        $out = foreach ($p in $procs) {
            $ports = Get-NetTCPConnection -OwningProcess $p.ProcessId -State Listen -ErrorAction SilentlyContinue | Select-Object -ExpandProperty LocalPort
            [PSCustomObject]@{ pid = $p.ProcessId; cmd = $p.CommandLine; ports = @($ports) }
        }
        @($out) | ConvertTo-Json -Depth 3 -Compress
    "#;

    let res = tokio::task::spawn_blocking(move || {
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", script])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
    })
    .await;

    let Ok(Ok(output)) = res else {
        return Vec::new();
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let Ok(arr) = serde_json::from_str::<Vec<Value>>(stdout.trim()) else {
        return Vec::new();
    };

    let mut targets = Vec::new();
    for item in arr {
        let Some(cmd) = item.get("cmd").and_then(Value::as_str) else {
            continue;
        };
        let Some(csrf) = extract_cli_flag(cmd, "--csrf_token") else {
            continue;
        };
        let mut ports = Vec::new();
        if let Some(ext_port_str) = extract_cli_flag(cmd, "--extension_server_port")
            && let Ok(p) = ext_port_str.parse::<u16>()
            && p > 0
        {
            ports.push(p);
        }
        if let Some(port_vals) = item.get("ports").and_then(Value::as_array) {
            for pv in port_vals {
                if let Some(n) = pv.as_u64()
                    && let Ok(p) = u16::try_from(n)
                    && p > 0
                    && !ports.contains(&p)
                {
                    ports.push(p);
                }
            }
        }
        if !ports.is_empty() {
            targets.push((csrf, ports));
        }
    }
    targets
}

#[cfg(not(target_os = "windows"))]
async fn discover_local_antigravity_servers() -> Vec<(String, Vec<u16>)> {
    Vec::new()
}

impl SlotCatalog {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn configure_alias_cache(&self, path: PathBuf) {
        if let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(disk_map) = serde_json::from_str::<HashMap<String, String>>(&raw)
        {
            let mut guard = self.alias_map.write().unwrap_or_else(|e| e.into_inner());
            for (k, v) in disk_map {
                let kl = k.trim().to_ascii_lowercase();
                let vl = v.trim().to_ascii_lowercase();
                if !kl.is_empty() && !vl.is_empty() {
                    guard.insert(kl, vl);
                }
            }
        }
        *self
            .alias_cache_path
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(path);
    }

    fn persist_aliases(&self) {
        let Some(path) = self
            .alias_cache_path
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        else {
            return;
        };
        let snapshot = self
            .alias_map
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if snapshot.is_empty() {
            return;
        }
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&snapshot) {
            let _ = std::fs::write(&path, json);
        }
    }

    fn insert_alias_pair(alias_guard: &mut HashMap<String, String>, raw: &str, family: &str) -> bool {
        let key = raw.trim().to_ascii_lowercase();
        let norm_key = normalize_slot_family(&key);
        let fam = family.trim().to_ascii_lowercase();
        if key.is_empty() || fam.is_empty() {
            return false;
        }
        let mut changed = false;
        if key != fam && alias_guard.get(&key).map(String::as_str) != Some(fam.as_str()) {
            alias_guard.insert(key, fam.clone());
            changed = true;
        }
        if !norm_key.is_empty()
            && norm_key != fam
            && alias_guard.get(&norm_key).map(String::as_str) != Some(fam.as_str())
        {
            alias_guard.insert(norm_key, fam);
            changed = true;
        }
        changed
    }

    #[must_use]
    pub fn resolve_family(&self, raw_model: &str) -> String {
        let mut clean = raw_model.trim().to_ascii_lowercase();
        loop {
            if let Some(rest) = clean.strip_prefix("models/") {
                clean = rest.trim().to_owned();
            } else if let Some(rest) = clean.strip_prefix("antigravity/") {
                clean = rest.trim().to_owned();
            } else {
                break;
            }
        }
        let norm = normalize_slot_family(&clean);
        {
            let guard = self.alias_map.read().unwrap_or_else(|e| e.into_inner());
            if let Some(mapped) = guard.get(&clean) {
                return mapped.clone();
            }
            if let Some(mapped) = guard.get(&norm) {
                return mapped.clone();
            }
        }
        if let Some(known) = static_placeholder_family(&clean) {
            return known.to_owned();
        }
        norm
    }

    #[must_use]
    pub fn is_unresolved_placeholder(&self, raw_model: &str) -> bool {
        let lower = raw_model.trim().to_ascii_lowercase();
        let stripped = lower.strip_prefix("models/").unwrap_or(&lower);
        if !stripped.starts_with("model_placeholder_") && !stripped.starts_with("model_openai_") {
            return false;
        }
        let resolved = self.resolve_family(raw_model);
        resolved.starts_with("model_placeholder_") || resolved.starts_with("model_openai_")
    }

    pub async fn ensure_aliases_hydrated(&self) {
        let should_fetch = {
            let guard = self
                .last_lazy_refresh
                .read()
                .unwrap_or_else(|e| e.into_inner());
            guard.is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
        };
        if !should_fetch {
            return;
        }
        *self
            .last_lazy_refresh
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        let _ = self.active_fetch_quota().await;
    }

    #[must_use]
    pub fn resolve_target(
        &self,
        raw_model: &str,
        mappings: &HashMap<String, ModelTarget>,
    ) -> (String, Option<ModelTarget>) {
        let raw_clean = raw_model.trim().to_ascii_lowercase();
        let raw_stripped = raw_clean
            .strip_prefix("models/")
            .or_else(|| raw_clean.strip_prefix("antigravity/"))
            .unwrap_or(&raw_clean)
            .to_owned();
        let family = self.resolve_family(raw_model);
        let norm_raw = normalize_slot_family(raw_model);

        let target = mappings
            .get(&raw_stripped)
            .or_else(|| mappings.get(&family))
            .or_else(|| mappings.get(&norm_raw))
            .or_else(|| {
                let parent = match family.as_str() {
                    "gemini-pro-orchestrator-argon" => Some("gemini-4-argon"),
                    "gemini-pro-orchestrator" => Some("gemini-4-carbon"),
                    "gemini-pro-orchestrator-neon" => Some("gemini-4-neon"),
                    "gemini-flash-worker-agy" => Some("gemini-4-hydrogen"),
                    "gemini-2.5-flash-lite" | "gemini-3.1-flash-lite" => {
                        Some("gemini-3.5-flash-lite")
                    }
                    _ => None,
                }?;
                mappings.get(parent)
            })
            .or_else(|| mappings.get("*"))
            .cloned();

        (family, target)
    }

    pub fn set_auth_token(&self, token: &str) {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return;
        }
        *self.auth_token.write().unwrap_or_else(|e| e.into_inner()) = Some(trimmed.to_owned());
    }

    #[must_use]
    pub fn get_auth_token(&self) -> Option<String> {
        self.auth_token
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Parses live Antigravity `:fetchAvailableModels` responses and merges variants by family.
    pub fn harvest_from_fetch_available_models(&self, body: &[u8]) -> usize {
        let Ok(val) = serde_json::from_slice::<Value>(body) else {
            return 0;
        };
        let Some(models_obj) = val.get("models").and_then(Value::as_object) else {
            return 0;
        };
        let mut guard = self.harvested.write().unwrap_or_else(|e| e.into_inner());
        let mut quota_guard = self.quota.write().unwrap_or_else(|e| e.into_inner());
        let mut alias_changed = false;
        let stamp = now_hms();
        let mut count = 0usize;
        let mut updated_quota = false;

        {
            let mut alias_guard = self.alias_map.write().unwrap_or_else(|e| e.into_inner());
            for (raw_id, meta) in models_obj {
                let lower = raw_id.to_ascii_lowercase();
                if lower.starts_with("tab_") || lower.contains("embedding") {
                    continue;
                }
                let raw_disp = meta
                    .get("displayName")
                    .or_else(|| meta.get("label"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let family = if raw_disp.trim().is_empty() {
                    static_placeholder_family(raw_id)
                        .map(str::to_owned)
                        .unwrap_or_else(|| normalize_slot_family(raw_id))
                } else {
                    canonical_family_from_label(raw_id, raw_disp)
                };
                if family.is_empty() {
                    continue;
                }
                if Self::insert_alias_pair(&mut alias_guard, raw_id, &family) {
                    alias_changed = true;
                }
                let is_internal = meta
                    .get("isInternal")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let display = {
                    let cleaned = clean_display_name(raw_disp);
                    if cleaned.is_empty() {
                        humanize_family(&family)
                    } else {
                        cleaned
                    }
                };

                if let Some(q_info) = meta.get("quotaInfo").and_then(Value::as_object) {
                    let frac = q_info.get("remainingFraction").and_then(Value::as_f64);
                    let reset = q_info.get("resetTime").and_then(Value::as_str);
                    if frac.is_some() || reset.is_some() {
                        if !updated_quota {
                            quota_guard.entries.retain(|k, _| !k.starts_with("summary:"));
                            updated_quota = true;
                        }
                        upsert_quota_entry(
                            &mut quota_guard.entries,
                            &family,
                            &display,
                            frac,
                            reset,
                            &stamp,
                        );
                    }
                }

                guard
                    .entry(family)
                    .and_modify(|entry| {
                        if !is_internal {
                            entry.is_internal = false;
                        }
                        if !entry.raw_variants.contains(raw_id) {
                            entry.raw_variants.push(raw_id.clone());
                            entry.raw_variants.sort();
                        }
                    })
                    .or_insert_with(|| HarvestedFamily {
                        display_name: display,
                        is_internal,
                        raw_variants: vec![raw_id.clone()],
                    });
                count += 1;
            }
        }
        if updated_quota {
            quota_guard.updated_at = Some(stamp);
        }
        drop(quota_guard);
        drop(guard);
        if alias_changed {
            self.persist_aliases();
        }
        count
    }

    /// Parses live Antigravity `:retrieveUserQuotaSummary` responses and updates the raw snapshot & summary groups.
    pub fn harvest_from_quota_summary(&self, body: &[u8]) -> bool {
        let Ok(val) = serde_json::from_slice::<Value>(body) else {
            return false;
        };
        let Ok(pretty) = serde_json::to_string_pretty(&val) else {
            return false;
        };
        let stamp = now_hms();
        let mut quota_guard = self.quota.write().unwrap_or_else(|e| e.into_inner());
        let summary = val
            .get("quotaSummary")
            .filter(|v| v.is_object())
            .unwrap_or(&val);
        if let Some(groups) = summary.get("groups").and_then(Value::as_array) {
            for g in groups {
                let Some(display) = g
                    .get("displayName")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let Some(buckets) = g.get("buckets").and_then(Value::as_array) else {
                    continue;
                };
                for (idx, b) in buckets.iter().enumerate() {
                    let disabled = b.get("disabled").and_then(Value::as_bool) == Some(true);
                    let frac = if disabled {
                        Some(0.0)
                    } else {
                        b.get("remainingFraction").and_then(Value::as_f64)
                    };
                    let reset = b.get("resetTime").and_then(Value::as_str);
                    if frac.is_none() && reset.is_none() {
                        continue;
                    }
                    let window_raw = b
                        .get("window")
                        .or_else(|| b.get("bucketId"))
                        .or_else(|| b.get("displayName"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| format!("w{}", idx + 1), str::to_owned);
                    let lower_w = window_raw.to_ascii_lowercase();
                    let window_label = if lower_w.contains("week") || lower_w.contains("7d") {
                        "Weekly".to_owned()
                    } else if lower_w.contains("5h") || lower_w.contains("five") {
                        "5h".to_owned()
                    } else if lower_w.contains("daily") || lower_w.contains("24h") || lower_w.contains("day") {
                        "Daily".to_owned()
                    } else {
                        window_raw
                    };
                    let key = format!(
                        "{}:{}",
                        display.to_ascii_lowercase().replace(' ', "-"),
                        window_label.to_ascii_lowercase()
                    );
                    let label = format!("{display} ({window_label})");
                    quota_guard.summary_groups.retain(|k, _| !k.starts_with("derived:"));
                    quota_guard.summary_groups.insert(
                        key.clone(),
                        QuotaEntry {
                            family: key,
                            display_name: label,
                            remaining_fraction: frac,
                            reset_time: reset.map(str::to_owned),
                            is_primary: true,
                            updated_at: stamp.clone(),
                        },
                    );
                }
            }
        }

        let tier_opt = val
            .get("userTier")
            .and_then(|v| v.as_str().or_else(|| v.get("name").and_then(Value::as_str)))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let plan_opt = val
            .get("planName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if (tier_opt.is_some() || plan_opt.is_some())
            && quota_guard
                .account
                .as_ref()
                .and_then(|a| a.email.as_ref())
                .is_none()
        {
            quota_guard.account = Some(ActiveAccountInfo {
                email: None,
                name: None,
                plan_name: plan_opt,
                tier: tier_opt,
                source: Some("MITM Live".to_owned()),
            });
        }

        quota_guard.raw_summary = Some(pretty);
        quota_guard.updated_at = Some(stamp);
        true
    }

    /// Parses local Antigravity `GetUserStatus` JSON responses into model quota cards.
    pub fn harvest_from_local_user_status(&self, body: &[u8]) -> usize {
        let Ok(val) = serde_json::from_slice::<Value>(body) else {
            return 0;
        };
        let Some(configs) = val
            .pointer("/userStatus/cascadeModelConfigData/clientModelConfigs")
            .and_then(Value::as_array)
        else {
            return 0;
        };
        let Ok(pretty) = serde_json::to_string_pretty(&val) else {
            return 0;
        };

        let stamp = now_hms();
        let mut quota_guard = self.quota.write().unwrap_or_else(|e| e.into_inner());
        let acc_email = val
            .pointer("/userStatus/email")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let acc_name = val
            .pointer("/userStatus/name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let acc_plan = val
            .pointer("/userStatus/planStatus/planInfo/planName")
            .or_else(|| val.pointer("/userStatus/planStatus/planInfo/planDisplayName"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let acc_tier = val
            .pointer("/userStatus/userTier/name")
            .or_else(|| val.pointer("/userStatus/planStatus/planInfo/teamsTier"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if acc_email.is_some() || acc_name.is_some() || acc_plan.is_some() || acc_tier.is_some() {
            quota_guard.account = Some(ActiveAccountInfo {
                email: acc_email,
                name: acc_name,
                plan_name: acc_plan,
                tier: acc_tier,
                source: Some("Local Antigravity".to_owned()),
            });
        }
        let mut harvested_guard = self.harvested.write().unwrap_or_else(|e| e.into_inner());
        let mut alias_guard = self.alias_map.write().unwrap_or_else(|e| e.into_inner());
        let mut alias_changed = false;
        let mut count = 0usize;
        for cfg in configs {
            let Some(raw_model) = cfg
                .pointer("/modelOrAlias/model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let lower = raw_model.to_ascii_lowercase();
            if lower.starts_with("tab_") || lower.contains("embedding") {
                continue;
            }
            let display = cfg
                .get("label")
                .and_then(Value::as_str)
                .map(clean_display_name)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| humanize_family(&normalize_slot_family(raw_model)));
            let family = canonical_family_from_label(raw_model, &display);
            if family.is_empty() {
                continue;
            }
            if Self::insert_alias_pair(&mut alias_guard, raw_model, &family) {
                alias_changed = true;
            }
            if let Some(alias_id) = cfg
                .pointer("/modelOrAlias/alias")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && Self::insert_alias_pair(&mut alias_guard, alias_id, &family)
            {
                alias_changed = true;
            }
            let is_internal = cfg
                .get("isInternal")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let raw_owned = raw_model.to_owned();
            harvested_guard
                .entry(family.clone())
                .and_modify(|entry| {
                    if !is_internal {
                        entry.is_internal = false;
                    }
                    if !entry.raw_variants.contains(&raw_owned) {
                        entry.raw_variants.push(raw_owned.clone());
                        entry.raw_variants.sort();
                    }
                })
                .or_insert_with(|| HarvestedFamily {
                    display_name: display.clone(),
                    is_internal,
                    raw_variants: vec![raw_owned],
                });

            let Some(q_info) = cfg.get("quotaInfo").and_then(Value::as_object) else {
                continue;
            };
            let frac = q_info.get("remainingFraction").and_then(Value::as_f64);
            let reset = q_info.get("resetTime").and_then(Value::as_str);
            if frac.is_some() || reset.is_some() {
                if count == 0 {
                    quota_guard.entries.retain(|k, _| {
                        !k.starts_with("summary:")
                            && !k.starts_with("model_placeholder_")
                            && !k.starts_with("model_openai_")
                    });
                }
                upsert_quota_entry(
                    &mut quota_guard.entries,
                    &family,
                    &display,
                    frac,
                    reset,
                    &stamp,
                );
                count += 1;
            }
        }
        drop(alias_guard);
        drop(harvested_guard);
        if alias_changed {
            self.persist_aliases();
        }
        if count > 0 {
            let has_live_groups = quota_guard
                .summary_groups
                .keys()
                .any(|k| !k.starts_with("derived:"));
            if !has_live_groups {
                let mut gemini_min: Option<(f64, Option<String>)> = None;
                let mut claude_min: Option<(f64, Option<String>)> = None;
                for entry in quota_guard.entries.values() {
                    let Some(f) = entry.remaining_fraction else {
                        continue;
                    };
                    if entry.family.starts_with("gemini-") && entry.is_primary {
                        let replace = gemini_min.as_ref().is_none_or(|(cur, _)| f < *cur);
                        if replace {
                            gemini_min = Some((f, entry.reset_time.clone()));
                        }
                    } else if entry.family.starts_with("claude-") || entry.family.contains("gpt") {
                        let replace = claude_min.as_ref().is_none_or(|(cur, _)| f < *cur);
                        if replace {
                            claude_min = Some((f, entry.reset_time.clone()));
                        }
                    }
                }
                if let Some((f, rt)) = gemini_min {
                    quota_guard.summary_groups.insert(
                        "derived:gemini".to_owned(),
                        QuotaEntry {
                            family: "gemini-pool".to_owned(),
                            display_name: "Gemini Pool".to_owned(),
                            remaining_fraction: Some(f),
                            reset_time: rt,
                            is_primary: true,
                            updated_at: stamp.clone(),
                        },
                    );
                }
                if let Some((f, rt)) = claude_min {
                    quota_guard.summary_groups.insert(
                        "derived:claude-3p".to_owned(),
                        QuotaEntry {
                            family: "claude-3p-pool".to_owned(),
                            display_name: "Claude & 3P Pool".to_owned(),
                            remaining_fraction: Some(f),
                            reset_time: rt,
                            is_primary: true,
                            updated_at: stamp.clone(),
                        },
                    );
                }
            }
            quota_guard.raw_summary = Some(pretty);
            quota_guard.updated_at = Some(stamp);
        }
        count
    }

    /// Actively fetches Antigravity quota from the running local binary (`GetUserStatus`)
    /// via daemon JSON (`~/.gemini/antigravity/daemon/*.json`) or CLI process inspection,
    /// then supplements/falls back via MITM-captured Bearer token against cloudcode-pa endpoints.
    pub async fn active_fetch_quota(&self) -> Result<QuotaSnapshot, String> {
        let mut fetched_local = false;
        let daemon_targets = discover_daemon_json_servers();
        let mut all_local: Vec<(String, Vec<(&'static str, u16)>)> = daemon_targets;
        for (csrf, ports) in discover_local_antigravity_servers().await {
            let endpoints = ports
                .into_iter()
                .flat_map(|p| [("https", p), ("http", p)])
                .collect();
            all_local.push((csrf, endpoints));
        }

        if !all_local.is_empty()
            && let Ok(local_client) = reqwest::Client::builder()
                .danger_accept_invalid_certs(true)
                .no_proxy()
                .timeout(Duration::from_millis(900))
                .use_rustls_tls()
                .build()
        {
            let body = json!({
                "metadata": {
                    "ideName": "antigravity",
                    "extensionName": "antigravity",
                    "locale": "en"
                }
            });
            'local_probe: for (csrf, endpoints) in all_local {
                for (scheme, port) in endpoints {
                    let url = format!(
                        "{scheme}://127.0.0.1:{port}/exa.language_server_pb.LanguageServerService/GetUserStatus"
                    );
                    if let Ok(resp) = local_client
                        .post(&url)
                        .header("X-Codeium-Csrf-Token", &csrf)
                        .header("Connect-Protocol-Version", "1")
                        .header("Content-Type", "application/json")
                        .json(&body)
                        .send()
                        .await
                        && resp.status().is_success()
                        && let Ok(bytes) = resp.bytes().await
                        && self.harvest_from_local_user_status(&bytes) > 0
                    {
                        fetched_local = true;
                        break 'local_probe;
                    }
                }
            }
        }

        if let Some(token) = self.get_auth_token() {
            let mut builder = reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .use_rustls_tls();
            if let Some(ip) = crate::mitm::resolve_public_ipv4("daily-cloudcode-pa.googleapis.com").await {
                builder = builder.resolve(
                    "daily-cloudcode-pa.googleapis.com",
                    SocketAddr::new(ip, 443),
                );
            }
            if let Ok(cloud_client) = builder.build() {
                let mut ok_any = fetched_local;
                if !fetched_local
                    && let Ok(resp) = cloud_client
                        .post("https://daily-cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels")
                        .bearer_auth(&token)
                        .header("user-agent", "antigravity/hub/2.35.2")
                        .header("content-type", "application/json")
                        .body("{}")
                        .send()
                        .await
                    && resp.status().is_success()
                    && let Ok(bytes) = resp.bytes().await
                    && self.harvest_from_fetch_available_models(&bytes) > 0
                {
                    ok_any = true;
                }
                if let Ok(resp) = cloud_client
                    .post("https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary")
                    .bearer_auth(&token)
                    .header("user-agent", "antigravity/hub/2.35.2")
                    .header("content-type", "application/json")
                    .body("{}")
                    .send()
                    .await
                    && resp.status().is_success()
                    && let Ok(bytes) = resp.bytes().await
                    && self.harvest_from_quota_summary(&bytes)
                {
                    ok_any = true;
                }
                if ok_any {
                    return Ok(self.get_quota());
                }
            }
        }

        if fetched_local {
            return Ok(self.get_quota());
        }

        Err("Antigravity daemon/language server could not be reached and no MITM auth token has been captured yet.".to_owned())
    }

    #[must_use]
    pub fn get_quota(&self) -> QuotaSnapshot {
        let guard = self.quota.read().unwrap_or_else(|e| e.into_inner());
        let mut entries: Vec<QuotaEntry> = guard.entries.values().cloned().collect();
        entries.sort_by(|a, b| a.family.cmp(&b.family));
        let mut summary_groups: Vec<QuotaEntry> = guard.summary_groups.values().cloned().collect();
        summary_groups.sort_by(|a, b| a.family.cmp(&b.family));
        QuotaSnapshot {
            entries,
            summary_groups,
            account: guard.account.clone(),
            raw_summary: guard.raw_summary.clone(),
            updated_at: guard.updated_at.clone(),
        }
    }

    #[must_use]
    pub fn list_with_mappings(
        &self,
        mappings: &HashMap<String, ModelTarget>,
    ) -> Vec<AntigravitySlotInfo> {
        let guard = self.harvested.read().unwrap_or_else(|e| e.into_inner());
        let has_live = !guard.is_empty();
        let mut out = Vec::new();
        let mut seen = HashSet::new();

        for preset in DEFAULT_PRESETS {
            seen.insert(preset.family.to_owned());
            let harvested = guard.get(preset.family);
            let is_live = harvested.is_some();
            let is_internal = harvested.is_some_and(|h| h.is_internal);
            let is_primary = if has_live {
                is_live && !is_secondary_family(preset.family, is_internal)
            } else {
                true
            };
            out.push(AntigravitySlotInfo {
                family: preset.family.to_owned(),
                display_name: harvested
                    .map_or_else(|| preset.display_name.to_owned(), |h| h.display_name.clone()),
                is_preset: true,
                is_live,
                is_primary,
                raw_variants: harvested.map_or_else(Vec::new, |h| h.raw_variants.clone()),
                target: mappings.get(preset.family).cloned(),
            });
        }

        let mut extra: Vec<_> = guard
            .iter()
            .filter(|(k, _)| !seen.contains(k.as_str()))
            .map(|(k, v)| {
                let is_primary = !is_secondary_family(k, v.is_internal);
                AntigravitySlotInfo {
                    family: k.clone(),
                    display_name: v.display_name.clone(),
                    is_preset: false,
                    is_live: true,
                    is_primary,
                    raw_variants: v.raw_variants.clone(),
                    target: mappings.get(k).cloned(),
                }
            })
            .collect();
        extra.sort_by(|a, b| a.family.cmp(&b.family));
        out.extend(extra);
        out
    }
}

fn humanize_family(family: &str) -> String {
    family
        .split('-')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn family_normalization_strips_stacked_tiers_and_models_prefix() {
        assert_eq!(normalize_slot_family("gemini-4-hydrogen-low"), "gemini-4-hydrogen");
        assert_eq!(normalize_slot_family("gemini-4-hydrogen-tiered-high"), "gemini-4-hydrogen");
        assert_eq!(normalize_slot_family("gemini-4-hydrogen-tiered-xhigh"), "gemini-4-hydrogen");
        assert_eq!(normalize_slot_family("models/gemini-4-hydrogen-high"), "gemini-4-hydrogen");
        assert_eq!(normalize_slot_family("claude-opus-5-5-high"), "claude-opus-5-5");
    }

    #[test]
    fn catalog_dedupes_live_variants_and_classifies_primary_vs_hidden() {
        let cat = SlotCatalog::new();
        let raw = br#"{
            "models": {
                "gemini-4-hydrogen-low": {"displayName": "Gemini 4 Hydrogen"},
                "gemini-4-hydrogen-tiered-high": {"displayName": "Gemini 4 Hydrogen (High)"},
                "claude-opus-5-5-high": {"displayName": "Claude Opus 5.5 (High)"},
                "gemini-pro-orchestrator": {"displayName": "Orchestrator (Carbon)", "isInternal": true},
                "gpt-oss-120b-medium": {"displayName": "GPT-OSS 120B (Medium)"},
                "tab_flash": {"displayName": "Tab"}
            }
        }"#;
        assert_eq!(cat.harvest_from_fetch_available_models(raw), 5);
        let list = cat.list_with_mappings(&HashMap::new());
        assert_eq!(list.iter().filter(|s| s.family == "gemini-4-hydrogen").count(), 1);
        assert_eq!(list.iter().filter(|s| s.family == "claude-opus-5-5").count(), 1);
        assert!(!list.iter().any(|s| s.family == "gemini-3.8-flash"));
        let hydro = list.iter().find(|s| s.family == "gemini-4-hydrogen").unwrap();
        assert!(hydro.is_live && hydro.is_primary);
        assert_eq!(hydro.raw_variants.len(), 2);
        let opus = list.iter().find(|s| s.family == "claude-opus-5-5").unwrap();
        assert_eq!(opus.display_name, "Claude Opus 5.5");
        assert!(opus.is_live && opus.is_primary);
        let orch = list.iter().find(|s| s.family == "gemini-pro-orchestrator").unwrap();
        assert!(orch.is_live && !orch.is_primary);
        let retired = list.iter().find(|s| s.family == "gpt-oss-120b").unwrap();
        assert!(retired.is_live && !retired.is_primary);
    }

    #[test]
    fn quota_harvests_lowest_fraction_across_tiers_and_raw_summary() {
        let cat = SlotCatalog::new();
        let raw_models = br#"{
            "models": {
                "gemini-4-hydrogen-low": {
                    "displayName": "Gemini 4 Hydrogen",
                    "quotaInfo": {"remainingFraction": 0.85, "resetTime": "2026-11-30T05:00:00Z"}
                },
                "gemini-4-hydrogen-high": {
                    "displayName": "Gemini 4 Hydrogen (High)",
                    "quotaInfo": {"remainingFraction": 0.42, "resetTime": "2026-11-30T05:00:00Z"}
                }
            }
        }"#;
        assert_eq!(cat.harvest_from_fetch_available_models(raw_models), 2);
        assert!(cat.harvest_from_quota_summary(
            br#"{"quotaSummary":{"groups":[{"displayName":"Gemini","buckets":[{"window":"weekly","remainingFraction":0.9,"resetTime":"2026-12-06T00:00:00Z"}]},{"displayName":"Claude & GPT","buckets":[{"window":"weekly","remainingFraction":0.75,"resetTime":"2026-12-06T00:00:00Z"}]}]}}"#
        ));
        let snap = cat.get_quota();
        assert_eq!(snap.entries.len(), 1);
        assert_eq!(snap.entries[0].family, "gemini-4-hydrogen");
        assert_eq!(snap.entries[0].remaining_fraction, Some(0.42));
        assert_eq!(snap.summary_groups.len(), 2);
        assert!(snap.raw_summary.as_deref().unwrap().contains("quotaSummary"));
        assert!(snap.updated_at.is_some());
    }

    #[test]
    fn harvests_local_user_status_and_extracts_cli_flags() {
        let cmd = r#""C:\Antigravity\language_server_windows_x64.exe" --csrf_token=tok_abc --extension_server_port 51234"#;
        assert_eq!(extract_cli_flag(cmd, "--csrf_token").as_deref(), Some("tok_abc"));
        assert_eq!(extract_cli_flag(cmd, "--extension_server_port").as_deref(), Some("51234"));

        let cat = SlotCatalog::new();
        let raw = br#"{
            "userStatus": {
                "email": "rover@example.com",
                "name": "Rover",
                "planStatus": { "planInfo": { "planName": "Google AI Ultra" } },
                "userTier": { "name": "ULTRA" },
                "cascadeModelConfigData": {
                    "clientModelConfigs": [
                        {
                            "label": "Gemini 4 Hydrogen (High)",
                            "modelOrAlias": {"model": "gemini-4-hydrogen-high"},
                            "quotaInfo": {"remainingFraction": 0.65, "resetTime": "2026-11-30T08:00:00Z"}
                        },
                        {
                            "label": "Claude Opus 5.5 (High)",
                            "modelOrAlias": {"model": "model_placeholder_m400"},
                            "quotaInfo": {"remainingFraction": 0.25, "resetTime": "2026-11-30T08:00:00Z"}
                        },
                        {
                            "label": "Claude Opus 5.5 (Low)",
                            "modelOrAlias": {"model": "model_placeholder_m401"},
                            "quotaInfo": {"remainingFraction": 0.15, "resetTime": "2026-11-30T08:00:00Z"}
                        },
                        {
                            "label": "Orchestrator (Neon)",
                            "modelOrAlias": {"model": "model_placeholder_m537"},
                            "quotaInfo": {"remainingFraction": 0.39, "resetTime": "2026-11-30T08:00:00Z"}
                        },
                        {
                            "label": "Gemini 3.8 Flash",
                            "modelOrAlias": {"model": "model_placeholder_m318"},
                            "quotaInfo": {"remainingFraction": 0.39, "resetTime": "2026-11-30T08:00:00Z"}
                        }
                    ]
                }
            }
        }"#;
        assert_eq!(cat.harvest_from_local_user_status(raw), 5);
        let snap = cat.get_quota();
        assert_eq!(snap.entries.len(), 4);
        assert_eq!(snap.entries[0].family, "claude-opus-5-5");
        assert_eq!(snap.entries[0].remaining_fraction, Some(0.15));
        assert!(snap.entries[0].is_primary);
        let orch = snap.entries.iter().find(|e| e.family == "gemini-pro-orchestrator-neon").unwrap();
        assert!(!orch.is_primary);
        let flash = snap.entries.iter().find(|e| e.family == "gemini-3.8-flash").unwrap();
        assert!(!flash.is_primary);
        assert_eq!(snap.summary_groups.len(), 2);
        let acc = snap.account.unwrap();
        assert_eq!(acc.email.as_deref(), Some("rover@example.com"));
        assert_eq!(acc.plan_name.as_deref(), Some("Google AI Ultra"));
        assert_eq!(acc.tier.as_deref(), Some("ULTRA"));
    }

    #[test]
    fn resolves_placeholders_and_orchestrator_parent_inheritance() {
        let cat = SlotCatalog::new();
        let raw_user_status = br#"{
            "userStatus": {
                "cascadeModelConfigData": {
                    "clientModelConfigs": [
                        {
                            "label": "Gemini 4 Argon (High)",
                            "modelOrAlias": {"model": "MODEL_PLACEHOLDER_M990"},
                            "quotaInfo": {"remainingFraction": 0.9}
                        },
                        {
                            "label": "Orchestrator (Argon)",
                            "modelOrAlias": {"model": "MODEL_PLACEHOLDER_M991"},
                            "isInternal": true
                        },
                        {
                            "label": "Claude Opus 5.5 (Max)",
                            "modelOrAlias": {"model": "MODEL_PLACEHOLDER_M406"}
                        }
                    ]
                }
            }
        }"#;
        assert_eq!(cat.harvest_from_local_user_status(raw_user_status), 1);
        assert_eq!(cat.resolve_family("MODEL_PLACEHOLDER_M990"), "gemini-4-argon");
        assert_eq!(
            cat.resolve_family("MODEL_PLACEHOLDER_M991"),
            "gemini-pro-orchestrator-argon"
        );
        assert_eq!(cat.resolve_family("MODEL_PLACEHOLDER_M406"), "claude-opus-5-5");
        assert_eq!(
            normalize_slot_family("antigravity/claude-opus-5-5-max"),
            "claude-opus-5-5"
        );

        let mut mappings = HashMap::new();
        mappings.insert(
            "gemini-4-argon".to_owned(),
            ModelTarget {
                provider_id: "p1".to_owned(),
                model_id: "deepai/deepai-cyber".to_owned(),
            },
        );
        mappings.insert(
            "gemini-3.5-flash-lite".to_owned(),
            ModelTarget {
                provider_id: "p1".to_owned(),
                model_id: "fast-lite".to_owned(),
            },
        );

        let (fam_argon, tgt_argon) = cat.resolve_target("MODEL_PLACEHOLDER_M990", &mappings);
        assert_eq!(fam_argon, "gemini-4-argon");
        assert_eq!(tgt_argon.unwrap().model_id, "deepai/deepai-cyber");

        // Orchestrator (Argon) inherits gemini-4-argon mapping when not explicitly overridden.
        let (fam_orch, tgt_orch) = cat.resolve_target("MODEL_PLACEHOLDER_M991", &mappings);
        assert_eq!(fam_orch, "gemini-pro-orchestrator-argon");
        assert_eq!(tgt_orch.unwrap().model_id, "deepai/deepai-cyber");

        // Background Flash Lite models inherit gemini-3.5-flash-lite mapping.
        let (_, tgt_fl) = cat.resolve_target("gemini-2.5-flash-lite", &mappings);
        assert_eq!(tgt_fl.unwrap().model_id, "fast-lite");

        // Explicit orchestrator override takes precedence over parent family.
        mappings.insert(
            "gemini-pro-orchestrator-argon".to_owned(),
            ModelTarget {
                provider_id: "p2".to_owned(),
                model_id: "custom-planner".to_owned(),
            },
        );
        let (_, tgt_orch_override) = cat.resolve_target("MODEL_PLACEHOLDER_M991", &mappings);
        assert_eq!(tgt_orch_override.unwrap().model_id, "custom-planner");
    }

    #[test]
    fn detects_web_search_and_sonar_for_google_passthrough() {
        assert!(is_web_search_or_sonar("gemini-4-hydrogen-sonar", &json!({})));
        assert!(is_web_search_or_sonar(
            "gemini-4-hydrogen",
            &json!({ "requestType": "web_search" })
        ));
        assert!(is_web_search_or_sonar(
            "gemini-4-hydrogen",
            &json!({ "request": { "tools": [{ "googleSearch": {} }] } })
        ));
        assert!(!is_web_search_or_sonar(
            "gemini-4-argon-high",
            &json!({
                "requestType": "agent",
                "request": { "tools": [{ "functionDeclarations": [{ "name": "search_web" }] }] }
            })
        ));
    }
}
