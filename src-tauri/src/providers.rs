use crate::config::{ModelCapabilities, ModelInfo, ProviderConfig, ProviderKind};
use serde_json::Value;

pub async fn fetch_models_for_provider(provider: &ProviderConfig) -> Result<Vec<ModelInfo>, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| format!("http client error: {e}"))?;

    let base = provider.base_url.trim_end_matches('/');
    if base.is_empty() {
        return Err("base_url cannot be empty".to_owned());
    }

    let (url, auth_mode) = match provider.kind {
        ProviderKind::OpenAi | ProviderKind::OpenAiResponses => {
            let u = if base.ends_with("/v1") {
                format!("{base}/models")
            } else {
                format!("{base}/v1/models")
            };
            (u, "bearer")
        }
        ProviderKind::Anthropic => {
            let u = if base.ends_with("/v1") {
                format!("{base}/models")
            } else {
                format!("{base}/v1/models")
            };
            (u, "anthropic")
        }
        ProviderKind::Gemini => {
            let u = if base.ends_with("/v1beta") {
                format!("{base}/models")
            } else {
                let root = base.strip_suffix("/v1").unwrap_or(base);
                format!("{root}/v1beta/models")
            };
            (u, "gemini")
        }
    };

    let mut req = client.get(&url);
    let key = provider.api_key.trim();
    match auth_mode {
        "bearer" if !key.is_empty() => {
            req = req.bearer_auth(key);
        }
        "anthropic" if !key.is_empty() => {
            req = req
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01");
        }
        "gemini" if !key.is_empty() => {
            req = req.header("x-goog-api-key", key);
        }
        _ => {}
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("failed fetching {url}: {e}"))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| format!("failed reading response from {url}: {e}"))?;
    if !status.is_success() {
        return Err(format!("HTTP {status} from {url}: {body}"));
    }

    let val: Value = serde_json::from_str(&body)
        .map_err(|e| format!("invalid JSON from {url}: {e}"))?;

    let mut out = Vec::new();
    match provider.kind {
        ProviderKind::Gemini => {
            if let Some(arr) = val.get("models").and_then(Value::as_array) {
                for item in arr {
                    let raw_name = item.get("name").and_then(Value::as_str).unwrap_or("");
                    let id = raw_name.strip_prefix("models/").unwrap_or(raw_name).trim();
                    if id.is_empty() {
                        continue;
                    }
                    let display = item
                        .get("displayName")
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .to_owned();
                    let ctx = item
                        .get("inputTokenLimit")
                        .and_then(Value::as_u64)
                        .or_else(|| infer_context_window(id));
                    let mut caps = infer_capabilities(id, provider.kind, item);
                    if item
                        .get("thinking")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    {
                        caps.thinking = true;
                    }
                    out.push(ModelInfo {
                        id: id.to_owned(),
                        name: display,
                        provider_id: provider.id.clone(),
                        context_window: ctx,
                        capabilities: caps,
                    });
                }
            }
        }
        ProviderKind::OpenAi
        | ProviderKind::OpenAiResponses
        | ProviderKind::Anthropic => {
            if let Some(arr) = val.get("data").and_then(Value::as_array) {
                for item in arr {
                    let id = item
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("");
                    if id.is_empty() {
                        continue;
                    }
                    let display = item
                        .get("display_name")
                        .or_else(|| item.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .to_owned();
                    let ctx = item
                        .get("context_length")
                        .or_else(|| item.get("context_window"))
                        .or_else(|| item.get("max_input_tokens"))
                        .and_then(Value::as_u64)
                        .or_else(|| infer_context_window(id));
                    let caps = infer_capabilities(id, provider.kind, item);
                    out.push(ModelInfo {
                        id: id.to_owned(),
                        name: display,
                        provider_id: provider.id.clone(),
                        context_window: ctx,
                        capabilities: caps,
                    });
                }
            }
        }
    }

    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    Ok(out)
}

fn infer_capabilities(id: &str, kind: ProviderKind, raw: &Value) -> ModelCapabilities {
    let lower = id.to_ascii_lowercase();
    let cap_obj = raw.get("capabilities");
    let explicit_thinking = cap_obj
        .and_then(|c| c.get("thinking").or_else(|| c.get("reasoning")))
        .and_then(Value::as_bool);
    let explicit_vision = cap_obj
        .and_then(|c| c.get("vision").or_else(|| c.get("multimodal")))
        .and_then(Value::as_bool);
    let explicit_tools = cap_obj
        .and_then(|c| c.get("tools").or_else(|| c.get("function_calling")))
        .and_then(Value::as_bool);

    let thinking = explicit_thinking.unwrap_or_else(|| {
        lower.contains("reason")
            || lower.contains("think")
            || lower.contains("r1")
            || lower.contains("o1")
            || lower.contains("o3")
            || lower.contains("o4")
            || lower.contains("glm-5")
            || lower.contains("glm-4.5")
            || lower.contains("claude-3-7")
            || lower.contains("claude-4")
            || lower.contains("claude-sonnet-4")
            || lower.contains("claude-opus-4")
            || lower.contains("gemini-2.5")
            || lower.contains("gemini-3")
            || lower.contains("gemini-4")
            || lower.contains("qwen3")
    });

    let vision = explicit_vision.unwrap_or_else(|| {
        lower.contains("vision")
            || lower.contains("vl")
            || lower.contains("4o")
            || lower.contains("gpt-4.1")
            || lower.contains("gpt-5")
            || lower.contains("gemini")
            || lower.contains("claude-3")
            || lower.contains("claude-4")
            || lower.contains("claude-sonnet")
            || lower.contains("claude-opus")
    });

    let tools = explicit_tools.unwrap_or_else(|| !lower.contains("embed") && !lower.contains("tts"));

    let _ = kind;
    ModelCapabilities {
        thinking,
        tools,
        vision,
        streaming: true,
    }
}

fn infer_context_window(id: &str) -> Option<u64> {
    let lower = id.to_ascii_lowercase();
    if lower.contains("gemini") || lower.contains("gpt-4.1") {
        Some(1_000_000)
    } else if lower.contains("claude") {
        Some(200_000)
    } else if lower.contains("glm")
        || lower.contains("deepseek")
        || lower.contains("qwen")
        || lower.contains("mistral")
        || lower.contains("gpt-4o")
        || lower.contains("gpt-5")
        || lower.contains("o1")
        || lower.contains("o3")
        || lower.contains("o4")
    {
        Some(128_000)
    } else {
        None
    }
}
