import type { ModelInfo } from "./types";

export interface SearchableModelEntry {
  model: ModelInfo;
  providerId: string;
  providerName: string;
}

export type CapFilter = "all" | "thinking" | "tools" | "vision";

export function formatContextWindow(ctx: number | null): string {
  if (!ctx) return "—";
  if (ctx >= 1_000_000) {
    return `${(ctx / 1_000_000).toFixed(ctx % 1_000_000 === 0 ? 0 : 1)}M`;
  }
  return `${Math.round(ctx / 1000)}K`;
}

/**
 * Splits query into lowercase tokens and requires every token to match across
 * model ID, display name, or provider name, ranked by specificity.
 */
export function rankAndFilterModels(
  entries: SearchableModelEntry[],
  query: string,
  capFilter: CapFilter,
  providerFilter: string,
): SearchableModelEntry[] {
  const tokens = query
    .trim()
    .toLowerCase()
    .split(/[\s/_:-]+/)
    .filter(Boolean);
  const fullQuery = query.trim().toLowerCase();

  const scored: { entry: SearchableModelEntry; score: number }[] = [];

  for (const entry of entries) {
    const { model, providerId, providerName } = entry;
    if (providerFilter !== "all" && providerId !== providerFilter) continue;
    if (capFilter === "thinking" && !model.capabilities.thinking) continue;
    if (capFilter === "tools" && !model.capabilities.tools) continue;
    if (capFilter === "vision" && !model.capabilities.vision) continue;

    if (tokens.length === 0) {
      scored.push({ entry, score: 0 });
      continue;
    }

    const idLower = model.id.toLowerCase();
    const shortId = idLower.includes("/")
      ? idLower.slice(idLower.lastIndexOf("/") + 1)
      : idLower;
    const nameLower = model.name.toLowerCase();
    const provLower = providerName.toLowerCase();
    const haystack = `${idLower} ${nameLower} ${provLower}`;

    if (!tokens.every((t) => haystack.includes(t))) {
      continue;
    }

    let score = 0;
    if (idLower === fullQuery || shortId === fullQuery) score += 1000;
    else if (shortId.startsWith(fullQuery) || idLower.startsWith(fullQuery))
      score += 500;
    else if (idLower.includes(fullQuery)) score += 300;
    else if (nameLower.includes(fullQuery)) score += 200;

    for (const tok of tokens) {
      if (shortId.includes(tok)) score += 40;
      else if (idLower.includes(tok)) score += 25;
      else if (nameLower.includes(tok)) score += 15;
      else if (provLower.includes(tok)) score += 10;
    }

    scored.push({ entry, score });
  }

  if (tokens.length > 0) {
    scored.sort(
      (a, b) =>
        b.score - a.score || a.entry.model.id.localeCompare(b.entry.model.id),
    );
  }
  return scored.map((s) => s.entry);
}
