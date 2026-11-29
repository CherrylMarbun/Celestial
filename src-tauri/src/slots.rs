use crate::config::ModelTarget;
use crate::traffic::now_hms;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::Duration;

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
    let mut clean = raw
        .trim()
        .strip_prefix("models/")
        .unwrap_or(raw.trim())
        .to_ascii_lowercase();
    loop {
        let mut stripped = false;
        for suffix in ["-tiered", "-minimal", "-xhigh", "-low", "-medium", "-high"] {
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
    for suffix in [
        " (High)",
        " (Low)",
        " (Medium)",
        " (Minimal)",
        " (XHigh)",
        " (Tiered)",
    ] {
        if let Some(stem) = s.strip_suffix(suffix) {
            s = stem.trim().to_owned();
            break;
        }
    }
    s
}

fn canonical_family_from_label(raw_model: &str, display_name: &str) -> String {
    let raw_lower = raw_model.trim().to_ascii_lowercase();
    if !raw_lower.starts_with("model_placeholder_") && !raw_lower.starts_with("model_openai_") {
        return normalize_slot_family(raw_model);
    }
    let clean = clean_display_name(display_name).to_ascii_lowercase();
    match clean.as_str() {
        "gemini 4 hydrogen" => "gemini-4-hydrogen".to_owned(),
        "gemini 4 carbon" => "gemini-4-carbon".to_owned(),
        "gemini 4 argon" => "gemini-4-argon".to_owned(),
        "gemini 4 neon" => "gemini-4-neon".to_owned(),
        "claude opus 5.5" => "claude-opus-5-5".to_owned(),
        "claude sonnet 5.5" => "claude-sonnet-5-5".to_owned(),
        "gemini 3.8 flash" => "gemini-3.8-flash".to_owned(),
        "gpt-oss 120b" => "gpt-oss-120b".to_owned(),
        "orchestrator (carbon)" => "gemini-pro-orchestrator".to_owned(),
        "orchestrator (argon)" => "gemini-pro-orchestrator-argon".to_owned(),
        "orchestrator (neon)" => "gemini-pro-orchestrator-neon".to_owned(),
        _ => {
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
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    let clean = raw.strip_prefix("models/").unwrap_or(raw).trim();
    (!clean.is_empty()).then(|| clean.to_owned())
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

async fn resolve_cloudcode_ip() -> Option<IpAddr> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .build()
        .ok()?;
    let resp = client
        .get("https://1.1.1.1/dns-query?name=daily-cloudcode-pa.googleapis.com&type=A")
        .header("accept", "application/dns-json")
        .send()
        .await
        .ok()?;
    let val = resp.json::<Value>().await.ok()?;
    let answers = val.get("Answer")?.as_array()?;
    for ans in answers {
        if ans.get("type").and_then(Value::as_u64) == Some(1)
            && let Some(ip_str) = ans.get("data").and_then(Value::as_str)
            && let Ok(ip) = ip_str.parse::<IpAddr>()
            && !ip.is_loopback()
        {
            return Some(ip);
        }
    }
    None
}

impl SlotCatalog {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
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
        let stamp = now_hms();
        let mut count = 0usize;
        let mut updated_quota = false;

        for (raw_id, meta) in models_obj {
            let lower = raw_id.to_ascii_lowercase();
            if lower.starts_with("tab_") || lower.contains("embedding") {
                continue;
            }
            let family = normalize_slot_family(raw_id);
            if family.is_empty() {
                continue;
            }
            let is_internal = meta
                .get("isInternal")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let display = meta
                .get("displayName")
                .and_then(Value::as_str)
                .map(clean_display_name)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| humanize_family(&family));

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
        if updated_quota {
            quota_guard.updated_at = Some(stamp);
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
            if let Some(ip) = resolve_cloudcode_ip().await {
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
