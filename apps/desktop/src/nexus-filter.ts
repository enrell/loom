// The filters of the Browse page.
//
// Most of them are the ones the Nexus Mods website offers: a category, a
// language, adult content, download and endorsement counts, and when the mod
// was created or updated. Two are Loom's own: which mods are installed, and
// who made the mod — the API cannot narrow by author and by name at the same
// time, so the author filters the results already loaded.

import type { NexusFilter, NexusModSummary, NexusSortId } from "./api";

export type AdultChoice = "any" | "hide" | "only";
export type DateChoice = "any" | "week" | "month" | "year";
export type InstalledChoice = "any" | "yes" | "no";

export interface BrowseFilter {
  /** The words typed in the search box. */
  query: string;
  /** A sub-category name ("Armour", "Patches", …). */
  category: string | null;
  /** A language name ("English"). */
  language: string | null;
  adult: AdultChoice;
  minDownloads: number | null;
  minEndorsements: number | null;
  updated: DateChoice;
  created: DateChoice;
  /** Only mods with an update file. */
  hasUpdates: boolean;
  /** The author's name, matched against the loaded results. */
  author: string;
  installed: InstalledChoice;
  sort: NexusSortId;
}

export const noBrowseFilter = (): BrowseFilter => ({
  query: "",
  category: null,
  language: null,
  adult: "any",
  minDownloads: null,
  minEndorsements: null,
  updated: "any",
  created: "any",
  hasUpdates: false,
  author: "",
  installed: "any",
  sort: "endorsements",
});

export const SORTS: { id: NexusSortId; label: string }[] = [
  { id: "endorsements", label: "Most endorsed" },
  { id: "relevance", label: "Best match" },
  { id: "downloads", label: "Most downloaded" },
  { id: "unique_downloads", label: "Most unique downloads" },
  { id: "updated", label: "Recently updated" },
  { id: "created", label: "Newest" },
  { id: "name", label: "Name A-Z" },
];

export function sortLabel(id: NexusSortId): string {
  return SORTS.find((s) => s.id === id)?.label ?? "Most endorsed";
}

const DAY = 86400;

/** The filter as the API takes it. */
export function toApi(f: BrowseFilter, offset = 0): NexusFilter {
  const now = Math.floor(Date.now() / 1000);
  const since = (choice: DateChoice): number | undefined => {
    if (choice === "any") return undefined;
    const days = choice === "week" ? 7 : choice === "month" ? 30 : 365;
    return now - days * DAY;
  };
  const filter: NexusFilter = { sort: f.sort };
  if (f.query.trim()) filter.query = f.query.trim();
  if (f.category) filter.category = f.category;
  if (f.language) filter.language = f.language;
  if (f.adult === "hide") filter.adult = false;
  if (f.adult === "only") filter.adult = true;
  if (f.minDownloads !== null) filter.min_downloads = f.minDownloads;
  if (f.minEndorsements !== null) filter.min_endorsements = f.minEndorsements;
  const updated = since(f.updated);
  if (updated !== undefined) filter.updated_after = updated;
  const created = since(f.created);
  if (created !== undefined) filter.created_after = created;
  if (f.hasUpdates) filter.has_updates = true;
  if (offset) filter.offset = offset;
  return filter;
}

/** A filter the user can take off again. */
export interface BrowseChip {
  key: keyof BrowseFilter;
  label: string;
}

export function browseChips(f: BrowseFilter): BrowseChip[] {
  const chips: BrowseChip[] = [];
  if (f.category) chips.push({ key: "category", label: f.category });
  if (f.language) chips.push({ key: "language", label: f.language });
  if (f.adult === "hide") chips.push({ key: "adult", label: "no adult content" });
  if (f.adult === "only") chips.push({ key: "adult", label: "adult content only" });
  if (f.minDownloads !== null) chips.push({ key: "minDownloads", label: `${compact(f.minDownloads)} downloads` });
  if (f.minEndorsements !== null) chips.push({ key: "minEndorsements", label: `${compact(f.minEndorsements)} endorsements` });
  if (f.updated !== "any") chips.push({ key: "updated", label: `updated ${f.updated === "week" ? "this week" : f.updated === "month" ? "this month" : "this year"}` });
  if (f.created !== "any") chips.push({ key: "created", label: `created ${f.created === "month" ? "this month" : "this year"}` });
  if (f.hasUpdates) chips.push({ key: "hasUpdates", label: "has updates" });
  if (f.author.trim()) chips.push({ key: "author", label: `by ${f.author.trim()}` });
  if (f.installed !== "any") chips.push({ key: "installed", label: f.installed === "yes" ? "installed" : "not installed" });
  return chips;
}

function compact(n: number): string {
  if (n >= 1_000_000) return `${+(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${+(n / 1_000).toFixed(1)}k`;
  return String(n);
}

/** How many controls are narrowing the results (the search box apart). */
export function activeFilterCount(f: BrowseFilter): number {
  return browseChips(f).length;
}

/** The filters that narrow the results already loaded, not on the server. */
export function matchesLocal(m: NexusModSummary, f: BrowseFilter, installed: Set<number>): boolean {
  if (f.installed === "yes" && !installed.has(m.mod_id)) return false;
  if (f.installed === "no" && installed.has(m.mod_id)) return false;
  const author = f.author.trim().toLowerCase();
  if (author && !(m.author ?? "").toLowerCase().includes(author)) return false;
  return true;
}

/** Whether any filter narrows the results on the server. */
export function narrowsServer(f: BrowseFilter): boolean {
  const api = toApi(f);
  return Object.keys(api).some((k) => k !== "sort");
}
