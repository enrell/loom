// Browse Nexus Mods natively (search, filters, mod pages with README,
// requirements and files, one-click install), with the real website one click
// away.
import { openUrl } from "@tauri-apps/plugin-opener";
import { api, type NexusFacet, type NexusFacets, type NexusFile, type NexusModPage, type NexusModSummary, type NexusStatus } from "../api";
import { bbcode } from "../bbcode";
import { ago, compact, debounce, errorText, esc, menu, size, toast } from "../dom";
import { icon } from "../icons";
import { activeFilterCount, browseChips, matchesLocal, noBrowseFilter, sortLabel, SORTS, toApi, type BrowseFilter } from "../nexus-filter";
import { go, refreshTitle } from "../shell";
import { installedFromNexus, state, type Page } from "../state";
import { downloadKey, percent, running, startModDownload } from "./downloads";

type Mode = { kind: "search" } | { kind: "mod"; id: number } | { kind: "web"; url: string };

/** How many mods a page of results holds. */
const PAGE = 40;

let mode: Mode = { kind: "search" };
let filter: BrowseFilter = noBrowseFilter();
let filtersOpen = false;
/** The counts the panel shows: how many mods each category and language has. */
let facets: NexusFacets = { categories: [], languages: [] };
/** The results loaded so far, and how many the whole search has. */
let loaded: NexusModSummary[] = [];
let total = 0;
/** The game the results belong to, and the filter they were fetched with. */
let loadedGame = "";
/** The facet counts already fetched, and the search they belong to. */
let facetsFor = { game: "", key: "" };
const pages = new Map<string, NexusModPage>();
let status: NexusStatus | null = null;
/** A Nexus account is saved, so the adult-image switch may be shown. */
let accountSaved = false;
/** Account is saved and the user turned the blur off. */
let revealAdult = false;
let readmeOpen = false;
// Old files are where the builds for earlier game versions live, so they are
// shown until the user hides them.
let showOld = true;
let host: HTMLElement | null = null;
let root: HTMLElement | null = null;

const CATEGORY_ORDER = ["MAIN", "UPDATE", "OPTIONAL", "MISCELLANEOUS", "OLD_VERSION", "ARCHIVED"];
const CATEGORY_LABEL: Record<string, string> = { MAIN: "Main files", UPDATE: "Updates", OPTIONAL: "Optional files", MISCELLANEOUS: "Miscellaneous", OLD_VERSION: "Old versions", ARCHIVED: "Archived" };

function place(): void {
  if (!host?.isConnected) return;
  const r = host.getBoundingClientRect();
  api.browserShow({ x: Math.round(r.left), y: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height) });
}
window.addEventListener("resize", () => { if (state.page === "nexus" && mode.kind === "web") place(); });

function webHome(): string {
  const d = state.overview?.nexus_domain;
  return d ? `https://www.nexusmods.com/games/${d}` : "https://www.nexusmods.com/games";
}

function show(m: Mode): void {
  if (mode.kind === "web" && m.kind !== "web") api.browserHide().catch(() => {});
  mode = m;
  if (state.page !== "nexus") go("nexus");
  else if (root) nexusPage.render(root);
}

/** Shows the Nexus website at `target` inside Loom. */
export function openNexus(target: string): void {
  show({ kind: "web", url: target });
}

/** Shows a mod's page in Browse. */
export function openNexusMod(modId: number): void {
  readmeOpen = false;
  show({ kind: "mod", id: modId });
}

export function onBrowserNavigated(u: string): void {
  if (mode.kind === "web") mode.url = u;
  const input = document.querySelector<HTMLInputElement>("#b-url");
  if (input) input.value = u;
}

/** Re-renders an open mod page after a download changed what's installed. */
export function onDownloadsChanged(): void {
  if (state.page === "nexus" && mode.kind === "mod" && root) nexusPage.render(root);
}

/** Updates progress labels of running downloads in place. */
export function onDownloadProgress(key: string): void {
  const d = running(key);
  if (!d) return;
  document.querySelectorAll<HTMLElement>(`[data-dl="${CSS.escape(key)}"]`).forEach((b) => {
    const p = percent(d);
    b.querySelector(".lbl")!.textContent = p === null ? "Downloading" : `${p}%`;
  });
}

async function nexusStatus(): Promise<NexusStatus | null> {
  status ??= await api.nexusStatus().catch(() => null);
  return status;
}

/** Forget the cached sign-in state (Settings calls this after changes). */
export function resetNexusStatus(): void {
  status = null;
}

async function loadAdultPref(): Promise<void> {
  const s = await api.settings().catch(() => null);
  accountSaved = !!(s && (s.nexus_session_set || s.nexus_api_key_set));
  revealAdult = accountSaved && !!s?.show_adult_images;
}

function blurAdult(adult: boolean): boolean {
  return adult && !revealAdult;
}

function adultToggle(): string {
  if (!accountSaved) return "";
  return `<button type="button" class="adult-toggle" id="adult-switch" role="switch" aria-checked="${revealAdult}" title="Adult images stay blurred until you turn this on"><span class="switch${revealAdult ? " on" : ""}"></span>Show adult images</button>`;
}

function bindAdultToggle(el: HTMLElement): void {
  el.querySelector("#adult-switch")?.addEventListener("click", async () => {
    const next = !revealAdult;
    try {
      await api.settingsSet("show_adult_images", next ? "true" : "false");
      revealAdult = next;
      if (root) void nexusPage.render(root);
    } catch (e) {
      toast(errorText(e), "error");
    }
  });
}

function tile(m: NexusModSummary, installed: boolean): string {
  return `
    <button class="tile-mod" data-mod="${m.mod_id}" title="${esc(m.name)}">
      <div class="shot${blurAdult(m.adult) ? " adult" : ""}">
        ${m.thumbnail ? `<img src="${esc(m.thumbnail)}" loading="lazy" alt="" onerror="this.remove()">` : ""}
        ${m.thumbnail ? "" : `<div class="noimg">${icon("box", "xl")}</div>`}
        ${installed ? `<span class="flag chip ok">${icon("check")}Installed</span>` : m.adult ? `<span class="flag chip">18+</span>` : ""}
      </div>
      <div class="t">${esc(m.name)}</div>
      <div class="by">${esc(m.author ?? "Unknown author")}${m.category ? ` · ${esc(m.category)}` : ""}</div>
      <div class="s">${esc(m.summary ?? "")}</div>
      <div class="stats">
        <span title="Endorsements">${icon("thumb-up")}${compact(m.endorsements)}</span>
        <span title="Downloads">${icon("download")}${compact(m.downloads)}</span>
        ${m.updated_at ? `<span title="Updated ${esc(new Date(m.updated_at).toLocaleDateString())}">${icon("clock")}${esc(ago(m.updated_at))}</span>` : ""}
      </div>
    </button>`;
}

/** One line of the facet list: a value, how many mods have it, whether it is picked. */
function facetList(items: NexusFacet[], picked: string | null, kind: "category" | "language"): string {
  if (!items.length) return `<div class="t3 facet-empty">Nothing to choose from</div>`;
  const rows = items
    .filter((f) => f.count > 0 || f.value === picked)
    .map((f) => `<button class="facet-item${f.value === picked ? " on" : ""}" data-facet="${kind}" data-value="${esc(f.value)}" aria-pressed="${f.value === picked}" title="${esc(f.value)}"><span class="v">${esc(f.value)}</span><span class="n num">${compact(f.count)}</span></button>`)
    .join("");
  return `<button class="facet-item${picked ? "" : " on"}" data-facet="${kind}" data-value="" aria-pressed="${!picked}"><span class="v">All</span></button>${rows}`;
}

async function renderSearch(el: HTMLElement): Promise<void> {
  const game = state.game;
  // The sidebar loads the overview in the background; the search needs its Nexus domain now.
  if (game && state.overview?.id !== game) state.overview = await api.overview(game).catch(() => null);
  await loadAdultPref();
  const opts = <T extends string>(list: { id: T; label: string }[], picked: T) =>
    list.map((o) => `<option value="${o.id}"${o.id === picked ? " selected" : ""}>${o.label}</option>`).join("");
  const adultOptions = [{ id: "any" as const, label: "Show everything" }, { id: "hide" as const, label: "Hide adult content" }, { id: "only" as const, label: "Only adult content" }];
  const countOptions = [{ id: "0", label: "Any" }, { id: "1000", label: "1,000+" }, { id: "10000", label: "10,000+" }, { id: "100000", label: "100,000+" }, { id: "1000000", label: "1,000,000+" }];
  const dateOptions = [{ id: "any" as const, label: "Any time" }, { id: "week" as const, label: "This week" }, { id: "month" as const, label: "This month" }, { id: "year" as const, label: "This year" }];
  const installedOptions = [{ id: "any" as const, label: "All" }, { id: "yes" as const, label: "Installed" }, { id: "no" as const, label: "Not installed" }];

  el.innerHTML = `
    <div class="browse-bar">
      <label class="search">${icon("search")}<input class="input" id="nq" placeholder="${game ? `Search ${esc(state.overview?.name.replace(/^The Elder Scrolls V: /, "") ?? "")} mods` : "Search mods"}" value="${esc(filter.query)}" spellcheck="false" ${game ? "" : "disabled"}><kbd>Ctrl F</kbd></label>
      <button class="btn" id="n-filters-btn" aria-expanded="${filtersOpen}" aria-controls="n-filters" title="Filter by category, language, downloads, endorsements and dates">${icon("filter")}Filters<span class="fcount" id="n-fbadge"></span></button>
      <button class="btn ghost" id="n-sort" title="Sort the results">${icon("arrows-sort")}<span id="n-sort-label">${sortLabel(filter.sort)}</span></button>
      <span class="t3 num" id="ncount"></span>
      <span class="spacer"></span>
      ${adultToggle()}
      <button class="btn ghost" id="to-web" title="Open nexusmods.com inside Loom">${icon("world")}Website</button>
    </div>
    <div class="browse-filters" id="n-filters" ${filtersOpen ? "" : "hidden"}>
      <div class="facets">
        <div class="facet">
          <div class="facet-title">Category</div>
          <div class="facet-list" id="n-cats"></div>
        </div>
        <div class="facet">
          <div class="facet-title">Language</div>
          <div class="facet-list" id="n-langs"></div>
        </div>
        <div class="facet-fields">
          <label class="ffield"><span>Adult content</span><select class="input" id="f-adult">${opts(adultOptions, filter.adult)}</select></label>
          <label class="ffield"><span>Downloads</span><select class="input" id="f-dl">${countOptions.map((o) => `<option value="${o.id}"${String(filter.minDownloads ?? 0) === o.id ? " selected" : ""}>${o.label}</option>`).join("")}</select></label>
          <label class="ffield"><span>Endorsements</span><select class="input" id="f-end">${countOptions.map((o) => `<option value="${o.id}"${String(filter.minEndorsements ?? 0) === o.id ? " selected" : ""}>${o.label}</option>`).join("")}</select></label>
          <label class="ffield"><span>Updated</span><select class="input" id="f-updated">${opts(dateOptions, filter.updated)}</select></label>
          <label class="ffield"><span>Created</span><select class="input" id="f-created">${opts(dateOptions, filter.created)}</select></label>
          <label class="ffield"><span>Status</span><select class="input" id="f-status">${opts([{ id: "any" as const, label: "Any" }, { id: "updates" as const, label: "Has updates" }], filter.hasUpdates ? "updates" : "any")}</select></label>
          <label class="ffield"><span>Installed</span><select class="input" id="f-installed">${opts(installedOptions, filter.installed)}</select></label>
          <label class="ffield"><span>Author</span><input class="input" id="f-author" placeholder="Name of the author" value="${esc(filter.author)}" spellcheck="false" title="Narrows the results already loaded"></label>
        </div>
      </div>
      <div class="frow" id="n-chips"></div>
    </div>
    <div class="scroll" id="nres"></div>`;
  el.querySelector("#to-web")!.addEventListener("click", () => openNexus(webHome()));
  bindAdultToggle(el);
  const box = el.querySelector<HTMLElement>("#nres")!;
  const count = el.querySelector<HTMLElement>("#ncount")!;
  const badge = el.querySelector<HTMLElement>("#n-fbadge")!;
  const filtersBtn = el.querySelector<HTMLElement>("#n-filters-btn")!;
  const panel = el.querySelector<HTMLElement>("#n-filters")!;
  const cats = el.querySelector<HTMLElement>("#n-cats")!;
  const langs = el.querySelector<HTMLElement>("#n-langs")!;
  const chips = el.querySelector<HTMLElement>("#n-chips")!;
  const sortLabelEl = el.querySelector<HTMLElement>("#n-sort-label")!;
  const author = el.querySelector<HTMLInputElement>("#f-author")!;
  let seq = 0;

  if (!game || !state.overview?.nexus_domain) {
    box.innerHTML = `<div class="empty">${icon("world-search", "xl")}<h3>${game ? "This game isn't on Nexus Mods" : "Add a game to browse its mods"}</h3><p>${game ? "Its plugin doesn't name a Nexus Mods domain. You can still use the website." : "Browse shows mods for the selected game."}</p></div>`;
    return;
  }

  /** The filter as the API takes it, as the cache key of a search. */
  const key = () => JSON.stringify(toApi(filter));

  /** A category the API accepts, used when the panel asks for the counts. */
  const hint = () => {
    const counts = new Map<string, number>();
    for (const m of loaded) if (m.category) counts.set(m.category, (counts.get(m.category) ?? 0) + 1);
    let best = "";
    let most = 0;
    for (const [c, n] of counts) if (n > most) { best = c; most = n; }
    return best || "Miscellaneous";
  };

  const paint = () => {
    const n = activeFilterCount(filter);
    badge.textContent = n ? String(n) : "";
    filtersBtn.classList.toggle("on", n > 0);
    sortLabelEl.textContent = sortLabel(filter.sort);
    const shown = shownMods();
    count.textContent = total
      ? `${total.toLocaleString()} mods${shown.length === loaded.length ? "" : ` · ${shown.length} of ${loaded.length} shown`}`
      : "";
    const list = browseChips(filter);
    chips.innerHTML = list.length
      ? `${list.map((c) => `<button class="fchip on" data-chip="${c.key}" title="Take this filter off">${esc(c.label)}${icon("x", "sm")}</button>`).join("")}<button class="btn sm ghost" id="f-clear">Clear all</button>`
      : `<span class="t3">No filters</span><span class="spacer"></span><button class="btn sm ghost" id="f-clear">Clear all</button>`;
    cats.innerHTML = facetList(facets.categories, filter.category, "category");
    langs.innerHTML = facetList(facets.languages, filter.language, "language");
  };

  /** The results the local filters (installed, author) let through. */
  const shownMods = () => {
    const ids = new Set(installedFromNexus().keys());
    return loaded.filter((m) => matchesLocal(m, filter, ids));
  };

  /** Puts the results on screen. The local filters narrow them here. */
  const renderGrid = () => {
    const mine = installedFromNexus();
    const shown = shownMods();
    if (!loaded.length) {
      box.innerHTML = `<div class="empty"><h3>Nothing found${filter.query ? ` for “${esc(filter.query)}”` : ""}</h3><p>Try fewer words, or take a filter off.</p></div>`;
      return;
    }
    if (!shown.length) {
      box.innerHTML = `<div class="empty"><h3>No mod here fits the filter</h3><p>Take the filter off, or load more results.</p></div>`;
      return;
    }
    box.innerHTML = `<div class="mod-grid">${shown.map((m) => tile(m, mine.has(m.mod_id))).join("")}</div>${loaded.length < total ? `<div class="more"><button class="btn" id="more">${icon("chevron-down", "sm")}Load more (${(total - loaded.length).toLocaleString()} left)</button></div>` : ""}`;
  };

  const load = async (reset: boolean) => {
    const my = ++seq;
    if (reset) {
      box.innerHTML = `<div class="loading" style="padding-left:24px">${icon("loader", "spin")}${filter.query ? `Searching for “${esc(filter.query)}”…` : "Loading the most endorsed mods…"}</div>`;
    }
    const k = key();
    const offset = reset ? 0 : loaded.length;
    try {
      const data = await api.nexusSearch(game, toApi(filter, offset), PAGE);
      if (my !== seq) return;
      loaded = reset ? data.mods : [...loaded, ...data.mods];
      total = data.total;
    } catch (e) {
      if (my !== seq) return;
      if (!reset) loaded = loaded.slice(0, offset);
      box.innerHTML = `<div class="empty">${icon("alert-triangle", "xl")}<h3>Couldn't reach Nexus Mods</h3><p class="mono">${esc(String(e))}</p><div class="row"><button class="btn" id="retry">${icon("refresh")}Try again</button></div></div>`;
      box.querySelector("#retry")?.addEventListener("click", () => void load(true));
      return;
    }
    if (my !== seq) return;
    renderGrid();
    paint();
    if (filtersOpen) void loadFacets(k, my);
  };

  const loadFacets = async (k: string, my: number) => {
    if (facetsFor.game === game && facetsFor.key === k) return;
    try {
      const f = await api.nexusFacets(game, toApi(filter), hint());
      if (my !== seq) return;
      // The API counts nothing when the category it was given does not exist
      // in this game: ask again with one of the categories it just listed.
      if (total > 0 && f.categories.length > 0 && f.categories.every((c) => c.count === 0) && f.categories[0].value !== hint()) {
        const again = await api.nexusFacets(game, toApi(filter), f.categories[0].value);
        if (my !== seq) return;
        facets = again;
      } else {
        facets = f;
      }
      facetsFor = { game, key: k };
      paint();
    } catch {
      // The counts are a convenience: the panel still works without them.
    }
  };

  const reload = () => void load(true);

  const input = el.querySelector<HTMLInputElement>("#nq")!;
  const later = debounce((q: string) => { filter.query = q; reload(); }, 350);
  input.addEventListener("input", () => { filter.query = input.value; later(input.value.trim()); });
  input.addEventListener("keydown", (e) => { if (e.key === "Enter") { filter.query = input.value.trim(); reload(); } });

  filtersBtn.addEventListener("click", () => {
    filtersOpen = !filtersOpen;
    panel.hidden = !filtersOpen;
    filtersBtn.setAttribute("aria-expanded", String(filtersOpen));
    if (filtersOpen) void loadFacets(key(), seq);
  });

  el.querySelector("#n-sort")!.addEventListener("click", (e) => {
    const btn = e.currentTarget as HTMLElement;
    menu(btn, SORTS.map((s) => ({
      label: s.label,
      checked: s.id === filter.sort,
      run: () => { filter.sort = s.id; reload(); },
    })), "right");
  });

  panel.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const item = t.closest<HTMLElement>("[data-facet]");
    if (item) {
      const value = item.dataset.value ?? "";
      if (item.dataset.facet === "category") filter.category = value || null;
      else filter.language = value || null;
      reload();
      return;
    }
    const chip = t.closest<HTMLElement>("[data-chip]");
    if (chip) {
      const key = chip.dataset.chip as keyof BrowseFilter;
      if (key === "category" || key === "language") filter[key] = null;
      else if (key === "adult") filter.adult = "any";
      else if (key === "minDownloads" || key === "minEndorsements") filter[key] = null;
      else if (key === "updated" || key === "created") filter[key] = "any";
      else if (key === "hasUpdates") filter.hasUpdates = false;
      else if (key === "author") { filter.author = ""; author.value = ""; }
      else if (key === "installed") filter.installed = "any";
      syncInputs();
      // The author and the installed ones narrow the results already here.
      if (key === "author" || key === "installed") { renderGrid(); paint(); } else reload();
      return;
    }
    if (t.closest("#f-clear")) {
      const query = filter.query;
      filter = { ...noBrowseFilter(), query, sort: filter.sort };
      syncInputs();
      reload();
    }
  });

  const syncInputs = () => {
    el.querySelector<HTMLSelectElement>("#f-adult")!.value = filter.adult;
    el.querySelector<HTMLSelectElement>("#f-dl")!.value = String(filter.minDownloads ?? 0);
    el.querySelector<HTMLSelectElement>("#f-end")!.value = String(filter.minEndorsements ?? 0);
    el.querySelector<HTMLSelectElement>("#f-updated")!.value = filter.updated;
    el.querySelector<HTMLSelectElement>("#f-created")!.value = filter.created;
    el.querySelector<HTMLSelectElement>("#f-status")!.value = filter.hasUpdates ? "updates" : "any";
    el.querySelector<HTMLSelectElement>("#f-installed")!.value = filter.installed;
    author.value = filter.author;
  };

  const select = (id: string, run: (v: string) => void) => {
    el.querySelector<HTMLSelectElement>(`#${id}`)!.addEventListener("change", (e) => run((e.target as HTMLSelectElement).value));
  };
  select("f-adult", (v) => { filter.adult = v as BrowseFilter["adult"]; reload(); });
  select("f-dl", (v) => { filter.minDownloads = v === "0" ? null : Number(v); reload(); });
  select("f-end", (v) => { filter.minEndorsements = v === "0" ? null : Number(v); reload(); });
  select("f-updated", (v) => { filter.updated = v as BrowseFilter["updated"]; reload(); });
  select("f-created", (v) => { filter.created = v as BrowseFilter["created"]; reload(); });
  select("f-status", (v) => { filter.hasUpdates = v === "updates"; reload(); });
  select("f-installed", (v) => { filter.installed = v as BrowseFilter["installed"]; renderGrid(); paint(); });
  author.addEventListener("input", () => { filter.author = author.value; renderGrid(); paint(); });

  box.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const more = t.closest<HTMLButtonElement>("#more");
    if (more) {
      // One page at a time: a second click would ask for the same page twice.
      more.disabled = true;
      more.innerHTML = `${icon("loader", "spin")}${icon("chevron-down", "sm")}Loading…`;
      void load(false);
      return;
    }
    const m = t.closest<HTMLElement>("[data-mod]");
    if (m) openNexusMod(Number(m.dataset.mod));
  });
  await load(true);
}

function fitChip(f: NexusFile): string {
  if (!f.fit || f.fit.verdict === "unknown") return "";
  const ok = f.fit.verdict === "match";
  return ` <span class="chip ${ok ? "ok" : "warn"}" title="${esc(f.fit.reason ?? "")}">${ok ? "fits this game" : "not for this game"}</span>`;
}

function fileButton(p: NexusModPage, f: NexusFile, primary: boolean, signedIn: boolean): string {
  const key = downloadKey(p.mod_info.url, f.file_id);
  const d = running(key);
  const local = installedFromNexus().get(p.mod_info.mod_id);
  const have = local?.meta.nexus?.file_id === f.file_id;
  if (d) {
    const pct = percent(d);
    return `<button class="btn${primary ? " primary" : ""} busy" data-dl="${esc(key)}">${icon("loader")}<span class="lbl">${pct === null ? "Downloading" : `${pct}%`}</span></button>`;
  }
  if (!signedIn) return `<button class="btn${primary ? " primary" : ""}" data-signin title="Downloads need a Nexus Mods account (free is fine)">${icon("login")}Sign in to install</button>`;
  return `<button class="btn${primary && !have ? " primary" : ""}" data-file="${f.file_id}" title="${esc(f.file_name)}">${icon(have ? "refresh" : "download")}${have ? "Reinstall" : "Install"}</button>`;
}

async function renderMod(el: HTMLElement, id: number): Promise<void> {
  const game = state.game!;
  const key = `${game}:${id}`;
  await loadAdultPref();
  el.innerHTML = `
    <div class="browse-bar">
      <button class="btn ghost" id="back">${icon("arrow-left")}Back</button>
      <span class="spacer"></span>
      ${adultToggle()}
      <button class="btn ghost" id="web" title="Open this page on nexusmods.com inside Loom">${icon("world")}Open on the website</button>
    </div>
    <div class="scroll" id="nmod"><div class="loading" style="padding-left:24px">${icon("loader", "spin")}Loading the mod page…</div></div>`;
  const url = `https://www.nexusmods.com/${state.overview?.nexus_domain}/mods/${id}`;
  el.querySelector("#back")!.addEventListener("click", () => show({ kind: "search" }));
  el.querySelector("#web")!.addEventListener("click", () => openNexus(url));
  bindAdultToggle(el);
  const box = el.querySelector<HTMLElement>("#nmod")!;
  let p = pages.get(key);
  const signedIn = (await nexusStatus())?.mode !== "none";
  if (!p) {
    try {
      p = await api.nexusMod(game, id);
      pages.set(key, p);
    } catch (e) {
      box.innerHTML = `<div class="empty">${icon("alert-triangle", "xl")}<h3>Couldn't load this mod</h3><p class="mono">${esc(String(e))}</p></div>`;
      return;
    }
  }
  if (mode.kind !== "mod" || mode.id !== id) return;
  const m = p.mod_info;
  const mine = installedFromNexus();
  const local = mine.get(m.mod_id);
  const files = [...p.files].sort((a, b) => b.uploaded - a.uploaded);
  /** A file that is not labelled as built for another game version. */
  const usable = (f: NexusFile) => f.fit?.verdict !== "mismatch";
  const main = (p.recommended != null ? files.find((f) => f.file_id === p.recommended) : undefined)
    ?? files.find((f) => f.category === "MAIN" && usable(f))
    ?? files.find((f) => !["OLD_VERSION", "ARCHIVED", "REMOVED"].includes(f.category) && usable(f));
  const byCat = new Map<string, NexusFile[]>();
  for (const f of files) if (f.category !== "REMOVED") byCat.set(f.category, [...(byCat.get(f.category) ?? []), f]);
  const cats = [...byCat.keys()].sort((a, b) => (CATEGORY_ORDER.indexOf(a) + 99) % 99 - (CATEGORY_ORDER.indexOf(b) + 99) % 99);
  const reqs = m.requirements ?? [];
  const missingReqs = reqs.filter((r) => !r.external && r.mod_id && !mine.has(r.mod_id));

  box.innerHTML = `
    <div class="mod-page">
      <div style="min-width:0">
        ${m.picture ?? m.thumbnail ? `<div class="mod-hero${blurAdult(m.adult) ? " adult" : ""}"><img src="${esc(m.picture ?? m.thumbnail)}" alt="" onerror="this.parentElement.remove()"></div>` : ""}
        <h2>${esc(m.name)}</h2>
        <div class="stats" style="font-size:13px;margin-top:8px">
          <span>${icon("user")}${esc(m.author ?? "Unknown")}</span>
          ${m.version ? `<span>${icon("tag")}${esc(m.version)}</span>` : ""}
          <span title="Endorsements">${icon("thumb-up")}${m.endorsements.toLocaleString()}</span>
          <span title="Downloads">${icon("download")}${m.downloads.toLocaleString()}</span>
          ${m.updated_at ? `<span title="${esc(new Date(m.updated_at).toLocaleString())}">${icon("clock")}Updated ${esc(ago(m.updated_at))}</span>` : ""}
        </div>
        ${m.summary ? `<p class="lede">${esc(m.summary)}</p>` : ""}
        <div class="row" style="margin-top:18px">
          ${main ? fileButton(p, main, true, signedIn) : `<span class="t3">No file here says it fits this game version. Old versions are listed below; install the one its author says fits.</span>`}
          ${main ? `<span class="t3">${esc(main.name)}${main.version ? ` ${esc(main.version)}` : ""}${main.size ? ` · ${size(main.size)}` : ""}</span>` : ""}
        </div>
        ${p.recommended_note ? `<div class="row t2" style="margin-top:10px;align-items:flex-start">${icon("info", "sm")}<span>${esc(p.recommended_note)}</span></div>` : ""}
        ${local ? `<div class="row t2" style="margin-top:10px">${icon("circle-check", "ok-c")}<span>Installed as <b>${esc(local.name)}</b>${local.meta.version ? ` (${esc(local.meta.version)})` : ""}${local.enabled ? "" : ", disabled in this profile"}</span></div>` : ""}
        ${missingReqs.length ? `<div class="row warn-c" style="margin-top:10px;align-items:flex-start">${icon("alert-triangle")}<span>Needs ${missingReqs.map((r) => esc(r.name)).join(", ")}, which ${missingReqs.length > 1 ? "aren't" : "isn't"} installed.</span></div>` : ""}

        <div class="files">
          ${cats.filter((c) => showOld || !["OLD_VERSION", "ARCHIVED"].includes(c)).map((c) => `
            <div class="group-head"><h3>${esc(CATEGORY_LABEL[c] ?? c)}</h3><span class="t3">${byCat.get(c)!.length}</span></div>
            ${byCat.get(c)!.map((f) => `
              <div class="file">
                <div class="fn">${esc(f.name)}${f.version ? ` <span class="t3" style="font-weight:400">${esc(f.version)}</span>` : ""}${fitChip(f)}</div>
                <div class="fm num">${[f.size ? size(f.size) : "", f.uploaded ? `uploaded ${ago(f.uploaded)}` : "", f.downloads ? `${compact(f.downloads)} downloads` : ""].filter(Boolean).join(" · ")}</div>
                ${f.description ? `<div class="fd">${bbcode(f.description)}</div>` : ""}
                <div class="act">${fileButton(p!, f, false, signedIn)}</div>
              </div>`).join("")}`).join("")}
          ${cats.some((c) => ["OLD_VERSION", "ARCHIVED"].includes(c)) ? `<button class="btn sm ghost" id="old" style="margin-top:10px">${icon(showOld ? "chevron-down" : "chevron-right", "sm")}${showOld ? "Hide" : "Show"} old versions</button>` : ""}
        </div>

        ${m.description ? `
          <div class="group-head" style="margin-top:36px"><h3>Description</h3></div>
          <div class="readme${readmeOpen ? "" : " clamped"}" id="readme">${bbcode(m.description)}</div>
          ${readmeOpen ? "" : `<button class="btn sm" id="more" style="margin-top:8px">${icon("chevron-down", "sm")}Read the full description</button>`}` : ""}
      </div>

      <aside class="mod-aside">
        <div class="block">
          <h4 class="h4">Requirements</h4>
          ${reqs.length ? reqs.map((r) => {
            const have = r.mod_id ? mine.has(r.mod_id) : false;
            const st = r.external ? icon("external-link", "sm t3") : have ? icon("circle-check", "sm ok-c") : icon("alert-triangle", "sm warn-c");
            const label = r.external || !r.mod_id
              ? `<button class="name" data-ext="${esc(r.url ?? "")}" title="${esc(r.notes ?? r.url ?? "")}">${esc(r.name)}</button>`
              : `<button class="name" data-mod="${r.mod_id}" title="${esc(r.notes ?? (have ? "Installed" : "Not installed"))}">${esc(r.name)}</button>`;
            return `<div class="req">${st}${label}</div>${r.notes ? `<div class="t3" style="font-size:12px;margin:-2px 0 4px 22px">${esc(r.notes)}</div>` : ""}`;
          }).join("") : `<div class="t3">None listed</div>`}
        </div>
        ${m.dlc_requirements?.length ? `<div class="block"><h4 class="h4">DLC</h4>${m.dlc_requirements.map((d) => `<div class="req">${icon("disc", "sm t3")}<span class="name">${esc(d.name)}</span></div>`).join("")}</div>` : ""}
        <div class="block">
          <dl class="facts">
            ${m.category ? `<dt>Category</dt><dd>${esc(m.category)}</dd>` : ""}
            <dt>Mod ID</dt><dd class="num">${m.mod_id}</dd>
            <dt>Files</dt><dd class="num">${p.files.length}</dd>
          </dl>
        </div>
        ${m.tags?.length ? `<div class="block"><h4 class="h4">Tags</h4><div class="tags">${m.tags.map((t) => `<span class="chip">${esc(t)}</span>`).join("")}</div></div>` : ""}
        <div class="block"><button class="btn sm ghost" id="ext">${icon("external-link", "sm")}Open in your browser</button></div>
      </aside>
    </div>`;

  box.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const fileBtn = t.closest<HTMLElement>("[data-file]");
    if (fileBtn) {
      const f = p!.files.find((x) => x.file_id === Number(fileBtn.dataset.file))!;
      startModDownload(m.url, m.name, f).then(() => renderMod(el, id));
      return;
    }
    if (t.closest("[data-signin]")) return void go("settings");
    const modLink = t.closest<HTMLElement>("[data-mod]");
    if (modLink) return openNexusMod(Number(modLink.dataset.mod));
    const ext = t.closest<HTMLElement>("[data-ext]");
    if (ext?.dataset.ext) return void openUrl(ext.dataset.ext);
    const a = t.closest<HTMLAnchorElement>("a[data-external]");
    if (a) { e.preventDefault(); openUrl(a.href); return; }
    if (t.closest("#more")) { readmeOpen = true; renderMod(el, id); return; }
    if (t.closest("#old")) { showOld = !showOld; renderMod(el, id); return; }
    if (t.closest("#ext")) openUrl(m.url);
  });
  refreshTitle();
}

function renderWeb(el: HTMLElement, target: string): void {
  el.innerHTML = `
    <div class="webview-bar">
      <button class="btn ghost" id="b-native" title="Back to Browse">${icon("arrow-left")}Browse</button>
      <span style="width:8px"></span>
      <button class="btn ghost icon" id="b-back" title="Back">${icon("arrow-left", "sm")}</button>
      <button class="btn ghost icon" id="b-fwd" title="Forward">${icon("arrow-right", "sm")}</button>
      <button class="btn ghost icon" id="b-reload" title="Reload">${icon("refresh", "sm")}</button>
      <button class="btn ghost icon" id="b-home" title="Game page">${icon("home", "sm")}</button>
      <input class="input" id="b-url" spellcheck="false" value="${esc(target)}">
      <button class="btn ghost icon" id="b-ext" title="Open in your browser">${icon("external-link", "sm")}</button>
    </div>
    <div class="webhost" id="webhost"></div>`;
  host = el.querySelector("#webhost");
  const input = el.querySelector<HTMLInputElement>("#b-url")!;
  const nav = (u: string) => {
    if (!/^[a-z][a-z0-9+.-]*:/i.test(u)) u = "https://" + u;
    if (mode.kind === "web") mode.url = u;
    input.value = u;
    api.browserNavigate(u);
  };
  input.addEventListener("keydown", (e) => { if (e.key === "Enter") nav(input.value.trim()); });
  el.querySelector("#b-native")!.addEventListener("click", () => {
    const m = /nexusmods\.com\/[^/]+\/mods\/(\d+)/.exec(input.value);
    show(m ? { kind: "mod", id: Number(m[1]) } : { kind: "search" });
  });
  el.querySelector("#b-back")!.addEventListener("click", () => api.browserEval("history.back()"));
  el.querySelector("#b-fwd")!.addEventListener("click", () => api.browserEval("history.forward()"));
  el.querySelector("#b-reload")!.addEventListener("click", () => api.browserEval("location.reload()"));
  el.querySelector("#b-home")!.addEventListener("click", () => nav(webHome()));
  el.querySelector("#b-ext")!.addEventListener("click", () => openUrl(input.value));
  requestAnimationFrame(() => { place(); nav(target); });
}

export const nexusPage: Page = {
  needsGame: false,
  title: () => (mode.kind === "web" ? "nexusmods.com" : "Browse Nexus Mods"),
  subtitle: () => (mode.kind === "web" ? "Mod Manager Download links install straight into Loom" : ""),
  async render(el) {
    root = el;
    if (mode.kind === "mod" && !state.game) mode = { kind: "search" };
    if (mode.kind === "web") return renderWeb(el, mode.url);
    host = null;
    // Another game has its own mods, its own categories and its own
    // languages: the filters of the last one would say nothing.
    if (loadedGame !== state.game) {
      loadedGame = state.game ?? "";
      filter = noBrowseFilter();
      filtersOpen = false;
      loaded = [];
      total = 0;
      facets = { categories: [], languages: [] };
      facetsFor = { game: "", key: "" };
    }
    if (mode.kind === "mod") return renderMod(el, mode.id);
    return renderSearch(el);
  },
  leave() {
    api.browserHide().catch(() => {});
    root = null;
  },
};
