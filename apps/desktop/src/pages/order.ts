import { api, type PluginEntry, type Problem } from "../api";
import { attempt, busy, esc, toast } from "../dom";
import { icon } from "../icons";
import { enableReorder } from "../reorder";
import { refreshSidebar } from "../shell";
import { state, type Page } from "../state";

const PLUGIN_CODES = ["missing-master", "inactive-master", "master-order"];
let filter = "";
let summary = "";

/** Load-order index as the game assigns it: 00–FD for full plugins, FE:000–FFF for light ones. */
function indices(order: PluginEntry[]): Map<string, string> {
  const out = new Map<string, string>();
  let full = 0;
  let light = 0;
  for (const p of order) {
    if (!p.active) continue;
    out.set(p.name, p.is_light ? `FE:${(light++).toString(16).toUpperCase().padStart(3, "0")}` : (full++).toString(16).toUpperCase().padStart(2, "0"));
  }
  return out;
}

export const orderPage: Page = {
  needsGame: true,
  title: () => "Load order",
  subtitle: () => summary,
  async render(el) {
    const game = state.game!;
    const [order, problems] = await Promise.all([api.loadOrder(game), api.doctor(game)]);
    const issues = new Map<string, Problem[]>();
    for (const p of problems.filter((p) => PLUGIN_CODES.includes(p.code))) {
      const k = p.subject.toLowerCase();
      issues.set(k, [...(issues.get(k) ?? []), p]);
    }
    const floor = order.filter((p) => p.implicit).length;
    const active = order.filter((p) => p.active);
    const full = active.filter((p) => !p.is_light).length;
    const light = active.length - full;
    summary = `${active.length} active · ${full}/254 full · ${light} light`;
    const idx = indices(order);

    el.innerHTML = `
      <div class="list" style="display:flex;flex-direction:column;flex:1;min-height:0">
        <div class="toolbar">
          <label class="search">${icon("search")}<input class="input" id="lo-filter" placeholder="Filter plugins" value="${esc(filter)}" spellcheck="false"><kbd>Ctrl F</kbd></label>
          ${issues.size ? `<span class="chip danger">${icon("alert-triangle")}${issues.size} plugin${issues.size > 1 ? "s" : ""} with missing or misplaced masters</span>` : ""}
          ${full > 254 ? `<span class="chip danger">${icon("alert-triangle")}over the 254 full-plugin limit</span>` : ""}
          <span class="spacer"></span>
          <button class="btn" id="lo-sort" title="Masters first, then every plugin after the masters it needs">${icon("arrows-sort")}Sort</button>
        </div>
        <div class="grid-head order-grid"><span></span><span></span><span title="Load-order index (hex), as used in form IDs">Index</span><span>Plugin</span><span>Type</span><span>From</span></div>
        <div class="rows" id="lo-rows" tabindex="0"></div>
      </div>`;

    const rows = el.querySelector<HTMLElement>("#lo-rows")!;
    const renderRows = () => {
      const q = filter.toLowerCase();
      const drag = !q;
      rows.innerHTML = order.filter((p) => !q || p.name.toLowerCase().includes(q) || p.provider.toLowerCase().includes(q)).map((p) => {
        const probs = issues.get(p.name.toLowerCase()) ?? [];
        const tip = probs.map((x) => x.message).join("\n") || (p.masters.length ? `Masters: ${p.masters.join(", ")}` : "No masters");
        return `
          <div class="grid-row order-grid${p.active ? "" : " off"}" data-name="${esc(p.name)}"${p.implicit || !drag ? "" : " data-drag"} data-base="${floor}" title="${esc(tip)}">
            <span class="grip">${p.implicit || !drag ? "" : icon("grip", "sm")}</span>
            ${p.implicit ? `<span class="check locked" title="Always loaded by the game">${icon("lock")}</span>` : `<span class="check${p.active ? " on" : ""}" data-toggle role="checkbox" aria-checked="${p.active}">${icon("check")}</span>`}
            <span class="idx mono">${idx.get(p.name) ?? ""}</span>
            <span class="name"><span>${esc(p.name)}</span>${probs.length ? `<span class="chip danger">${icon("alert-triangle")}${esc(probs[0].code.replace(/-/g, " "))}</span>` : ""}</span>
            <span>${p.is_master ? `<span class="chip">ESM</span> ` : ""}${p.is_light ? `<span class="chip">ESL</span>` : ""}${!p.is_master && !p.is_light ? `<span class="chip">ESP</span>` : ""}</span>
            <span class="t2 ellipsis">${esc(p.provider === "base" ? "Base game" : p.provider)}</span>
          </div>`;
      }).join("") || `<div class="empty"><p>No plugins match “${esc(filter)}”.</p></div>`;
    };
    renderRows();

    rows.addEventListener("click", async (e) => {
      if (!(e.target as HTMLElement).closest("[data-toggle]")) return;
      const name = (e.target as HTMLElement).closest<HTMLElement>(".grid-row")!.dataset.name!;
      const p = order.find((x) => x.name === name)!;
      p.active = !p.active;
      renderRows();
      await attempt(() => api.pluginSetActive(game, name, p.active));
      await orderPage.render(el);
      refreshSidebar();
    });
    enableReorder(rows, async (name, index) => {
      await attempt(() => api.pluginMove(game, name, index));
      await orderPage.render(el);
      refreshSidebar();
    });
    const sort = el.querySelector<HTMLElement>("#lo-sort")!;
    sort.addEventListener("click", () => busy(sort, async () => {
      if (await attempt(() => api.loadOrderSort(game))) toast("Sorted: masters first, every plugin after its masters", "ok");
      await orderPage.render(el);
      refreshSidebar();
    }));
    const f = el.querySelector<HTMLInputElement>("#lo-filter")!;
    f.addEventListener("input", () => { filter = f.value; renderRows(); });
    f.addEventListener("keydown", (e) => { if (e.key === "Escape") { f.value = ""; filter = ""; renderRows(); } });
  },
};
