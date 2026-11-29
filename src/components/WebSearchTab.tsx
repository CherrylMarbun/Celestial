import { useState } from "react";
import {
  ArrowRight,
  Check,
  ExternalLink,
  Globe,
  Loader2,
  Search,
  Shield,
  Sparkles,
  Zap,
} from "lucide-react";
import type { SearchHit, WebSearchStrategy } from "../types";

interface WebSearchTabProps {
  strategy: WebSearchStrategy;
  onChangeStrategy: (strategy: WebSearchStrategy) => Promise<void>;
  onTestSearch: (
    query: string,
    strategy: WebSearchStrategy,
  ) => Promise<SearchHit[]>;
}

interface StrategyCardMeta {
  id: WebSearchStrategy;
  title: string;
  shortName: string;
  badge: string;
  endpoint: string;
  description: string;
  accentActive: string;
  accentBadge: string;
  accentDot: string;
  accentIcon: string;
}

const STRATEGIES: StrategyCardMeta[] = [
  {
    id: "native",
    title: "Native (Antigravity)",
    shortName: "Native",
    badge: "Google Passthrough",
    endpoint: "daily-cloudcode-pa.googleapis.com",
    description:
      "Routes web_search, googleSearch, and sonar models directly to Google upstream without translating into agentic providers.",
    accentActive:
      "border-emerald-500/60 bg-gradient-to-br from-emerald-500/15 via-teal-500/5 to-zinc-900/90 ring-1 ring-emerald-500/35 shadow-[0_0_24px_-8px_rgba(16,185,129,0.35)]",
    accentBadge: "border-emerald-500/35 bg-emerald-500/15 text-emerald-300",
    accentDot: "bg-emerald-400",
    accentIcon: "text-emerald-400",
  },
  {
    id: "exa_mcp",
    title: "Exa Public MCP",
    shortName: "Exa MCP",
    badge: "Free · No API Key",
    endpoint: "https://mcp.exa.ai/mcp?tools=web_search_exa",
    description:
      "Answers search requests via Exa's public JSON-RPC MCP endpoint (web_search_exa) with zero API key setup required.",
    accentActive:
      "border-sky-500/60 bg-gradient-to-br from-sky-500/15 via-cyan-500/5 to-zinc-900/90 ring-1 ring-sky-500/35 shadow-[0_0_24px_-8px_rgba(14,165,233,0.35)]",
    accentBadge: "border-sky-500/35 bg-sky-500/15 text-sky-300",
    accentDot: "bg-sky-400",
    accentIcon: "text-sky-400",
  },
  {
    id: "parallel_mcp",
    title: "Parallel Public MCP",
    shortName: "Parallel MCP",
    badge: "Free · No API Key",
    endpoint: "https://search.parallel.ai/mcp",
    description:
      "Answers search requests via Parallel AI's public JSON-RPC MCP endpoint (web_search) with zero API key setup required.",
    accentActive:
      "border-violet-500/60 bg-gradient-to-br from-violet-500/15 via-fuchsia-500/5 to-zinc-900/90 ring-1 ring-violet-500/35 shadow-[0_0_24px_-8px_rgba(139,92,246,0.35)]",
    accentBadge: "border-violet-500/35 bg-violet-500/15 text-violet-300",
    accentDot: "bg-violet-400",
    accentIcon: "text-violet-400",
  },
];

function buildFallbackChain(primary: WebSearchStrategy): WebSearchStrategy[] {
  switch (primary) {
    case "native":
      return ["native", "exa_mcp", "parallel_mcp"];
    case "exa_mcp":
      return ["exa_mcp", "parallel_mcp", "native"];
    case "parallel_mcp":
      return ["parallel_mcp", "exa_mcp", "native"];
  }
}

export function WebSearchTab({
  strategy,
  onChangeStrategy,
  onTestSearch,
}: WebSearchTabProps) {
  const [saving, setSaving] = useState<WebSearchStrategy | null>(null);
  const [testTarget, setTestTarget] = useState<"exa_mcp" | "parallel_mcp">(
    strategy === "parallel_mcp" ? "parallel_mcp" : "exa_mcp",
  );
  const [query, setQuery] = useState("");
  const [testing, setTesting] = useState(false);
  const [hits, setHits] = useState<SearchHit[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const chain = buildFallbackChain(strategy);

  const handleSelect = async (next: WebSearchStrategy) => {
    setSaving(next);
    setError(null);
    if (next === "exa_mcp" || next === "parallel_mcp") {
      setTestTarget(next);
    }
    try {
      await onChangeStrategy(next);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(null);
    }
  };

  const handleTest = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = query.trim();
    if (!trimmed) return;
    setTesting(true);
    setError(null);
    try {
      const res = await onTestSearch(trimmed, testTarget);
      setHits(res);
    } catch (err) {
      setError(String(err));
      setHits(null);
    } finally {
      setTesting(false);
    }
  };

  return (
    <div className="space-y-3.5">
      {/* Hero Banner + Live Auto-Fallback Chain */}
      <div className="rounded-xl border border-indigo-500/25 bg-gradient-to-r from-indigo-500/12 via-violet-500/8 to-sky-500/10 p-3.5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-3">
            <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-indigo-500/35 bg-indigo-500/15 text-indigo-300 shadow-inner">
              <Globe className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-xs font-semibold text-zinc-100">
                WebSearch Routing &amp; Auto-Fallback
              </h2>
              <p className="text-[11px] text-zinc-400">
                Select one primary search backend. If it fails or returns empty
                results, Celestial automatically falls back down the chain.
              </p>
            </div>
          </div>

          <span className="inline-flex items-center gap-1.5 rounded-full border border-emerald-500/35 bg-emerald-500/15 px-2.5 py-1 text-[10px] font-medium text-emerald-300">
            <Shield className="h-3 w-3" />
            Auto-Fallback Active
          </span>
        </div>

        {/* Ordered Fallback Strip */}
        <div className="flex flex-wrap items-center gap-1.5 rounded-lg border border-zinc-800/90 bg-zinc-950/80 px-2.5 py-2 text-[11px]">
          <span className="mr-1 font-mono text-[10px] uppercase tracking-wider text-zinc-500">
            Order:
          </span>
          {chain.map((id, idx) => {
            const meta = STRATEGIES.find((s) => s.id === id);
            if (!meta) return null;
            return (
              <div key={id} className="flex items-center gap-1.5">
                {idx > 0 && <ArrowRight className="h-3 w-3 text-zinc-600" />}
                <span
                  className={`inline-flex items-center gap-1.5 rounded-md border px-2 py-0.5 font-mono text-[10px] ${
                    idx === 0
                      ? meta.accentBadge
                      : "border-zinc-800 bg-zinc-900/90 text-zinc-400"
                  }`}
                >
                  <span
                    className={`h-1.5 w-1.5 rounded-full ${
                      idx === 0 ? meta.accentDot : "bg-zinc-600"
                    }`}
                  />
                  {idx === 0 ? "Primary" : `Fallback #${idx}`}:{" "}
                  <strong className="font-semibold text-zinc-100">
                    {meta.shortName}
                  </strong>
                </span>
              </div>
            );
          })}
        </div>
      </div>

      {error && (
        <div className="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-[11px] text-rose-200">
          {error}
        </div>
      )}

      {/* Strategy Selector Cards */}
      <div className="grid grid-cols-1 gap-2.5 md:grid-cols-3">
        {STRATEGIES.map((item) => {
          const chainIndex = chain.indexOf(item.id);
          const isPrimary = chainIndex === 0;
          const isBusy = saving === item.id;

          return (
            <button
              key={item.id}
              type="button"
              disabled={saving !== null}
              onClick={() => void handleSelect(item.id)}
              className={`group flex flex-col justify-between gap-3 rounded-xl border p-3.5 text-left transition-all ${
                isPrimary
                  ? item.accentActive
                  : "border-zinc-800/90 bg-zinc-900/50 hover:border-zinc-700 hover:bg-zinc-900/80"
              }`}
            >
              <div className="space-y-2">
                <div className="flex items-center justify-between gap-2">
                  <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-zinc-100">
                    <Sparkles
                      className={`h-3.5 w-3.5 transition ${
                        isPrimary
                          ? item.accentIcon
                          : "text-zinc-500 group-hover:text-zinc-300"
                      }`}
                    />
                    {item.title}
                  </span>

                  {isPrimary ? (
                    <span className="inline-flex items-center gap-1 rounded-full border border-white/15 bg-white/10 px-2 py-0.5 font-mono text-[9px] font-semibold uppercase tracking-wider text-zinc-100">
                      <Check className="h-2.5 w-2.5" />
                      Primary
                    </span>
                  ) : (
                    <span className="rounded-full border border-zinc-800 bg-zinc-950 px-2 py-0.5 font-mono text-[9px] uppercase tracking-wider text-zinc-500">
                      Fallback #{chainIndex}
                    </span>
                  )}
                </div>

                <div className="flex flex-wrap items-center gap-1.5">
                  <span
                    className={`rounded border px-1.5 py-0.5 font-mono text-[10px] ${item.accentBadge}`}
                  >
                    {item.badge}
                  </span>
                  {isBusy && (
                    <span className="font-mono text-[10px] text-zinc-400">
                      Saving...
                    </span>
                  )}
                </div>

                <p className="text-[11px] leading-relaxed text-zinc-400">
                  {item.description}
                </p>
              </div>

              <div className="truncate rounded-md border border-zinc-800/90 bg-zinc-950/90 px-2 py-1 font-mono text-[10px] text-zinc-500">
                {item.endpoint}
              </div>
            </button>
          );
        })}
      </div>

      {/* Live Public MCP Playground */}
      <div className="rounded-xl border border-zinc-800/90 bg-zinc-900/55 p-3.5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Zap className="h-3.5 w-3.5 text-sky-400" />
            <span className="text-xs font-semibold text-zinc-100">
              Public MCP Test Console
            </span>
          </div>

          <div className="flex items-center rounded-lg border border-zinc-800 bg-zinc-950 p-0.5">
            {(
              [
                ["exa_mcp", "Exa MCP"],
                ["parallel_mcp", "Parallel MCP"],
              ] as const
            ).map(([id, label]) => (
              <button
                key={id}
                type="button"
                onClick={() => setTestTarget(id)}
                className={`rounded-md px-2.5 py-0.5 text-[11px] font-medium transition ${
                  testTarget === id
                    ? id === "exa_mcp"
                      ? "bg-sky-500/20 text-sky-200 ring-1 ring-sky-500/40"
                      : "bg-violet-500/20 text-violet-200 ring-1 ring-violet-500/40"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                {label}
              </button>
            ))}
          </div>
        </div>

        <form onSubmit={(e) => void handleTest(e)} className="flex gap-2">
          <div className="relative flex-1">
            <Search className="pointer-events-none absolute left-2.5 top-2 h-3.5 w-3.5 text-zinc-500" />
            <input
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Enter a live search query to verify MCP connectivity..."
              className="w-full rounded-lg border border-zinc-800 bg-zinc-950 py-1.5 pl-8 pr-3 text-xs text-zinc-100 placeholder-zinc-500 focus:border-sky-500 focus:outline-none"
            />
          </div>
          <button
            type="submit"
            disabled={testing || !query.trim()}
            className="inline-flex items-center gap-1.5 rounded-lg border border-sky-500/40 bg-sky-500/20 px-3.5 py-1.5 text-xs font-medium text-sky-200 transition hover:bg-sky-500/30 disabled:opacity-50"
          >
            {testing && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
            Run Test
          </button>
        </form>

        {hits && (
          <div className="space-y-2">
            {hits.length === 0 ? (
              <div className="rounded-lg border border-zinc-800 bg-zinc-950/60 px-3 py-4 text-center text-[11px] text-zinc-500">
                No search results returned.
              </div>
            ) : (
              hits.map((hit, idx) => (
                <div
                  key={`${hit.url}-${idx}`}
                  className="rounded-lg border border-zinc-800/80 bg-zinc-950/70 px-3 py-2.5 space-y-1 transition hover:border-zinc-700"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="truncate text-xs font-semibold text-zinc-100">
                      <span className="mr-1.5 font-mono text-[10px] text-sky-400">
                        [{idx + 1}]
                      </span>
                      {hit.title}
                    </span>
                    <a
                      href={hit.url}
                      target="_blank"
                      rel="noreferrer"
                      className="inline-flex shrink-0 items-center gap-1 rounded border border-zinc-800 bg-zinc-900 px-1.5 py-0.5 font-mono text-[10px] text-sky-300 transition hover:border-sky-500/40 hover:text-sky-200"
                    >
                      Open
                      <ExternalLink className="h-2.5 w-2.5" />
                    </a>
                  </div>
                  <div className="truncate font-mono text-[10px] text-zinc-500">
                    {hit.url}
                  </div>
                  {hit.snippet && (
                    <p className="text-[11px] leading-relaxed text-zinc-400 line-clamp-3">
                      {hit.snippet}
                    </p>
                  )}
                </div>
              ))
            )}
          </div>
        )}
      </div>
    </div>
  );
}
