export type ProviderKind =
  | "open_ai"
  | "open_ai_responses"
  | "anthropic"
  | "gemini";

export interface ModelCapabilities {
  thinking: boolean;
  tools: boolean;
  vision: boolean;
  streaming: boolean;
}

export interface ModelInfo {
  id: string;
  name: string;
  provider_id: string;
  context_window: number | null;
  capabilities: ModelCapabilities;
}

export interface ProviderConfig {
  id: string;
  name: string;
  kind: ProviderKind;
  base_url: string;
  api_key: string;
  enabled: boolean;
  models: ModelInfo[];
}

export interface ModelTarget {
  provider_id: string;
  model_id: string;
}

export interface AntigravitySlotInfo {
  family: string;
  display_name: string;
  is_preset: boolean;
  is_live: boolean;
  is_primary: boolean;
  raw_variants: string[];
  target: ModelTarget | null;
}

export interface MitmStatus {
  running: boolean;
  hosts_active: boolean;
  ca_trusted: boolean;
  port: number;
  ca_path: string;
  capture_full: boolean;
}

export interface TrafficRecord {
  id: string;
  timestamp: string;
  method: string;
  host: string;
  path: string;
  slot_raw: string | null;
  slot_family: string | null;
  target_provider: string | null;
  target_model: string | null;
  kind: string;
  status: number;
  duration_ms: number;
  req_bytes: number;
  resp_bytes: number;
  has_thinking: boolean;
  in_tokens: number | null;
  out_tokens: number | null;
  cached_tokens: number | null;
  ttft_ms: number | null;
  stage1_inbound_req: string | null;
  stage2_upstream_req: string | null;
  stage3_upstream_resp: string | null;
  stage4_outbound_resp: string | null;
  error: string | null;
}

export interface ActiveAccountInfo {
  email: string | null;
  name: string | null;
  plan_name: string | null;
  tier: string | null;
  source: string | null;
}

export interface QuotaEntry {
  family: string;
  display_name: string;
  remaining_fraction: number | null;
  reset_time: string | null;
  is_primary: boolean;
  updated_at: string;
}

export interface QuotaSnapshot {
  entries: QuotaEntry[];
  summary_groups: QuotaEntry[];
  account: ActiveAccountInfo | null;
  raw_summary: string | null;
  updated_at: string | null;
}

export type WebSearchStrategy = "native" | "exa_mcp" | "parallel_mcp";

export interface SearchHit {
  title: string;
  url: string;
  snippet: string;
}

export type ActiveTab = "home" | "models" | "websearch" | "traffic" | "quota";
