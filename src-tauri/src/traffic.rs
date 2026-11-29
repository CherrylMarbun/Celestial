use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use serde::Serialize;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_TRAFFIC_RECORDS: usize = 100;
const MAX_STAGE_BYTES: usize = 64 * 1024;

static NEXT_TRAFFIC_ID: AtomicU64 = AtomicU64::new(1);

#[must_use]
pub fn next_record_id() -> String {
    let seq = NEXT_TRAFFIC_ID.fetch_add(1, Ordering::Relaxed);
    format!("req-{seq}")
}

#[must_use]
pub fn now_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        % 86_400;
    let h = secs / 3_600;
    let m = (secs % 3_600) / 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02}Z")
}

#[derive(Debug, Clone, Serialize)]
pub struct TrafficRecord {
    pub id: String,
    pub timestamp: String,
    pub method: String,
    pub host: String,
    pub path: String,
    pub slot_raw: Option<String>,
    pub slot_family: Option<String>,
    pub target_provider: Option<String>,
    pub target_model: Option<String>,
    pub kind: String,
    pub status: u16,
    pub duration_ms: u64,
    pub req_bytes: usize,
    pub resp_bytes: usize,
    pub has_thinking: bool,
    pub in_tokens: Option<u64>,
    pub out_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub ttft_ms: Option<u64>,
    pub stage1_inbound_req: Option<String>,
    pub stage2_upstream_req: Option<String>,
    pub stage3_upstream_resp: Option<String>,
    pub stage4_outbound_resp: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Default)]
pub struct TrafficRing {
    inner: Arc<Mutex<VecDeque<TrafficRecord>>>,
}

impl TrafficRing {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, mut record: TrafficRecord) {
        record.stage1_inbound_req = record.stage1_inbound_req.map(cap_stage);
        record.stage2_upstream_req = record.stage2_upstream_req.map(cap_stage);
        record.stage3_upstream_resp = record.stage3_upstream_resp.map(cap_stage);
        record.stage4_outbound_resp = record.stage4_outbound_resp.map(cap_stage);

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_TRAFFIC_RECORDS {
            guard.pop_back();
        }
        guard.push_front(record);
    }

    #[must_use]
    pub fn list(&self) -> Vec<TrafficRecord> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    pub fn clear(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.clear();
        guard.shrink_to_fit();
    }
}

fn cap_stage(mut s: String) -> String {
    if s.len() > MAX_STAGE_BYTES {
        let mut end = MAX_STAGE_BYTES;
        while !s.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        s.truncate(end);
        s.shrink_to_fit();
        s.push_str("\n...[truncated at 64 KiB]");
    }
    s
}

#[must_use]
pub fn format_headers_raw(headers: &[(String, String)]) -> String {
    headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[must_use]
pub fn decompress_if_encoded<'a>(
    content_encoding: Option<&str>,
    bytes: &'a [u8],
) -> Cow<'a, [u8]> {
    if bytes.is_empty() {
        return Cow::Borrowed(bytes);
    }
    let enc = content_encoding.unwrap_or("").to_ascii_lowercase();
    let looks_gzip = enc.contains("gzip") || bytes.starts_with(&[0x1f, 0x8b]);
    if looks_gzip {
        let mut out = Vec::new();
        if GzDecoder::new(bytes).read_to_end(&mut out).is_ok() && !out.is_empty() {
            return Cow::Owned(out);
        }
    }
    if enc.contains("deflate") {
        let mut out = Vec::new();
        if ZlibDecoder::new(bytes).read_to_end(&mut out).is_ok() && !out.is_empty() {
            return Cow::Owned(out);
        }
        out.clear();
        if DeflateDecoder::new(bytes).read_to_end(&mut out).is_ok() && !out.is_empty() {
            return Cow::Owned(out);
        }
    }
    Cow::Borrowed(bytes)
}

#[must_use]
pub fn decode_body_readable(content_encoding: Option<&str>, bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let decoded = decompress_if_encoded(content_encoding, bytes);
    let text = String::from_utf8_lossy(&decoded);
    if let Ok(val) = serde_json::from_str::<Value>(text.trim())
        && let Ok(pretty) = serde_json::to_string_pretty(&val)
    {
        return pretty;
    }
    text.into_owned()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageStats {
    pub in_tokens: Option<u64>,
    pub out_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
}

impl UsageStats {
    pub fn merge(&mut self, other: Self) {
        if other.in_tokens.is_some() {
            self.in_tokens = Some(self.in_tokens.map_or(other.in_tokens.unwrap_or(0), |a| {
                a.max(other.in_tokens.unwrap_or(0))
            }));
        }
        if other.out_tokens.is_some() {
            self.out_tokens = Some(self.out_tokens.map_or(other.out_tokens.unwrap_or(0), |a| {
                a.max(other.out_tokens.unwrap_or(0))
            }));
        }
        if other.cached_tokens.is_some() {
            self.cached_tokens = Some(self.cached_tokens.map_or(other.cached_tokens.unwrap_or(0), |a| {
                a.max(other.cached_tokens.unwrap_or(0))
            }));
        }
    }
}

#[must_use]
pub fn extract_usage_from_value(val: &Value) -> UsageStats {
    if let Some(um) = val
        .pointer("/response/usageMetadata")
        .or_else(|| val.get("usageMetadata"))
    {
        return UsageStats {
            in_tokens: um.get("promptTokenCount").and_then(Value::as_u64),
            out_tokens: um.get("candidatesTokenCount").and_then(Value::as_u64),
            cached_tokens: um.get("cachedContentTokenCount").and_then(Value::as_u64),
        };
    }

    if let Some(usage) = val
        .pointer("/response/usage")
        .or_else(|| val.pointer("/message/usage"))
        .or_else(|| val.get("usage"))
    {
        let in_tok = usage
            .get("prompt_tokens")
            .or_else(|| usage.get("input_tokens"))
            .and_then(Value::as_u64);
        let out_tok = usage
            .get("completion_tokens")
            .or_else(|| usage.get("output_tokens"))
            .and_then(Value::as_u64);
        let cached = usage
            .pointer("/prompt_tokens_details/cached_tokens")
            .or_else(|| usage.pointer("/input_tokens_details/cached_tokens"))
            .or_else(|| usage.get("cache_read_input_tokens"))
            .and_then(Value::as_u64);
        return UsageStats {
            in_tokens: in_tok,
            out_tokens: out_tok,
            cached_tokens: cached,
        };
    }

    UsageStats::default()
}

#[must_use]
pub fn extract_usage_from_sse(raw: &str) -> UsageStats {
    let mut stats = UsageStats::default();
    for line in raw.lines() {
        let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(data) {
            stats.merge(extract_usage_from_value(&val));
        }
    }
    stats
}

#[must_use]
pub fn extract_usage_from_bytes(content_encoding: Option<&str>, bytes: &[u8]) -> UsageStats {
    if bytes.is_empty() {
        return UsageStats::default();
    }
    let decoded = decompress_if_encoded(content_encoding, bytes);
    let text = String::from_utf8_lossy(&decoded);
    if let Ok(val) = serde_json::from_str::<Value>(text.trim()) {
        return extract_usage_from_value(&val);
    }
    extract_usage_from_sse(&text)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    #[test]
    fn traffic_ring_preserves_headers_and_decodes_gzip_json() {
        let ring = TrafficRing::new();
        for i in 0..205 {
            ring.push(TrafficRecord {
                id: format!("id-{i}"),
                timestamp: now_hms(),
                method: "POST".to_owned(),
                host: "daily-cloudcode-pa.googleapis.com".to_owned(),
                path: "/v1internal:generateContent".to_owned(),
                slot_raw: Some("gemini-4-hydrogen-low".to_owned()),
                slot_family: Some("gemini-4-hydrogen".to_owned()),
                target_provider: Some("OpenAI".to_owned()),
                target_model: Some("zai-glm-5".to_owned()),
                kind: "mapped".to_owned(),
                status: 200,
                duration_ms: 10,
                req_bytes: 256,
                resp_bytes: 512,
                has_thinking: true,
                in_tokens: Some(1200),
                out_tokens: Some(75),
                cached_tokens: Some(400),
                ttft_ms: Some(150),
                stage1_inbound_req: Some("{}".to_owned()),
                stage2_upstream_req: None,
                stage3_upstream_resp: None,
                stage4_outbound_resp: None,
                error: None,
            });
        }
        let items = ring.list();
        assert_eq!(items.len(), MAX_TRAFFIC_RECORDS);
        assert_eq!(items[0].id, "id-204");

        let raw_hdrs = format_headers_raw(&[
            ("Authorization".to_owned(), "Bearer sk-visible-123".to_owned()),
            ("Content-Type".to_owned(), "application/json".to_owned()),
        ]);
        assert!(raw_hdrs.contains("Bearer sk-visible-123"));

        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(br#"{"hello":"world","n":1}"#).unwrap();
        let gz = enc.finish().unwrap();
        let readable = decode_body_readable(Some("gzip"), &gz);
        assert!(readable.contains("\"hello\": \"world\""), "readable={readable}");
    }

    #[test]
    fn extracts_usage_across_gemini_openai_responses_and_anthropic() {
        let gemini: Value = serde_json::from_str(
            r#"{"response":{"usageMetadata":{"promptTokenCount":92279,"candidatesTokenCount":75,"cachedContentTokenCount":45696}}}"#,
        )
        .unwrap();
        assert_eq!(
            extract_usage_from_value(&gemini),
            UsageStats {
                in_tokens: Some(92_279),
                out_tokens: Some(75),
                cached_tokens: Some(45_696),
            }
        );

        let openai: Value = serde_json::from_str(
            r#"{"usage":{"prompt_tokens":1000,"completion_tokens":42,"prompt_tokens_details":{"cached_tokens":300}}}"#,
        )
        .unwrap();
        assert_eq!(
            extract_usage_from_value(&openai),
            UsageStats {
                in_tokens: Some(1000),
                out_tokens: Some(42),
                cached_tokens: Some(300),
            }
        );

        let responses: Value = serde_json::from_str(
            r#"{"response":{"usage":{"input_tokens":500,"output_tokens":80,"input_tokens_details":{"cached_tokens":120}}}}"#,
        )
        .unwrap();
        assert_eq!(
            extract_usage_from_value(&responses),
            UsageStats {
                in_tokens: Some(500),
                out_tokens: Some(80),
                cached_tokens: Some(120),
            }
        );

        let anthropic_sse = "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":800,\"cache_read_input_tokens\":250}}}\n\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":99}}\n\n";
        assert_eq!(
            extract_usage_from_sse(anthropic_sse),
            UsageStats {
                in_tokens: Some(800),
                out_tokens: Some(99),
                cached_tokens: Some(250),
            }
        );
    }
}
