use crate::certs::MitmCertAuthority;
use crate::config::{AppConfig, ModelTarget, ProviderConfig, ProviderKind, WebSearchStrategy};
use crate::hosts::DEFAULT_MITM_HOSTS;
use crate::slots::{
    SlotCatalog, extract_antigravity_model, is_tab_autocomplete, is_web_search_or_sonar,
};
use crate::traffic::{
    TrafficRecord, TrafficRing, UsageStats, decode_body_readable, decompress_if_encoded,
    extract_usage_from_bytes, extract_usage_from_value, format_headers_raw, next_record_id,
    now_hms,
};
use crate::websearch::{
    execute_public_mcp_search, extract_search_query, fallback_chain, format_gemini_search_response,
};
use bytes::Bytes;
use futures_util::StreamExt;
use futures_util::stream;
use http::{HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, StreamBody, combinators::BoxBody};
use hyper::body::{Frame, Incoming};
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoServerBuilder;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio_rustls::TlsAcceptor;

type BoxMitmBody = BoxBody<Bytes, Infallible>;

#[derive(Clone)]
pub struct MitmRuntimeDeps {
    pub config: Arc<RwLock<AppConfig>>,
    pub slots: SlotCatalog,
    pub traffic: TrafficRing,
    pub ca_dir: PathBuf,
    pub app_handle: Option<AppHandle>,
}

pub struct MitmServerHandle {
    pub local_addr: SocketAddr,
    pub ipv6_bound: bool,
    shutdown: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl MitmServerHandle {
    pub async fn stop(self) {
        let _ = self.shutdown.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(2), self.task).await;
    }
}

fn empty_response(status: StatusCode, body: impl Into<Bytes>, content_type: &str) -> Response<BoxMitmBody> {
    let mut resp = Response::new(
        Full::new(body.into())
            .map_err(|never| match never {})
            .boxed(),
    );
    *resp.status_mut() = status;
    if let Ok(hv) = HeaderValue::from_str(content_type) {
        resp.headers_mut().insert(http::header::CONTENT_TYPE, hv);
    }
    resp
}

fn format_stage(headers: &[(String, String)], content_encoding: Option<&str>, body: &[u8]) -> String {
    let hdr_txt = format_headers_raw(headers);
    let body_txt = decode_body_readable(content_encoding, body);
    if hdr_txt.is_empty() {
        body_txt
    } else if body_txt.is_empty() {
        hdr_txt
    } else {
        format!("{hdr_txt}\n\n{body_txt}")
    }
}

fn is_public_routable_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !ip.is_broadcast()
}

fn is_public_routable_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_routable_ipv4(v4),
        IpAddr::V6(v6) => !v6.is_loopback() && !v6.is_unspecified() && !v6.is_multicast(),
    }
}

fn build_dns_a_query(host: &str, tx_id: u16) -> Option<Vec<u8>> {
    let clean = host.trim().trim_end_matches('.');
    if clean.is_empty() || clean.len() > 253 {
        return None;
    }
    let mut pkt = Vec::with_capacity(clean.len() + 18);
    pkt.extend_from_slice(&tx_id.to_be_bytes());
    pkt.extend_from_slice(&[0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    for label in clean.split('.') {
        let len = u8::try_from(label.len()).ok()?;
        if len == 0 || len > 63 {
            return None;
        }
        pkt.push(len);
        pkt.extend_from_slice(label.as_bytes());
    }
    pkt.push(0x00);
    pkt.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]);
    Some(pkt)
}

fn skip_dns_name(packet: &[u8], mut offset: usize) -> Option<usize> {
    for _ in 0..64 {
        let len = *packet.get(offset)?;
        if len == 0 {
            return Some(offset + 1);
        }
        if (len & 0xC0) == 0xC0 {
            let _ = packet.get(offset + 1)?;
            return Some(offset + 2);
        }
        if len > 63 {
            return None;
        }
        offset = offset.checked_add(1 + usize::from(len))?;
        if offset > packet.len() {
            return None;
        }
    }
    None
}

fn parse_dns_a_response(packet: &[u8], expected_tx_id: u16) -> Vec<IpAddr> {
    if packet.len() < 12
        || u16::from_be_bytes([packet[0], packet[1]]) != expected_tx_id
        || (packet[2] & 0x80) == 0
        || (packet[3] & 0x0F) != 0
    {
        return Vec::new();
    }
    let qd_count = usize::from(u16::from_be_bytes([packet[4], packet[5]]));
    let an_count = usize::from(u16::from_be_bytes([packet[6], packet[7]]));
    let mut offset = 12usize;
    for _ in 0..qd_count {
        let Some(next) = skip_dns_name(packet, offset) else {
            return Vec::new();
        };
        if next + 4 > packet.len() {
            return Vec::new();
        }
        offset = next + 4;
    }
    let mut addrs = Vec::new();
    for _ in 0..an_count {
        let Some(next) = skip_dns_name(packet, offset) else {
            break;
        };
        if next + 10 > packet.len() {
            break;
        }
        let rr_type = u16::from_be_bytes([packet[next], packet[next + 1]]);
        let rr_class = u16::from_be_bytes([packet[next + 2], packet[next + 3]]);
        let rd_len = usize::from(u16::from_be_bytes([packet[next + 8], packet[next + 9]]));
        let rdata_start = next + 10;
        let Some(rdata_end) = rdata_start.checked_add(rd_len) else {
            break;
        };
        if rdata_end > packet.len() {
            break;
        }
        if rr_type == 1 && rr_class == 1 && rd_len == 4 {
            let v4 = Ipv4Addr::new(
                packet[rdata_start],
                packet[rdata_start + 1],
                packet[rdata_start + 2],
                packet[rdata_start + 3],
            );
            if is_public_routable_ipv4(v4) {
                addrs.push(IpAddr::V4(v4));
            }
        }
        offset = rdata_end;
    }
    addrs
}

pub(crate) async fn resolve_public_ipv4(host: &str) -> Option<IpAddr> {
    // Tier 1: Direct UDP DNS A query bypassing hosts file across three public resolvers.
    if let Some(query) = build_dns_a_query(host, 0xCE1E)
        && let Ok(sock) = tokio::net::UdpSocket::bind("0.0.0.0:0").await
    {
        let mut buf = [0u8; 512];
        for server in ["8.8.8.8:53", "1.1.1.1:53", "9.9.9.9:53"] {
            if let Ok(addr) = server.parse::<SocketAddr>()
                && sock.send_to(&query, addr).await.is_ok()
                && let Ok(Ok((n, _))) =
                    tokio::time::timeout(Duration::from_millis(800), sock.recv_from(&mut buf)).await
                && let Some(ip) = parse_dns_a_response(&buf[..n], 0xCE1E).into_iter().next()
            {
                return Some(ip);
            }
        }
    }

    // Tier 2: DoH JSON fallback.
    if let Ok(doh_client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
    {
        for url in [
            format!("https://8.8.8.8/resolve?name={host}&type=A"),
            format!("https://1.1.1.1/dns-query?name={host}&type=A"),
        ] {
            if let Ok(resp) = doh_client
                .get(&url)
                .header("accept", "application/dns-json")
                .send()
                .await
                && let Ok(val) = resp.json::<Value>().await
                && let Some(answers) = val.get("Answer").and_then(Value::as_array)
            {
                for ans in answers {
                    if ans.get("type").and_then(Value::as_u64) == Some(1)
                        && let Some(ip_str) = ans.get("data").and_then(Value::as_str)
                        && let Ok(ip) = ip_str.parse::<IpAddr>()
                        && is_public_routable_ip(ip)
                    {
                        return Some(ip);
                    }
                }
            }
        }
    }

    // Tier 3: OS resolver fallback (valid when hosts is not yet redirected).
    if let Ok(Ok(addrs)) = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::net::lookup_host((host, 443)),
    )
    .await
    {
        for sa in addrs {
            if is_public_routable_ip(sa.ip()) {
                return Some(sa.ip());
            }
        }
    }

    None
}

async fn resolve_real_upstream_ips() -> Result<HashMap<String, IpAddr>, String> {
    let mut map = HashMap::new();
    for host in DEFAULT_MITM_HOSTS {
        let Some(ip) = resolve_public_ipv4(host).await else {
            return Err(format!(
                "failed resolving real upstream IP for {host} (UDP DNS 8.8.8.8/1.1.1.1/9.9.9.9 and DoH all failed; refusing unpinned passthrough that would self-loop)"
            ));
        };
        map.insert((*host).to_owned(), ip);
    }
    Ok(map)
}

fn build_passthrough_client(resolved: &HashMap<String, IpAddr>) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .use_rustls_tls();
    for (host, ip) in resolved {
        builder = builder.resolve(host, SocketAddr::new(*ip, 443));
    }
    builder
        .build()
        .map_err(|e| format!("failed building passthrough HTTP client: {e}"))
}

pub async fn spawn_mitm_server(
    deps: MitmRuntimeDeps,
    port: u16,
) -> Result<MitmServerHandle, String> {
    let ca = MitmCertAuthority::load_or_generate(&deps.ca_dir)?;
    let tls_cfg = ca.build_server_config()?;
    let acceptor = TlsAcceptor::from(tls_cfg);

    let resolved_ips = resolve_real_upstream_ips().await?;
    let passthrough_client = build_passthrough_client(&resolved_ips)?;
    let upstream_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .use_rustls_tls()
        .build()
        .map_err(|e| format!("failed building upstream HTTP client: {e}"))?;

    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let listener = TcpListener::bind(bind_addr).await.map_err(|e| {
        format!("failed binding MITM TLS listener on {bind_addr}: {e} (check port 443 is free / close other MITM apps)")
    })?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("failed reading MITM local_addr: {e}"))?;
    let v6_addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), local_addr.port());
    let listener_v6 = if port != 0 {
        match TcpListener::bind(v6_addr).await {
            Ok(l) => Some(l),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied
                ) =>
            {
                return Err(format!(
                    "failed binding IPv6 MITM listener on {v6_addr}: {e} (check port {port} is free / close other MITM apps)"
                ));
            }
            Err(_) => None,
        }
    } else {
        None
    };
    let ipv6_bound = listener_v6.is_some();

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

    let spawn_tls_conn = |tcp: tokio::net::TcpStream,
                          acceptor: TlsAcceptor,
                          deps: MitmRuntimeDeps,
                          pt_client: reqwest::Client,
                          up_client: reqwest::Client,
                          mut conn_shutdown: watch::Receiver<bool>| {
        let _ = tcp.set_nodelay(true);
        tokio::spawn(async move {
            let Ok(tls_stream) = acceptor.accept(tcp).await else {
                return;
            };
            let sni = tls_stream
                .get_ref()
                .1
                .server_name()
                .unwrap_or("daily-cloudcode-pa.googleapis.com")
                .to_owned();
            let svc = service_fn(move |req: Request<Incoming>| {
                let deps = deps.clone();
                let pt_client = pt_client.clone();
                let up_client = up_client.clone();
                let sni_host = sni.clone();
                async move {
                    Ok::<_, Infallible>(
                        handle_mitm_http(req, deps, pt_client, up_client, sni_host).await,
                    )
                }
            });
            let io = TokioIo::new(tls_stream);
            let builder = AutoServerBuilder::new(TokioExecutor::new());
            tokio::select! {
                _ = conn_shutdown.changed() => {}
                _ = builder.serve_connection(io, svc) => {}
            }
        });
    };

    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    let Ok((tcp, _peer)) = accepted else {
                        break;
                    };
                    spawn_tls_conn(
                        tcp,
                        acceptor.clone(),
                        deps.clone(),
                        passthrough_client.clone(),
                        upstream_client.clone(),
                        shutdown_rx.clone(),
                    );
                }
                accepted_v6 = async {
                    match listener_v6.as_ref() {
                        Some(l) => l.accept().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if let Ok((tcp, _peer)) = accepted_v6 {
                        spawn_tls_conn(
                            tcp,
                            acceptor.clone(),
                            deps.clone(),
                            passthrough_client.clone(),
                            upstream_client.clone(),
                            shutdown_rx.clone(),
                        );
                    }
                }
            }
        }
    });

    Ok(MitmServerHandle {
        local_addr,
        ipv6_bound,
        shutdown: shutdown_tx,
        task,
    })
}

fn is_generation_path(path_q: &str) -> bool {
    let p = path_q.split('?').next().unwrap_or(path_q);
    p.contains(":generateContent") || p.contains(":streamGenerateContent")
}

fn collect_header_pairs(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .filter_map(|(k, v)| {
            v.to_str()
                .ok()
                .map(|val| (k.as_str().to_owned(), val.to_owned()))
        })
        .collect()
}

fn record_and_emit(deps: &MitmRuntimeDeps, record: TrafficRecord) {
    deps.traffic.push(record.clone());
    if let Some(ref handle) = deps.app_handle {
        let _ = handle.emit("traffic-event", &record);
    }
}

fn emit_quota_update(deps: &MitmRuntimeDeps) {
    if let Some(ref handle) = deps.app_handle {
        let _ = handle.emit("quota-updated", deps.slots.get_quota());
    }
}

fn feed_sse_usage(line_buf: &mut String, chunk: &[u8], usage: &mut UsageStats) {
    line_buf.push_str(&String::from_utf8_lossy(chunk));
    while let Some(nl) = line_buf.find('\n') {
        let line = line_buf[..nl].trim().to_owned();
        line_buf.drain(..=nl);
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(data) {
            usage.merge(extract_usage_from_value(&val));
        }
    }
}

async fn handle_mitm_http(
    req: Request<Incoming>,
    deps: MitmRuntimeDeps,
    pt_client: reqwest::Client,
    up_client: reqwest::Client,
    sni_host: String,
) -> Response<BoxMitmBody> {
    let started = Instant::now();
    let method = req.method().clone();
    let path_q = req
        .uri()
        .path_and_query()
        .map_or_else(|| "/".to_owned(), |pq| pq.as_str().to_owned());
    let inbound_host = req
        .headers()
        .get(http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.split(':').next())
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .unwrap_or(&sni_host)
        .to_owned();
    let req_headers = req.headers().clone();
    let req_hdr_pairs = collect_header_pairs(&req_headers);
    if inbound_host.contains("cloudcode-pa.googleapis.com")
        && let Some(auth_val) = req_headers
            .get(http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
        && let Some(tok) = auth_val
            .strip_prefix("Bearer ")
            .or_else(|| auth_val.strip_prefix("bearer "))
    {
        deps.slots.set_auth_token(tok);
    }

    let Ok(collected) = http_body_util::Limited::new(req.into_body(), 16 * 1024 * 1024)
        .collect()
        .await
    else {
        return empty_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            br#"{"error":{"message":"request body limit exceeded"}}"#.as_slice(),
            "application/json",
        );
    };
    let req_bytes = collected.to_bytes();
    let req_encoding = req_headers
        .get(http::header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    let decoded_req = decompress_if_encoded(req_encoding.as_deref(), &req_bytes);
    let body_val = serde_json::from_slice::<Value>(&decoded_req).ok();
    let slot_raw = body_val
        .as_ref()
        .and_then(|v| extract_antigravity_model(&path_q, v));

    if method == Method::POST
        && is_generation_path(&path_q)
        && slot_raw
            .as_deref()
            .is_some_and(|r| deps.slots.is_unresolved_placeholder(r))
    {
        deps.slots.ensure_aliases_hydrated().await;
    }

    let (capture_full, web_search_strategy, search_ctx, resolved_target) = {
        let cfg = deps.config.read().unwrap_or_else(|e| e.into_inner());
        let is_tab = body_val
            .as_ref()
            .zip(slot_raw.as_deref())
            .is_some_and(|(v, m)| is_tab_autocomplete(m, v));
        let is_web_search = body_val
            .as_ref()
            .zip(slot_raw.as_deref())
            .is_some_and(|(v, m)| is_web_search_or_sonar(m, v));

        let resolved_slot = if !is_tab {
            slot_raw
                .as_deref()
                .map(|raw| (raw, deps.slots.resolve_target(raw, &cfg.mappings)))
        } else {
            None
        };

        let sonar_explicitly_mapped = resolved_slot
            .as_ref()
            .is_some_and(|(_, (family, target))| {
                family == "gemini-4-hydrogen-sonar"
                    && target.is_some()
                    && cfg.mappings.contains_key("gemini-4-hydrogen-sonar")
            });

        let search_ctx = if method == Method::POST
            && is_generation_path(&path_q)
            && is_web_search
            && !sonar_explicitly_mapped
        {
            body_val.clone().map(|v| (slot_raw.clone(), v))
        } else {
            None
        };

        let resolved = if method == Method::POST
            && is_generation_path(&path_q)
            && !is_tab
            && search_ctx.is_none()
        {
            resolved_slot.and_then(|(raw, (family, target_opt))| {
                let target = target_opt?;
                let provider = cfg
                    .providers
                    .iter()
                    .find(|p| p.id == target.provider_id && p.enabled)?
                    .clone();
                Some((raw.to_owned(), family, target, provider, body_val?))
            })
        } else {
            None
        };
        (cfg.capture_full, cfg.web_search_strategy, search_ctx, resolved)
    };

    if resolved_target.is_none()
        && let Some((sr_raw, sr_body)) = search_ctx
    {
        let chain = fallback_chain(web_search_strategy);
        let is_stream = path_q
            .split('?')
            .next()
            .unwrap_or(&path_q)
            .contains(":streamGenerateContent");
        let query_opt = extract_search_query(&sr_body);

        for (idx, step) in chain.into_iter().enumerate() {
            let is_last = idx + 1 == chain.len();
            match step {
                WebSearchStrategy::Native => {
                    if let Ok(resp) = try_forward_passthrough(
                        &deps,
                        &pt_client,
                        method.clone(),
                        &inbound_host,
                        &path_q,
                        req_headers.clone(),
                        &req_hdr_pairs,
                        req_encoding.as_deref(),
                        req_bytes.clone(),
                        capture_full,
                        started,
                        !is_last,
                    )
                    .await
                    {
                        return resp;
                    }
                }
                WebSearchStrategy::ExaMcp | WebSearchStrategy::ParallelMcp => {
                    let Some(ref query) = query_opt else {
                        continue;
                    };
                    if let Ok(hits) = execute_public_mcp_search(&up_client, step, query, 6).await
                        && !hits.is_empty()
                    {
                        let model_label =
                            sr_raw.as_deref().unwrap_or("gemini-4-hydrogen-sonar");
                        let (out_bytes, ct) =
                            format_gemini_search_response(model_label, query, &hits, is_stream);
                        let provider_label = if idx == 0 {
                            match step {
                                WebSearchStrategy::ExaMcp => "Exa Public MCP",
                                WebSearchStrategy::ParallelMcp => "Parallel Public MCP",
                                WebSearchStrategy::Native => "Google",
                            }
                        } else {
                            match step {
                                WebSearchStrategy::ExaMcp => "Exa Public MCP (fallback)",
                                WebSearchStrategy::ParallelMcp => {
                                    "Parallel Public MCP (fallback)"
                                }
                                WebSearchStrategy::Native => "Google",
                            }
                        };
                        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0);
                        let resp_len = out_bytes.len();
                        let stage1 = capture_full
                            .then(|| format_stage(&req_hdr_pairs, req_encoding.as_deref(), &req_bytes));
                        let stage2 = capture_full.then(|| {
                            json!({
                                "strategy": provider_label,
                                "primary": web_search_strategy,
                                "query": query,
                                "max_results": 6
                            })
                            .to_string()
                        });
                        let stage3 = capture_full.then(|| {
                            serde_json::to_string_pretty(&hits)
                                .unwrap_or_else(|_| "[]".to_owned())
                        });
                        let stage4 =
                            capture_full.then(|| decode_body_readable(None, &out_bytes));
                        record_and_emit(
                            &deps,
                            TrafficRecord {
                                id: next_record_id(),
                                timestamp: now_hms(),
                                method: "POST".to_owned(),
                                host: inbound_host.clone(),
                                path: path_q.clone(),
                                slot_raw: sr_raw.clone(),
                                slot_family: sr_raw
                                    .as_deref()
                                    .map(|s| deps.slots.resolve_family(s)),
                                target_provider: Some(provider_label.to_owned()),
                                target_model: Some("web_search".to_owned()),
                                kind: "mapped".to_owned(),
                                status: 200,
                                duration_ms,
                                req_bytes: req_bytes.len(),
                                resp_bytes: resp_len,
                                has_thinking: false,
                                in_tokens: None,
                                out_tokens: None,
                                cached_tokens: None,
                                ttft_ms: Some(duration_ms),
                                stage1_inbound_req: stage1,
                                stage2_upstream_req: stage2,
                                stage3_upstream_resp: stage3,
                                stage4_outbound_resp: stage4,
                                error: None,
                            },
                        );
                        return empty_response(StatusCode::OK, out_bytes, &ct);
                    }
                }
            }
        }
    }

    let Some((slot_raw, slot_family, target, provider, body_val)) = resolved_target else {
        return forward_passthrough(
            &deps,
            &pt_client,
            method,
            &inbound_host,
            &path_q,
            req_headers,
            &req_hdr_pairs,
            req_encoding.as_deref(),
            req_bytes,
            capture_full,
            started,
        )
        .await;
    };

    dispatch_mapped(
        &deps,
        &up_client,
        &path_q,
        &inbound_host,
        &req_hdr_pairs,
        req_encoding.as_deref(),
        &req_bytes,
        &slot_raw,
        &slot_family,
        &target,
        &provider,
        &body_val,
        capture_full,
        started,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn forward_passthrough(
    deps: &MitmRuntimeDeps,
    client: &reqwest::Client,
    method: Method,
    inbound_host: &str,
    path_q: &str,
    headers: HeaderMap,
    req_hdr_pairs: &[(String, String)],
    req_encoding: Option<&str>,
    body: Bytes,
    capture_full: bool,
    started: Instant,
) -> Response<BoxMitmBody> {
    match try_forward_passthrough(
        deps,
        client,
        method,
        inbound_host,
        path_q,
        headers,
        req_hdr_pairs,
        req_encoding,
        body,
        capture_full,
        started,
        false,
    )
    .await
    {
        Ok(resp) => resp,
        Err(()) => empty_response(
            StatusCode::BAD_GATEWAY,
            br#"{"error":{"message":"passthrough failed"}}"#.as_slice(),
            "application/json",
        ),
    }
}

#[allow(clippy::too_many_arguments)]
async fn try_forward_passthrough(
    deps: &MitmRuntimeDeps,
    client: &reqwest::Client,
    method: Method,
    inbound_host: &str,
    path_q: &str,
    mut headers: HeaderMap,
    req_hdr_pairs: &[(String, String)],
    req_encoding: Option<&str>,
    body: Bytes,
    capture_full: bool,
    started: Instant,
    abort_on_error: bool,
) -> Result<Response<BoxMitmBody>, ()> {
    let req_len = body.len();
    let url = format!("https://{inbound_host}{path_q}");
    headers.remove(http::header::HOST);
    headers.remove(http::header::CONTENT_LENGTH);
    headers.remove(http::header::CONNECTION);
    headers.remove(http::header::TRANSFER_ENCODING);
    headers.remove(http::header::ACCEPT_ENCODING);
    headers.insert(
        http::header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    if let Ok(hv) = HeaderValue::from_str(inbound_host) {
        headers.insert(http::header::HOST, hv);
    }

    let decoded_req = decompress_if_encoded(req_encoding, &body);
    let slot_raw = serde_json::from_slice::<Value>(&decoded_req)
        .ok()
        .and_then(|v| extract_antigravity_model(path_q, &v));
    let slot_family = slot_raw
        .as_deref()
        .map(|s| deps.slots.resolve_family(s));

    let req_method = reqwest::Method::from_bytes(method.as_str().as_bytes())
        .unwrap_or(reqwest::Method::POST);
    let mut rb = client.request(req_method, &url);
    for (k, v) in &headers {
        if let Ok(name) = reqwest::header::HeaderName::from_bytes(k.as_str().as_bytes())
            && let Ok(val) = reqwest::header::HeaderValue::from_bytes(v.as_bytes())
        {
            rb = rb.header(name, val);
        }
    }
    if !body.is_empty() {
        rb = rb.body(body.to_vec());
    }

    let upstream = match rb.send().await {
        Ok(r) => r,
        Err(e) => {
            if abort_on_error {
                return Err(());
            }
            let err_msg = format!("passthrough error to {url}: {e}");
            record_and_emit(
                deps,
                TrafficRecord {
                    id: next_record_id(),
                    timestamp: now_hms(),
                    method: method.as_str().to_owned(),
                    host: inbound_host.to_owned(),
                    path: path_q.to_owned(),
                    slot_raw,
                    slot_family,
                    target_provider: None,
                    target_model: None,
                    kind: "passthrough".to_owned(),
                    status: 502,
                    duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                    req_bytes: req_len,
                    resp_bytes: 0,
                    has_thinking: false,
                    in_tokens: None,
                    out_tokens: None,
                    cached_tokens: None,
                    ttft_ms: None,
                    stage1_inbound_req: capture_full
                        .then(|| format_stage(req_hdr_pairs, req_encoding, &body)),
                    stage2_upstream_req: None,
                    stage3_upstream_resp: None,
                    stage4_outbound_resp: None,
                    error: Some(err_msg.clone()),
                },
            );
            return Ok(empty_response(
                StatusCode::BAD_GATEWAY,
                json!({ "error": { "message": err_msg } }).to_string(),
                "application/json",
            ));
        }
    };

    if abort_on_error && !upstream.status().is_success() {
        return Err(());
    }

    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
    let resp_encoding = upstream
        .headers()
        .get(reqwest::header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let mut resp_headers = HeaderMap::new();
    for (k, v) in upstream.headers() {
        if matches!(
            k.as_str().to_ascii_lowercase().as_str(),
            "connection" | "transfer-encoding" | "content-length"
        ) {
            continue;
        }
        if let Ok(hk) = http::header::HeaderName::from_bytes(k.as_str().as_bytes())
            && let Ok(hv) = HeaderValue::from_bytes(v.as_bytes())
        {
            resp_headers.insert(hk, hv);
        }
    }

    let is_sse = upstream
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.contains("text/event-stream"));

    if !is_sse {
        let Ok(raw_body) = upstream.bytes().await else {
            if abort_on_error {
                return Err(());
            }
            return Ok(empty_response(
                StatusCode::BAD_GATEWAY,
                br#"{"error":{"message":"failed reading passthrough response"}}"#.as_slice(),
                "application/json",
            ));
        };
        let resp_len = raw_body.len();
        if path_q.contains(":fetchAvailableModels") {
            let decoded_models = decompress_if_encoded(resp_encoding.as_deref(), &raw_body);
            if deps.slots.harvest_from_fetch_available_models(&decoded_models) > 0 {
                emit_quota_update(deps);
            }
        } else if path_q.contains(":retrieveUserQuotaSummary") {
            let decoded_quota = decompress_if_encoded(resp_encoding.as_deref(), &raw_body);
            if deps.slots.harvest_from_quota_summary(&decoded_quota) {
                emit_quota_update(deps);
            }
        }
        let readable_resp =
            capture_full.then(|| decode_body_readable(resp_encoding.as_deref(), &raw_body));
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0);
        let is_gen = is_generation_path(path_q);
        let usage = if is_gen {
            extract_usage_from_bytes(resp_encoding.as_deref(), &raw_body)
        } else {
            UsageStats::default()
        };
        record_and_emit(
            deps,
            TrafficRecord {
                id: next_record_id(),
                timestamp: now_hms(),
                method: method.as_str().to_owned(),
                host: inbound_host.to_owned(),
                path: path_q.to_owned(),
                slot_raw,
                slot_family,
                target_provider: None,
                target_model: None,
                kind: "passthrough".to_owned(),
                status: status.as_u16(),
                duration_ms,
                req_bytes: req_len,
                resp_bytes: resp_len,
                has_thinking: false,
                in_tokens: usage.in_tokens,
                out_tokens: usage.out_tokens,
                cached_tokens: usage.cached_tokens,
                ttft_ms: is_gen.then_some(duration_ms),
                stage1_inbound_req: capture_full
                    .then(|| format_stage(req_hdr_pairs, req_encoding, &body)),
                stage2_upstream_req: capture_full.then(|| {
                    format!(
                        "PASSTHROUGH {method} {url}\n\n{}",
                        decode_body_readable(req_encoding, &body)
                    )
                }),
                stage3_upstream_resp: readable_resp.clone(),
                stage4_outbound_resp: readable_resp,
                error: None,
            },
        );
        let mut resp = Response::new(
            Full::new(raw_body)
                .map_err(|never| match never {})
                .boxed(),
        );
        *resp.status_mut() = status;
        *resp.headers_mut() = resp_headers;
        return Ok(resp);
    }

    let deps_clone = deps.clone();
    let method_str = method.as_str().to_owned();
    let host_str = inbound_host.to_owned();
    let path_str = path_q.to_owned();
    let stage1 = capture_full.then(|| format_stage(req_hdr_pairs, req_encoding, &body));
    let stage2 = capture_full.then(|| {
        format!(
            "PASSTHROUGH SSE {method} {url}\n\n{}",
            decode_body_readable(req_encoding, &body)
        )
    });

    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let mut byte_stream = upstream.bytes_stream();
    tokio::spawn(async move {
        let mut captured = Vec::new();
        let mut resp_bytes = 0usize;
        let mut ttft_ms: Option<u64> = None;
        let mut line_buf = String::new();
        let mut usage = UsageStats::default();
        while let Some(chunk_res) = byte_stream.next().await {
            let Ok(chunk) = chunk_res else {
                break;
            };
            if ttft_ms.is_none() {
                ttft_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(0));
            }
            resp_bytes += chunk.len();
            feed_sse_usage(&mut line_buf, &chunk, &mut usage);
            if capture_full && captured.len() < 128 * 1024 {
                captured.extend_from_slice(&chunk);
            }
            if tx.send(chunk).await.is_err() {
                break;
            }
        }
        let body_text =
            capture_full.then(|| decode_body_readable(resp_encoding.as_deref(), &captured));
        record_and_emit(
            &deps_clone,
            TrafficRecord {
                id: next_record_id(),
                timestamp: now_hms(),
                method: method_str,
                host: host_str,
                path: path_str,
                slot_raw,
                slot_family,
                target_provider: None,
                target_model: None,
                kind: "passthrough".to_owned(),
                status: status.as_u16(),
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                req_bytes: req_len,
                resp_bytes,
                has_thinking: false,
                in_tokens: usage.in_tokens,
                out_tokens: usage.out_tokens,
                cached_tokens: usage.cached_tokens,
                ttft_ms,
                stage1_inbound_req: stage1,
                stage2_upstream_req: stage2,
                stage3_upstream_resp: body_text.clone(),
                stage4_outbound_resp: body_text,
                error: None,
            },
        );
    });

    let stream_out = stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|b| (Ok::<_, Infallible>(Frame::data(b)), rx))
    });
    let mut resp = Response::new(BodyExt::boxed(StreamBody::new(stream_out)));
    *resp.status_mut() = status;
    *resp.headers_mut() = resp_headers;
    Ok(resp)
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_mapped(
    deps: &MitmRuntimeDeps,
    client: &reqwest::Client,
    path_q: &str,
    inbound_host: &str,
    req_hdr_pairs: &[(String, String)],
    req_encoding: Option<&str>,
    raw_req_bytes: &[u8],
    slot_raw: &str,
    slot_family: &str,
    target: &ModelTarget,
    provider: &ProviderConfig,
    body_val: &Value,
    capture_full: bool,
    started: Instant,
) -> Response<BoxMitmBody> {
    let is_stream = path_q
        .split('?')
        .next()
        .unwrap_or(path_q)
        .contains(":streamGenerateContent");
    let inner_body = body_val
        .get("request")
        .filter(|v| v.is_object())
        .unwrap_or(body_val);

    let base = provider.base_url.trim_end_matches('/');
    let stage1 = capture_full.then(|| format_stage(req_hdr_pairs, req_encoding, raw_req_bytes));
    let req_bytes = raw_req_bytes.len();
    let has_thinking = extract_thinking_effort(inner_body).is_some();

    match provider.kind {
        ProviderKind::Gemini => {
            dispatch_gemini_wire(
                deps,
                client,
                path_q,
                inbound_host,
                slot_raw,
                slot_family,
                target,
                provider,
                inner_body,
                base,
                is_stream,
                stage1,
                capture_full,
                req_bytes,
                has_thinking,
                started,
            )
            .await
        }
        ProviderKind::OpenAi => {
            dispatch_openai_wire(
                deps,
                client,
                path_q,
                inbound_host,
                slot_raw,
                slot_family,
                target,
                provider,
                inner_body,
                base,
                is_stream,
                stage1,
                capture_full,
                req_bytes,
                has_thinking,
                started,
            )
            .await
        }
        ProviderKind::OpenAiResponses => {
            dispatch_openai_responses_wire(
                deps,
                client,
                path_q,
                inbound_host,
                slot_raw,
                slot_family,
                target,
                provider,
                inner_body,
                base,
                is_stream,
                stage1,
                capture_full,
                req_bytes,
                has_thinking,
                started,
            )
            .await
        }
        ProviderKind::Anthropic => {
            dispatch_anthropic_wire(
                deps,
                client,
                path_q,
                inbound_host,
                slot_raw,
                slot_family,
                target,
                provider,
                inner_body,
                base,
                is_stream,
                stage1,
                capture_full,
                req_bytes,
                has_thinking,
                started,
            )
            .await
        }
    }
}

fn wrap_v1internal_sse_data(data_line: &str) -> String {
    match serde_json::from_str::<Value>(data_line) {
        Ok(val) if val.get("response").is_some() || val.get("error").is_some() => {
            format!("data: {val}\r\n\r\n")
        }
        Ok(val) => format!("data: {}\r\n\r\n", json!({ "response": val })),
        Err(_) => format!("data: {data_line}\r\n\r\n"),
    }
}

fn gemini_part_frame(model: &str, text: &str, thought: bool) -> String {
    let mut part = json!({ "text": text });
    if thought
        && let Some(obj) = part.as_object_mut()
    {
        obj.insert("thought".to_owned(), Value::Bool(true));
    }
    let inner = json!({
        "candidates": [{
            "content": { "role": "model", "parts": [part] },
            "index": 0
        }],
        "modelVersion": model
    });
    format!("data: {}\r\n\r\n", json!({ "response": inner }))
}

fn gemini_finish_frame(model: &str, reason: &str) -> String {
    let inner = json!({
        "candidates": [{
            "finishReason": reason,
            "index": 0
        }],
        "modelVersion": model
    });
    format!("data: {}\r\n\r\n", json!({ "response": inner }))
}

fn gemini_tool_call_frame(model: &str, name: &str, args: Value) -> String {
    let inner = json!({
        "candidates": [{
            "content": {
                "role": "model",
                "parts": [{
                    "functionCall": {
                        "name": name,
                        "args": args
                    }
                }]
            },
            "index": 0
        }],
        "modelVersion": model
    });
    format!("data: {}\r\n\r\n", json!({ "response": inner }))
}

fn parse_args_value(raw: &str) -> Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return json!({});
    }
    serde_json::from_str::<Value>(trimmed).unwrap_or_else(|_| json!({}))
}

fn normalize_gemini_schema(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                if k == "type"
                    && let Some(s) = v.as_str()
                {
                    out.insert(k.clone(), Value::String(s.to_ascii_lowercase()));
                } else {
                    out.insert(k.clone(), normalize_gemini_schema(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(normalize_gemini_schema).collect()),
        other => other.clone(),
    }
}

fn extract_thinking_effort(inner: &Value) -> Option<&'static str> {
    let cfg = inner.pointer("/generationConfig/thinkingConfig")?;
    if let Some(level) = cfg.get("thinkingLevel").and_then(Value::as_str) {
        return match level.trim().to_ascii_uppercase().as_str() {
            "MINIMAL" | "LOW" => Some("low"),
            "MEDIUM" => Some("medium"),
            "HIGH" | "XHIGH" => Some("high"),
            _ => None,
        };
    }
    if cfg.get("includeThoughts").and_then(Value::as_bool) == Some(true) {
        return Some("medium");
    }
    None
}

fn collect_function_declarations(inner: &Value) -> Vec<(String, Option<String>, Value)> {
    let mut out = Vec::new();
    let Some(tools) = inner.get("tools").and_then(Value::as_array) else {
        return out;
    };
    for t in tools {
        let Some(decls) = t.get("functionDeclarations").and_then(Value::as_array) else {
            continue;
        };
        for decl in decls {
            let Some(name) = decl
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let desc = decl
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let params = decl
                .get("parametersJsonSchema")
                .or_else(|| decl.get("parameters"))
                .map(normalize_gemini_schema)
                .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
            out.push((name.to_owned(), desc, params));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_gemini_wire(
    deps: &MitmRuntimeDeps,
    client: &reqwest::Client,
    path_q: &str,
    inbound_host: &str,
    slot_raw: &str,
    slot_family: &str,
    target: &ModelTarget,
    provider: &ProviderConfig,
    inner_body: &Value,
    base: &str,
    is_stream: bool,
    stage1: Option<String>,
    capture_full: bool,
    req_bytes: usize,
    has_thinking: bool,
    started: Instant,
) -> Response<BoxMitmBody> {
    let action = if is_stream {
        "streamGenerateContent?alt=sse"
    } else {
        "generateContent"
    };
    let prefix = if base.ends_with("/v1beta") {
        base.to_owned()
    } else {
        let root = base.strip_suffix("/v1").unwrap_or(base);
        format!("{root}/v1beta")
    };
    let url = format!("{prefix}/models/{}:{action}", target.model_id);
    let payload_str = serde_json::to_string(inner_body).unwrap_or_else(|_| "{}".to_owned());
    let stage2 = capture_full.then(|| {
        let pretty = serde_json::to_string_pretty(inner_body).unwrap_or_else(|_| payload_str.clone());
        format!("POST {url}\n\n{pretty}")
    });

    let mut rb = client
        .post(&url)
        .header("content-type", "application/json")
        .body(payload_str);
    let key = provider.api_key.trim();
    if !key.is_empty() {
        rb = rb.header("x-goog-api-key", key);
    }

    let upstream = match rb.send().await {
        Ok(r) => r,
        Err(e) => {
            return record_mapped_error(
                deps,
                inbound_host,
                path_q,
                slot_raw,
                slot_family,
                provider,
                &target.model_id,
                StatusCode::BAD_GATEWAY,
                format!("upstream request error: {e}"),
                stage1,
                stage2,
                req_bytes,
                has_thinking,
                started,
            );
        }
    };

    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
    let ct = upstream
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_owned();

    if !is_stream || !status.is_success() || !ct.contains("text/event-stream") {
        let Ok(raw) = upstream.bytes().await else {
            return empty_response(
                StatusCode::BAD_GATEWAY,
                br#"{"error":{"message":"failed reading upstream body"}}"#.as_slice(),
                "application/json",
            );
        };
        let stage3 = capture_full.then(|| decode_body_readable(None, &raw));
        let usage = if status.is_success() {
            extract_usage_from_bytes(None, &raw)
        } else {
            UsageStats::default()
        };
        let out_bytes = if status.is_success() {
            if let Ok(parsed) = serde_json::from_slice::<Value>(&raw) {
                if parsed.get("response").is_some() || parsed.get("error").is_some() {
                    raw
                } else {
                    Bytes::from(
                        serde_json::to_vec(&json!({ "response": parsed }))
                            .unwrap_or_else(|_| raw.to_vec()),
                    )
                }
            } else {
                raw
            }
        } else {
            raw
        };
        let stage4 = capture_full.then(|| decode_body_readable(None, &out_bytes));
        let resp_bytes = out_bytes.len();
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0);
        record_and_emit(
            deps,
            TrafficRecord {
                id: next_record_id(),
                timestamp: now_hms(),
                method: "POST".to_owned(),
                host: inbound_host.to_owned(),
                path: path_q.to_owned(),
                slot_raw: Some(slot_raw.to_owned()),
                slot_family: Some(slot_family.to_owned()),
                target_provider: Some(provider.name.clone()),
                target_model: Some(target.model_id.clone()),
                kind: "mapped".to_owned(),
                status: status.as_u16(),
                duration_ms,
                req_bytes,
                resp_bytes,
                has_thinking,
                in_tokens: usage.in_tokens,
                out_tokens: usage.out_tokens,
                cached_tokens: usage.cached_tokens,
                ttft_ms: Some(duration_ms),
                stage1_inbound_req: stage1,
                stage2_upstream_req: stage2,
                stage3_upstream_resp: stage3,
                stage4_outbound_resp: stage4,
                error: (!status.is_success()).then(|| format!("HTTP {}", status.as_u16())),
            },
        );
        return empty_response(status, out_bytes, &ct);
    }

    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let mut byte_stream = upstream.bytes_stream();
    let deps_clone = deps.clone();
    let host_owned = inbound_host.to_owned();
    let path_owned = path_q.to_owned();
    let slot_raw_owned = slot_raw.to_owned();
    let slot_family_owned = slot_family.to_owned();
    let provider_name = provider.name.clone();
    let target_model = target.model_id.clone();

    tokio::spawn(async move {
        let mut line_buf = String::new();
        let mut raw_cap = String::new();
        let mut out_cap = String::new();
        let mut resp_bytes = 0usize;
        let mut ttft_ms: Option<u64> = None;
        let mut usage = UsageStats::default();
        while let Some(chunk_res) = byte_stream.next().await {
            let Ok(chunk) = chunk_res else {
                break;
            };
            if ttft_ms.is_none() {
                ttft_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(0));
            }
            resp_bytes += chunk.len();
            let s = String::from_utf8_lossy(&chunk);
            if capture_full && raw_cap.len() < 128 * 1024 {
                raw_cap.push_str(&s);
            }
            line_buf.push_str(&s);
            while let Some(nl) = line_buf.find('\n') {
                let line = line_buf[..nl].trim().to_owned();
                line_buf.drain(..=nl);
                if let Some(data) = line.strip_prefix("data:").map(str::trim)
                    && !data.is_empty()
                {
                    if data != "[DONE]"
                        && let Ok(val) = serde_json::from_str::<Value>(data)
                    {
                        usage.merge(extract_usage_from_value(&val));
                    }
                    let wrapped = if data == "[DONE]" {
                        "data: [DONE]\r\n\r\n".to_owned()
                    } else {
                        wrap_v1internal_sse_data(data)
                    };
                    if capture_full && out_cap.len() < 128 * 1024 {
                        out_cap.push_str(&wrapped);
                    }
                    if tx.send(Bytes::from(wrapped)).await.is_err() {
                        break;
                    }
                }
            }
        }
        record_and_emit(
            &deps_clone,
            TrafficRecord {
                id: next_record_id(),
                timestamp: now_hms(),
                method: "POST".to_owned(),
                host: host_owned,
                path: path_owned,
                slot_raw: Some(slot_raw_owned),
                slot_family: Some(slot_family_owned),
                target_provider: Some(provider_name),
                target_model: Some(target_model),
                kind: "mapped".to_owned(),
                status: 200,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                req_bytes,
                resp_bytes,
                has_thinking,
                in_tokens: usage.in_tokens,
                out_tokens: usage.out_tokens,
                cached_tokens: usage.cached_tokens,
                ttft_ms,
                stage1_inbound_req: stage1,
                stage2_upstream_req: stage2,
                stage3_upstream_resp: capture_full.then_some(raw_cap),
                stage4_outbound_resp: capture_full.then_some(out_cap),
                error: None,
            },
        );
    });

    sse_response(rx)
}

fn collect_non_thought_text(parts: Option<&Value>) -> String {
    let Some(arr) = parts.and_then(Value::as_array) else {
        return String::new();
    };
    arr.iter()
        .filter_map(|p| {
            let is_thought = p.get("thought").and_then(Value::as_bool).unwrap_or(false);
            if is_thought {
                None
            } else {
                p.get("text").and_then(Value::as_str).map(str::to_owned)
            }
        })
        .collect::<Vec<_>>()
        .join("")
}

fn gemini_to_openai_tools(inner: &Value) -> Vec<Value> {
    collect_function_declarations(inner)
        .into_iter()
        .map(|(name, desc, params)| {
            let mut fn_obj = serde_json::Map::new();
            fn_obj.insert("name".to_owned(), Value::String(name));
            if let Some(d) = desc {
                fn_obj.insert("description".to_owned(), Value::String(d));
            }
            fn_obj.insert("parameters".to_owned(), params);
            json!({ "type": "function", "function": Value::Object(fn_obj) })
        })
        .collect()
}

fn next_call_id(seq: &mut usize) -> String {
    *seq += 1;
    format!("call_cel_{seq}")
}

fn gemini_to_openai_messages(inner: &Value) -> Vec<Value> {
    let mut msgs = Vec::new();
    if let Some(sys) = inner.get("systemInstruction") {
        let sys_text = collect_non_thought_text(sys.get("parts"));
        if !sys_text.is_empty() {
            msgs.push(json!({ "role": "system", "content": sys_text }));
        }
    }

    let mut pending_ids: HashMap<String, VecDeque<String>> = HashMap::new();
    let mut seq = 0usize;

    let Some(contents) = inner.get("contents").and_then(Value::as_array) else {
        return msgs;
    };

    for turn in contents {
        let role = turn.get("role").and_then(Value::as_str).unwrap_or("user");
        let Some(parts) = turn.get("parts").and_then(Value::as_array) else {
            continue;
        };
        let has_fn_resp = parts.iter().any(|p| p.get("functionResponse").is_some());

        if role == "model" && !has_fn_resp {
            let mut text_buf = String::new();
            let mut tool_calls = Vec::new();
            for p in parts {
                let is_thought = p.get("thought").and_then(Value::as_bool).unwrap_or(false);
                if is_thought {
                    continue;
                }
                if let Some(t) = p.get("text").and_then(Value::as_str) {
                    text_buf.push_str(t);
                } else if let Some(fc) = p.get("functionCall")
                    && let Some(name) = fc.get("name").and_then(Value::as_str)
                {
                    let cid = fc
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| next_call_id(&mut seq), str::to_owned);
                    pending_ids
                        .entry(name.to_owned())
                        .or_default()
                        .push_back(cid.clone());
                    let args_str = fc
                        .get("args")
                        .map(|a| serde_json::to_string(a).unwrap_or_else(|_| "{}".to_owned()))
                        .unwrap_or_else(|| "{}".to_owned());
                    tool_calls.push(json!({
                        "id": cid,
                        "type": "function",
                        "function": {
                            "name": name,
                            "arguments": args_str
                        }
                    }));
                }
            }
            if !text_buf.is_empty() || !tool_calls.is_empty() {
                let mut m = serde_json::Map::new();
                m.insert("role".to_owned(), Value::String("assistant".to_owned()));
                m.insert("content".to_owned(), Value::String(text_buf));
                if !tool_calls.is_empty() {
                    m.insert("tool_calls".to_owned(), Value::Array(tool_calls));
                }
                msgs.push(Value::Object(m));
            }
            continue;
        }

        let mut user_text = String::new();
        for p in parts {
            if let Some(fr) = p.get("functionResponse")
                && let Some(name) = fr.get("name").and_then(Value::as_str)
            {
                let cid = fr
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or_else(|| pending_ids.get_mut(name).and_then(VecDeque::pop_front))
                    .unwrap_or_else(|| next_call_id(&mut seq));
                let content = fr
                    .get("response")
                    .map(|r| serde_json::to_string(r).unwrap_or_else(|_| "{}".to_owned()))
                    .unwrap_or_else(|| "{}".to_owned());
                msgs.push(json!({
                    "role": "tool",
                    "tool_call_id": cid,
                    "name": name,
                    "content": content
                }));
            } else if let Some(t) = p.get("text").and_then(Value::as_str) {
                user_text.push_str(t);
            }
        }
        if !user_text.is_empty() {
            let role_out = if role == "system" { "system" } else { "user" };
            msgs.push(json!({ "role": role_out, "content": user_text }));
        }
    }
    msgs
}

async fn flush_openai_tool_calls(
    tx: &mpsc::Sender<Bytes>,
    pending: &mut BTreeMap<usize, (String, String)>,
    target_model: &str,
    capture_full: bool,
    out_cap: &mut String,
) -> bool {
    let entries = std::mem::take(pending);
    for (_, (name, args_raw)) in entries {
        if name.is_empty() {
            continue;
        }
        let frame = gemini_tool_call_frame(target_model, &name, parse_args_value(&args_raw));
        if capture_full && out_cap.len() < 128 * 1024 {
            out_cap.push_str(&frame);
        }
        if tx.send(Bytes::from(frame)).await.is_err() {
            return false;
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_openai_wire(
    deps: &MitmRuntimeDeps,
    client: &reqwest::Client,
    path_q: &str,
    inbound_host: &str,
    slot_raw: &str,
    slot_family: &str,
    target: &ModelTarget,
    provider: &ProviderConfig,
    inner_body: &Value,
    base: &str,
    is_stream: bool,
    stage1: Option<String>,
    capture_full: bool,
    req_bytes: usize,
    has_thinking: bool,
    started: Instant,
) -> Response<BoxMitmBody> {
    let prefix = if base.ends_with("/v1") {
        base.to_owned()
    } else {
        format!("{base}/v1")
    };
    let url = format!("{prefix}/chat/completions");

    let mut req_obj = serde_json::Map::new();
    req_obj.insert("model".to_owned(), json!(target.model_id));
    req_obj.insert(
        "messages".to_owned(),
        Value::Array(gemini_to_openai_messages(inner_body)),
    );
    req_obj.insert("stream".to_owned(), Value::Bool(is_stream));
    let tools = gemini_to_openai_tools(inner_body);
    if !tools.is_empty() {
        req_obj.insert("tools".to_owned(), Value::Array(tools));
    }
    if let Some(effort) = extract_thinking_effort(inner_body) {
        req_obj.insert("reasoning_effort".to_owned(), Value::String(effort.to_owned()));
    }
    let oai_body = Value::Object(req_obj);
    let payload_str = serde_json::to_string(&oai_body).unwrap_or_else(|_| "{}".to_owned());
    let stage2 = capture_full.then(|| {
        let pretty = serde_json::to_string_pretty(&oai_body).unwrap_or_else(|_| payload_str.clone());
        format!("POST {url}\n\n{pretty}")
    });

    let mut rb = client
        .post(&url)
        .header("content-type", "application/json")
        .body(payload_str);
    if !provider.api_key.trim().is_empty() {
        rb = rb.bearer_auth(provider.api_key.trim());
    }

    let upstream = match rb.send().await {
        Ok(r) => r,
        Err(e) => {
            return record_mapped_error(
                deps,
                inbound_host,
                path_q,
                slot_raw,
                slot_family,
                provider,
                &target.model_id,
                StatusCode::BAD_GATEWAY,
                format!("OpenAI upstream error: {e}"),
                stage1,
                stage2,
                req_bytes,
                has_thinking,
                started,
            );
        }
    };
    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
    if !is_stream || !status.is_success() {
        let Ok(raw) = upstream.bytes().await else {
            return empty_response(StatusCode::BAD_GATEWAY, b"{}".as_slice(), "application/json");
        };
        let stage3 = capture_full.then(|| decode_body_readable(None, &raw));
        let usage = if status.is_success() {
            extract_usage_from_bytes(None, &raw)
        } else {
            UsageStats::default()
        };
        let out_val = if status.is_success()
            && let Ok(v) = serde_json::from_slice::<Value>(&raw)
        {
            let mut parts = Vec::new();
            let msg = v.pointer("/choices/0/message");
            if let Some(r) = msg
                .and_then(|m| m.get("reasoning_content").or_else(|| m.get("reasoning")))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                parts.push(json!({ "text": r, "thought": true }));
            }
            if let Some(t) = msg
                .and_then(|m| m.get("content"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                parts.push(json!({ "text": t }));
            }
            if let Some(tcs) = msg
                .and_then(|m| m.get("tool_calls"))
                .and_then(Value::as_array)
            {
                for tc in tcs {
                    if let Some(name) = tc.pointer("/function/name").and_then(Value::as_str) {
                        let args_str = tc
                            .pointer("/function/arguments")
                            .and_then(Value::as_str)
                            .unwrap_or("{}");
                        parts.push(json!({
                            "functionCall": {
                                "name": name,
                                "args": parse_args_value(args_str)
                            }
                        }));
                    }
                }
            }
            let resp = json!({
                "response": {
                    "candidates": [{
                        "content": { "role": "model", "parts": parts },
                        "finishReason": "STOP",
                        "index": 0
                    }],
                    "modelVersion": target.model_id
                }
            });
            Bytes::from(serde_json::to_vec(&resp).unwrap_or_else(|_| raw.to_vec()))
        } else {
            raw
        };
        let stage4 = capture_full.then(|| decode_body_readable(None, &out_val));
        let resp_bytes = out_val.len();
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0);
        record_and_emit(
            deps,
            TrafficRecord {
                id: next_record_id(),
                timestamp: now_hms(),
                method: "POST".to_owned(),
                host: inbound_host.to_owned(),
                path: path_q.to_owned(),
                slot_raw: Some(slot_raw.to_owned()),
                slot_family: Some(slot_family.to_owned()),
                target_provider: Some(provider.name.clone()),
                target_model: Some(target.model_id.clone()),
                kind: "mapped".to_owned(),
                status: status.as_u16(),
                duration_ms,
                req_bytes,
                resp_bytes,
                has_thinking,
                in_tokens: usage.in_tokens,
                out_tokens: usage.out_tokens,
                cached_tokens: usage.cached_tokens,
                ttft_ms: Some(duration_ms),
                stage1_inbound_req: stage1,
                stage2_upstream_req: stage2,
                stage3_upstream_resp: stage3,
                stage4_outbound_resp: stage4,
                error: (!status.is_success()).then(|| format!("HTTP {}", status.as_u16())),
            },
        );
        return empty_response(status, out_val, "application/json");
    }

    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let mut byte_stream = upstream.bytes_stream();
    let deps_clone = deps.clone();
    let host_owned = inbound_host.to_owned();
    let path_owned = path_q.to_owned();
    let slot_raw_owned = slot_raw.to_owned();
    let slot_family_owned = slot_family.to_owned();
    let provider_name = provider.name.clone();
    let target_model = target.model_id.clone();

    tokio::spawn(async move {
        let mut line_buf = String::new();
        let mut raw_cap = String::new();
        let mut out_cap = String::new();
        let mut resp_bytes = 0usize;
        let mut ttft_ms: Option<u64> = None;
        let mut usage = UsageStats::default();
        let mut pending_tcs: BTreeMap<usize, (String, String)> = BTreeMap::new();
        let mut emitted_finish = false;

        while let Some(chunk_res) = byte_stream.next().await {
            let Ok(chunk) = chunk_res else {
                break;
            };
            if ttft_ms.is_none() {
                ttft_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(0));
            }
            resp_bytes += chunk.len();
            let s = String::from_utf8_lossy(&chunk);
            if capture_full && raw_cap.len() < 128 * 1024 {
                raw_cap.push_str(&s);
            }
            line_buf.push_str(&s);
            while let Some(nl) = line_buf.find('\n') {
                let line = line_buf[..nl].trim().to_owned();
                line_buf.drain(..=nl);
                let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                    continue;
                };
                if data.is_empty() || data == "[DONE]" {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                usage.merge(extract_usage_from_value(&val));
                if let Some(d) = val.pointer("/choices/0/delta") {
                    if let Some(r) = d
                        .get("reasoning_content")
                        .or_else(|| d.get("reasoning"))
                        .and_then(Value::as_str)
                        .filter(|t| !t.is_empty())
                    {
                        let frame = gemini_part_frame(&target_model, r, true);
                        if capture_full && out_cap.len() < 128 * 1024 {
                            out_cap.push_str(&frame);
                        }
                        if tx.send(Bytes::from(frame)).await.is_err() {
                            return;
                        }
                    }
                    match d.get("content") {
                        Some(Value::String(txt)) if !txt.is_empty() => {
                            let frame = gemini_part_frame(&target_model, txt, false);
                            if capture_full && out_cap.len() < 128 * 1024 {
                                out_cap.push_str(&frame);
                            }
                            if tx.send(Bytes::from(frame)).await.is_err() {
                                return;
                            }
                        }
                        Some(Value::Array(parts)) => {
                            for p in parts {
                                let kind = p.get("type").and_then(Value::as_str);
                                if matches!(kind, Some("thinking" | "reasoning")) {
                                    if let Some(Value::Array(inner)) = p.get("thinking") {
                                        for item in inner {
                                            if let Some(t) = item
                                                .get("text")
                                                .and_then(Value::as_str)
                                                .or_else(|| item.as_str())
                                                .filter(|t| !t.is_empty())
                                            {
                                                let frame =
                                                    gemini_part_frame(&target_model, t, true);
                                                if capture_full && out_cap.len() < 128 * 1024 {
                                                    out_cap.push_str(&frame);
                                                }
                                                if tx.send(Bytes::from(frame)).await.is_err() {
                                                    return;
                                                }
                                            }
                                        }
                                    }
                                } else if let Some(t) =
                                    p.get("text").and_then(Value::as_str).filter(|t| !t.is_empty())
                                {
                                    let frame = gemini_part_frame(&target_model, t, false);
                                    if capture_full && out_cap.len() < 128 * 1024 {
                                        out_cap.push_str(&frame);
                                    }
                                    if tx.send(Bytes::from(frame)).await.is_err() {
                                        return;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                    if let Some(tcs) = d.get("tool_calls").and_then(Value::as_array) {
                        for tc in tcs {
                            let idx = tc
                                .get("index")
                                .and_then(Value::as_u64)
                                .and_then(|n| usize::try_from(n).ok())
                                .unwrap_or(0);
                            let entry = pending_tcs.entry(idx).or_default();
                            if let Some(name) = tc.pointer("/function/name").and_then(Value::as_str)
                                && !name.is_empty()
                            {
                                entry.0 = name.to_owned();
                            }
                            if let Some(args) =
                                tc.pointer("/function/arguments").and_then(Value::as_str)
                            {
                                entry.1.push_str(args);
                            }
                        }
                    }
                }
                if val
                    .pointer("/choices/0/finish_reason")
                    .and_then(Value::as_str)
                    .is_some()
                {
                    if !flush_openai_tool_calls(
                        &tx,
                        &mut pending_tcs,
                        &target_model,
                        capture_full,
                        &mut out_cap,
                    )
                    .await
                    {
                        return;
                    }
                    let fin = gemini_finish_frame(&target_model, "STOP");
                    if capture_full && out_cap.len() < 128 * 1024 {
                        out_cap.push_str(&fin);
                    }
                    emitted_finish = true;
                    let _ = tx.send(Bytes::from(fin)).await;
                }
            }
        }
        if !pending_tcs.is_empty()
            && !flush_openai_tool_calls(
                &tx,
                &mut pending_tcs,
                &target_model,
                capture_full,
                &mut out_cap,
            )
            .await
        {
            return;
        }
        if !emitted_finish {
            let fin = gemini_finish_frame(&target_model, "STOP");
            if capture_full && out_cap.len() < 128 * 1024 {
                out_cap.push_str(&fin);
            }
            let _ = tx.send(Bytes::from(fin)).await;
        }
        record_and_emit(
            &deps_clone,
            TrafficRecord {
                id: next_record_id(),
                timestamp: now_hms(),
                method: "POST".to_owned(),
                host: host_owned,
                path: path_owned,
                slot_raw: Some(slot_raw_owned),
                slot_family: Some(slot_family_owned),
                target_provider: Some(provider_name),
                target_model: Some(target_model),
                kind: "mapped".to_owned(),
                status: 200,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                req_bytes,
                resp_bytes,
                has_thinking,
                in_tokens: usage.in_tokens,
                out_tokens: usage.out_tokens,
                cached_tokens: usage.cached_tokens,
                ttft_ms,
                stage1_inbound_req: stage1,
                stage2_upstream_req: stage2,
                stage3_upstream_resp: capture_full.then_some(raw_cap),
                stage4_outbound_resp: capture_full.then_some(out_cap),
                error: None,
            },
        );
    });

    sse_response(rx)
}

fn gemini_to_responses_request(inner: &Value, model: &str, is_stream: bool) -> Value {
    let mut input = Vec::new();
    let mut pending_ids: HashMap<String, VecDeque<String>> = HashMap::new();
    let mut seq = 0usize;

    if let Some(contents) = inner.get("contents").and_then(Value::as_array) {
        for turn in contents {
            let role = turn.get("role").and_then(Value::as_str).unwrap_or("user");
            let Some(parts) = turn.get("parts").and_then(Value::as_array) else {
                continue;
            };
            let has_fn_resp = parts.iter().any(|p| p.get("functionResponse").is_some());
            if role == "model" && !has_fn_resp {
                let mut text_buf = String::new();
                for p in parts {
                    if p.get("thought").and_then(Value::as_bool).unwrap_or(false) {
                        continue;
                    }
                    if let Some(t) = p.get("text").and_then(Value::as_str) {
                        text_buf.push_str(t);
                    } else if let Some(fc) = p.get("functionCall")
                        && let Some(name) = fc.get("name").and_then(Value::as_str)
                    {
                        if !text_buf.is_empty() {
                            input.push(json!({
                                "type": "message",
                                "role": "assistant",
                                "content": [{ "type": "output_text", "text": std::mem::take(&mut text_buf) }]
                            }));
                        }
                        let cid = fc
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map_or_else(|| next_call_id(&mut seq), str::to_owned);
                        pending_ids
                            .entry(name.to_owned())
                            .or_default()
                            .push_back(cid.clone());
                        let args_str = fc
                            .get("args")
                            .map(|a| serde_json::to_string(a).unwrap_or_else(|_| "{}".to_owned()))
                            .unwrap_or_else(|| "{}".to_owned());
                        input.push(json!({
                            "type": "function_call",
                            "call_id": cid,
                            "name": name,
                            "arguments": args_str
                        }));
                    }
                }
                if !text_buf.is_empty() {
                    input.push(json!({
                        "type": "message",
                        "role": "assistant",
                        "content": [{ "type": "output_text", "text": text_buf }]
                    }));
                }
            } else {
                let mut user_text = String::new();
                for p in parts {
                    if let Some(fr) = p.get("functionResponse")
                        && let Some(name) = fr.get("name").and_then(Value::as_str)
                    {
                        let cid = fr
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .or_else(|| pending_ids.get_mut(name).and_then(VecDeque::pop_front))
                            .unwrap_or_else(|| next_call_id(&mut seq));
                        let out_str = fr
                            .get("response")
                            .map(|r| serde_json::to_string(r).unwrap_or_else(|_| "{}".to_owned()))
                            .unwrap_or_else(|| "{}".to_owned());
                        input.push(json!({
                            "type": "function_call_output",
                            "call_id": cid,
                            "output": out_str
                        }));
                    } else if let Some(t) = p.get("text").and_then(Value::as_str) {
                        user_text.push_str(t);
                    }
                }
                if !user_text.is_empty() {
                    input.push(json!({
                        "type": "message",
                        "role": "user",
                        "content": [{ "type": "input_text", "text": user_text }]
                    }));
                }
            }
        }
    }

    let mut obj = serde_json::Map::new();
    obj.insert("model".to_owned(), Value::String(model.to_owned()));
    obj.insert("input".to_owned(), Value::Array(input));
    obj.insert("stream".to_owned(), Value::Bool(is_stream));

    if let Some(sys) = inner.get("systemInstruction") {
        let sys_text = collect_non_thought_text(sys.get("parts"));
        if !sys_text.is_empty() {
            obj.insert("instructions".to_owned(), Value::String(sys_text));
        }
    }

    let tools: Vec<Value> = collect_function_declarations(inner)
        .into_iter()
        .map(|(name, desc, params)| {
            let mut t = serde_json::Map::new();
            t.insert("type".to_owned(), Value::String("function".to_owned()));
            t.insert("name".to_owned(), Value::String(name));
            if let Some(d) = desc {
                t.insert("description".to_owned(), Value::String(d));
            }
            t.insert("parameters".to_owned(), params);
            Value::Object(t)
        })
        .collect();
    if !tools.is_empty() {
        obj.insert("tools".to_owned(), Value::Array(tools));
    }
    if let Some(eff) = extract_thinking_effort(inner) {
        obj.insert("reasoning".to_owned(), json!({ "effort": eff }));
    }
    Value::Object(obj)
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_openai_responses_wire(
    deps: &MitmRuntimeDeps,
    client: &reqwest::Client,
    path_q: &str,
    inbound_host: &str,
    slot_raw: &str,
    slot_family: &str,
    target: &ModelTarget,
    provider: &ProviderConfig,
    inner_body: &Value,
    base: &str,
    is_stream: bool,
    stage1: Option<String>,
    capture_full: bool,
    req_bytes: usize,
    has_thinking: bool,
    started: Instant,
) -> Response<BoxMitmBody> {
    let prefix = if base.ends_with("/v1") {
        base.to_owned()
    } else {
        format!("{base}/v1")
    };
    let url = format!("{prefix}/responses");
    let resp_body = gemini_to_responses_request(inner_body, &target.model_id, is_stream);
    let payload_str = serde_json::to_string(&resp_body).unwrap_or_else(|_| "{}".to_owned());
    let stage2 = capture_full.then(|| {
        let pretty =
            serde_json::to_string_pretty(&resp_body).unwrap_or_else(|_| payload_str.clone());
        format!("POST {url}\n\n{pretty}")
    });

    let mut rb = client
        .post(&url)
        .header("content-type", "application/json")
        .body(payload_str);
    if !provider.api_key.trim().is_empty() {
        rb = rb.bearer_auth(provider.api_key.trim());
    }

    let upstream = match rb.send().await {
        Ok(r) => r,
        Err(e) => {
            return record_mapped_error(
                deps,
                inbound_host,
                path_q,
                slot_raw,
                slot_family,
                provider,
                &target.model_id,
                StatusCode::BAD_GATEWAY,
                format!("OpenAI Responses upstream error: {e}"),
                stage1,
                stage2,
                req_bytes,
                has_thinking,
                started,
            );
        }
    };
    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
    if !is_stream || !status.is_success() {
        let Ok(raw) = upstream.bytes().await else {
            return empty_response(StatusCode::BAD_GATEWAY, b"{}".as_slice(), "application/json");
        };
        let stage3 = capture_full.then(|| decode_body_readable(None, &raw));
        let usage = if status.is_success() {
            extract_usage_from_bytes(None, &raw)
        } else {
            UsageStats::default()
        };
        let out_val = if status.is_success()
            && let Ok(v) = serde_json::from_slice::<Value>(&raw)
        {
            let mut parts = Vec::new();
            if let Some(output) = v.get("output").and_then(Value::as_array) {
                for item in output {
                    match item.get("type").and_then(Value::as_str) {
                        Some("reasoning") => {
                            if let Some(summary) = item.get("summary").and_then(Value::as_array) {
                                for s in summary {
                                    if let Some(t) = s.get("text").and_then(Value::as_str)
                                        && !t.is_empty()
                                    {
                                        parts.push(json!({ "text": t, "thought": true }));
                                    }
                                }
                            }
                        }
                        Some("message") => {
                            if let Some(content) = item.get("content").and_then(Value::as_array) {
                                for c in content {
                                    if let Some(t) = c.get("text").and_then(Value::as_str)
                                        && !t.is_empty()
                                    {
                                        parts.push(json!({ "text": t }));
                                    }
                                }
                            }
                        }
                        Some("function_call") => {
                            if let Some(name) = item.get("name").and_then(Value::as_str) {
                                let args_str = item
                                    .get("arguments")
                                    .and_then(Value::as_str)
                                    .unwrap_or("{}");
                                parts.push(json!({
                                    "functionCall": {
                                        "name": name,
                                        "args": parse_args_value(args_str)
                                    }
                                }));
                            }
                        }
                        _ => {}
                    }
                }
            }
            Bytes::from(
                serde_json::to_vec(&json!({
                    "response": {
                        "candidates": [{
                            "content": { "role": "model", "parts": parts },
                            "finishReason": "STOP",
                            "index": 0
                        }],
                        "modelVersion": target.model_id
                    }
                }))
                .unwrap_or_else(|_| raw.to_vec()),
            )
        } else {
            raw
        };
        let stage4 = capture_full.then(|| decode_body_readable(None, &out_val));
        let resp_bytes = out_val.len();
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0);
        record_and_emit(
            deps,
            TrafficRecord {
                id: next_record_id(),
                timestamp: now_hms(),
                method: "POST".to_owned(),
                host: inbound_host.to_owned(),
                path: path_q.to_owned(),
                slot_raw: Some(slot_raw.to_owned()),
                slot_family: Some(slot_family.to_owned()),
                target_provider: Some(provider.name.clone()),
                target_model: Some(target.model_id.clone()),
                kind: "mapped".to_owned(),
                status: status.as_u16(),
                duration_ms,
                req_bytes,
                resp_bytes,
                has_thinking,
                in_tokens: usage.in_tokens,
                out_tokens: usage.out_tokens,
                cached_tokens: usage.cached_tokens,
                ttft_ms: Some(duration_ms),
                stage1_inbound_req: stage1,
                stage2_upstream_req: stage2,
                stage3_upstream_resp: stage3,
                stage4_outbound_resp: stage4,
                error: (!status.is_success()).then(|| format!("HTTP {}", status.as_u16())),
            },
        );
        return empty_response(status, out_val, "application/json");
    }

    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let mut byte_stream = upstream.bytes_stream();
    let deps_clone = deps.clone();
    let host_owned = inbound_host.to_owned();
    let path_owned = path_q.to_owned();
    let slot_raw_owned = slot_raw.to_owned();
    let slot_family_owned = slot_family.to_owned();
    let provider_name = provider.name.clone();
    let target_model = target.model_id.clone();

    tokio::spawn(async move {
        let mut line_buf = String::new();
        let mut raw_cap = String::new();
        let mut out_cap = String::new();
        let mut resp_bytes = 0usize;
        let mut ttft_ms: Option<u64> = None;
        let mut usage = UsageStats::default();
        let mut pending_calls: BTreeMap<usize, (String, String)> = BTreeMap::new();
        let mut emitted_finish = false;

        while let Some(chunk_res) = byte_stream.next().await {
            let Ok(chunk) = chunk_res else {
                break;
            };
            if ttft_ms.is_none() {
                ttft_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(0));
            }
            resp_bytes += chunk.len();
            let s = String::from_utf8_lossy(&chunk);
            if capture_full && raw_cap.len() < 128 * 1024 {
                raw_cap.push_str(&s);
            }
            line_buf.push_str(&s);
            while let Some(nl) = line_buf.find('\n') {
                let line = line_buf[..nl].trim().to_owned();
                line_buf.drain(..=nl);
                let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                    continue;
                };
                if data.is_empty() || data == "[DONE]" {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                usage.merge(extract_usage_from_value(&val));
                let ev_type = val.get("type").and_then(Value::as_str).unwrap_or("");
                match ev_type {
                    "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                        if let Some(d) = val
                            .get("delta")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            let frame = gemini_part_frame(&target_model, d, true);
                            if capture_full && out_cap.len() < 128 * 1024 {
                                out_cap.push_str(&frame);
                            }
                            if tx.send(Bytes::from(frame)).await.is_err() {
                                return;
                            }
                        }
                    }
                    "response.output_text.delta" => {
                        if let Some(d) = val
                            .get("delta")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            let frame = gemini_part_frame(&target_model, d, false);
                            if capture_full && out_cap.len() < 128 * 1024 {
                                out_cap.push_str(&frame);
                            }
                            if tx.send(Bytes::from(frame)).await.is_err() {
                                return;
                            }
                        }
                    }
                    "response.output_item.added" => {
                        let idx = val
                            .get("output_index")
                            .and_then(Value::as_u64)
                            .and_then(|n| usize::try_from(n).ok())
                            .unwrap_or(0);
                        if let Some(item) = val.get("item")
                            && item.get("type").and_then(Value::as_str) == Some("function_call")
                            && let Some(name) = item.get("name").and_then(Value::as_str)
                        {
                            pending_calls.insert(idx, (name.to_owned(), String::new()));
                        }
                    }
                    "response.function_call_arguments.delta" => {
                        let idx = val
                            .get("output_index")
                            .and_then(Value::as_u64)
                            .and_then(|n| usize::try_from(n).ok())
                            .unwrap_or(0);
                        if let Some(delta) = val.get("delta").and_then(Value::as_str) {
                            let entry = pending_calls.entry(idx).or_default();
                            entry.1.push_str(delta);
                        }
                    }
                    "response.output_item.done" => {
                        let idx = val
                            .get("output_index")
                            .and_then(Value::as_u64)
                            .and_then(|n| usize::try_from(n).ok())
                            .unwrap_or(0);
                        if let Some(item) = val.get("item")
                            && item.get("type").and_then(Value::as_str) == Some("function_call")
                        {
                            let accumulated = pending_calls.remove(&idx).unwrap_or_default();
                            let name = item
                                .get("name")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .unwrap_or(&accumulated.0);
                            let args_raw = item
                                .get("arguments")
                                .and_then(Value::as_str)
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or(&accumulated.1);
                            if !name.is_empty() {
                                let frame = gemini_tool_call_frame(
                                    &target_model,
                                    name,
                                    parse_args_value(args_raw),
                                );
                                if capture_full && out_cap.len() < 128 * 1024 {
                                    out_cap.push_str(&frame);
                                }
                                if tx.send(Bytes::from(frame)).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                    "response.completed" | "response.done" => {
                        if !flush_openai_tool_calls(
                            &tx,
                            &mut pending_calls,
                            &target_model,
                            capture_full,
                            &mut out_cap,
                        )
                        .await
                        {
                            return;
                        }
                        let fin = gemini_finish_frame(&target_model, "STOP");
                        if capture_full && out_cap.len() < 128 * 1024 {
                            out_cap.push_str(&fin);
                        }
                        emitted_finish = true;
                        let _ = tx.send(Bytes::from(fin)).await;
                    }
                    _ => {}
                }
            }
        }
        if !emitted_finish {
            let _ = flush_openai_tool_calls(
                &tx,
                &mut pending_calls,
                &target_model,
                capture_full,
                &mut out_cap,
            )
            .await;
            let fin = gemini_finish_frame(&target_model, "STOP");
            if capture_full && out_cap.len() < 128 * 1024 {
                out_cap.push_str(&fin);
            }
            let _ = tx.send(Bytes::from(fin)).await;
        }
        record_and_emit(
            &deps_clone,
            TrafficRecord {
                id: next_record_id(),
                timestamp: now_hms(),
                method: "POST".to_owned(),
                host: host_owned,
                path: path_owned,
                slot_raw: Some(slot_raw_owned),
                slot_family: Some(slot_family_owned),
                target_provider: Some(provider_name),
                target_model: Some(target_model),
                kind: "mapped".to_owned(),
                status: 200,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                req_bytes,
                resp_bytes,
                has_thinking,
                in_tokens: usage.in_tokens,
                out_tokens: usage.out_tokens,
                cached_tokens: usage.cached_tokens,
                ttft_ms,
                stage1_inbound_req: stage1,
                stage2_upstream_req: stage2,
                stage3_upstream_resp: capture_full.then_some(raw_cap),
                stage4_outbound_resp: capture_full.then_some(out_cap),
                error: None,
            },
        );
    });

    sse_response(rx)
}

fn gemini_to_anthropic_payload(inner: &Value, model: &str, is_stream: bool) -> Value {
    let sys_text = inner
        .get("systemInstruction")
        .map(|s| collect_non_thought_text(s.get("parts")))
        .unwrap_or_default();

    let mut pending_ids: HashMap<String, VecDeque<String>> = HashMap::new();
    let mut seq = 0usize;
    let mut msgs = Vec::new();

    if let Some(contents) = inner.get("contents").and_then(Value::as_array) {
        for turn in contents {
            let Some(parts) = turn.get("parts").and_then(Value::as_array) else {
                continue;
            };
            let has_fn_resp = parts.iter().any(|p| p.get("functionResponse").is_some());
            let role = if has_fn_resp
                || turn.get("role").and_then(Value::as_str) != Some("model")
            {
                "user"
            } else {
                "assistant"
            };
            let mut blocks = Vec::new();
            for p in parts {
                if p.get("thought").and_then(Value::as_bool).unwrap_or(false) {
                    continue;
                }
                if let Some(t) = p.get("text").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    blocks.push(json!({ "type": "text", "text": t }));
                } else if let Some(fc) = p.get("functionCall")
                    && let Some(name) = fc.get("name").and_then(Value::as_str)
                {
                    let cid = fc
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| next_call_id(&mut seq), str::to_owned);
                    pending_ids
                        .entry(name.to_owned())
                        .or_default()
                        .push_back(cid.clone());
                    let input = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                    blocks.push(json!({
                        "type": "tool_use",
                        "id": cid,
                        "name": name,
                        "input": input
                    }));
                } else if let Some(fr) = p.get("functionResponse")
                    && let Some(name) = fr.get("name").and_then(Value::as_str)
                {
                    let cid = fr
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .or_else(|| pending_ids.get_mut(name).and_then(VecDeque::pop_front))
                        .unwrap_or_else(|| next_call_id(&mut seq));
                    let content = fr
                        .get("response")
                        .map(|r| serde_json::to_string(r).unwrap_or_else(|_| "{}".to_owned()))
                        .unwrap_or_else(|| "{}".to_owned());
                    blocks.push(json!({
                        "type": "tool_result",
                        "tool_use_id": cid,
                        "content": content
                    }));
                }
            }
            if !blocks.is_empty() {
                msgs.push(json!({ "role": role, "content": blocks }));
            }
        }
    }

    let mut req_obj = serde_json::Map::new();
    req_obj.insert("model".to_owned(), json!(model));
    req_obj.insert("max_tokens".to_owned(), json!(8192));
    req_obj.insert("messages".to_owned(), Value::Array(msgs));
    req_obj.insert("stream".to_owned(), Value::Bool(is_stream));
    if !sys_text.is_empty() {
        req_obj.insert("system".to_owned(), json!(sys_text));
    }
    let tools: Vec<Value> = collect_function_declarations(inner)
        .into_iter()
        .map(|(name, desc, params)| {
            let mut t = serde_json::Map::new();
            t.insert("name".to_owned(), Value::String(name));
            if let Some(d) = desc {
                t.insert("description".to_owned(), Value::String(d));
            }
            t.insert("input_schema".to_owned(), params);
            Value::Object(t)
        })
        .collect();
    if !tools.is_empty() {
        req_obj.insert("tools".to_owned(), Value::Array(tools));
    }
    Value::Object(req_obj)
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_anthropic_wire(
    deps: &MitmRuntimeDeps,
    client: &reqwest::Client,
    path_q: &str,
    inbound_host: &str,
    slot_raw: &str,
    slot_family: &str,
    target: &ModelTarget,
    provider: &ProviderConfig,
    inner_body: &Value,
    base: &str,
    is_stream: bool,
    stage1: Option<String>,
    capture_full: bool,
    req_bytes: usize,
    has_thinking: bool,
    started: Instant,
) -> Response<BoxMitmBody> {
    let prefix = if base.ends_with("/v1") {
        base.to_owned()
    } else {
        format!("{base}/v1")
    };
    let url = format!("{prefix}/messages");
    let req_val = gemini_to_anthropic_payload(inner_body, &target.model_id, is_stream);
    let payload_str = req_val.to_string();
    let stage2 = capture_full.then(|| {
        let pretty = serde_json::to_string_pretty(&req_val).unwrap_or_else(|_| payload_str.clone());
        format!("POST {url}\n\n{pretty}")
    });

    let mut rb = client
        .post(&url)
        .header("content-type", "application/json")
        .header("anthropic-version", "2023-06-01")
        .body(payload_str);
    if !provider.api_key.trim().is_empty() {
        rb = rb.header("x-api-key", provider.api_key.trim());
    }

    let upstream = match rb.send().await {
        Ok(r) => r,
        Err(e) => {
            return record_mapped_error(
                deps,
                inbound_host,
                path_q,
                slot_raw,
                slot_family,
                provider,
                &target.model_id,
                StatusCode::BAD_GATEWAY,
                format!("Anthropic upstream error: {e}"),
                stage1,
                stage2,
                req_bytes,
                has_thinking,
                started,
            );
        }
    };
    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
    if !is_stream || !status.is_success() {
        let Ok(raw) = upstream.bytes().await else {
            return empty_response(StatusCode::BAD_GATEWAY, b"{}".as_slice(), "application/json");
        };
        let stage3 = capture_full.then(|| decode_body_readable(None, &raw));
        let usage = if status.is_success() {
            extract_usage_from_bytes(None, &raw)
        } else {
            UsageStats::default()
        };
        let out_val = if status.is_success()
            && let Ok(v) = serde_json::from_slice::<Value>(&raw)
        {
            let parts: Vec<Value> = v
                .get("content")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|b| match b.get("type").and_then(Value::as_str) {
                            Some("thinking") => b
                                .get("thinking")
                                .and_then(Value::as_str)
                                .map(|t| json!({ "text": t, "thought": true })),
                            Some("text") => b
                                .get("text")
                                .and_then(Value::as_str)
                                .map(|t| json!({ "text": t })),
                            Some("tool_use") => b.get("name").and_then(Value::as_str).map(|name| {
                                json!({
                                    "functionCall": {
                                        "name": name,
                                        "args": b.get("input").cloned().unwrap_or_else(|| json!({}))
                                    }
                                })
                            }),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            Bytes::from(
                serde_json::to_vec(&json!({
                    "response": {
                        "candidates": [{
                            "content": { "role": "model", "parts": parts },
                            "finishReason": "STOP",
                            "index": 0
                        }],
                        "modelVersion": target.model_id
                    }
                }))
                .unwrap_or_else(|_| raw.to_vec()),
            )
        } else {
            raw
        };
        let stage4 = capture_full.then(|| decode_body_readable(None, &out_val));
        let resp_bytes = out_val.len();
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0);
        record_and_emit(
            deps,
            TrafficRecord {
                id: next_record_id(),
                timestamp: now_hms(),
                method: "POST".to_owned(),
                host: inbound_host.to_owned(),
                path: path_q.to_owned(),
                slot_raw: Some(slot_raw.to_owned()),
                slot_family: Some(slot_family.to_owned()),
                target_provider: Some(provider.name.clone()),
                target_model: Some(target.model_id.clone()),
                kind: "mapped".to_owned(),
                status: status.as_u16(),
                duration_ms,
                req_bytes,
                resp_bytes,
                has_thinking,
                in_tokens: usage.in_tokens,
                out_tokens: usage.out_tokens,
                cached_tokens: usage.cached_tokens,
                ttft_ms: Some(duration_ms),
                stage1_inbound_req: stage1,
                stage2_upstream_req: stage2,
                stage3_upstream_resp: stage3,
                stage4_outbound_resp: stage4,
                error: (!status.is_success()).then(|| format!("HTTP {}", status.as_u16())),
            },
        );
        return empty_response(status, out_val, "application/json");
    }

    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let mut byte_stream = upstream.bytes_stream();
    let deps_clone = deps.clone();
    let host_owned = inbound_host.to_owned();
    let path_owned = path_q.to_owned();
    let slot_raw_owned = slot_raw.to_owned();
    let slot_family_owned = slot_family.to_owned();
    let provider_name = provider.name.clone();
    let target_model = target.model_id.clone();

    tokio::spawn(async move {
        let mut line_buf = String::new();
        let mut raw_cap = String::new();
        let mut out_cap = String::new();
        let mut resp_bytes = 0usize;
        let mut ttft_ms: Option<u64> = None;
        let mut usage = UsageStats::default();
        let mut active_tools: BTreeMap<usize, (String, String)> = BTreeMap::new();

        while let Some(chunk_res) = byte_stream.next().await {
            let Ok(chunk) = chunk_res else {
                break;
            };
            if ttft_ms.is_none() {
                ttft_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(0));
            }
            resp_bytes += chunk.len();
            let s = String::from_utf8_lossy(&chunk);
            if capture_full && raw_cap.len() < 128 * 1024 {
                raw_cap.push_str(&s);
            }
            line_buf.push_str(&s);
            while let Some(nl) = line_buf.find('\n') {
                let line = line_buf[..nl].trim().to_owned();
                line_buf.drain(..=nl);
                let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                    continue;
                };
                if data.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                usage.merge(extract_usage_from_value(&val));
                let ev_type = val.get("type").and_then(Value::as_str).unwrap_or("");
                let idx = val
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .unwrap_or(0);
                match ev_type {
                    "content_block_start" => {
                        if let Some(cb) = val.get("content_block")
                            && cb.get("type").and_then(Value::as_str) == Some("tool_use")
                            && let Some(name) = cb.get("name").and_then(Value::as_str)
                        {
                            active_tools.insert(idx, (name.to_owned(), String::new()));
                        }
                    }
                    "content_block_delta" => {
                        if let Some(delta) = val.get("delta") {
                            match delta.get("type").and_then(Value::as_str) {
                                Some("thinking_delta") => {
                                    if let Some(t) = delta
                                        .get("thinking")
                                        .and_then(Value::as_str)
                                        .filter(|t| !t.is_empty())
                                    {
                                        let frame = gemini_part_frame(&target_model, t, true);
                                        if capture_full && out_cap.len() < 128 * 1024 {
                                            out_cap.push_str(&frame);
                                        }
                                        if tx.send(Bytes::from(frame)).await.is_err() {
                                            return;
                                        }
                                    }
                                }
                                Some("text_delta") => {
                                    if let Some(t) = delta
                                        .get("text")
                                        .and_then(Value::as_str)
                                        .filter(|t| !t.is_empty())
                                    {
                                        let frame = gemini_part_frame(&target_model, t, false);
                                        if capture_full && out_cap.len() < 128 * 1024 {
                                            out_cap.push_str(&frame);
                                        }
                                        if tx.send(Bytes::from(frame)).await.is_err() {
                                            return;
                                        }
                                    }
                                }
                                Some("input_json_delta") => {
                                    if let Some(pj) =
                                        delta.get("partial_json").and_then(Value::as_str)
                                        && let Some(entry) = active_tools.get_mut(&idx)
                                    {
                                        entry.1.push_str(pj);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    "content_block_stop" => {
                        if let Some((name, args_raw)) = active_tools.remove(&idx)
                            && !name.is_empty()
                        {
                            let frame = gemini_tool_call_frame(
                                &target_model,
                                &name,
                                parse_args_value(&args_raw),
                            );
                            if capture_full && out_cap.len() < 128 * 1024 {
                                out_cap.push_str(&frame);
                            }
                            if tx.send(Bytes::from(frame)).await.is_err() {
                                return;
                            }
                        }
                    }
                    "message_stop" => {
                        let fin = gemini_finish_frame(&target_model, "STOP");
                        if capture_full && out_cap.len() < 128 * 1024 {
                            out_cap.push_str(&fin);
                        }
                        let _ = tx.send(Bytes::from(fin)).await;
                    }
                    _ => {}
                }
            }
        }
        record_and_emit(
            &deps_clone,
            TrafficRecord {
                id: next_record_id(),
                timestamp: now_hms(),
                method: "POST".to_owned(),
                host: host_owned,
                path: path_owned,
                slot_raw: Some(slot_raw_owned),
                slot_family: Some(slot_family_owned),
                target_provider: Some(provider_name),
                target_model: Some(target_model),
                kind: "mapped".to_owned(),
                status: 200,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                req_bytes,
                resp_bytes,
                has_thinking,
                in_tokens: usage.in_tokens,
                out_tokens: usage.out_tokens,
                cached_tokens: usage.cached_tokens,
                ttft_ms,
                stage1_inbound_req: stage1,
                stage2_upstream_req: stage2,
                stage3_upstream_resp: capture_full.then_some(raw_cap),
                stage4_outbound_resp: capture_full.then_some(out_cap),
                error: None,
            },
        );
    });

    sse_response(rx)
}

#[allow(clippy::too_many_arguments)]
fn record_mapped_error(
    deps: &MitmRuntimeDeps,
    host: &str,
    path: &str,
    slot_raw: &str,
    slot_family: &str,
    provider: &ProviderConfig,
    target_model: &str,
    status: StatusCode,
    err_msg: String,
    stage1: Option<String>,
    stage2: Option<String>,
    req_bytes: usize,
    has_thinking: bool,
    started: Instant,
) -> Response<BoxMitmBody> {
    record_and_emit(
        deps,
        TrafficRecord {
            id: next_record_id(),
            timestamp: now_hms(),
            method: "POST".to_owned(),
            host: host.to_owned(),
            path: path.to_owned(),
            slot_raw: Some(slot_raw.to_owned()),
            slot_family: Some(slot_family.to_owned()),
            target_provider: Some(provider.name.clone()),
            target_model: Some(target_model.to_owned()),
            kind: "error".to_owned(),
            status: status.as_u16(),
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(0),
            req_bytes,
            resp_bytes: 0,
            has_thinking,
            in_tokens: None,
            out_tokens: None,
            cached_tokens: None,
            ttft_ms: None,
            stage1_inbound_req: stage1,
            stage2_upstream_req: stage2,
            stage3_upstream_resp: None,
            stage4_outbound_resp: None,
            error: Some(err_msg.clone()),
        },
    );
    empty_response(
        status,
        json!({ "error": { "message": err_msg } }).to_string(),
        "application/json",
    )
}

fn sse_response(rx: mpsc::Receiver<Bytes>) -> Response<BoxMitmBody> {
    let stream_out = stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|b| (Ok::<_, Infallible>(Frame::data(b)), rx))
    });
    let mut resp = Response::new(BodyExt::boxed(StreamBody::new(stream_out)));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        http::header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    resp.headers_mut().insert(
        http::header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache"),
    );
    resp
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn openai_chat_translates_tools_and_pairs_tool_call_ids() {
        let req = json!({
            "systemInstruction": { "parts": [{ "text": "Be concise." }] },
            "contents": [
                { "role": "user", "parts": [{ "text": "Write greeting" }] },
                { "role": "model", "parts": [{ "functionCall": { "name": "write_file", "args": { "path": "a.txt" } } }] },
                { "role": "user", "parts": [{ "functionResponse": { "name": "write_file", "response": { "ok": true } } }] }
            ],
            "tools": [{
                "functionDeclarations": [{
                    "name": "write_file",
                    "description": "Write a file",
                    "parameters": {
                        "type": "OBJECT",
                        "properties": { "path": { "type": "STRING" } },
                        "required": ["path"]
                    }
                }]
            }]
        });

        let tools = gemini_to_openai_tools(&req);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["function"]["parameters"]["type"], "object");
        assert_eq!(tools[0]["function"]["parameters"]["properties"]["path"]["type"], "string");

        let msgs = gemini_to_openai_messages(&req);
        assert_eq!(msgs[0]["role"], "system");
        assert_eq!(msgs[1]["role"], "user");
        assert_eq!(msgs[2]["role"], "assistant");
        let cid = msgs[2]["tool_calls"][0]["id"].as_str().unwrap();
        assert_eq!(msgs[3]["role"], "tool");
        assert_eq!(msgs[3]["tool_call_id"], cid);
        assert_eq!(msgs[3]["name"], "write_file");
    }

    #[test]
    fn responses_and_anthropic_translators_preserve_tools_and_reasoning() {
        let req = json!({
            "systemInstruction": { "parts": [{ "text": "Sys" }] },
            "generationConfig": { "thinkingConfig": { "thinkingLevel": "HIGH" } },
            "contents": [
                { "role": "user", "parts": [{ "text": "Check" }] },
                { "role": "model", "parts": [{ "functionCall": { "name": "run", "args": { "cmd": "ls" } } }] },
                { "role": "user", "parts": [{ "functionResponse": { "name": "run", "response": { "out": "ok" } } }] }
            ],
            "tools": [{
                "functionDeclarations": [{
                    "name": "run",
                    "parameters": { "type": "OBJECT", "properties": { "cmd": { "type": "STRING" } } }
                }]
            }]
        });

        let r = gemini_to_responses_request(&req, "gpt-5.4", true);
        assert_eq!(r["instructions"], "Sys");
        assert_eq!(r["reasoning"]["effort"], "high");
        assert_eq!(r["tools"][0]["type"], "function");
        assert_eq!(r["tools"][0]["parameters"]["type"], "object");
        assert_eq!(r["input"][1]["type"], "function_call");
        assert_eq!(r["input"][2]["type"], "function_call_output");
        assert_eq!(r["input"][1]["call_id"], r["input"][2]["call_id"]);

        let a = gemini_to_anthropic_payload(&req, "claude-opus-4-6", false);
        assert_eq!(a["system"], "Sys");
        assert_eq!(a["tools"][0]["input_schema"]["type"], "object");
        assert_eq!(a["messages"][1]["content"][0]["type"], "tool_use");
        assert_eq!(a["messages"][2]["content"][0]["type"], "tool_result");
        assert_eq!(
            a["messages"][1]["content"][0]["id"],
            a["messages"][2]["content"][0]["tool_use_id"]
        );
    }

    #[test]
    fn preserves_function_response_tagged_as_model_role_and_explicit_ids() {
        let req = json!({
            "contents": [
                { "role": "user", "parts": [{ "text": "search" }] },
                { "role": "model", "parts": [{ "functionCall": { "id": "call-abc", "name": "search_web", "args": { "query": "test" } } }] },
                { "role": "model", "parts": [{ "functionResponse": { "id": "call-abc", "name": "search_web", "response": { "output": "found" } } }] }
            ]
        });

        let msgs = gemini_to_openai_messages(&req);
        assert_eq!(msgs[2]["role"], "tool");
        assert_eq!(msgs[2]["tool_call_id"], "call-abc");

        let resp = gemini_to_responses_request(&req, "gpt-5.4", false);
        assert_eq!(resp["input"][2]["type"], "function_call_output");
        assert_eq!(resp["input"][2]["call_id"], "call-abc");

        let anth = gemini_to_anthropic_payload(&req, "claude-opus-4-6", false);
        assert_eq!(anth["messages"][2]["role"], "user");
        assert_eq!(anth["messages"][2]["content"][0]["type"], "tool_result");
        assert_eq!(anth["messages"][2]["content"][0]["tool_use_id"], "call-abc");
    }
}
