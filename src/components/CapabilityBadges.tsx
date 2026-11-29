import { Brain, Eye, Wrench } from "lucide-react";
import type { ModelCapabilities } from "../types";

interface Props {
  capabilities: ModelCapabilities;
  contextWindow?: number | null;
}

export function CapabilityBadges({ capabilities, contextWindow }: Props) {
  return (
    <div className="flex flex-wrap items-center gap-1.5">
      {capabilities.thinking && (
        <span className="inline-flex items-center gap-1 rounded-md border border-violet-500/30 bg-violet-500/10 px-1.5 py-0.5 text-[11px] font-medium text-violet-300">
          <Brain className="h-3 w-3" />
          Thinking
        </span>
      )}
      {capabilities.tools && (
        <span className="inline-flex items-center gap-1 rounded-md border border-sky-500/30 bg-sky-500/10 px-1.5 py-0.5 text-[11px] font-medium text-sky-300">
          <Wrench className="h-3 w-3" />
          Tools
        </span>
      )}
      {capabilities.vision && (
        <span className="inline-flex items-center gap-1 rounded-md border border-emerald-500/30 bg-emerald-500/10 px-1.5 py-0.5 text-[11px] font-medium text-emerald-300">
          <Eye className="h-3 w-3" />
          Vision
        </span>
      )}
      {contextWindow ? (
        <span className="rounded-md border border-zinc-700/70 bg-zinc-800/70 px-1.5 py-0.5 text-[11px] text-zinc-400">
          {Math.round(contextWindow / 1000)}k ctx
        </span>
      ) : null}
    </div>
  );
}
