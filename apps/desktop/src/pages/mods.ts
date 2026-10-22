import { open } from "@tauri-apps/plugin-dialog";
import { api, type Conflict, type ModInfo } from "../api";
import { ago, attempt, busy, confirmBox, copyText, esc, menu, modal, size, toast, type MenuEntry } from "../dom";
import { icon, type IconName } from "../icons";
import { enableReorder } from "../reorder";
import { state, type Page } from "../state";
import { go, refreshSidebar, refreshTitle } from "../shell";
import {
  activeFilterCount, conflictStats, filtersActive, matchesFilters, matchesQuery, noFilters, parseQuery, sortLabel,
  sortMods, sourceText, SORTS, QUERY_HELP, type Flag, type InstalledRange, type QueryContext,
  type SortId, type SourceKind,
} from "../mod-query";
import { openNexusMod } from "./nexus";

type View = "all" | "enabled" | "disabled" | "conflicts";
interface Source { label: string; icon: IconName; title: string }

let selected: string | null = null;
let selection = new Set<string>();
let anchor: string | null = null;
let filter = "";
let filters = noFilters();
let sort: SortId = "priority";
let filtersOpen = false;
let lastGame: string | null = null;
let view: View = "all";
let showFiles = false;
let selectedConflict: number | null = null;
/** Files with more than one enabled provider; shown in the title bar. */
let conflictFiles = 0;

/** Installs archives into the current game, one after another. */
export async function installFiles(files: string[]): Promise<number> {
  const game = state.game;
  if (!game) { toast("Add a game first", "error"); return 0; }
  let ok = 0;
  for (const f of files) {
    const name = f.split(/[\\/]/).pop();
    toast(`Installing ${name}…`, "info", 2500);
    const r = await attempt(() => api.modInstall(game, f));
    if (r) { ok++; selected = r.name; toast(`Installed ${r.name} (${r.files} files)`, "ok"); }
  }
  return ok;
}

export async function installMod(): Promise<void> {
  const picked = await open({ multiple: true, title: "Install mods", filters: [{ name: "Mod archives", extensions: ["zip", "7z", "rar"] }] });
  await installFiles(Array.isArray(picked) ? picked : picked ? [picked] : []);
}

function sourceOf(m: ModInfo): Source {
  const s = sourceText(m);
  const icons: Record<SourceKind, IconName> = { nexus: "world-search", archive: "file-zip", generated: "wand", unknown: "box" };
  return { label: s.label, icon: icons[s.kind], title: s.title };
}

export const modsPage: Page = {
  needsGame: true,
  title: () => "Mods",
  subtitle: () => {
    if (!state.mods.length) return "";
    const on = state.mods.filter((m) => m.enabled).length;
    const bytes = state.mods.reduce((a, m) => a + m.bytes, 0);
    const parts = [`${on} of ${state.mods.length} enabled`];
    if (conflictFiles) parts.push(`${conflictFiles} conflicting file${conflictFiles > 1 ? "s" : ""}`);
    parts.push(size(bytes));
    return parts.join(" · ");
  },
  async render(el) {
    const game = state.game!;
    if (lastGame !== game) {
      lastGame = game;
      filter = "";
      filters = noFilters();
      sort = "priority";
      filtersOpen = false;
      selectedConflict = null;
    }
    const scroll = el.querySelector<HTMLElement>("#mod-rows")?.scrollTop ?? 0;
    const [mods, conflicts] = await Promise.all([api.mods(game), api.conflicts(game).catch(() => [] as Conflict[])]);
    state.mods = mods;
    conflictFiles = conflicts.length;
    const stats = conflictStats(conflicts);
    const patched = new Set(mods.flatMap((m) => (m.meta.patches ? [m.meta.patches] : [])));
    const ctx: QueryContext = { stats, patched };
    let query = parseQuery(filter);
    let queryText = filter.trim();
    const setFilter = (text: string) => { filter = text; query = parseQuery(text); queryText = text.trim(); };
    const facetsOn = () => filtersActive(filters);
    const searchOn = () => !!queryText;
    const narrowing = () => facetsOn() || searchOn();
    const matchesAll = (m: ModInfo) => matchesFilters(m, ctx, filters) && matchesQuery(m, ctx, query);
    const toggleIn = <T,>(set: Set<T>, value: T) => { if (set.has(value)) set.delete(value); else set.add(value); };

    // Keep the previous selection when it still exists.
    const names = new Set(mods.map((m) => m.name));
    selection = new Set([...selection].filter((n) => names.has(n)));
    if (!selected || !names.has(selected)) selected = mods[0]?.name ?? null;
    if (selected && !selection.size) selection.add(selected);
    if (selected && !selection.has(selected)) selection = new Set([selected]);
    anchor = selected;
    if (selectedConflict !== null && selectedConflict >= conflicts.length) selectedConflict = null;

    if (!mods.length) {
      selection.clear();
      filters = noFilters();
      setFilter("");
      el.innerHTML = `
        <div class="empty">
          ${icon("packages", "xl")}
          <h3>No mods in this profile yet</h3>
          <p>Find mods on Nexus Mods and install them in one click, or install archives you already downloaded. You can also drop .zip, .7z or .rar files anywhere on this window.</p>
          <div class="row"><button class="btn primary" id="to-nexus">${icon("world-search")}Browse Nexus Mods</button><button class="btn" id="mod-install">${icon("file-zip")}Install from file</button></div>
        </div>`;
      el.querySelector("#to-nexus")!.addEventListener("click", () => go("nexus"));
      el.querySelector("#mod-install")!.addEventListener("click", async () => { await installMod(); await refreshSidebar(); modsPage.render(el); });
      return;
    }

    const matchView = (m: ModInfo) =>
      view === "all" || (view === "enabled" ? m.enabled : view === "disabled" ? !m.enabled : stats.has(m.name));
    const byName = new Map(mods.map((m) => [m.name, m]));
    const filtered = () => sortMods(mods.filter((m) => matchView(m) && matchesAll(m)), sort, stats);
    const involved = (name: string) => byName.get(name);
    const filteredConflicts = () => conflicts.filter((c) => {
      const providers = [c.winner, ...c.losers];
      if (facetsOn() && !providers.some((n) => { const m = involved(n); return !!m && matchesFilters(m, ctx, filters); })) return false;
      if (!searchOn()) return true;
      if ([c.path, ...providers].join(" ").toLowerCase().includes(queryText.toLowerCase())) return true;
      return providers.some((n) => { const m = involved(n); return !!m && matchesQuery(m, ctx, query); });
    });
    const selectedMods = () => mods.filter((m) => selection.has(m.name));
    const conflictMods = () => new Set(filteredConflicts().flatMap((c) => [c.winner, ...c.losers])).size;
    const count = (v: View) => v === "conflicts"
      ? conflictMods()
      : mods.filter((m) => (v === "all" || (v === "enabled" ? m.enabled : !m.enabled)) && matchesAll(m)).length;
    const viewLabel = (v: View) => v === "conflicts" ? "Conflict mods" : v[0].toUpperCase() + v.slice(1);
    const viewTitle = (v: View) => v === "all" ? "Every mod in the profile"
      : v === "enabled" ? "Mods that are enabled"
      : v === "disabled" ? "Mods that are disabled"
      : `${conflicts.length} file${conflicts.length === 1 ? "" : "s"} shared by ${stats.size} mod${stats.size === 1 ? "" : "s"}`;

    const missing = mods.filter((m) => m.missing);
    const health = [
      missing.length
        ? `<button class="hi danger-c" data-health="missing">${icon("alert-triangle", "sm")}${missing.length} mod${missing.length > 1 ? "s" : ""} with files missing</button>`
        : "",
      conflicts.length
        ? `<button class="hi warn-c" data-health="conflicts">${icon("arrows-exchange", "sm")}${conflicts.length} file conflict${conflicts.length > 1 ? "s" : ""} in ${stats.size} mod${stats.size > 1 ? "s" : ""}</button>`
        : "",
    ].join("");

    const chip = (group: "source" | "flag", value: string, label: string, title = "") => {
      const on = group === "source" ? filters.sources.has(value as SourceKind) : filters.flags.has(value as Flag);
      return `<button class="fchip${on ? " on" : ""}" data-fgroup="${group}" data-fvalue="${value}" aria-pressed="${on}"${title ? ` title="${esc(title)}"` : ""}>${label}</button>`;
    };
    const mb = (bytes: number | null) => bytes === null ? "" : String(+(bytes / (1024 * 1024)).toFixed(2));
    const installedOptions: { id: InstalledRange; label: string }[] = [
      { id: "any", label: "Any time" },
      { id: "week", label: "Last 7 days" },
      { id: "month", label: "Last 30 days" },
      { id: "year", label: "Last year" },
      { id: "older", label: "Older than a year" },
    ];

    el.innerHTML = `
      <div class="mods-page">
        <div class="toolbar">
          <label class="search">${icon("search")}<input class="input" id="mod-filter" placeholder="Search mods or name:sky size:>100mb" value="${esc(filter)}" spellcheck="false" title="Search names and metadata. Use field:value, - to exclude."><kbd>Ctrl F</kbd></label>
          <button class="btn${facetsOn() ? " on" : ""}" id="mod-filters" aria-expanded="${filtersOpen}" aria-controls="mods-filters" title="Filter by source, conflicts, size and more">${icon("filter")}Filters<span class="fcount" id="f-badge">${activeFilterCount(filters) || ""}</span></button>
          <button class="btn ghost" id="mod-sort" title="Sort mods" ${view === "conflicts" ? "hidden" : ""}>${icon("arrows-sort")}${sortLabel(sort)}</button>
          <span class="t3 num" id="mod-count"></span>
          <span class="spacer"></span>
          <button class="btn" id="mod-install" title="Or drop archives on the window">${icon("file-zip")}Install from file</button>
        </div>
        <div class="mods-filters" id="mods-filters" ${filtersOpen ? "" : "hidden"}>
          <div class="frow">
            <span class="flabel">Source</span>
            ${chip("source", "nexus", "Nexus Mods")}${chip("source", "archive", "Archive")}${chip("source", "generated", "Generated")}${chip("source", "unknown", "Unknown")}
          </div>
          <div class="frow">
            <span class="flabel">Content</span>
            ${chip("flag", "conflict", "Has conflicts", "Wins or loses at least one file")}${chip("flag", "clean", "No conflicts", "Shares no files with another mod")}${chip("flag", "wins", "Wins files")}${chip("flag", "loses", "Loses files")}${chip("flag", "patch", "Is a patch", "Translates or patches another mod")}${chip("flag", "patched", "Patched by", "Another installed mod patches this one")}${chip("flag", "missing", "Missing files", "Loom cannot find this mod's files")}
          </div>
          <div class="frow">
            <span class="flabel">Added</span>
            <select class="input" id="f-installed" aria-label="Installed date">${installedOptions.map((o) => `<option value="${o.id}"${filters.installed === o.id ? " selected" : ""}>${o.label}</option>`).join("")}</select>
            <span class="flabel flabel-gap">Size</span>
            <input class="input fnum" id="f-min-size" type="number" min="0" step="1" placeholder="Min" value="${mb(filters.minSize)}" aria-label="Minimum size in MB">
            <span class="t3">to</span>
            <input class="input fnum" id="f-max-size" type="number" min="0" step="1" placeholder="Max" value="${mb(filters.maxSize)}" aria-label="Maximum size in MB">
            <span class="t3">MB</span>
            <span class="flabel flabel-gap">Files</span>
            <span class="t3">at least</span>
            <input class="input fnum" id="f-min-files" type="number" min="0" step="1" placeholder="Min" value="${filters.minFiles ?? ""}" aria-label="Minimum number of files">
            <span class="spacer"></span>
            <button class="btn sm ghost" id="f-clear">Clear all</button>
            <button class="btn sm ghost" id="f-help">${icon("help-circle", "sm")}Syntax</button>
          </div>
        </div>
        <div class="mods-health" id="mods-health">${health}</div>
        <div class="split mods-split">
          <div class="list">
            <div class="mods-tabs">
              <div class="seg" id="views">
                ${(["all", "enabled", "disabled", "conflicts"] as View[]).map((v) => `<button data-view="${v}" class="${view === v ? "on" : ""}" title="${esc(viewTitle(v))}">${viewLabel(v)} <span class="n">${count(v)}</span></button>`).join("")}
              </div>
            </div>
            <div id="mods-head"></div>
            <div class="rows" id="mod-rows" tabindex="0" role="listbox" aria-label="Mods"></div>
            <div class="mods-batch" id="mods-batch" hidden></div>
            <div class="mods-hint" id="mods-hint"></div>
          </div>
          <aside class="panel" id="mod-details"></aside>
        </div>
      </div>`;

    const rows = el.querySelector<HTMLElement>("#mod-rows")!;
    const head = el.querySelector<HTMLElement>("#mods-head")!;
    const detail = el.querySelector<HTMLElement>("#mod-details")!;
    const batchBar = el.querySelector<HTMLElement>("#mods-batch")!;
    const hint = el.querySelector<HTMLElement>("#mods-hint")!;
    const countLabel = el.querySelector<HTMLElement>("#mod-count")!;
    const filtersEl = el.querySelector<HTMLElement>("#mods-filters")!;
    const filtersBtn = el.querySelector<HTMLElement>("#mod-filters")!;
    const filterBadge = el.querySelector<HTMLElement>("#f-badge")!;
    const clearBtn = el.querySelector<HTMLButtonElement>("#f-clear")!;
    const sortBtn = el.querySelector<HTMLElement>("#mod-sort")!;
    const input = el.querySelector<HTMLInputElement>("#mod-filter")!;
    const installedSel = el.querySelector<HTMLSelectElement>("#f-installed")!;
    const minSize = el.querySelector<HTMLInputElement>("#f-min-size")!;
    const maxSize = el.querySelector<HTMLInputElement>("#f-max-size")!;
    const minFiles = el.querySelector<HTMLInputElement>("#f-min-files")!;

    const headHtml = () => view === "conflicts"
      ? `<div class="conflict-head"><span>File conflicts</span><span class="t3">The higher mod wins each file</span></div>`
      : `<div class="grid-head mods-grid"><span></span><span></span><span>#</span><span>Name</span><span>Conflicts</span><span class="r">Size</span></div>`;

    const canReorder = () => view === "all" && sort === "priority" && !narrowing();
    const hintHtml = () => view === "conflicts"
      ? `<span>Click a file for its winner and losers</span><span class="t3">Filters apply to the mods involved</span>`
      : sort !== "priority"
        ? `<span>Sorted by ${esc(sortLabel(sort))}</span><span class="t3">Switch to Priority to drag rows</span><span><kbd>Space</kbd> enables</span>`
        : canReorder()
          ? `<span>Drag rows to change priority</span><span><kbd>Space</kbd> enables</span><span><kbd>Alt ↑↓</kbd> moves</span><span>Right-click for more</span>`
          : `<span>${facetsOn() || searchOn() ? "Clear filters to reorder" : "Switch to All to reorder"}</span><span><kbd>Space</kbd> enables</span><span>Right-click for more</span>`;

    const rowHtml = (m: ModInfo) => {
      const c = stats.get(m.name);
      const drag = canReorder();
      const on = selection.has(m.name);
      const source = sourceOf(m);
      return `
        <div class="grid-row mods-grid${on ? " sel" : ""}${m.enabled ? "" : " off"}" data-name="${esc(m.name)}"${drag ? " data-drag" : ""} data-base="0" role="option" aria-selected="${on}" title="${esc(`${m.name}${m.meta.version ? ` ${m.meta.version}` : ""} · priority ${m.priority} · ${source.label}`)}">
          <span class="grip">${drag ? icon("grip", "sm") : ""}</span>
          <span class="check${m.enabled ? " on" : ""}" data-toggle role="checkbox" aria-checked="${m.enabled}" title="${m.enabled ? "Disable" : "Enable"} (Space)">${icon("check")}</span>
          <span class="idx">${m.priority}</span>
          <span class="name"><span>${esc(m.name)}</span>${m.meta.version ? `<span class="ver t3">${esc(m.meta.version)}</span>` : ""}${m.missing ? `<span class="chip danger">${icon("alert-triangle")}files missing</span>` : ""}${m.meta.patches ? `<span class="chip" title="Patch for ${esc(m.meta.patches)}">${icon("puzzle")}patch</span>` : ""}${m.meta.generated_by ? `<span class="chip accent" title="Output of ${esc(m.meta.generated_by)}">${icon("wand")}generated</span>` : ""}</span>
          <span class="conf-sum num" title="${c ? `Wins ${c.wins} file(s) over ${c.over.size} mod(s), loses ${c.loses} to ${c.under.size} mod(s)` : "No file conflicts"}">${c ? `${icon("arrows-exchange", "sm")}${c.wins ? `<span class="ok-c">+${c.wins}</span>` : ""}${c.loses ? `<span class="warn-c">−${c.loses}</span>` : ""}` : ""}</span>
          <span class="r t2 num">${size(m.bytes)}</span>
        </div>`;
    };

    const conflictHtml = (c: Conflict, i: number) => `
      <div class="conflict-row${i === selectedConflict ? " sel" : ""}" data-conflict="${i}" role="option" aria-selected="${i === selectedConflict}" title="${esc(c.path)}">
        <span class="cf-icon">${icon("arrows-exchange", "sm")}</span>
        <span class="cf-body">
          <span class="cf-path">${esc(c.path)}</span>
          <span class="cf-meta"><b class="ok-c">${esc(c.winner)}</b> <span>wins over</span> ${c.losers.map((l) => esc(l)).join(", ")}</span>
        </span>
        <span class="cf-count">${c.losers.length} loser${c.losers.length > 1 ? "s" : ""}</span>
      </div>`;

    const noMatches = () => {
      const what = view === "conflicts" ? "file conflicts" : view === "enabled" ? "enabled mods" : view === "disabled" ? "disabled mods" : "mods";
      const why = searchOn() ? ` match “${esc(filter)}”` : facetsOn() ? " match the current filters" : "";
      return `<div class="empty"><p>No ${what}${why}.</p>${narrowing() ? `<button class="btn sm" id="empty-clear">Clear filters</button>` : ""}</div>`;
    };

    const scrollTo = (attr: string, value: string) => {
      const target = [...rows.querySelectorAll<HTMLElement>(`[${attr}]`)].find((r) => r.dataset[attr === "data-name" ? "name" : "conflict"] === value);
      target?.scrollIntoView({ block: "nearest" });
    };

    const paint = () => {
      rows.querySelectorAll<HTMLElement>("[data-name]").forEach((r) => {
        const on = selection.has(r.dataset.name!);
        r.classList.toggle("sel", on);
        r.setAttribute("aria-selected", String(on));
      });
      rows.querySelectorAll<HTMLElement>("[data-conflict]").forEach((r) => {
        const on = Number(r.dataset.conflict) === selectedConflict;
        r.classList.toggle("sel", on);
        r.setAttribute("aria-selected", String(on));
      });
    };

    const updateBatch = () => {
      const list = selectedMods();
      if (view === "conflicts" || list.length < 2) {
        batchBar.hidden = true;
        batchBar.innerHTML = "";
        return;
      }
      const allOn = list.every((m) => m.enabled);
      batchBar.hidden = false;
      batchBar.innerHTML = `
        <span class="sel-count">${list.length} selected</span>
        <span class="t3">${list.filter((m) => m.enabled).length} enabled</span>
        <span class="spacer"></span>
        <button class="btn sm" data-batch="toggle">${icon(allOn ? "x" : "check", "sm")}${allOn ? "Disable" : "Enable"}</button>
        <button class="btn sm" data-batch="top" title="Move above every other mod">${icon("arrow-bar-to-up", "sm")}Top</button>
        <button class="btn sm" data-batch="bottom" title="Move below every other mod">${icon("arrow-bar-to-down", "sm")}Bottom</button>
        <button class="btn sm ghost danger icon" data-batch="remove" title="Remove the selected mods">${icon("trash", "sm")}</button>
        <button class="btn sm ghost icon" data-batch="clear" title="Clear selection">${icon("x", "sm")}</button>`;
    };

    const currentConflict = (): Conflict | undefined => {
      const list = filteredConflicts();
      return selectedConflict !== null ? list[selectedConflict] : undefined;
    };

    const conflictLinks = (map: Map<string, number>, up: boolean) =>
      [...map].sort((a, b) => b[1] - a[1]).map(([n, k]) => `
        <button class="conf" data-goto="${esc(n)}">
          ${icon(up ? "arrow-bar-to-up" : "arrow-bar-to-down", up ? "sm ok-c" : "sm warn-c")}
          <span class="ellipsis">${esc(n)}</span>
          <span class="n num">${k} file${k > 1 ? "s" : ""}</span>
        </button>`).join("");

    const modDetails = (m: ModInfo) => {
      const c = stats.get(m.name);
      const source = sourceOf(m);
      const patchInstalled = m.meta.patches ? mods.some((x) => x.name === m.meta.patches) : false;
      const patchedBy = mods.filter((x) => x.meta.patches === m.name);
      const priority = m.priority === 0 ? "0, highest" : m.priority === mods.length - 1 ? `${m.priority}, lowest` : String(m.priority);
      return `
        <div class="row" style="align-items:flex-start">
          <div style="flex:1;min-width:0">
            <h2>${esc(m.name)}</h2>
            <div class="meta">${[m.meta.version ? `Version ${esc(m.meta.version)}` : "", `Priority ${priority}`].filter(Boolean).join(" · ")}</div>
          </div>
          <span class="switch${m.enabled ? " on" : ""}" data-toggle-panel role="switch" aria-checked="${m.enabled}" title="${m.enabled ? "Enabled" : "Disabled"}"></span>
        </div>
        <div class="panel-actions">
          ${m.meta.nexus ? `<button class="btn sm" data-act="nexus">${icon("world-search", "sm")}View on Nexus</button>` : ""}
          <button class="btn sm" data-act="top" title="Highest priority: wins every conflict">${icon("arrow-bar-to-up", "sm")}To top</button>
          <button class="btn sm" data-act="bottom" title="Lowest priority">${icon("arrow-bar-to-down", "sm")}To bottom</button>
        </div>
        <section>
          <dl class="facts">
            <dt>Files</dt><dd class="num">${m.files.toLocaleString()}</dd>
            <dt>Size</dt><dd class="num">${size(m.bytes)}</dd>
            <dt>Source</dt><dd class="row" style="gap:6px">${icon(source.icon, "sm")}<span class="ellipsis" title="${esc(source.title)}">${esc(source.label)}</span></dd>
            ${m.meta.installed ? `<dt>Installed</dt><dd title="${esc(new Date(m.meta.installed * 1000).toLocaleString())}">${esc(ago(m.meta.installed))}</dd>` : ""}
            ${m.meta.generated_by && m.meta.source ? `<dt>Output</dt><dd>${esc(m.meta.generated_by)}</dd>` : ""}
            ${m.meta.patches ? `<dt>Patch for</dt><dd>${patchInstalled ? `<button class="link-btn" data-goto="${esc(m.meta.patches)}">${esc(m.meta.patches)}</button>` : `${esc(m.meta.patches)} <span class="t3">(not installed)</span>`}</dd>` : ""}
            ${patchedBy.length ? `<dt>Patched by</dt><dd class="stack">${patchedBy.map((x) => `<button class="link-btn" data-goto="${esc(x.name)}">${esc(x.name)}</button>`).join("")}</dd>` : ""}
          </dl>
        </section>
        ${m.missing ? `<section><div class="row danger-c" style="align-items:flex-start">${icon("alert-triangle")}<span>This mod's folder is missing. Reinstall it or remove it from the list.</span></div></section>` : ""}
        ${c ? `
          <section>
            <div class="section-head"><h4>Conflicts</h4><span class="t3 num">${c.paths.length} file${c.paths.length > 1 ? "s" : ""}</span></div>
            ${c.over.size ? `<div class="conf-title ok-c">Wins over ${c.over.size} mod${c.over.size > 1 ? "s" : ""}</div><div class="conf-list">${conflictLinks(c.over, true)}</div>` : ""}
            ${c.under.size ? `<div class="conf-title warn-c">Loses to ${c.under.size} mod${c.under.size > 1 ? "s" : ""}</div><div class="conf-list">${conflictLinks(c.under, false)}</div>` : ""}
            <button class="btn sm ghost" data-act="files" title="Show the paths this mod wins and loses">${icon(showFiles ? "chevron-down" : "chevron-right", "sm")}${showFiles ? "Hide files" : "Show files"}</button>
            ${showFiles ? `<div class="file-list">${c.paths.slice(0, 60).map((p) => `<div class="file-row${p.winner === m.name ? "" : " t3"}" data-conflict-path="${esc(p.path)}" title="${esc(p.path)}: ${p.winner === m.name ? "wins" : `loses to ${esc(p.winner)}`}">${icon(p.winner === m.name ? "check" : "x", p.winner === m.name ? "sm ok-c" : "sm warn-c")}<span class="ellipsis">${esc(p.path)}</span></div>`).join("")}${c.paths.length > 60 ? `<div class="t3">and ${c.paths.length - 60} more</div>` : ""}</div>` : ""}
          </section>`
        : `<section><p class="t3" style="margin:0">No file conflicts with other enabled mods.</p></section>`}
        <section class="mod-danger"><button class="btn sm ghost danger" data-act="remove" title="Remove mod (Delete)">${icon("trash", "sm")}Remove mod</button></section>`;
    };

    const selectionDetails = () => {
      const list = selectedMods().sort((a, b) => a.priority - b.priority);
      const on = list.filter((m) => m.enabled).length;
      const bytes = list.reduce((a, m) => a + m.bytes, 0);
      const files = list.reduce((a, m) => a + m.files, 0);
      return `
        <h2>${list.length} mods selected</h2>
        <div class="meta">${on} enabled · ${files.toLocaleString()} files · ${size(bytes)}</div>
        <p class="t3" style="margin-top:12px">Enable, move or remove them together from the bar under the list.</p>
        <section>
          <div class="section-head"><h4>Selected</h4><button class="btn sm ghost" data-act="clear-selection">${icon("x", "sm")}Clear</button></div>
          <div class="sel-list">${list.map((m) => `
            <button class="sel-item" data-goto="${esc(m.name)}">
              ${icon(m.enabled ? "circle-check" : "x", m.enabled ? "sm ok-c" : "sm t3")}
              <span class="ellipsis">${esc(m.name)}</span>
              <span class="t3 num">${size(m.bytes)}</span>
            </button>`).join("")}</div>
        </section>`;
    };

    const conflictDetails = () => {
      const c = currentConflict();
      if (!c) return `<div class="empty"><p class="t3">Select a file conflict to see its mods.</p></div>`;
      const winner = mods.find((m) => m.name === c.winner);
      return `
        <h2 class="path-title">${esc(c.path)}</h2>
        <div class="meta">${c.losers.length + 1} enabled mods provide this file</div>
        <section>
          <div class="section-head"><h4>Winner</h4><span class="chip ok">${icon("check")}wins</span></div>
          <button class="conf-mod" data-goto="${esc(c.winner)}">
            ${icon("arrow-bar-to-up", "sm ok-c")}
            <span class="ellipsis">${esc(c.winner)}</span>
            <span class="t3">priority ${winner?.priority ?? "?"}</span>
          </button>
        </section>
        <section>
          <h4>Overridden by ${c.losers.length} mod${c.losers.length > 1 ? "s" : ""}</h4>
          <div class="conf-list">${c.losers.map((l) => {
            const loser = mods.find((m) => m.name === l);
            return `<div class="conf-mod-row">
              <button class="conf-mod" data-goto="${esc(l)}">
                ${icon("arrow-bar-to-down", "sm warn-c")}
                <span class="ellipsis">${esc(l)}</span>
                <span class="t3">priority ${loser?.priority ?? "?"}</span>
              </button>
              ${winner ? `<button class="btn sm ghost" data-raise="${esc(l)}" title="Move above ${esc(c.winner)} so it wins this file">${icon("arrow-bar-to-up", "sm")}Put above</button>` : ""}
            </div>`;
          }).join("")}</div>
        </section>
        <section><p class="t3" style="margin:0">Loom gives each file to the mod higher in the list. Put a mod above the winner to change this file.</p></section>`;
    };

    const details = () => {
      if (view === "conflicts") { detail.innerHTML = conflictDetails(); return; }
      if (selection.size > 1) { detail.innerHTML = selectionDetails(); return; }
      const m = mods.find((x) => x.name === selected);
      detail.innerHTML = m ? modDetails(m) : `<div class="empty"><p class="t3">Select a mod to see its details.</p></div>`;
    };

    const paintCounts = () => {
      el.querySelectorAll<HTMLElement>("#views [data-view]").forEach((b) => {
        const n = b.querySelector<HTMLElement>(".n");
        if (n) n.textContent = String(count(b.dataset.view as View));
      });
    };

    const paintFilterControls = () => {
      const n = activeFilterCount(filters);
      filterBadge.textContent = n ? String(n) : "";
      filtersBtn.classList.toggle("on", n > 0);
      clearBtn.disabled = n === 0 && !searchOn();
      filtersEl.querySelectorAll<HTMLElement>("[data-fgroup]").forEach((b) => {
        const on = b.dataset.fgroup === "source"
          ? filters.sources.has(b.dataset.fvalue as SourceKind)
          : filters.flags.has(b.dataset.fvalue as Flag);
        b.classList.toggle("on", on);
        b.setAttribute("aria-pressed", String(on));
      });
    };

    const syncFilterInputs = () => {
      installedSel.value = filters.installed;
      minSize.value = mb(filters.minSize);
      maxSize.value = mb(filters.maxSize);
      minFiles.value = filters.minFiles === null ? "" : String(filters.minFiles);
    };

    const clearAll = () => {
      filters = noFilters();
      setFilter("");
      input.value = "";
      syncFilterInputs();
      rows.scrollTop = 0;
      renderList();
    };

    const renderList = () => {
      head.innerHTML = headHtml();
      hint.innerHTML = hintHtml();
      let shown = 0;
      if (view === "conflicts") {
        const list = filteredConflicts();
        shown = list.length;
        if (!list.length) selectedConflict = null;
        else if (selectedConflict === null || selectedConflict < 0 || selectedConflict >= list.length) selectedConflict = 0;
        rows.classList.add("conflict-rows");
        rows.setAttribute("aria-label", "File conflicts");
        rows.innerHTML = list.length ? list.map(conflictHtml).join("") : noMatches();
      } else {
        const list = filtered();
        shown = list.length;
        // Drop hidden mods from the selection so batch actions never touch them.
        const visible = new Set(list.map((m) => m.name));
        selection = new Set([...selection].filter((n) => visible.has(n)));
        if (!selection.size) {
          selected = list[0]?.name ?? null;
          if (selected) selection.add(selected);
        } else if (!selected || !visible.has(selected)) selected = [...selection][0] ?? null;
        if (!anchor || !visible.has(anchor)) anchor = selected;
        rows.classList.remove("conflict-rows");
        rows.setAttribute("aria-label", "Mods");
        rows.innerHTML = list.length ? list.map(rowHtml).join("") : noMatches();
      }
      countLabel.textContent = narrowing() ? `${shown} of ${view === "conflicts" ? conflicts.length : mods.length}` : "";
      paintCounts();
      paint();
      details();
      updateBatch();
      paintFilterControls();
    };

    const selectMod = (name: string, opts: { toggle?: boolean; range?: boolean } = {}) => {
      if (view === "conflicts") return;
      if (opts.range && anchor) {
        const list = filtered();
        const a = list.findIndex((m) => m.name === anchor);
        const b = list.findIndex((m) => m.name === name);
        if (a >= 0 && b >= 0) {
          const [lo, hi] = a < b ? [a, b] : [b, a];
          selection = new Set(list.slice(lo, hi + 1).map((m) => m.name));
        } else selection = new Set([name]);
      } else if (opts.toggle) {
        if (selection.has(name)) {
          selection.delete(name);
          if (!selection.size) {
            selection.add(name);
            selected = name;
          } else if (selected === name) {
            selected = [...selection][selection.size - 1] ?? name;
          }
        } else {
          selection.add(name);
          selected = name;
          anchor = name;
        }
      } else {
        selection = new Set([name]);
        selected = name;
        anchor = name;
      }
      if (!opts.range) anchor = name;
      paint();
      details();
      updateBatch();
    };

    const selectConflict = (i: number) => {
      selectedConflict = i;
      paint();
      details();
    };

    const syncViewButtons = () =>
      el.querySelectorAll<HTMLElement>("#views [data-view]").forEach((b) => b.classList.toggle("on", b.dataset.view === view));

    const setView = (v: View) => {
      view = v;
      syncViewButtons();
      sortBtn.hidden = v === "conflicts";
      if (v === "conflicts") selectedConflict = 0;
      renderList();
      rows.scrollTop = 0;
    };

    const jumpToMod = (name: string) => {
      const m = mods.find((x) => x.name === name);
      if (!m) return;
      if (!matchesAll(m)) {
        if (searchOn()) { setFilter(""); input.value = ""; }
        if (facetsOn()) { filters = noFilters(); syncFilterInputs(); }
      }
      if (view !== "all") {
        view = "all";
        syncViewButtons();
        sortBtn.hidden = false;
      }
      selected = name;
      selection = new Set([name]);
      anchor = name;
      renderList();
      scrollTo("data-name", name);
      rows.focus({ preventScroll: true });
    };

    const focusConflict = (path: string) => {
      view = "conflicts";
      syncViewButtons();
      sortBtn.hidden = true;
      const found = () => filteredConflicts().some((c) => c.path === path);
      if (!found() && searchOn()) { setFilter(""); input.value = ""; }
      if (!found() && facetsOn()) { filters = noFilters(); syncFilterInputs(); }
      selectedConflict = filteredConflicts().findIndex((c) => c.path === path);
      renderList();
      if (selectedConflict !== null && selectedConflict >= 0) scrollTo("data-conflict", String(selectedConflict));
      rows.focus({ preventScroll: true });
    };

    const toggle = async (name: string) => {
      const m = mods.find((x) => x.name === name);
      if (!m) return;
      m.enabled = !m.enabled;
      renderList();
      if ((await attempt(() => api.modSetEnabled(game, name, m.enabled))) === undefined) {
        m.enabled = !m.enabled;
        renderList();
      } else await modsPage.render(el);
      await refreshSidebar();
    };

    const toggleMany = async (enabled: boolean) => {
      let ok = 0;
      for (const m of selectedMods()) {
        if (m.enabled === enabled) continue;
        m.enabled = enabled;
        if ((await attempt(() => api.modSetEnabled(game, m.name, enabled))) !== undefined) ok++;
        else m.enabled = !enabled;
      }
      if (ok) await modsPage.render(el);
      else renderList();
      await refreshSidebar();
      if (ok) toast(`${enabled ? "Enabled" : "Disabled"} ${ok} mod${ok > 1 ? "s" : ""}`, "ok", 2200);
    };

    const move = async (name: string, index: number) => {
      const to = Math.max(0, Math.min(mods.length - 1, index));
      if ((await attempt(() => api.modMove(game, name, to))) === undefined) return;
      selected = name;
      selection = new Set([name]);
      anchor = name;
      await modsPage.render(el);
      await refreshSidebar();
      el.querySelector<HTMLElement>("#mod-rows")?.focus();
    };

    const moveMany = async (where: "top" | "bottom") => {
      const list = selectedMods().sort((a, b) => a.priority - b.priority);
      if (!list.length) return;
      const ordered = where === "top" ? [...list].reverse() : list;
      for (const m of ordered) {
        if ((await attempt(() => api.modMove(game, m.name, where === "top" ? 0 : mods.length - 1))) === undefined) break;
      }
      selected = list[0].name;
      selection = new Set(list.map((m) => m.name));
      anchor = selected;
      await modsPage.render(el);
      await refreshSidebar();
      toast(`Moved ${list.length} mod${list.length > 1 ? "s" : ""} to the ${where}`, "ok", 2200);
    };

    const removeMany = async (names: string[]) => {
      if (!names.length) return;
      const label = names.length === 1 ? names[0] : `${names.length} mods`;
      const files = names.length === 1 ? "Its files are" : "Their files are";
      if (!(await confirmBox(`Remove ${label}?`, `${files} deleted from Loom's library. The game folder is not affected. This can't be undone.`, names.length === 1 ? "Remove mod" : "Remove mods", true))) return;
      let ok = 0;
      for (const n of names) if ((await attempt(() => api.modRemove(game, n))) !== undefined) ok++;
      if (ok) toast(`Removed ${ok} mod${ok > 1 ? "s" : ""}`, "ok");
      selection.clear();
      selected = null;
      showFiles = false;
      await modsPage.render(el);
      await refreshSidebar();
    };

    const remove = (name: string) => removeMany([name]);

    const openRowMenu = (m: ModInfo) => {
      const row = [...rows.querySelectorAll<HTMLElement>("[data-name]")].find((r) => r.dataset.name === m.name);
      if (!row) return;
      const entries: MenuEntry[] = [{ head: m.name }];
      entries.push({ label: m.enabled ? "Disable" : "Enable", icon: m.enabled ? "x" : "check", run: () => void toggle(m.name) });
      entries.push("sep");
      entries.push({ label: "Move to top", icon: "arrow-bar-to-up", run: () => void move(m.name, 0) });
      if (m.priority > 0) entries.push({ label: "Move up", icon: "arrow-bar-to-up", run: () => void move(m.name, m.priority - 1) });
      if (m.priority < mods.length - 1) entries.push({ label: "Move down", icon: "arrow-bar-to-down", run: () => void move(m.name, m.priority + 1) });
      entries.push({ label: "Move to bottom", icon: "arrow-bar-to-down", run: () => void move(m.name, mods.length - 1) });
      if (m.meta.nexus) {
        entries.push("sep", { label: "View on Nexus", icon: "world-search", run: () => openNexusMod(m.meta.nexus!.mod_id) });
      }
      entries.push({ label: "Copy name", icon: "copy", run: () => void copyText(m.name) });
      entries.push("sep", { label: "Remove", icon: "trash", danger: true, run: () => void remove(m.name) });
      menu(row, entries, "right");
    };

    renderList();
    rows.focus({ preventScroll: true });
    rows.scrollTop = scroll;

    rows.addEventListener("click", (e) => {
      const t = e.target as HTMLElement;
      if (t.closest("#empty-clear")) { clearAll(); return; }
      rows.focus({ preventScroll: true });
      if (view === "conflicts") {
        const c = t.closest<HTMLElement>("[data-conflict]");
        if (c) selectConflict(Number(c.dataset.conflict));
        return;
      }
      const row = t.closest<HTMLElement>(".grid-row");
      if (!row) return;
      if (t.closest("[data-toggle]")) { void toggle(row.dataset.name!); return; }
      selectMod(row.dataset.name!, { toggle: e.ctrlKey || e.metaKey, range: e.shiftKey });
    });
    rows.addEventListener("dblclick", (e) => {
      const t = e.target as HTMLElement;
      if (view === "conflicts") return;
      const row = t.closest<HTMLElement>(".grid-row");
      if (row && !t.closest("[data-toggle]")) void toggle(row.dataset.name!);
    });
    rows.addEventListener("contextmenu", (e) => {
      if (view === "conflicts") return;
      const row = (e.target as HTMLElement).closest<HTMLElement>(".grid-row");
      if (!row) return;
      const m = mods.find((x) => x.name === row.dataset.name);
      if (!m) return;
      e.preventDefault();
      rows.focus({ preventScroll: true });
      selected = m.name;
      selection = new Set([m.name]);
      anchor = m.name;
      paint();
      details();
      updateBatch();
      openRowMenu(m);
    });
    rows.addEventListener("keydown", (e) => {
      if (view === "conflicts") {
        const list = filteredConflicts();
        const i = selectedConflict ?? -1;
        if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          e.preventDefault();
          const next = Math.max(0, Math.min(list.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)));
          if (list[next]) { selectConflict(next); scrollTo("data-conflict", String(next)); }
        } else if (e.key === "Home" || e.key === "End") {
          e.preventDefault();
          const next = e.key === "Home" ? 0 : list.length - 1;
          if (list[next]) { selectConflict(next); scrollTo("data-conflict", String(next)); }
        }
        return;
      }
      const list = filtered();
      const i = list.findIndex((m) => m.name === selected);
      if (e.ctrlKey && e.key.toLowerCase() === "a") {
        e.preventDefault();
        selection = new Set(list.map((m) => m.name));
        if (list.length) { selected = list[0].name; anchor = selected; }
        paint();
        details();
        updateBatch();
        return;
      }
      if (e.key === "Escape" && selection.size > 1) {
        e.preventDefault();
        selection = new Set(selected ? [selected] : []);
        paint();
        details();
        updateBatch();
        return;
      }
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const m = list[i];
        if (e.altKey && m && sort === "priority" && canReorder()) { void move(m.name, m.priority + (e.key === "ArrowDown" ? 1 : -1)); return; }
        const next = list[Math.max(0, Math.min(list.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)))];
        if (next) { selectMod(next.name); scrollTo("data-name", next.name); }
      } else if (e.key === "Home" || e.key === "End") {
        e.preventDefault();
        const next = e.key === "Home" ? list[0] : list[list.length - 1];
        if (next) { selectMod(next.name); scrollTo("data-name", next.name); }
      } else if (e.key === " ") {
        e.preventDefault();
        if (selection.size > 1) {
          const lead = mods.find((m) => m.name === selected);
          if (lead) void toggleMany(!lead.enabled);
        } else if (selected) void toggle(selected);
      } else if (e.key === "Delete" && selection.size) {
        e.preventDefault();
        void removeMany([...selection]);
      }
    });
    enableReorder(rows, (name, index) => move(name, index));

    detail.addEventListener("click", (e) => {
      const t = e.target as HTMLElement;
      const raise = t.closest<HTMLElement>("[data-raise]");
      if (raise) {
        const c = currentConflict();
        const winner = mods.find((m) => m.name === c?.winner);
        if (c && winner) void move(raise.dataset.raise!, winner.priority).then(() => toast(`Moved ${raise.dataset.raise} above ${c.winner}`, "ok", 2500));
        return;
      }
      const goto = t.closest<HTMLElement>("[data-goto]");
      if (goto) { jumpToMod(goto.dataset.goto!); return; }
      const conflict = t.closest<HTMLElement>("[data-conflict-path]");
      if (conflict) { focusConflict(conflict.dataset.conflictPath!); return; }
      if (t.closest("[data-toggle-panel]")) {
        const m = mods.find((x) => x.name === selected);
        if (m) void toggle(m.name);
        return;
      }
      const act = t.closest<HTMLElement>("[data-act]")?.dataset.act;
      if (!act) return;
      const m = mods.find((x) => x.name === selected);
      if (act === "clear-selection") {
        selection = new Set(selected ? [selected] : []);
        paint();
        details();
        updateBatch();
      } else if (act === "files") { showFiles = !showFiles; details(); }
      else if (!m) return;
      else if (act === "top") void move(m.name, 0);
      else if (act === "bottom") void move(m.name, mods.length - 1);
      else if (act === "remove") void remove(m.name);
      else if (act === "nexus" && m.meta.nexus) openNexusMod(m.meta.nexus.mod_id);
    });

    batchBar.addEventListener("click", (e) => {
      const b = (e.target as HTMLElement).closest<HTMLElement>("[data-batch]");
      if (!b) return;
      const act = b.dataset.batch;
      if (act === "clear") {
        selection = new Set(selected ? [selected] : []);
        paint();
        details();
        updateBatch();
        return;
      }
      void busy(b, async () => {
        if (act === "toggle") {
          const list = selectedMods();
          await toggleMany(!list.every((m) => m.enabled));
        } else if (act === "top" || act === "bottom") await moveMany(act);
        else if (act === "remove") await removeMany([...selection]);
      });
    });

    el.querySelector("#mods-health")!.addEventListener("click", (e) => {
      const b = (e.target as HTMLElement).closest<HTMLElement>("[data-health]");
      if (!b) return;
      if (b.dataset.health === "conflicts") setView("conflicts");
      else if (b.dataset.health === "missing") {
        const m = mods.find((x) => x.missing);
        if (m) jumpToMod(m.name);
      }
    });

    const install = el.querySelector<HTMLElement>("#mod-install")!;
    install.addEventListener("click", () => busy(install, async () => {
      await installMod();
      selection = new Set(selected ? [selected] : []);
      await refreshSidebar();
      await modsPage.render(el);
    }));
    input.addEventListener("input", () => {
      setFilter(input.value);
      if (view === "conflicts") selectedConflict = 0;
      rows.scrollTop = 0;
      renderList();
    });
    input.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setFilter("");
        input.value = "";
        if (view === "conflicts") selectedConflict = 0;
        renderList();
        rows.focus();
      }
      if (e.key === "ArrowDown" || e.key === "Enter") {
        e.preventDefault();
        rows.focus();
        if (view === "conflicts") { selectedConflict = 0; renderList(); }
        else {
          const v = filtered();
          if (v[0] && !v.some((m) => m.name === selected)) selectMod(v[0].name);
        }
      }
    });

    filtersBtn.addEventListener("click", () => {
      filtersOpen = !filtersOpen;
      filtersEl.hidden = !filtersOpen;
      filtersBtn.setAttribute("aria-expanded", String(filtersOpen));
    });
    filtersEl.addEventListener("click", (e) => {
      const t = e.target as HTMLElement;
      if (t.closest("#f-clear")) { clearAll(); return; }
      if (t.closest("#f-help")) { showQueryHelp(); return; }
      const b = t.closest<HTMLElement>("[data-fgroup]");
      if (!b) return;
      if (b.dataset.fgroup === "source") toggleIn(filters.sources, b.dataset.fvalue as SourceKind);
      else toggleIn(filters.flags, b.dataset.fvalue as Flag);
      if (view === "conflicts") selectedConflict = 0;
      rows.scrollTop = 0;
      renderList();
    });
    installedSel.addEventListener("change", () => {
      filters.installed = installedSel.value as InstalledRange;
      if (view === "conflicts") selectedConflict = 0;
      rows.scrollTop = 0;
      renderList();
    });
    const onNumber = (field: HTMLInputElement, apply: (value: string) => void) =>
      field.addEventListener("input", () => {
        apply(field.value);
        if (view === "conflicts") selectedConflict = 0;
        rows.scrollTop = 0;
        renderList();
      });
    const toMb = (v: string) => {
      const n = Number(v);
      return v.trim() && Number.isFinite(n) ? Math.max(0, Math.round(n * 1024 * 1024)) : null;
    };
    const toCount = (v: string) => {
      const n = Number(v);
      return v.trim() && Number.isFinite(n) ? Math.max(0, Math.round(n)) : null;
    };
    onNumber(minSize, (v) => { filters.minSize = toMb(v); });
    onNumber(maxSize, (v) => { filters.maxSize = toMb(v); });
    onNumber(minFiles, (v) => { filters.minFiles = toCount(v); });

    sortBtn.addEventListener("click", () => {
      menu(sortBtn, SORTS.map((s) => ({
        label: s.label,
        checked: s.id === sort,
        run: () => { sort = s.id; void modsPage.render(el); },
      })), "right");
    });

    const showQueryHelp = () => {
      void modal("Search syntax", `
        <p class="t3" style="margin:0 0 12px">Plain words search names and metadata. Combine terms with spaces and prefix one with <code>-</code> to exclude it.</p>
        <dl class="facts query-help">${QUERY_HELP.map((h) => `<dt><code>${esc(h.example)}</code></dt><dd>${esc(h.what)}</dd>`).join("")}</dl>
        <p class="t3" style="margin:12px 0 0">Example: <code>nexus conflict:loses size:&gt;50mb</code></p>`, { ok: "Close", cancel: null });
    };

    el.querySelector("#views")!.addEventListener("click", (e) => {
      const b = (e.target as HTMLElement).closest<HTMLElement>("[data-view]");
      if (b) setView(b.dataset.view as View);
    });
    refreshTitle();
  },
};

// Ctrl+F focuses the page's filter box.
document.addEventListener("keydown", (e) => {
  if (e.ctrlKey && e.key.toLowerCase() === "f") {
    const input = document.querySelector<HTMLInputElement>("#page .search input");
    if (input) { e.preventDefault(); input.focus(); input.select(); }
  }
});
