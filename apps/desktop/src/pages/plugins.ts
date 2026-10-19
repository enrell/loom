import { open } from "@tauri-apps/plugin-dialog";
import { api, type InstalledPlugin, type MarketEntry } from "../api";
import { attempt, busy, confirmBox, esc, toast } from "../dom";
import { icon } from "../icons";
import { refreshSidebar } from "../shell";
import type { Page } from "../state";

let query = "";
let tab: "market" | "installed" = "market";
let market: MarketEntry[] | null = null;
let marketError = "";

export const pluginsPage: Page = {
  needsGame: false,
  title: () => "Plugins",
  subtitle: () => "Game support and tools, reviewed and hash-pinned",
  async render(el) {
    const installed = await api.plugins();
    if (market === null) {
      try {
        market = await api.marketSearch("");
        marketError = "";
      } catch (e) {
        market = [];
        marketError = String(e);
      }
    }
    const have = new Map<string, InstalledPlugin>(installed.map((p) => [p.lock.id, p]));
    el.innerHTML = `
      <div class="toolbar">
        <div class="seg" id="tabs">
          <button data-tab="market" class="${tab === "market" ? "on" : ""}">Marketplace <span class="n">${market.length}</span></button>
          <button data-tab="installed" class="${tab === "installed" ? "on" : ""}">Installed <span class="n">${installed.length}</span></button>
        </div>
        <label class="search">${icon("search")}<input class="input" id="mq" placeholder="Search games and tools" value="${esc(query)}" spellcheck="false"></label>
        <span class="spacer"></span>
        <button class="btn ghost" id="add-dir" title="For plugin authors: install an unpublished plugin from a folder">${icon("folder")}Install from folder</button>
      </div>
      <div class="scroll"><div class="wrap-narrow" style="padding-top:8px" id="plist"></div></div>`;

    const list = el.querySelector<HTMLElement>("#plist")!;
    const renderList = () => {
      const q = query.toLowerCase();
      if (tab === "installed") {
        const shown = installed.filter((p) => !q || p.name.toLowerCase().includes(q) || (p.game ?? "").includes(q));
        list.innerHTML = shown.length ? `<div class="list-rows">${shown.map((p) => `
          <div class="item">
            <span class="tile">${icon(p.game ? "gamepad" : "tool")}</span>
            <div class="body">
              <div class="title">${esc(p.name)} <span class="t3" style="font-weight:400">${esc(p.lock.version)}</span></div>
              <div class="desc">${[p.game ? `Adds ${esc(p.game)}` : "", p.tools ? `${p.tools} tool${p.tools > 1 ? "s" : ""}` : ""].filter(Boolean).join(" · ")}</div>
              <div class="t3 mono ellipsis" style="margin-top:2px">${esc(p.lock.id)}</div>
            </div>
            <button class="btn ghost danger" data-remove="${esc(p.lock.id)}">Remove</button>
          </div>`).join("")}</div>`
          : `<div class="empty">${icon("plug", "xl")}<h3>${installed.length ? "No match" : "No plugins yet"}</h3><p>${installed.length ? "Try another search." : "Loom supports games through plugins. Install one from the marketplace."}</p></div>`;
      } else {
        const shown = market!.filter((e) => !q || e.name.toLowerCase().includes(q) || e.games.some((g) => g.includes(q)) || e.tags.some((t) => t.includes(q)));
        list.innerHTML = `
          ${marketError ? `<div class="row danger-c" style="margin-bottom:12px">${icon("alert-triangle")}Marketplace unavailable: ${esc(marketError)}</div>` : ""}
          ${shown.length ? `<div class="list-rows">${shown.map((e) => {
            const mine = have.get(e.id);
            const latest = e.versions.at(-1);
            const update = mine && latest && mine.lock.version !== latest.version;
            return `
            <div class="item">
              <span class="tile">${icon(e.kind === "game" ? "gamepad" : "tool")}</span>
              <div class="body">
                <div class="title">${esc(e.name)} <span class="t3" style="font-weight:400">${esc(latest?.version ?? "")}</span></div>
                <div class="desc">${esc(e.description)}</div>
              </div>
              ${mine && !update ? `<span class="t3 row" style="gap:4px">${icon("check", "sm")}Installed</span>`
                : `<button class="btn${update ? "" : " primary"}" data-install="${esc(e.id)}">${icon(update ? "refresh" : "download")}${update ? "Update" : "Install"}</button>`}
            </div>`;
          }).join("")}</div>` : `<div class="empty"><p>Nothing matches “${esc(query)}”.</p></div>`}`;
      }
      list.querySelectorAll<HTMLElement>("[data-install]").forEach((b) => b.addEventListener("click", () => busy(b, async () => {
        const r = await attempt(() => api.marketInstall(b.dataset.install!));
        if (r) toast(`Installed ${r.id.split("/").pop()} ${r.version}, hash verified`, "ok");
        await pluginsPage.render(el);
        refreshSidebar();
      })));
      list.querySelectorAll<HTMLElement>("[data-remove]").forEach((b) => b.addEventListener("click", async () => {
        const id = b.dataset.remove!;
        if (await confirmBox("Remove plugin?", `Its game's mods and profiles are kept and come back if you install ${id.split("/").pop()} again.`, "Remove plugin", true)) {
          await attempt(() => api.pluginRemove(id));
          await pluginsPage.render(el);
          refreshSidebar();
        }
      }));
    };
    renderList();

    const mq = el.querySelector<HTMLInputElement>("#mq")!;
    mq.addEventListener("input", () => { query = mq.value; renderList(); });
    el.querySelector("#tabs")!.addEventListener("click", (e) => {
      const b = (e.target as HTMLElement).closest<HTMLElement>("[data-tab]");
      if (!b) return;
      tab = b.dataset.tab as typeof tab;
      el.querySelectorAll("#tabs button").forEach((x) => x.classList.toggle("on", x === b));
      renderList();
    });
    el.querySelector("#add-dir")!.addEventListener("click", async () => {
      const dir = await open({ directory: true, title: "Plugin folder (with loom-plugin.toml)" });
      if (typeof dir === "string") {
        const r = await attempt(() => api.pluginAddDir(dir));
        if (r) toast(`Installed ${r.id}`, "ok");
        await pluginsPage.render(el);
        refreshSidebar();
      }
    });
  },
};
