import { useEffect, useMemo, useState } from "react";
import {
  ArrowRight,
  Check,
  ChevronDown,
  ChevronUp,
  EyeOff,
  Layers,
  Search,
  Sparkles,
  X,
} from "lucide-react";
import type {
  AntigravitySlotInfo,
  ModelTarget,
  ProviderConfig,
} from "../types";
import {
  formatContextWindow,
  rankAndFilterModels,
  type CapFilter,
  type SearchableModelEntry,
} from "../search";
import { CapabilityBadges } from "./CapabilityBadges";

interface HomeTabProps {
  slots: AntigravitySlotInfo[];
  providers: ProviderConfig[];
  onSetMapping: (family: string, target: ModelTarget) => Promise<void>;
  onRemoveMapping: (family: string) => Promise<void>;
  onGoToModels: () => void;
}

export function HomeTab({
  slots,
  providers,
  onSetMapping,
  onRemoveMapping,
  onGoToModels,
}: HomeTabProps) {
  const [modalSlotFamily, setModalSlotFamily] = useState<string | null>(null);
  const [modalSearch, setModalSearch] = useState("");
  const [modalCapFilter, setModalCapFilter] = useState<CapFilter>("all");
  const [modalProviderFilter, setModalProviderFilter] = useState("all");
  const [slotFilter, setSlotFilter] = useState("");
  const [showHidden, setShowHidden] = useState(false);

  useEffect(() => {
    if (!modalSlotFamily) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setModalSlotFamily(null);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [modalSlotFamily]);

  const allModels = useMemo<SearchableModelEntry[]>(() => {
    const out: SearchableModelEntry[] = [];
    const seen = new Set<string>();
    for (const p of providers) {
      if (!p.enabled) continue;
      for (const m of p.models) {
        const key = `${p.id}::${m.id}`;
        if (seen.has(key)) continue;
        seen.add(key);
        out.push({ model: m, providerId: p.id, providerName: p.name });
      }
    }
    return out;
  }, [providers]);

  const modelLookup = useMemo(() => {
    const map = new Map<string, SearchableModelEntry>();
    for (const entry of allModels) {
      map.set(`${entry.model.provider_id}::${entry.model.id}`, entry);
    }
    return map;
  }, [allModels]);

  const filteredSlots = useMemo(() => {
    const q = slotFilter.trim().toLowerCase();
    if (!q) return slots;
    return slots.filter(
      (s) =>
        s.display_name.toLowerCase().includes(q) ||
        s.family.toLowerCase().includes(q) ||
        s.raw_variants.some((v) => v.toLowerCase().includes(q)),
    );
  }, [slots, slotFilter]);

  const primarySlots = useMemo(
    () => filteredSlots.filter((s) => s.is_primary),
    [filteredSlots],
  );
  const hiddenSlots = useMemo(
    () => filteredSlots.filter((s) => !s.is_primary),
    [filteredSlots],
  );

  const modalSlot = useMemo(
    () => slots.find((s) => s.family === modalSlotFamily) ?? null,
    [slots, modalSlotFamily],
  );

  const filteredModalModels = useMemo(
    () =>
      rankAndFilterModels(
        allModels,
        modalSearch,
        modalCapFilter,
        modalProviderFilter,
      ),
    [allModels, modalSearch, modalCapFilter, modalProviderFilter],
  );

  const mappedCount = slots.filter((s) => s.target !== null).length;

  const openModalFor = (family: string) => {
    setModalSlotFamily(family);
    setModalSearch("");
    setModalCapFilter("all");
    setModalProviderFilter("all");
  };

  const renderSlotCard = (slot: AntigravitySlotInfo) => {
    const targetKey = slot.target
      ? `${slot.target.provider_id}::${slot.target.model_id}`
      : null;
    const resolved = targetKey ? modelLookup.get(targetKey) : undefined;
    const providerLabel =
      resolved?.providerName ??
      providers.find((p) => p.id === slot.target?.provider_id)?.name ??
      slot.target?.provider_id;

    return (
      <div
        key={slot.family}
        className={`rounded-lg border transition ${
          slot.target
            ? "border-indigo-500/35 bg-zinc-900/80"
            : "border-zinc-800/90 bg-zinc-900/40"
        }`}
      >
        <div className="grid grid-cols-[minmax(210px,0.95fr)_24px_minmax(260px,1.4fr)] items-center gap-2 p-2.5">
          {/* Left: Model A (Antigravity Family) */}
          <div className="min-w-0">
            <div className="flex items-center gap-1.5">
              <Sparkles
                className={`h-3.5 w-3.5 shrink-0 ${
                  slot.family.startsWith("claude")
                    ? "text-amber-400"
                    : "text-indigo-400"
                }`}
              />
              <span className="truncate text-xs font-semibold text-zinc-100">
                {slot.display_name}
              </span>
              <span className="inline-flex shrink-0 items-center gap-1 rounded border border-zinc-700/70 bg-zinc-800/70 px-1.5 py-0.5 text-[9px] font-medium text-zinc-400">
                <Layers className="h-2.5 w-2.5" />
                All tiers
              </span>
              {slot.is_live && (
                <span className="shrink-0 rounded border border-emerald-500/30 bg-emerald-500/10 px-1 py-0.5 text-[9px] font-medium text-emerald-300">
                  live
                </span>
              )}
            </div>
            <div className="mt-0.5 flex flex-wrap items-center gap-2 pl-5">
              <code className="text-[10px] text-zinc-500">{slot.family}</code>
            </div>
          </div>

          {/* Middle arrow */}
          <div className="flex justify-center">
            <ArrowRight
              className={`h-3.5 w-3.5 ${
                slot.target ? "text-indigo-400" : "text-zinc-600"
              }`}
            />
          </div>

          {/* Right: Model B (Opens Modal) */}
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={() => openModalFor(slot.family)}
              className="flex w-full items-center justify-between gap-2 rounded-md border border-zinc-700/80 bg-zinc-950/90 px-2.5 py-1.5 text-left text-xs transition hover:border-indigo-500/60"
            >
              {slot.target ? (
                <div className="min-w-0 flex-1 space-y-1">
                  <div className="flex items-center gap-1.5">
                    <span className="shrink-0 rounded bg-indigo-500/20 px-1.5 py-0.5 text-[10px] font-semibold text-indigo-300">
                      {providerLabel}
                    </span>
                    <span className="truncate font-mono text-[11px] font-medium text-zinc-100">
                      {slot.target.model_id}
                    </span>
                    {resolved?.model.context_window && (
                      <span className="ml-auto shrink-0 rounded bg-zinc-800 px-1 py-0.5 font-mono text-[9px] text-zinc-300">
                        {formatContextWindow(resolved.model.context_window)}
                      </span>
                    )}
                  </div>
                  {resolved && (
                    <CapabilityBadges
                      capabilities={resolved.model.capabilities}
                      contextWindow={null}
                    />
                  )}
                </div>
              ) : (
                <span className="text-[11px] text-zinc-500">
                  Passthrough (native) — select target...
                </span>
              )}
            </button>

            {slot.target && (
              <button
                type="button"
                title="Reset to passthrough"
                onClick={() => void onRemoveMapping(slot.family)}
                className="rounded-md border border-zinc-800 bg-zinc-950 p-1.5 text-zinc-400 transition hover:border-rose-500/40 hover:text-rose-400"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            )}
          </div>
        </div>
      </div>
    );
  };

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-zinc-800/90 bg-zinc-900/60 px-3 py-2">
        <div>
          <h2 className="text-xs font-semibold text-zinc-100">
            Model Routing (Antigravity → Target)
          </h2>
          <p className="text-[11px] text-zinc-400">
            Active live Antigravity families shown below. One mapping covers all
            tiers.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <div className="relative">
            <Search className="pointer-events-none absolute left-2 top-1.5 h-3.5 w-3.5 text-zinc-500" />
            <input
              type="text"
              value={slotFilter}
              onChange={(e) => setSlotFilter(e.target.value)}
              placeholder="Filter slots..."
              className="w-40 rounded-md border border-zinc-800 bg-zinc-950 py-1 pl-7 pr-2 text-xs text-zinc-200 placeholder-zinc-500 focus:border-indigo-500 focus:outline-none"
            />
          </div>
          <span className="rounded-md border border-indigo-500/30 bg-indigo-500/10 px-2 py-1 text-[11px] font-medium text-indigo-300">
            {mappedCount}/{slots.length} mapped
          </span>
        </div>
      </div>

      {allModels.length === 0 && (
        <div className="flex items-center justify-between rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-200">
          <span>
            No upstream models loaded yet. Add a provider in the Models tab first.
          </span>
          <button
            type="button"
            onClick={onGoToModels}
            className="rounded-md bg-amber-500/20 px-2.5 py-1 font-medium text-amber-100 transition hover:bg-amber-500/30"
          >
            Models →
          </button>
        </div>
      )}

      {/* Primary / Live Slots */}
      <div className="space-y-2">{primarySlots.map(renderSlotCard)}</div>

      {/* Divider + Collapsible Hidden / Legacy / Internal Slots */}
      {hiddenSlots.length > 0 && (
        <div className="pt-2 space-y-2">
          <div className="flex items-center gap-3">
            <div className="h-px flex-1 bg-zinc-800/90" />
            <button
              type="button"
              onClick={() => setShowHidden((v) => !v)}
              className="inline-flex items-center gap-1.5 rounded-full border border-zinc-800 bg-zinc-900/80 px-3 py-1 text-[11px] font-medium text-zinc-400 transition hover:border-zinc-700 hover:text-zinc-200"
            >
              <EyeOff className="h-3 w-3" />
              {showHidden
                ? `Hide other / offline slots (${hiddenSlots.length})`
                : `Show other / offline slots (${hiddenSlots.length})`}
              {showHidden ? (
                <ChevronUp className="h-3 w-3" />
              ) : (
                <ChevronDown className="h-3 w-3" />
              )}
            </button>
            <div className="h-px flex-1 bg-zinc-800/90" />
          </div>

          {showHidden && (
            <div className="space-y-2">{hiddenSlots.map(renderSlotCard)}</div>
          )}
        </div>
      )}

      {/* Target Model Picker Modal */}
      {modalSlot && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4 backdrop-blur-xs"
          onClick={() => setModalSlotFamily(null)}
        >
          <div
            className="flex w-full max-w-2xl flex-col rounded-xl border border-zinc-800 bg-zinc-900 shadow-2xl"
            onClick={(e) => e.stopPropagation()}
          >
            {/* Modal Header */}
            <div className="flex items-center justify-between gap-2 border-b border-zinc-800 px-4 py-3">
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <Sparkles className="h-4 w-4 text-indigo-400" />
                  <h3 className="truncate text-sm font-semibold text-zinc-100">
                    Route {modalSlot.display_name}
                  </h3>
                  <code className="rounded bg-zinc-800 px-1.5 py-0.5 text-[10px] text-zinc-400">
                    {modalSlot.family}
                  </code>
                </div>
              </div>

              <div className="flex items-center gap-2">
                {modalSlot.target && (
                  <button
                    type="button"
                    onClick={async () => {
                      await onRemoveMapping(modalSlot.family);
                      setModalSlotFamily(null);
                    }}
                    className="rounded-md border border-rose-500/40 bg-rose-500/15 px-2.5 py-1 text-[11px] font-medium text-rose-200 transition hover:bg-rose-500/25"
                  >
                    Reset Passthrough
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => setModalSlotFamily(null)}
                  className="rounded-md border border-zinc-800 bg-zinc-950 p-1 text-zinc-400 hover:text-zinc-200"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>
            </div>

            {/* Modal Search & Filters */}
            <div className="flex flex-wrap items-center gap-2 border-b border-zinc-800/80 px-4 py-2.5">
              <div className="relative min-w-[200px] flex-1">
                <Search className="pointer-events-none absolute left-2.5 top-2 h-3.5 w-3.5 text-zinc-500" />
                <input
                  type="text"
                  autoFocus
                  value={modalSearch}
                  onChange={(e) => setModalSearch(e.target.value)}
                  placeholder="Search model (e.g. glm 5, cyber, sonnet, qwen)..."
                  className="w-full rounded-md border border-zinc-700 bg-zinc-950 py-1.5 pl-8 pr-3 text-xs text-zinc-100 placeholder-zinc-500 focus:border-indigo-500 focus:outline-none"
                />
              </div>

              <div className="flex items-center gap-1">
                {(["all", "thinking", "tools", "vision"] as CapFilter[]).map(
                  (f) => (
                    <button
                      key={f}
                      type="button"
                      onClick={() => setModalCapFilter(f)}
                      className={`rounded-md px-2 py-1 text-[11px] capitalize transition ${
                        modalCapFilter === f
                          ? "border border-indigo-500/40 bg-indigo-500/20 text-indigo-200"
                          : "border border-zinc-800 bg-zinc-950 text-zinc-400 hover:text-zinc-200"
                      }`}
                    >
                      {f}
                    </button>
                  ),
                )}
              </div>

              <select
                value={modalProviderFilter}
                onChange={(e) => setModalProviderFilter(e.target.value)}
                className="rounded-md border border-zinc-800 bg-zinc-950 px-2 py-1 text-[11px] text-zinc-300 focus:border-indigo-500 focus:outline-none"
              >
                <option value="all">All providers</option>
                {providers
                  .filter((p) => p.enabled)
                  .map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
              </select>
            </div>

            {/* Modal 2-Column Model Results */}
            <div className="max-h-[340px] overflow-y-auto p-3">
              {filteredModalModels.length === 0 ? (
                <div className="rounded-lg border border-dashed border-zinc-800 py-12 text-center text-xs text-zinc-500">
                  No matching models found. Try fewer keywords or fetch models in
                  the Models tab.
                </div>
              ) : (
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  {filteredModalModels.map(({ model, providerId, providerName }) => {
                    const isSelected =
                      modalSlot.target?.provider_id === providerId &&
                      modalSlot.target?.model_id === model.id;
                    return (
                      <button
                        key={`${providerId}::${model.id}`}
                        type="button"
                        onClick={async () => {
                          await onSetMapping(modalSlot.family, {
                            provider_id: providerId,
                            model_id: model.id,
                          });
                          setModalSlotFamily(null);
                        }}
                        className={`flex flex-col justify-between gap-1.5 rounded-lg border p-2.5 text-left transition ${
                          isSelected
                            ? "border-indigo-500 bg-indigo-500/15"
                            : "border-zinc-800 bg-zinc-950/80 hover:border-indigo-500/50 hover:bg-zinc-950"
                        }`}
                      >
                        <div className="flex w-full items-start justify-between gap-2">
                          <span
                            title={model.id}
                            className="truncate font-mono text-[11px] font-semibold text-zinc-100"
                          >
                            {model.id}
                          </span>
                          <div className="flex shrink-0 items-center gap-1">
                            <span className="rounded border border-zinc-700/70 bg-zinc-800/80 px-1.5 py-0.5 font-mono text-[10px] text-zinc-200">
                              {formatContextWindow(model.context_window)}
                            </span>
                            {isSelected && (
                              <Check className="h-3.5 w-3.5 text-indigo-400" />
                            )}
                          </div>
                        </div>

                        <div className="flex items-center justify-between gap-2">
                          <span className="rounded bg-zinc-900 px-1.5 py-0.5 text-[10px] text-zinc-400">
                            {providerName}
                          </span>
                          <CapabilityBadges
                            capabilities={model.capabilities}
                            contextWindow={null}
                          />
                        </div>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
