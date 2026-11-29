import { useMemo, useState } from "react";
import {
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Clock,
  Copy,
  EyeOff,
  Gauge,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  User,
} from "lucide-react";
import type { QuotaEntry, QuotaSnapshot } from "../types";

interface QuotaTabProps {
  quota: QuotaSnapshot;
  onRefresh: () => Promise<void>;
}

const TOTAL_BOXES = 20;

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

function formatResetCountdown(iso: string | null): string {
  if (!iso) return "No reset schedule";
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return iso;
  const diffMs = ts - Date.now();
  if (diffMs <= 0) return "Resetting now";
  const totalMins = Math.floor(diffMs / 60_000);
  const hours = Math.floor(totalMins / 60);
  const mins = totalMins % 60;
  if (hours >= 24) {
    const days = Math.floor(hours / 24);
    const remHours = hours % 24;
    return `Resets in ${days}d ${remHours}h`;
  }
  if (hours > 0) return `Resets in ${hours}h ${mins}m`;
  return `Resets in ${Math.max(1, mins)}m`;
}

function getQuotaTone(pct: number | null): {
  box: string;
  badge: string;
} {
  if (pct === null) {
    return {
      box: "bg-zinc-600",
      badge: "border-zinc-700 bg-zinc-800/80 text-zinc-400",
    };
  }
  if (pct >= 50) {
    return {
      box: "bg-emerald-500",
      badge: "border-emerald-500/30 bg-emerald-500/15 text-emerald-300",
    };
  }
  if (pct >= 20) {
    return {
      box: "bg-amber-500",
      badge: "border-amber-500/30 bg-amber-500/15 text-amber-300",
    };
  }
  return {
    box: "bg-rose-500",
    badge: "border-rose-500/30 bg-rose-500/15 text-rose-300",
  };
}

export function QuotaTab({ quota, onRefresh }: QuotaTabProps) {
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [showHidden, setShowHidden] = useState(false);
  const [rawOpen, setRawOpen] = useState(false);
  const [copied, setCopied] = useState(false);

  const primaryEntries = useMemo(
    () => quota.entries.filter((e) => e.is_primary),
    [quota.entries],
  );
  const hiddenEntries = useMemo(
    () => quota.entries.filter((e) => !e.is_primary),
    [quota.entries],
  );

  const hasData =
    quota.entries.length > 0 ||
    quota.summary_groups.length > 0 ||
    Boolean(quota.raw_summary);
  const account = quota.account;

  const handleRefresh = async () => {
    setRefreshing(true);
    setError(null);
    try {
      await onRefresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setRefreshing(false);
    }
  };

  const handleCopyRaw = () => {
    if (!quota.raw_summary) return;
    void navigator.clipboard.writeText(quota.raw_summary).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    });
  };

  const renderQuotaCard = (entry: QuotaEntry) => {
    const pct =
      entry.remaining_fraction !== null
        ? Math.round(Math.max(0, Math.min(1, entry.remaining_fraction)) * 100)
        : null;
    const filledBoxes =
      pct !== null ? Math.round((pct / 100) * TOTAL_BOXES) : 0;
    const tone = getQuotaTone(pct);

    return (
      <div
        key={entry.family}
        className="rounded-lg border border-zinc-800/90 bg-zinc-900/55 px-3 py-2.5 space-y-2 transition hover:border-zinc-700"
      >
        <div className="flex items-start justify-between gap-2">
          <div className="min-w-0">
            <div className="flex items-center gap-1.5">
              <Sparkles
                className={`h-3 w-3 shrink-0 ${
                  entry.is_primary ? "text-indigo-400" : "text-zinc-500"
                }`}
              />
              <span className="truncate text-xs font-semibold text-zinc-100">
                {entry.display_name}
              </span>
            </div>
            <div className="truncate pl-4 font-mono text-[10px] text-zinc-500">
              {entry.family}
            </div>
          </div>

          <span
            className={`shrink-0 rounded-md border px-2 py-0.5 font-mono text-xs font-semibold ${tone.badge}`}
          >
            {pct !== null ? `${pct}%` : "N/A"}
          </span>
        </div>

        {/* 20-Segment Discrete Box Meter (5% per box) */}
        <div
          className="grid gap-1"
          style={{
            gridTemplateColumns: `repeat(${TOTAL_BOXES}, minmax(0, 1fr))`,
          }}
          aria-label={pct !== null ? `${pct}% remaining` : "No quota data"}
        >
          {Array.from({ length: TOTAL_BOXES }, (_, idx) => {
            const active = pct !== null && idx < filledBoxes;
            return (
              <span
                key={idx}
                className={`h-2.5 rounded-[2px] transition-colors ${
                  active
                    ? tone.box
                    : "border border-zinc-800/90 bg-zinc-950/90"
                }`}
              />
            );
          })}
        </div>

        <div className="flex items-center justify-between gap-2 text-[11px] text-zinc-400">
          <span
            className="inline-flex items-center gap-1 truncate"
            title={entry.reset_time ?? undefined}
          >
            <Clock className="h-3 w-3 shrink-0 text-zinc-500" />
            {formatResetCountdown(entry.reset_time)}
          </span>
          <span className="shrink-0 font-mono text-[10px] text-zinc-500">
            {formatLocalHms(entry.updated_at)}
          </span>
        </div>
      </div>
    );
  };

  return (
    <div className="grid grid-cols-1 gap-3 md:grid-cols-[240px_1fr]">
      {/* Left Sidebar: Active Account (future multi-account slot) */}
      <aside className="flex flex-col justify-between gap-3 rounded-xl border border-zinc-800/90 bg-zinc-900/60 p-3 self-start">
        <div className="space-y-3">
          <div className="flex items-center justify-between">
            <span className="text-[10px] font-semibold uppercase tracking-wider text-zinc-500">
              Accounts
            </span>
            <span className="rounded border border-zinc-800 bg-zinc-950 px-1.5 py-0.5 font-mono text-[10px] text-zinc-400">
              1 active
            </span>
          </div>

          <div className="rounded-lg border border-indigo-500/35 bg-indigo-500/10 p-2.5 space-y-2">
            <div className="flex items-start gap-2">
              <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-md border border-indigo-500/40 bg-indigo-500/15 text-indigo-300">
                <User className="h-3.5 w-3.5" />
              </div>
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-1.5">
                  <span className="truncate text-xs font-semibold text-zinc-100">
                    {account?.name ??
                      account?.email ??
                      (hasData ? "Active Session" : "Waiting for Antigravity")}
                  </span>
                  <span
                    className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                      hasData ? "bg-emerald-400" : "bg-zinc-600"
                    }`}
                  />
                </div>
                {account?.email && account.name && (
                  <div className="truncate font-mono text-[10px] text-zinc-400">
                    {account.email}
                  </div>
                )}
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-1.5">
              {account?.plan_name && (
                <span className="inline-flex items-center gap-1 rounded border border-emerald-500/30 bg-emerald-500/10 px-1.5 py-0.5 text-[10px] font-medium text-emerald-300">
                  <ShieldCheck className="h-2.5 w-2.5" />
                  {account.plan_name}
                </span>
              )}
              {account?.tier && (
                <span className="rounded border border-zinc-700 bg-zinc-900 px-1.5 py-0.5 font-mono text-[10px] text-zinc-300">
                  {account.tier}
                </span>
              )}
              {account?.source && (
                <span className="rounded border border-zinc-800 bg-zinc-950 px-1.5 py-0.5 font-mono text-[10px] text-zinc-400">
                  {account.source}
                </span>
              )}
            </div>
          </div>
        </div>

        <div className="rounded-lg border border-dashed border-zinc-800 px-2.5 py-2 text-[10px] text-zinc-500">
          Multi-account switching coming soon.
        </div>
      </aside>

      {/* Right Content: Weekly Limits -> Per-Model Quota -> Raw JSON */}
      <div className="space-y-3 min-w-0">
        {/* Compact Header */}
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-zinc-800/90 bg-zinc-900/60 px-3 py-2">
          <div className="flex items-center gap-2.5">
            <div className="flex items-center gap-2">
              <span
                className={`h-2 w-2 rounded-full ${
                  hasData
                    ? "bg-emerald-400 shadow-[0_0_8px_rgba(52,211,153,0.6)]"
                    : "bg-zinc-600"
                }`}
              />
              <span className="text-xs font-semibold text-zinc-100">
                Antigravity Live Quota
              </span>
            </div>
            <span className="rounded-md border border-zinc-800 bg-zinc-950 px-2 py-0.5 font-mono text-[11px] text-zinc-400">
              {quota.updated_at
                ? `Synced ${formatLocalHms(quota.updated_at)}`
                : "Waiting for data"}
            </span>
          </div>

          <button
            type="button"
            disabled={refreshing}
            onClick={() => void handleRefresh()}
            className="inline-flex items-center gap-1.5 rounded-lg border border-zinc-800 bg-zinc-950 px-2.5 py-1 text-xs font-medium text-zinc-300 transition hover:border-indigo-500/40 hover:text-indigo-200 disabled:opacity-50"
          >
            <RefreshCw
              className={`h-3 w-3 ${refreshing ? "animate-spin" : ""}`}
            />
            Fetch Quota
          </button>
        </div>

        {error && (
          <div className="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-[11px] text-rose-200">
            {error}
          </div>
        )}

        {/* Section 1: Weekly & Group Limits (Gemini / Claude) */}
        <div className="space-y-2">
          <div className="flex items-center justify-between px-0.5">
            <span className="text-[11px] font-semibold uppercase tracking-wider text-zinc-400">
              Weekly & Group Limits (Gemini / Claude)
            </span>
            <span className="font-mono text-[10px] text-zinc-500">
              {quota.summary_groups.length} buckets
            </span>
          </div>
          {quota.summary_groups.length > 0 ? (
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {quota.summary_groups.map(renderQuotaCard)}
            </div>
          ) : (
            <div className="rounded-lg border border-zinc-800/80 bg-zinc-900/40 px-3 py-2 text-[11px] text-zinc-500">
              Weekly Gemini &amp; Claude summary limits appear once{" "}
              <code className="text-zinc-300">:retrieveUserQuotaSummary</code>{" "}
              traffic is captured.
            </div>
          )}
        </div>

        {/* Section 2: Per-Model Quota */}
        <div className="space-y-2">
          <div className="flex items-center justify-between px-0.5">
            <span className="text-[11px] font-semibold uppercase tracking-wider text-zinc-400">
              Per-Model Quota
            </span>
            <span className="font-mono text-[10px] text-zinc-500">
              {primaryEntries.length} primary
            </span>
          </div>

          {quota.entries.length === 0 ? (
            <div className="flex flex-col items-center justify-center gap-2 rounded-xl border border-zinc-800/80 bg-zinc-900/40 px-4 py-10 text-center">
              <Gauge className="h-6 w-6 text-zinc-600" />
              <p className="text-xs font-medium text-zinc-300">
                No per-model quota snapshot yet
              </p>
              <p className="max-w-md text-[11px] text-zinc-500">
                Click <span className="text-zinc-300">Fetch Quota</span> while
                Antigravity is open, or send traffic through MITM.
              </p>
            </div>
          ) : (
            <div className="space-y-3">
              {primaryEntries.length > 0 && (
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  {primaryEntries.map(renderQuotaCard)}
                </div>
              )}

              {/* Home-style Divider + Hidden / Orchestrator Quota Toggle */}
              {hiddenEntries.length > 0 && (
                <div className="pt-1 space-y-2">
                  <div className="flex items-center gap-3">
                    <div className="h-px flex-1 bg-zinc-800/90" />
                    <button
                      type="button"
                      onClick={() => setShowHidden((v) => !v)}
                      className="inline-flex items-center gap-1.5 rounded-full border border-zinc-800 bg-zinc-900/80 px-3 py-1 text-[11px] font-medium text-zinc-400 transition hover:border-zinc-700 hover:text-zinc-200"
                    >
                      <EyeOff className="h-3 w-3" />
                      {showHidden
                        ? `Hide orchestrator / other models (${hiddenEntries.length})`
                        : `Show orchestrator / other models (${hiddenEntries.length})`}
                      {showHidden ? (
                        <ChevronUp className="h-3 w-3" />
                      ) : (
                        <ChevronDown className="h-3 w-3" />
                      )}
                    </button>
                    <div className="h-px flex-1 bg-zinc-800/90" />
                  </div>

                  {showHidden && (
                    <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                      {hiddenEntries.map(renderQuotaCard)}
                    </div>
                  )}
                </div>
              )}
            </div>
          )}
        </div>

        {/* Section 3: Collapsible Raw Quota JSON */}
        <div className="rounded-xl border border-zinc-800/90 bg-zinc-900/50">
          <div className="flex items-center justify-between px-3.5 py-2">
            <button
              type="button"
              onClick={() => setRawOpen((v) => !v)}
              className="inline-flex items-center gap-1.5 text-xs font-medium text-zinc-300 hover:text-zinc-100"
            >
              {rawOpen ? (
                <ChevronDown className="h-3.5 w-3.5 text-zinc-500" />
              ) : (
                <ChevronRight className="h-3.5 w-3.5 text-zinc-500" />
              )}
              Raw Quota JSON
              <span className="rounded bg-zinc-800 px-1.5 py-0.5 font-mono text-[10px] text-zinc-400">
                GetUserStatus / Summary
              </span>
            </button>

            {quota.raw_summary && (
              <button
                type="button"
                onClick={handleCopyRaw}
                className="inline-flex items-center gap-1 rounded-md border border-zinc-800 bg-zinc-950 px-2 py-1 text-[11px] text-zinc-300 transition hover:border-indigo-500/40 hover:text-indigo-200"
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

          {rawOpen && (
            <pre className="max-h-64 overflow-auto border-t border-zinc-800/80 p-3 font-mono text-[11px] leading-relaxed text-zinc-300 whitespace-pre-wrap break-all">
              {quota.raw_summary ?? "(no quota JSON captured yet)"}
            </pre>
          )}
        </div>
      </div>
    </div>
  );
}
