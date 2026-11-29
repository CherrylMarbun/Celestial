import { useMemo, useState } from "react";
import { Activity, Check, Copy, Database, Search, Trash2 } from "lucide-react";
import type { TrafficRecord } from "../types";

interface TrafficTabProps {
  records: TrafficRecord[];
  captureFull: boolean;
  onToggleCaptureFull: (enabled: boolean) => Promise<void>;
  onClear: () => Promise<void>;
}

type KindFilter = "all" | "mapped" | "passthrough" | "error";
type StageTab = "request" | "response";
type ReqSide = "inbound" | "upstream";
type RespSide = "upstream" | "outbound";
type PayloadView = "body" | "headers" | "both";

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0B";
  if (bytes < 1024) return `${bytes}B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb < 10 ? kb.toFixed(1) : Math.round(kb)}KB`;
  const mb = kb / 1024;
  return `${mb.toFixed(1)}MB`;
}

function formatDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "0 ms";
  if (ms >= 1000) return `${(ms / 1000).toFixed(1)} s`;
  return `${Math.round(ms)} ms`;
}

function formatNum(n: number): string {
  return n.toLocaleString("en-US");
}

function formatLocalHms(ts: string): string {
  const m = /^(\d{2}):(\d{2}):(\d{2})Z$/i.exec(ts.trim());
  if (!m) return ts;
  const now = new Date();
  const utcDate = new Date(
    Date.UTC(
      now.getUTCFullYear(),
      now.getUTCMonth(),
      now.getUTCDate(),
      Number(m[1]),
      Number(m[2]),
      Number(m[3]),
    ),
  );
  return utcDate.toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
}

function computeTps(rec: TrafficRecord): number | null {
  if (rec.out_tokens === null || rec.out_tokens <= 0) return null;
  const genMs =
    rec.ttft_ms !== null && rec.duration_ms > rec.ttft_ms
      ? rec.duration_ms - rec.ttft_ms
      : rec.duration_ms;
  if (genMs <= 0) return null;
  return Math.round((rec.out_tokens * 1000) / genMs);
}

function splitStageParts(
  raw: string | null,
  hasHeadersSection: boolean,
): {
  headers: string;
  body: string;
} {
  if (raw === null) {
    return {
      headers: "(not captured)",
      body: "(not captured)",
    };
  }
  if (!hasHeadersSection) {
    return {
      headers: "(headers are only captured on request stages)",
      body: raw || "(empty body)",
    };
  }
  const sep = raw.indexOf("\n\n");
  if (sep === -1) {
    const trimmed = raw.trimStart();
    if (trimmed.startsWith("{") || trimmed.startsWith("[")) {
      return { headers: "(no headers)", body: raw };
    }
    return { headers: raw || "(empty)", body: "(empty body)" };
  }
  const hdrs = raw.slice(0, sep).trim();
  const body = raw.slice(sep + 2).trim();
  return {
    headers: hdrs || "(no headers)",
    body: body || "(empty body)",
  };
}

function shortPath(path: string): string {
  const idx = path.indexOf(":");
  if (idx !== -1 && path.startsWith("/v1internal")) {
    return path.slice(idx);
  }
  return path;
}

export function TrafficTab({
  records,
  captureFull,
  onToggleCaptureFull,
  onClear,
}: TrafficTabProps) {
  const [kindFilter, setKindFilter] = useState<KindFilter>("all");
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [stageTab, setStageTab] = useState<StageTab>("request");
  const [reqSide, setReqSide] = useState<ReqSide>("inbound");
  const [respSide, setRespSide] = useState<RespSide>("outbound");
  const [payloadView, setPayloadView] = useState<PayloadView>("body");
  const [copied, setCopied] = useState(false);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return records.filter((r) => {
      if (kindFilter === "mapped" && r.kind !== "mapped") return false;
      if (kindFilter === "passthrough" && r.kind !== "passthrough") return false;
      if (kindFilter === "error" && r.kind !== "error" && r.status < 400)
        return false;
      if (!q) return true;
      return (
        r.path.toLowerCase().includes(q) ||
        r.host.toLowerCase().includes(q) ||
        (r.slot_raw ?? "").toLowerCase().includes(q) ||
        (r.slot_family ?? "").toLowerCase().includes(q) ||
        (r.target_model ?? "").toLowerCase().includes(q) ||
        (r.target_provider ?? "").toLowerCase().includes(q)
      );
    });
  }, [records, kindFilter, search]);

  const selected = useMemo(
    () => filtered.find((r) => r.id === selectedId) ?? filtered[0] ?? null,
    [filtered, selectedId],
  );

  const hasReqVariant =
    selected !== null &&
    selected.kind === "mapped" &&
    selected.stage2_upstream_req !== null &&
    selected.stage2_upstream_req !== selected.stage1_inbound_req;

  const hasRespVariant =
    selected !== null &&
    selected.kind === "mapped" &&
    selected.stage3_upstream_resp !== null &&
    selected.stage4_outbound_resp !== null &&
    selected.stage3_upstream_resp !== selected.stage4_outbound_resp;

  const stageRaw = useMemo(() => {
    if (!selected) return null;
    if (stageTab === "request") {
      if (hasReqVariant && reqSide === "upstream") {
        return selected.stage2_upstream_req;
      }
      return selected.stage1_inbound_req ?? selected.stage2_upstream_req;
    }
    if (hasRespVariant && respSide === "upstream") {
      return selected.stage3_upstream_resp;
    }
    return selected.stage4_outbound_resp ?? selected.stage3_upstream_resp;
  }, [selected, stageTab, hasReqVariant, reqSide, hasRespVariant, respSide]);

  const hasHeadersSection = stageTab === "request";

  const displayedText = useMemo(() => {
    if (!selected) return "";
    if (payloadView === "both") {
      return stageRaw ?? "(not captured)";
    }
    const parts = splitStageParts(stageRaw, hasHeadersSection);
    return payloadView === "headers" ? parts.headers : parts.body;
  }, [selected, stageRaw, hasHeadersSection, payloadView]);

  const selectedTps = selected ? computeTps(selected) : null;
  const selectedHasTokens =
    selected !== null &&
    (selected.in_tokens !== null || selected.out_tokens !== null);

  const filterLabels: [KindFilter, string][] = [
    ["all", "All"],
    ["mapped", "Mapped"],
    ["passthrough", "Pass"],
    ["error", "Err"],
  ];

  return (
    <div className="space-y-3">
      {/* Compact Single-Row Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-zinc-800/90 bg-zinc-900/60 px-3 py-2">
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative">
            <Search className="pointer-events-none absolute left-2.5 top-2 h-3.5 w-3.5 text-zinc-500" />
            <input
              type="text"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="Search slot, target model, path..."
              className="w-56 rounded-lg border border-zinc-800 bg-zinc-950 py-1 pl-8 pr-2.5 text-xs text-zinc-100 placeholder-zinc-500 focus:border-indigo-500 focus:outline-none"
            />
          </div>

          <div className="flex items-center rounded-lg border border-zinc-800 bg-zinc-950 p-0.5">
            {filterLabels.map(([k, label]) => (
              <button
                key={k}
                type="button"
                onClick={() => setKindFilter(k)}
                className={`rounded-md px-2.5 py-0.5 text-[11px] font-medium transition ${
                  kindFilter === k
                    ? "bg-indigo-500/20 text-indigo-200 ring-1 ring-indigo-500/40"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                {label}
              </button>
            ))}
          </div>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => void onToggleCaptureFull(!captureFull)}
            title="Toggle full payload capture"
            className={`inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-[11px] font-medium transition ${
              captureFull
                ? "border-indigo-500/40 bg-indigo-500/15 text-indigo-200"
                : "border-zinc-800 bg-zinc-950 text-zinc-400 hover:text-zinc-200"
            }`}
          >
            <span
              className={`h-1.5 w-1.5 rounded-full ${
                captureFull ? "bg-indigo-400" : "bg-zinc-600"
              }`}
            />
            Full
          </button>
          <button
            type="button"
            onClick={() => void onClear()}
            className="inline-flex items-center gap-1 rounded-lg border border-zinc-800 bg-zinc-950 px-2.5 py-1 text-[11px] text-zinc-300 transition hover:border-rose-500/40 hover:text-rose-300"
          >
            <Trash2 className="h-3 w-3" />
            Clear
          </button>
        </div>
      </div>

      {/* Split View: Left Feed / Right Inspector */}
      <div className="grid grid-cols-1 gap-3 md:grid-cols-[minmax(285px,0.9fr)_minmax(360px,1.3fr)]">
        {/* Left Feed */}
        <div className="max-h-[485px] space-y-1.5 overflow-y-auto rounded-xl border border-zinc-800/90 bg-zinc-900/50 p-2">
          {filtered.length === 0 ? (
            <div className="flex flex-col items-center justify-center gap-2 py-20 text-xs text-zinc-500">
              <Activity className="h-5 w-5 text-zinc-600" />
              No MITM traffic captured yet.
            </div>
          ) : (
            filtered.map((rec) => {
              const isSelected = selected?.id === rec.id;
              const isErr = rec.kind === "error" || rec.status >= 400;
              const accentClass = isErr
                ? "border-l-rose-500"
                : rec.kind === "mapped"
                  ? "border-l-indigo-500"
                  : "border-l-zinc-600";

              const primaryTitle =
                rec.kind === "mapped" && (rec.slot_raw || rec.slot_family)
                  ? `${rec.slot_raw ?? rec.slot_family}${
                      rec.target_model ? ` → ${rec.target_model}` : ""
                    }`
                  : `${rec.method} ${shortPath(rec.path)}`;

              const hasTokens =
                rec.in_tokens !== null || rec.out_tokens !== null;
              const tps = computeTps(rec);

              return (
                <button
                  key={rec.id}
                  type="button"
                  onClick={() => setSelectedId(rec.id)}
                  className={`w-full rounded-lg border border-l-2 px-2.5 py-2 text-left transition ${accentClass} ${
                    isSelected
                      ? "border-y-indigo-500/40 border-r-indigo-500/40 bg-indigo-500/10"
                      : "border-y-zinc-800/70 border-r-zinc-800/70 bg-zinc-950/60 hover:border-y-zinc-700 hover:border-r-zinc-700"
                  }`}
                >
                  {/* Row 1: Route / Method + Status + Done */}
                  <div className="flex items-center justify-between gap-2">
                    <span className="min-w-0 truncate font-mono text-[11px] font-medium text-zinc-100">
                      {primaryTitle}
                    </span>
                    <div className="flex shrink-0 items-center gap-1.5 font-mono text-[10px]">
                      <span
                        className={`rounded px-1.5 py-0.5 font-semibold ${
                          isErr
                            ? "bg-rose-500/15 text-rose-300"
                            : "bg-emerald-500/15 text-emerald-300"
                        }`}
                      >
                        {rec.status}
                      </span>
                      <span className="text-zinc-400">
                        {formatDuration(rec.duration_ms)}
                      </span>
                    </div>
                  </div>

                  {/* Row 2: Tokens (IN / OUT / CACHED) or Byte Sizes + TPS + Thinking */}
                  <div className="mt-1.5 flex flex-wrap items-center justify-between gap-1.5 text-[10px] font-mono">
                    {hasTokens ? (
                      <div className="flex flex-wrap items-center gap-1">
                        <span className="rounded bg-sky-500/10 px-1.5 py-0.5 text-sky-300">
                          ↑ IN {formatNum(rec.in_tokens ?? 0)}
                        </span>
                        <span className="rounded bg-emerald-500/10 px-1.5 py-0.5 text-emerald-300">
                          ↓ OUT {formatNum(rec.out_tokens ?? 0)}
                        </span>
                        {(rec.cached_tokens ?? 0) > 0 && (
                          <span className="inline-flex items-center gap-1 rounded bg-amber-500/10 px-1.5 py-0.5 text-amber-300">
                            <Database className="h-2.5 w-2.5" />
                            {formatNum(rec.cached_tokens ?? 0)}
                          </span>
                        )}
                      </div>
                    ) : (
                      <div className="flex items-center gap-1">
                        <span className="rounded bg-sky-500/10 px-1.5 py-0.5 text-sky-300">
                          ↑ {formatBytes(rec.req_bytes)}
                        </span>
                        <span className="rounded bg-emerald-500/10 px-1.5 py-0.5 text-emerald-300">
                          ↓ {formatBytes(rec.resp_bytes)}
                        </span>
                      </div>
                    )}

                    <div className="flex shrink-0 items-center gap-1">
                      {tps !== null && (
                        <span className="rounded bg-zinc-800 px-1.5 py-0.5 text-zinc-300">
                          {tps} tok/s
                        </span>
                      )}
                      {rec.has_thinking && (
                        <span
                          title="Thinking enabled"
                          className="rounded bg-violet-500/15 px-1 py-0.5"
                        >
                          🧠
                        </span>
                      )}
                    </div>
                  </div>
                </button>
              );
            })
          )}
        </div>

        {/* Right Inspector */}
        <div className="flex flex-col rounded-xl border border-zinc-800/90 bg-zinc-900/50">
          {/* Request Path + Telemetry Grid (Tokens | TPS | TTFT | Done) */}
          <div className="border-b border-zinc-800/80 px-3 py-2 space-y-2">
            {selected ? (
              <>
                <div className="flex items-center justify-between gap-2 text-[11px]">
                  <div className="flex min-w-0 flex-1 items-center gap-1.5 font-mono">
                    <span className="shrink-0 font-semibold text-zinc-200">
                      {selected.method}
                    </span>
                    <span
                      className="truncate text-zinc-300"
                      title={selected.path}
                    >
                      {selected.path}
                    </span>
                    <span className="text-zinc-600">·</span>
                    <span
                      className={`shrink-0 font-semibold ${
                        selected.status >= 400
                          ? "text-rose-400"
                          : "text-emerald-400"
                      }`}
                    >
                      {selected.status}
                    </span>
                    <span className="text-zinc-600">·</span>
                    <span className="shrink-0 text-zinc-500">
                      {formatLocalHms(selected.timestamp)}
                    </span>
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5 font-mono text-[10px]">
                    {selected.has_thinking && (
                      <span className="rounded bg-violet-500/15 px-1.5 py-0.5 text-violet-200">
                        🧠 Think
                      </span>
                    )}
                    {selected.error && (
                      <span
                        title={selected.error}
                        className="max-w-[150px] truncate rounded bg-rose-500/15 px-1.5 py-0.5 text-rose-300"
                      >
                        {selected.error}
                      </span>
                    )}
                  </div>
                </div>

                {/* Tokens / TPS / TTFT / Done Bar */}
                <div className="grid grid-cols-[1.6fr_0.75fr_0.7fr_0.65fr] items-center gap-2 rounded-lg border border-zinc-800/80 bg-zinc-950/70 px-2.5 py-1.5 font-mono text-[11px]">
                  <div>
                    <div className="text-[9px] uppercase tracking-wider text-zinc-500">
                      Tokens
                    </div>
                    {selectedHasTokens ? (
                      <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5">
                        <span className="text-sky-300">
                          ↑ IN {formatNum(selected.in_tokens ?? 0)}
                        </span>
                        <span className="text-emerald-300">
                          ↓ OUT {formatNum(selected.out_tokens ?? 0)}
                        </span>
                        {(selected.cached_tokens ?? 0) > 0 && (
                          <span className="inline-flex items-center gap-1 text-[10px] text-amber-300">
                            <Database className="h-2.5 w-2.5" />
                            CACHED {formatNum(selected.cached_tokens ?? 0)}
                          </span>
                        )}
                      </div>
                    ) : (
                      <div className="mt-0.5 flex items-center gap-2 text-zinc-300">
                        <span className="text-sky-300">
                          ↑ {formatBytes(selected.req_bytes)}
                        </span>
                        <span className="text-emerald-300">
                          ↓ {formatBytes(selected.resp_bytes)}
                        </span>
                      </div>
                    )}
                  </div>

                  <div>
                    <div className="text-[9px] uppercase tracking-wider text-zinc-500">
                      TPS
                    </div>
                    <div className="mt-0.5 text-zinc-200">
                      {selectedTps !== null ? `${selectedTps} tok/s` : "—"}
                    </div>
                  </div>

                  <div>
                    <div className="text-[9px] uppercase tracking-wider text-zinc-500">
                      TTFT
                    </div>
                    <div className="mt-0.5 text-zinc-200">
                      {selected.ttft_ms !== null
                        ? formatDuration(selected.ttft_ms)
                        : "—"}
                    </div>
                  </div>

                  <div>
                    <div className="text-[9px] uppercase tracking-wider text-zinc-500">
                      Done
                    </div>
                    <div className="mt-0.5 text-zinc-200">
                      {formatDuration(selected.duration_ms)}
                    </div>
                  </div>
                </div>
              </>
            ) : (
              <span className="text-[11px] text-zinc-500">
                Select a request to inspect
              </span>
            )}
          </div>

          {/* Merged Tabs (Request / Response) + Optional Wire Side Toggle + Body/Headers/Both + Copy */}
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-zinc-800 px-3 py-1.5">
            <div className="flex items-center gap-1">
              {(
                [
                  ["request", "Request"],
                  ["response", "Response"],
                ] as [StageTab, string][]
              ).map(([tab, label]) => (
                <button
                  key={tab}
                  type="button"
                  onClick={() => setStageTab(tab)}
                  className={`rounded-md px-2.5 py-1 text-[11px] font-medium transition ${
                    stageTab === tab
                      ? "bg-indigo-500/20 text-indigo-200"
                      : "text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  {label}
                </button>
              ))}

              {stageTab === "request" && hasReqVariant && (
                <div className="ml-1.5 flex items-center rounded-md border border-zinc-800 bg-zinc-950 p-0.5">
                  {(
                    [
                      ["inbound", "Inbound"],
                      ["upstream", "Upstream"],
                    ] as [ReqSide, string][]
                  ).map(([side, label]) => (
                    <button
                      key={side}
                      type="button"
                      onClick={() => setReqSide(side)}
                      className={`rounded px-2 py-0.5 text-[10px] font-medium transition ${
                        reqSide === side
                          ? "bg-indigo-500/20 text-indigo-200"
                          : "text-zinc-400 hover:text-zinc-200"
                      }`}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              )}

              {stageTab === "response" && hasRespVariant && (
                <div className="ml-1.5 flex items-center rounded-md border border-zinc-800 bg-zinc-950 p-0.5">
                  {(
                    [
                      ["outbound", "Outbound"],
                      ["upstream", "Upstream"],
                    ] as [RespSide, string][]
                  ).map(([side, label]) => (
                    <button
                      key={side}
                      type="button"
                      onClick={() => setRespSide(side)}
                      className={`rounded px-2 py-0.5 text-[10px] font-medium transition ${
                        respSide === side
                          ? "bg-indigo-500/20 text-indigo-200"
                          : "text-zinc-400 hover:text-zinc-200"
                      }`}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              )}
            </div>

            <div className="flex items-center gap-1.5">
              <div className="flex items-center rounded-md border border-zinc-800 bg-zinc-950 p-0.5">
                {(
                  [
                    ["body", "Body"],
                    ["headers", "Headers"],
                    ["both", "Both"],
                  ] as [PayloadView, string][]
                ).map(([view, label]) => (
                  <button
                    key={view}
                    type="button"
                    onClick={() => setPayloadView(view)}
                    className={`rounded px-2 py-0.5 text-[10px] font-medium transition ${
                      payloadView === view
                        ? "bg-zinc-800 text-zinc-100"
                        : "text-zinc-400 hover:text-zinc-200"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>

              {selected && (
                <button
                  type="button"
                  onClick={() => {
                    void navigator.clipboard
                      .writeText(displayedText)
                      .then(() => {
                        setCopied(true);
                        window.setTimeout(() => setCopied(false), 1500);
                      });
                  }}
                  className="inline-flex items-center gap-1 rounded-md border border-zinc-800 bg-zinc-950 px-2 py-1 text-[11px] text-zinc-300 transition hover:border-indigo-500/50 hover:text-indigo-200"
                >
                  {copied ? (
                    <>
                      <Check className="h-3 w-3 text-emerald-400" />
                      Copied
                    </>
                  ) : (
                    <>
                      <Copy className="h-3 w-3" />
                      Copy
                    </>
                  )}
                </button>
              )}
            </div>
          </div>

          <pre className="h-[365px] overflow-auto p-3 font-mono text-[11px] leading-relaxed text-zinc-300 whitespace-pre-wrap break-all">
            {selected
              ? displayedText
              : "Select a request from the feed to inspect its payload."}
          </pre>
        </div>
      </div>
    </div>
  );
}
