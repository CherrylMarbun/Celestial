import { useMemo, useState } from "react";
import {
  Check,
  KeyRound,
  Plus,
  RefreshCw,
  Search,
  Server,
  Trash2,
} from "lucide-react";
import type { ProviderConfig, ProviderKind } from "../types";
import {
  formatContextWindow,
  rankAndFilterModels,
  type CapFilter,
} from "../search";
import { CapabilityBadges } from "./CapabilityBadges";

interface ModelsTabProps {
  providers: ProviderConfig[];
  onSaveProvider: (provider: ProviderConfig) => Promise<void>;
  onDeleteProvider: (providerId: string) => Promise<void>;
  onFetchModels: (providerId: string) => Promise<void>;
}

export function ModelsTab({
  providers,
  onSaveProvider,
  onDeleteProvider,
  onFetchModels,
}: ModelsTabProps) {
  const [name, setName] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [kind, setKind] = useState<ProviderKind>("open_ai");
  const [fetchingId, setFetchingId] = useState<string | null>(null);
  const [editingKeyId, setEditingKeyId] = useState<string | null>(null);
  const [editingKeyVal, setEditingKeyVal] = useState("");
  const [statusMsg, setStatusMsg] = useState<string | null>(null);

  const [search, setSearch] = useState("");
  const [capFilter, setCapFilter] = useState<CapFilter>("all");
  const [providerFilter, setProviderFilter] = useState<string>("all");

  const handleAddCustom = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim() || !baseUrl.trim()) return;
    const slug = name
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-|-$/g, "");
    const id = `${slug || "provider"}-${Date.now().toString(36)}`;
    const provider: ProviderConfig = {
      id,
      name: name.trim(),
      kind,
      base_url: baseUrl.trim(),
      api_key: apiKey.trim(),
      enabled: true,
      models: [],
    };
    await onSaveProvider(provider);
    setName("");
    setBaseUrl("");
    setApiKey("");
    setFetchingId(id);
    setStatusMsg(null);
    try {
      await onFetchModels(id);
      setStatusMsg(`Added ${provider.name} and fetched models.`);
    } catch (err) {
      setStatusMsg(`Saved ${provider.name}, fetch failed: ${String(err)}`);
    } finally {
      setFetchingId(null);
    }
  };

  const handleFetch = async (providerId: string) => {
    setFetchingId(providerId);
    setStatusMsg(null);
    try {
      await onFetchModels(providerId);
    } catch (err) {
      setStatusMsg(String(err));
    } finally {
      setFetchingId(null);
    }
  };

  const handleSaveApiKey = async (provider: ProviderConfig) => {
    await onSaveProvider({ ...provider, api_key: editingKeyVal.trim() });
    setEditingKeyId(null);
    await handleFetch(provider.id);
  };

  const allModels = useMemo(() => {
    const raw = [];
    const seen = new Set<string>();
    for (const p of providers) {
      for (const m of p.models) {
        const key = `${p.id}::${m.id}`;
        if (seen.has(key)) continue;
        seen.add(key);
        raw.push({
          model: m,
          providerId: p.id,
          providerName: p.name,
        });
      }
    }
    return rankAndFilterModels(raw, search, capFilter, providerFilter);
  }, [providers, providerFilter, capFilter, search]);

  return (
    <div className="grid grid-cols-1 gap-3.5 md:grid-cols-[270px_1fr]">
      {/* Left column: Ordered Provider Form + Provider List */}
      <div className="space-y-3">
        <div className="rounded-lg border border-zinc-800/90 bg-zinc-900/60 p-3 space-y-2.5">
          <div className="flex items-center justify-between">
            <h2 className="text-xs font-semibold text-zinc-100">
              Add Provider
            </h2>
            <span className="text-[10px] text-zinc-500">
              OpenAI / Anthropic / Gemini
            </span>
          </div>

          <form
            onSubmit={(e) => void handleAddCustom(e)}
            className="space-y-2"
          >
            <div>
              <label className="mb-1 block text-[10px] font-medium uppercase tracking-wide text-zinc-400">
                Name
              </label>
              <input
                type="text"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="OpenRouter, Anthropic, etc."
                className="w-full rounded-md border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 text-xs text-zinc-100 placeholder-zinc-500 focus:border-indigo-500 focus:outline-none"
              />
            </div>

            <div>
              <label className="mb-1 block text-[10px] font-medium uppercase tracking-wide text-zinc-400">
                Base URL
              </label>
              <input
                type="text"
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                placeholder="https://api.openai.com"
                className="w-full rounded-md border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 text-xs text-zinc-100 placeholder-zinc-500 focus:border-indigo-500 focus:outline-none"
              />
            </div>

            <div>
              <label className="mb-1 block text-[10px] font-medium uppercase tracking-wide text-zinc-400">
                API Key
              </label>
              <input
                type="password"
                value={apiKey}
                onChange={(e) => setApiKey(e.target.value)}
                placeholder="sk-... (optional for local)"
                className="w-full rounded-md border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 text-xs text-zinc-100 placeholder-zinc-500 focus:border-indigo-500 focus:outline-none"
              />
            </div>

            <div>
              <label className="mb-1 block text-[10px] font-medium uppercase tracking-wide text-zinc-400">
                Format
              </label>
              <select
                value={kind}
                onChange={(e) => setKind(e.target.value as ProviderKind)}
                className="w-full rounded-md border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 text-xs text-zinc-100 focus:border-indigo-500 focus:outline-none"
              >
                <option value="open_ai">OpenAI Chat</option>
                <option value="open_ai_responses">OpenAI Responses</option>
                <option value="anthropic">Anthropic</option>
                <option value="gemini">Gemini</option>
              </select>
            </div>

            <button
              type="submit"
              className="inline-flex w-full items-center justify-center gap-1.5 rounded-md bg-indigo-500/20 border border-indigo-500/40 px-2.5 py-1.5 text-xs font-medium text-indigo-200 transition hover:bg-indigo-500/30"
            >
              <Plus className="h-3.5 w-3.5" />
              Save & Fetch Models
            </button>
          </form>

          {statusMsg && (
            <div className="rounded-md border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 text-[11px] text-zinc-300">
              {statusMsg}
            </div>
          )}
        </div>

        <div className="max-h-[210px] space-y-1.5 overflow-y-auto pr-0.5">
          {providers.map((p) => (
            <div
              key={p.id}
              className="rounded-lg border border-zinc-800/90 bg-zinc-900/50 p-2.5 space-y-1.5"
            >
              <div className="flex items-start justify-between gap-2">
                <div className="min-w-0">
                  <div className="flex items-center gap-1.5">
                    <Server className="h-3 w-3 shrink-0 text-indigo-400" />
                    <span className="truncate text-xs font-semibold text-zinc-100">
                      {p.name}
                    </span>
                    <span className="rounded bg-zinc-800 px-1 py-0.5 text-[9px] uppercase text-zinc-400">
                      {p.kind === "open_ai"
                        ? "openai"
                        : p.kind === "open_ai_responses"
                          ? "responses"
                          : p.kind}
                    </span>
                  </div>
                  <div className="mt-0.5 truncate font-mono text-[10px] text-zinc-500">
                    {p.base_url}
                  </div>
                  <div className="mt-0.5 text-[10px] text-zinc-400">
                    {p.models.length} model(s)
                    {p.api_key ? " · key set" : " · no key"}
                  </div>
                </div>
                <div className="flex items-center gap-1">
                  <button
                    type="button"
                    title="Edit API key"
                    onClick={() => {
                      if (editingKeyId === p.id) {
                        setEditingKeyId(null);
                      } else {
                        setEditingKeyId(p.id);
                        setEditingKeyVal(p.api_key);
                      }
                    }}
                    className="rounded border border-zinc-800 bg-zinc-950 p-1 text-zinc-400 transition hover:border-indigo-500/50 hover:text-indigo-300"
                  >
                    <KeyRound className="h-3 w-3" />
                  </button>
                  <button
                    type="button"
                    title="Fetch models"
                    onClick={() => void handleFetch(p.id)}
                    disabled={fetchingId === p.id}
                    className="rounded border border-zinc-800 bg-zinc-950 p-1 text-zinc-300 transition hover:border-indigo-500/50 hover:text-indigo-300 disabled:opacity-50"
                  >
                    <RefreshCw
                      className={`h-3 w-3 ${
                        fetchingId === p.id ? "animate-spin" : ""
                      }`}
                    />
                  </button>
                  <button
                    type="button"
                    title="Delete provider"
                    onClick={() => void onDeleteProvider(p.id)}
                    className="rounded border border-zinc-800 bg-zinc-950 p-1 text-zinc-400 transition hover:border-rose-500/50 hover:text-rose-400"
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
              </div>

              {editingKeyId === p.id && (
                <div className="flex items-center gap-1 pt-1">
                  <input
                    type="password"
                    value={editingKeyVal}
                    onChange={(e) => setEditingKeyVal(e.target.value)}
                    placeholder="Paste API key..."
                    className="min-w-0 flex-1 rounded border border-zinc-800 bg-zinc-950 px-2 py-1 text-[11px] text-zinc-100 focus:border-indigo-500 focus:outline-none"
                  />
                  <button
                    type="button"
                    onClick={() => void handleSaveApiKey(p)}
                    className="rounded border border-emerald-500/40 bg-emerald-500/20 p-1 text-emerald-200 hover:bg-emerald-500/30"
                  >
                    <Check className="h-3 w-3" />
                  </button>
                </div>
              )}
            </div>
          ))}
        </div>
      </div>

      {/* Right column: Compact 2x2 Model Cards */}
      <div className="space-y-2.5 rounded-lg border border-zinc-800/90 bg-zinc-900/60 p-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="relative min-w-[180px] flex-1">
            <Search className="pointer-events-none absolute left-2 top-1.5 h-3.5 w-3.5 text-zinc-500" />
            <input
              type="text"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="Search models..."
              className="w-full rounded-md border border-zinc-800 bg-zinc-950 py-1 pl-7 pr-2.5 text-xs text-zinc-100 placeholder-zinc-500 focus:border-indigo-500 focus:outline-none"
            />
          </div>

          <div className="flex flex-wrap items-center gap-1">
            {(["all", "thinking", "tools", "vision"] as CapFilter[]).map(
              (f) => (
                <button
                  key={f}
                  type="button"
                  onClick={() => setCapFilter(f)}
                  className={`rounded-md px-2 py-1 text-[11px] capitalize transition ${
                    capFilter === f
                      ? "border border-indigo-500/40 bg-indigo-500/20 text-indigo-200"
                      : "border border-zinc-800 bg-zinc-950 text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  {f}
                </button>
              ),
            )}

            <select
              value={providerFilter}
              onChange={(e) => setProviderFilter(e.target.value)}
              className="rounded-md border border-zinc-800 bg-zinc-950 px-2 py-1 text-[11px] text-zinc-300 focus:border-indigo-500 focus:outline-none"
            >
              <option value="all">All providers</option>
              {providers.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </div>
        </div>

        <div className="text-[11px] text-zinc-400">
          {allModels.length} model(s)
        </div>

        <div className="max-h-[400px] overflow-y-auto pr-1">
          {allModels.length === 0 ? (
            <div className="rounded-lg border border-dashed border-zinc-800 py-12 text-center text-xs text-zinc-500">
              No models match. Add a custom provider on the left to load models.
            </div>
          ) : (
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {allModels.map(({ model, providerId, providerName }) => (
                <div
                  key={`${providerId}::${model.id}`}
                  className="flex flex-col justify-between gap-2 rounded-lg border border-zinc-800/80 bg-zinc-950/80 p-2.5 hover:border-zinc-700"
                >
                  <div className="space-y-1">
                    <div className="flex items-start justify-between gap-2">
                      <span
                        title={model.id}
                        className="truncate font-mono text-[11px] font-semibold text-zinc-100"
                      >
                        {model.id}
                      </span>
                      <span className="shrink-0 rounded border border-zinc-700/70 bg-zinc-800/80 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-zinc-200">
                        {formatContextWindow(model.context_window)}
                      </span>
                    </div>
                    <div className="flex items-center gap-1.5 text-[10px] text-zinc-500">
                      <span className="truncate rounded bg-zinc-900 px-1.5 py-0.5 text-zinc-400">
                        {providerName}
                      </span>
                      {model.name !== model.id && (
                        <span className="truncate">{model.name}</span>
                      )}
                    </div>
                  </div>

                  <CapabilityBadges
                    capabilities={model.capabilities}
                    contextWindow={null}
                  />
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
