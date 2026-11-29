import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AntigravitySlotInfo,
  MitmStatus,
  ModelInfo,
  ModelTarget,
  ProviderConfig,
  QuotaSnapshot,
  SearchHit,
  TrafficRecord,
  WebSearchStrategy,
} from "./types";

const isTauri = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const api = {
  async getStatus(): Promise<MitmStatus> {
    if (!isTauri()) {
      return {
        running: false,
        hosts_active: false,
        ca_trusted: false,
        port: 443,
        ca_path: "./data/mitm/rootCA.crt",
        capture_full: true,
      };
    }
    return invoke<MitmStatus>("get_status");
  },

  async toggleMitm(): Promise<MitmStatus> {
    return invoke<MitmStatus>("toggle_mitm");
  },

  async minimizeToTray(): Promise<void> {
    if (!isTauri()) return;
    return invoke<void>("minimize_to_tray");
  },

  async quitApp(): Promise<void> {
    if (!isTauri()) return;
    return invoke<void>("quit_app");
  },

  async onCloseRequested(cb: () => void): Promise<UnlistenFn> {
    if (!isTauri()) return () => {};
    return listen<void>("close-requested", () => cb());
  },

  async onMitmStatusChanged(cb: (status: MitmStatus) => void): Promise<UnlistenFn> {
    if (!isTauri()) return () => {};
    return listen<MitmStatus>("mitm-status-changed", (ev) => cb(ev.payload));
  },

  async installCaCert(): Promise<string> {
    return invoke<string>("install_ca_cert");
  },

  async setCaptureFull(enabled: boolean): Promise<boolean> {
    return invoke<boolean>("set_capture_full", { enabled });
  },

  async getSlots(): Promise<AntigravitySlotInfo[]> {
    if (!isTauri()) {
      return [
        {
          family: "gemini-4-hydrogen",
          display_name: "Gemini 4 Hydrogen",
          is_preset: true,
          is_live: false,
          is_primary: true,
          raw_variants: [],
          target: null,
        },
        {
          family: "gemini-4-carbon",
          display_name: "Gemini 4 Carbon",
          is_preset: true,
          is_live: false,
          is_primary: true,
          raw_variants: [],
          target: null,
        },
        {
          family: "gemini-4-argon",
          display_name: "Gemini 4 Argon",
          is_preset: true,
          is_live: false,
          is_primary: true,
          raw_variants: [],
          target: null,
        },
        {
          family: "gemini-4-neon",
          display_name: "Gemini 4 Neon",
          is_preset: true,
          is_live: false,
          is_primary: true,
          raw_variants: [],
          target: null,
        },
        {
          family: "claude-opus-5-5",
          display_name: "Claude Opus 5.5",
          is_preset: true,
          is_live: false,
          is_primary: true,
          raw_variants: [],
          target: null,
        },
        {
          family: "claude-sonnet-5-5",
          display_name: "Claude Sonnet 5.5",
          is_preset: true,
          is_live: false,
          is_primary: true,
          raw_variants: [],
          target: null,
        },
      ];
    }
    return invoke<AntigravitySlotInfo[]>("get_slots");
  },

  async setMapping(
    family: string,
    target: ModelTarget,
  ): Promise<AntigravitySlotInfo[]> {
    return invoke<AntigravitySlotInfo[]>("set_mapping", { family, target });
  },

  async removeMapping(family: string): Promise<AntigravitySlotInfo[]> {
    return invoke<AntigravitySlotInfo[]>("remove_mapping", { family });
  },

  async getProviders(): Promise<ProviderConfig[]> {
    if (!isTauri()) return [];
    return invoke<ProviderConfig[]>("get_providers");
  },

  async saveProvider(provider: ProviderConfig): Promise<ProviderConfig[]> {
    return invoke<ProviderConfig[]>("save_provider", { provider });
  },

  async deleteProvider(providerId: string): Promise<ProviderConfig[]> {
    return invoke<ProviderConfig[]>("delete_provider", { providerId });
  },

  async fetchProviderModels(providerId: string): Promise<ModelInfo[]> {
    return invoke<ModelInfo[]>("fetch_provider_models", { providerId });
  },

  async getTraffic(): Promise<TrafficRecord[]> {
    if (!isTauri()) return [];
    return invoke<TrafficRecord[]>("get_traffic");
  },

  async clearTraffic(): Promise<void> {
    if (!isTauri()) return;
    return invoke<void>("clear_traffic");
  },

  async onTrafficEvent(
    cb: (record: TrafficRecord) => void,
  ): Promise<UnlistenFn> {
    if (!isTauri()) return () => {};
    return listen<TrafficRecord>("traffic-event", (ev) => cb(ev.payload));
  },

  async getQuota(): Promise<QuotaSnapshot> {
    if (!isTauri()) {
      return {
        entries: [],
        summary_groups: [],
        account: null,
        raw_summary: null,
        updated_at: null,
      };
    }
    return invoke<QuotaSnapshot>("get_quota");
  },

  async fetchQuota(): Promise<QuotaSnapshot> {
    if (!isTauri()) {
      return {
        entries: [],
        summary_groups: [],
        account: null,
        raw_summary: null,
        updated_at: null,
      };
    }
    return invoke<QuotaSnapshot>("fetch_quota");
  },

  async onQuotaUpdated(
    cb: (quota: QuotaSnapshot) => void,
  ): Promise<UnlistenFn> {
    if (!isTauri()) return () => {};
    return listen<QuotaSnapshot>("quota-updated", (ev) => cb(ev.payload));
  },

  async getWebSearchStrategy(): Promise<WebSearchStrategy> {
    if (!isTauri()) return "native";
    return invoke<WebSearchStrategy>("get_web_search_strategy");
  },

  async setWebSearchStrategy(
    strategy: WebSearchStrategy,
  ): Promise<WebSearchStrategy> {
    return invoke<WebSearchStrategy>("set_web_search_strategy", { strategy });
  },

  async testWebSearch(
    query: string,
    strategy: WebSearchStrategy,
  ): Promise<SearchHit[]> {
    if (!isTauri()) return [];
    return invoke<SearchHit[]>("test_web_search", { query, strategy });
  },
};
