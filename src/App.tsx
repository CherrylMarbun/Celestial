import { useEffect, useState } from "react";
import {
  Activity,
  Cpu,
  Gauge,
  Globe,
  Home,
  Minimize2,
  Power,
  Sparkles,
  XCircle,
} from "lucide-react";
import { api } from "./api";
import { HomeTab } from "./components/HomeTab";
import { ModelsTab } from "./components/ModelsTab";
import { QuotaTab } from "./components/QuotaTab";
import { TrafficTab } from "./components/TrafficTab";
import { WebSearchTab } from "./components/WebSearchTab";
import type {
  ActiveTab,
  AntigravitySlotInfo,
  MitmStatus,
  ModelTarget,
  ProviderConfig,
  QuotaSnapshot,
  TrafficRecord,
  WebSearchStrategy,
} from "./types";

export function App() {
  const [tab, setTab] = useState<ActiveTab>("home");
  const [status, setStatus] = useState<MitmStatus | null>(null);
  const [slots, setSlots] = useState<AntigravitySlotInfo[]>([]);
  const [providers, setProviders] = useState<ProviderConfig[]>([]);
  const [traffic, setTraffic] = useState<TrafficRecord[]>([]);
  const [quota, setQuota] = useState<QuotaSnapshot>({
    entries: [],
    summary_groups: [],
    account: null,
    raw_summary: null,
    updated_at: null,
  });
  const [webSearchStrategy, setWebSearchStrategy] =
    useState<WebSearchStrategy>("native");
  const [busyToggle, setBusyToggle] = useState(false);
  const [showCloseModal, setShowCloseModal] = useState(false);
  const [busyQuit, setBusyQuit] = useState(false);
  const [bannerError, setBannerError] = useState<string | null>(null);

  useEffect(() => {
    const loadAll = async () => {
      const [s, sl, pr, tr, q, ws] = await Promise.all([
        api.getStatus(),
        api.getSlots(),
        api.getProviders(),
        api.getTraffic(),
        api.getQuota(),
        api.getWebSearchStrategy(),
      ]);
      setStatus(s);
      setSlots(sl);
      setProviders(pr);
      setTraffic(tr);
      setQuota(q);
      setWebSearchStrategy(ws);
    };
    void loadAll().then(() => {
      void api
        .fetchQuota()
        .then(setQuota)
        .catch(() => {});
    });

    let unlistenTraffic: (() => void) | undefined;
    let unlistenQuota: (() => void) | undefined;
    let unlistenClose: (() => void) | undefined;
    let unlistenStatus: (() => void) | undefined;

    void api
      .onTrafficEvent((rec) => {
        setTraffic((prev) => [rec, ...prev].slice(0, 200));
        void api.getSlots().then(setSlots);
      })
      .then((fn) => {
        unlistenTraffic = fn;
      });

    void api
      .onQuotaUpdated((nextQuota) => {
        setQuota(nextQuota);
      })
      .then((fn) => {
        unlistenQuota = fn;
      });

    void api
      .onMitmStatusChanged((nextStatus) => {
        setStatus(nextStatus);
      })
      .then((fn) => {
        unlistenStatus = fn;
      });

    void api
      .onCloseRequested(() => {
        setShowCloseModal(true);
      })
      .then((fn) => {
        unlistenClose = fn;
      });

    return () => {
      unlistenTraffic?.();
      unlistenQuota?.();
      unlistenStatus?.();
      unlistenClose?.();
    };
  }, []);

  const handleToggleMitm = async () => {
    setBusyToggle(true);
    setBannerError(null);
    try {
      const next = await api.toggleMitm();
      setStatus(next);
    } catch (err) {
      setBannerError(String(err));
    } finally {
      setBusyToggle(false);
    }
  };

  const handleMinimizeToTray = async () => {
    setShowCloseModal(false);
    try {
      await api.minimizeToTray();
    } catch (err) {
      setBannerError(String(err));
    }
  };

  const handleFullQuit = async () => {
    setBusyQuit(true);
    try {
      await api.quitApp();
    } catch (err) {
      setBusyQuit(false);
      setShowCloseModal(false);
      setBannerError(String(err));
    }
  };

  const handleSetMapping = async (family: string, target: ModelTarget) => {
    const updated = await api.setMapping(family, target);
    setSlots(updated);
  };

  const handleRemoveMapping = async (family: string) => {
    const updated = await api.removeMapping(family);
    setSlots(updated);
  };

  const handleSaveProvider = async (provider: ProviderConfig) => {
    const updated = await api.saveProvider(provider);
    setProviders(updated);
  };

  const handleDeleteProvider = async (providerId: string) => {
    const updated = await api.deleteProvider(providerId);
    setProviders(updated);
    setSlots(await api.getSlots());
  };

  const handleFetchModels = async (providerId: string) => {
    await api.fetchProviderModels(providerId);
    setProviders(await api.getProviders());
  };

  const handleToggleCaptureFull = async (enabled: boolean) => {
    await api.setCaptureFull(enabled);
    setStatus(await api.getStatus());
  };

  const handleClearTraffic = async () => {
    await api.clearTraffic();
    setTraffic([]);
  };

  const handleRefreshQuota = async () => {
    setQuota(await api.fetchQuota());
  };

  const handleSetWebSearchStrategy = async (next: WebSearchStrategy) => {
    setWebSearchStrategy(await api.setWebSearchStrategy(next));
  };

  useEffect(() => {
    if (tab === "quota" && quota.entries.length === 0) {
      void api
        .fetchQuota()
        .then(setQuota)
        .catch(() => {});
    }
  }, [tab, quota.entries.length]);

  return (
    <div className="min-h-screen bg-zinc-950 text-zinc-100">
      <header className="sticky top-0 z-20 border-b border-zinc-800/80 bg-zinc-950/90 backdrop-blur">
        <div className="mx-auto flex max-w-5xl items-center justify-between gap-3 px-4 py-2.5">
          {/* Brand + Nav Tabs */}
          <div className="flex items-center gap-4">
            <div className="flex items-center gap-2">
              <div className="flex h-7 w-7 items-center justify-center rounded-lg bg-indigo-500/20 text-indigo-400 ring-1 ring-indigo-500/40">
                <Sparkles className="h-3.5 w-3.5" />
              </div>
              <div className="leading-tight">
                <span className="block text-sm font-bold tracking-tight text-zinc-100">
                  Celestial
                </span>
                <span className="block text-[10px] text-zinc-400">
                  Simple Antigravity MITM
                </span>
              </div>
            </div>

            <nav className="flex items-center gap-1 rounded-lg border border-zinc-800/80 bg-zinc-900/70 p-0.5">
              {(
                [
                  ["home", "Home", Home],
                  ["models", "Models", Cpu],
                  ["websearch", "WebSearch", Globe],
                  ["traffic", "Traffic", Activity],
                  ["quota", "Quota", Gauge],
                ] as const
              ).map(([key, label, Icon]) => (
                <button
                  key={key}
                  type="button"
                  onClick={() => setTab(key)}
                  className={`inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition ${
                    tab === key
                      ? "bg-indigo-500/20 text-indigo-200 ring-1 ring-indigo-500/40"
                      : "text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  <Icon className="h-3 w-3" />
                  {label}
                  {key === "traffic" && traffic.length > 0 && (
                    <span className="rounded-full bg-zinc-800 px-1.5 text-[10px] text-zinc-300">
                      {traffic.length}
                    </span>
                  )}
                </button>
              ))}
            </nav>
          </div>

          {/* Single MITM ON/OFF Toggle */}
          <button
            type="button"
            disabled={busyToggle}
            onClick={() => void handleToggleMitm()}
            className={`inline-flex items-center gap-2 rounded-lg border px-3 py-1.5 text-xs font-semibold transition disabled:opacity-50 ${
              status?.running
                ? "border-emerald-500/50 bg-emerald-500/20 text-emerald-200 hover:bg-emerald-500/30"
                : "border-zinc-700 bg-zinc-900 text-zinc-200 hover:border-indigo-500/60"
            }`}
          >
            <Power className="h-3.5 w-3.5" />
            {busyToggle
              ? "Switching..."
              : status?.running
                ? "ON"
                : "OFF"}
          </button>
        </div>
      </header>

      <main className="mx-auto max-w-5xl px-4 py-3.5 space-y-3">
        {bannerError && (
          <div className="flex items-center justify-between rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
            <span>{bannerError}</span>
            <button
              type="button"
              onClick={() => setBannerError(null)}
              className="text-rose-300 hover:text-rose-100"
            >
              Dismiss
            </button>
          </div>
        )}

        {tab === "home" && (
          <HomeTab
            slots={slots}
            providers={providers}
            onSetMapping={handleSetMapping}
            onRemoveMapping={handleRemoveMapping}
            onGoToModels={() => setTab("models")}
          />
        )}

        {tab === "models" && (
          <ModelsTab
            providers={providers}
            onSaveProvider={handleSaveProvider}
            onDeleteProvider={handleDeleteProvider}
            onFetchModels={handleFetchModels}
          />
        )}

        {tab === "websearch" && (
          <WebSearchTab
            strategy={webSearchStrategy}
            onChangeStrategy={handleSetWebSearchStrategy}
            onTestSearch={api.testWebSearch}
          />
        )}

        {tab === "traffic" && (
          <TrafficTab
            records={traffic}
            captureFull={status?.capture_full ?? true}
            onToggleCaptureFull={handleToggleCaptureFull}
            onClear={handleClearTraffic}
          />
        )}

        {tab === "quota" && (
          <QuotaTab quota={quota} onRefresh={handleRefreshQuota} />
        )}
      </main>

      {showCloseModal && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs">
          <div className="w-full max-w-sm rounded-xl border border-zinc-800 bg-zinc-900 p-4 shadow-2xl space-y-3">
            <div>
              <h3 className="text-sm font-semibold text-zinc-100">
                Close Celestial
              </h3>
              <p className="mt-1 text-xs text-zinc-400">
                Minimize to the system tray to keep MITM routing active, or quit
                completely to turn off MITM and restore your hosts file.
              </p>
            </div>

            <div className="flex flex-col gap-2">
              <button
                type="button"
                onClick={() => void handleMinimizeToTray()}
                className="inline-flex w-full items-center justify-center gap-2 rounded-lg border border-indigo-500/40 bg-indigo-500/20 px-3 py-2 text-xs font-semibold text-indigo-200 transition hover:bg-indigo-500/30"
              >
                <Minimize2 className="h-3.5 w-3.5" />
                Minimize to Tray
              </button>

              <button
                type="button"
                disabled={busyQuit}
                onClick={() => void handleFullQuit()}
                className="inline-flex w-full items-center justify-center gap-2 rounded-lg border border-rose-500/40 bg-rose-500/15 px-3 py-2 text-xs font-semibold text-rose-200 transition hover:bg-rose-500/25 disabled:opacity-50"
              >
                <XCircle className="h-3.5 w-3.5" />
                {busyQuit
                  ? "Turning off MITM..."
                  : "Full Close (Turn Off MITM & Quit)"}
              </button>

              <button
                type="button"
                onClick={() => setShowCloseModal(false)}
                className="w-full rounded-lg border border-zinc-800 bg-zinc-950 px-3 py-1.5 text-xs text-zinc-400 transition hover:text-zinc-200"
              >
                Cancel
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

export default App;
