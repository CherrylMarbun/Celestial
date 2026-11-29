use crate::config::WebSearchStrategy;
use bytes::Bytes;
use serde::Serialize;
use serde_json::{Value, json};
use std::fmt::Write as _;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SearchHit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

#[must_use]
pub fn fallback_chain(primary: WebSearchStrategy) -> [WebSearchStrategy; 3] {
    match primary {
        WebSearchStrategy::Native => [
            WebSearchStrategy::Native,
            WebSearchStrategy::ExaMcp,
            WebSearchStrategy::ParallelMcp,
        ],
        WebSearchStrategy::ExaMcp => [
            WebSearchStrategy::ExaMcp,
            WebSearchStrategy::ParallelMcp,
            WebSearchStrategy::Native,
        ],
        WebSearchStrategy::ParallelMcp => [
            WebSearchStrategy::ParallelMcp,
            WebSearchStrategy::ExaMcp,
            WebSearchStrategy::Native,
        ],
    }
}

#[must_use]
pub fn extract_search_query(body: &Value) -> Option<String> {
    let inner = body
        .get("request")
        .filter(|v| v.is_object())
        .unwrap_or(body);
    let contents = inner.get("contents").and_then(Value::as_array)?;
    for turn in contents.iter().rev() {
        let role = turn.get("role").and_then(Value::as_str).unwrap_or("user");
        if role != "user" {
            continue;
        }
        let Some(parts) = turn.get("parts").and_then(Value::as_array) else {
            continue;
        };
        let mut combined = String::new();
        for p in parts {
            if let Some(t) = p.get("text").and_then(Value::as_str) {
                combined.push_str(t);
            }
        }
        let trimmed = combined.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(start) = trimmed.find("<USER_REQUEST>") {
            let after = &trimmed[start + "<USER_REQUEST>".len()..];
            if let Some(end) = after.find("</USER_REQUEST>") {
                let inner_q = after[..end].trim();
                if !inner_q.is_empty() {
                    return Some(inner_q.to_owned());
                }
            }
        }
        return Some(trimmed.to_owned());
    }
    None
}

fn parse_mcp_response_value(raw: &[u8]) -> Result<Value, String> {
    let text = String::from_utf8_lossy(raw);
    let trimmed = text.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return Ok(val);
    }
    for line in trimmed.lines() {
        let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(data) {
            return Ok(val);
        }
    }
    Err("unrecognized MCP search response format".to_owned())
}

fn extract_result_items(data: &Value) -> Vec<&Value> {
    if let Some(arr) = data.get("results").and_then(Value::as_array) {
        return arr.iter().collect();
    }
    if let Some(arr) = data
        .pointer("/result/structuredContent/results")
        .and_then(Value::as_array)
    {
        return arr.iter().collect();
    }
    Vec::new()
}

fn normalize_structured_hits(items: &[&Value]) -> Vec<SearchHit> {
    let mut hits = Vec::new();
    for item in items {
        let url = item
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if url.is_empty() {
            continue;
        }
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(url)
            .to_owned();

        let snippet = item
            .get("highlights")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(Value::as_str)
            .or_else(|| {
                item.get("excerpts")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(Value::as_str)
            })
            .or_else(|| item.get("text").and_then(Value::as_str))
            .or_else(|| item.get("snippet").and_then(Value::as_str))
            .unwrap_or("")
            .trim()
            .chars()
            .take(500)
            .collect();

        hits.push(SearchHit {
            title,
            url: url.to_owned(),
            snippet,
        });
    }
    hits
}

fn normalize_exa_text_blocks(data: &Value) -> Vec<SearchHit> {
    let mut hits = Vec::new();
    let Some(content) = data.pointer("/result/content").and_then(Value::as_array) else {
        return hits;
    };
    for part in content {
        let Some(text) = part.get("text").and_then(Value::as_str) else {
            continue;
        };
        if let Ok(parsed) = serde_json::from_str::<Value>(text)
            && let Some(arr) = parsed.get("results").and_then(Value::as_array)
        {
            let refs: Vec<&Value> = arr.iter().collect();
            let parsed_hits = normalize_structured_hits(&refs);
            if !parsed_hits.is_empty() {
                hits.extend(parsed_hits);
                continue;
            }
        }
        for block in text.split("\n\n---\n\n") {
            let mut title = String::new();
            let mut url = String::new();
            for line in block.lines() {
                let l = line.trim();
                if let Some(rest) = l.strip_prefix("Title:") {
                    title = rest.trim().to_owned();
                } else if let Some(rest) = l.strip_prefix("URL:") {
                    let candidate = rest.trim();
                    if candidate.starts_with("http://") || candidate.starts_with("https://") {
                        url = candidate.to_owned();
                    }
                }
            }
            if url.is_empty() {
                continue;
            }
            let snippet = block
                .split("Highlights:")
                .nth(1)
                .or_else(|| block.split("Text:").nth(1))
                .unwrap_or("")
                .trim()
                .chars()
                .take(500)
                .collect();
            hits.push(SearchHit {
                title: if title.is_empty() { url.clone() } else { title },
                url,
                snippet,
            });
        }
    }
    hits
}

#[must_use]
pub fn normalize_exa_hits(data: &Value, max_results: usize) -> Vec<SearchHit> {
    let direct = extract_result_items(data);
    let mut hits = if direct.is_empty() {
        normalize_exa_text_blocks(data)
    } else {
        normalize_structured_hits(&direct)
    };
    if hits.is_empty() {
        hits = normalize_exa_text_blocks(data);
    }
    hits.truncate(max_results);
    hits
}

#[must_use]
pub fn normalize_parallel_hits(data: &Value, max_results: usize) -> Vec<SearchHit> {
    let direct = extract_result_items(data);
    let mut hits = normalize_structured_hits(&direct);
    if hits.is_empty()
        && let Some(content) = data.pointer("/result/content").and_then(Value::as_array)
    {
        for part in content {
            if let Some(text) = part.get("text").and_then(Value::as_str)
                && let Ok(parsed) = serde_json::from_str::<Value>(text)
                && let Some(arr) = parsed.get("results").and_then(Value::as_array)
            {
                let refs: Vec<&Value> = arr.iter().collect();
                hits.extend(normalize_structured_hits(&refs));
            }
        }
    }
    hits.truncate(max_results);
    hits
}

pub async fn execute_public_mcp_search(
    client: &reqwest::Client,
    strategy: WebSearchStrategy,
    query: &str,
    max_results: usize,
) -> Result<Vec<SearchHit>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("search query cannot be empty".to_owned());
    }
    let limit = max_results.clamp(1, 15);

    let (url, payload) = match strategy {
        WebSearchStrategy::Native => {
            return Err("Native strategy passes through directly to Antigravity/Google.".to_owned());
        }
        WebSearchStrategy::ExaMcp => (
            "https://mcp.exa.ai/mcp?tools=web_search_exa",
            json!({
                "jsonrpc": "2.0",
                "id": "exa-search",
                "method": "tools/call",
                "params": {
                    "name": "web_search_exa",
                    "arguments": {
                        "query": trimmed,
                        "numResults": limit
                    }
                }
            }),
        ),
        WebSearchStrategy::ParallelMcp => (
            "https://search.parallel.ai/mcp",
            json!({
                "jsonrpc": "2.0",
                "id": "parallel-search",
                "method": "tools/call",
                "params": {
                    "name": "web_search",
                    "arguments": {
                        "objective": trimmed,
                        "search_queries": [trimmed]
                    }
                }
            }),
        ),
    };

    let resp = client
        .post(url)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("MCP search request failed: {e}"))?;

    let status = resp.status();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("failed reading MCP search body: {e}"))?;
    if !status.is_success() {
        let preview = String::from_utf8_lossy(&bytes);
        return Err(format!("MCP search HTTP {status}: {preview}"));
    }

    let val = parse_mcp_response_value(&bytes)?;
    if let Some(err_msg) = val.pointer("/error/message").and_then(Value::as_str) {
        return Err(format!("MCP server error: {err_msg}"));
    }

    let hits = match strategy {
        WebSearchStrategy::ExaMcp => normalize_exa_hits(&val, limit),
        WebSearchStrategy::ParallelMcp => normalize_parallel_hits(&val, limit),
        WebSearchStrategy::Native => Vec::new(),
    };
    Ok(hits)
}

#[must_use]
pub fn format_gemini_search_response(
    model: &str,
    query: &str,
    hits: &[SearchHit],
    is_stream: bool,
) -> (Bytes, String) {
    let mut text = format!("Search results for **\"{query}\"**:\n\n");
    let mut chunks = Vec::with_capacity(hits.len());

    for (idx, hit) in hits.iter().enumerate() {
        let num = idx + 1;
        let _ = writeln!(text, "[{num}] **{}**\n{}\n{}\n", hit.title, hit.snippet, hit.url);
        chunks.push(json!({
            "web": {
                "uri": hit.url,
                "title": hit.title
            }
        }));
    }

    if !hits.is_empty() {
        text.push_str("Sources:\n");
        for (idx, hit) in hits.iter().enumerate() {
            let num = idx + 1;
            let _ = writeln!(text, "[{num}] [{}]({})", hit.title, hit.url);
        }
    }

    let inner = json!({
        "candidates": [{
            "content": {
                "role": "model",
                "parts": [{ "text": text }]
            },
            "finishReason": "STOP",
            "index": 0,
            "groundingMetadata": {
                "webSearchQueries": [query],
                "groundingChunks": chunks
            }
        }],
        "modelVersion": model
    });

    if is_stream {
        let frame = format!("data: {}\r\n\r\n", json!({ "response": inner }));
        let bytes = Bytes::from(frame);
        (bytes, "text/event-stream; charset=utf-8".to_owned())
    } else {
        let vec = serde_json::to_vec(&json!({ "response": inner }))
            .unwrap_or_else(|_| b"{}".to_vec());
        (Bytes::from(vec), "application/json".to_owned())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_exa_text_blocks_and_query_extraction() {
        let req = json!({
            "request": {
                "contents": [
                    {
                        "role": "user",
                        "parts": [{ "text": "<USER_REQUEST>\nnegoro angin arti\n</USER_REQUEST>" }]
                    }
                ]
            }
        });
        assert_eq!(
            extract_search_query(&req).as_deref(),
            Some("negoro angin arti")
        );

        let exa_payload = json!({
            "jsonrpc": "2.0",
            "id": "exa-search",
            "result": {
                "content": [{
                    "type": "text",
                    "text": "Title: Negoro Angin - Denny Caknan\nURL: https://kumparan.com/negoro-angin\nHighlights: Lagu berbahasa Jawa yang berarti Negara Angin.\n\n---\n\nTitle: Makna Lagu\nURL: https://detik.com/makna\nHighlights: Merujuk pada Belanda."
                }]
            }
        });
        let hits = normalize_exa_hits(&exa_payload, 5);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].title, "Negoro Angin - Denny Caknan");
        assert_eq!(hits[0].url, "https://kumparan.com/negoro-angin");
        assert!(hits[0].snippet.contains("Negara Angin"));
        assert_eq!(hits[1].url, "https://detik.com/makna");
    }

    #[test]
    fn normalizes_parallel_structured_and_text_json() {
        let parallel_payload = json!({
            "jsonrpc": "2.0",
            "id": "parallel-search",
            "result": {
                "structuredContent": {
                    "results": [
                        {
                            "title": "Parallel Hit",
                            "url": "https://example.org/hit",
                            "excerpts": ["Relevant excerpt text"]
                        }
                    ]
                }
            }
        });
        let hits = normalize_parallel_hits(&parallel_payload, 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Parallel Hit");
        assert_eq!(hits[0].snippet, "Relevant excerpt text");
    }

    #[test]
    fn builds_ordered_fallback_chain_for_all_strategies() {
        assert_eq!(
            fallback_chain(WebSearchStrategy::Native),
            [
                WebSearchStrategy::Native,
                WebSearchStrategy::ExaMcp,
                WebSearchStrategy::ParallelMcp,
            ]
        );
        assert_eq!(
            fallback_chain(WebSearchStrategy::ExaMcp),
            [
                WebSearchStrategy::ExaMcp,
                WebSearchStrategy::ParallelMcp,
                WebSearchStrategy::Native,
            ]
        );
        assert_eq!(
            fallback_chain(WebSearchStrategy::ParallelMcp),
            [
                WebSearchStrategy::ParallelMcp,
                WebSearchStrategy::ExaMcp,
                WebSearchStrategy::Native,
            ]
        );
    }
}
