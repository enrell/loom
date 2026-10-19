import { open } from "@tauri-apps/plugin-dialog";
import { api, type AvailableGame } from "../api";
import { attempt, busy, esc, initials, toast } from "../dom";
import { icon } from "../icons";
import { go, refreshSidebar, selectGame } from "../shell";
import type { Page } from "../state";

export const addGamePage: Page = {
  needsGame: false,
  title: () => "Add a game",
  async render(el) {
    el.innerHTML = `<div class="loading">${icon("loader", "spin")}Looking for games on this PC…</div>`;
    const games = await api.availableGames();
    const setUp = games.filter((g) => g.set_up);
    const found = games.filter((g) => !g.set_up && g.found.length);
    const other = games.filter((g) => !g.set_up && !g.found.length);
    const row = (g: AvailableGame) => `
      <div class="item">
        <span class="tile" style="font-weight:700;font-size:12px;color:${g.found.length || g.set_up ? "var(--accent)" : "var(--text-3)"}">${esc(initials(g.name))}</span>
        <div class="body">
          <div class="title">${esc(g.name)}</div>
          <div class="desc ${g.found.length && !g.set_up ? "mono" : "t3"}" style="font-size:12px">${g.set_up ? "Already set up" : g.found.length ? `${esc(g.found[0].path)} <span class="t3">(${esc(g.found[0].source)})</span>` : "Not found automatically"}</div>
        </div>
        ${g.set_up ? `<button class="btn" data-open="${esc(g.id)}">Open${icon("arrow-right", "sm")}</button>`
          : `${g.found.length ? `<button class="btn primary" data-add="${esc(g.id)}">${icon("plus")}Add</button>` : ""}<button class="btn${g.found.length ? " ghost" : ""}" data-pick="${esc(g.id)}" title="Choose the game's install folder">${icon("folder-search")}${g.found.length ? "Other folder" : "Locate"}</button>`}
      </div>`;
    el.innerHTML = `<div class="scroll"><div class="wrap-narrow">
      ${games.length ? `
        ${found.length ? `<div class="group-head"><h3>Found on this PC</h3><span class="t3">${found.length}</span></div><div class="list-rows">${found.map(row).join("")}</div>` : ""}
        ${setUp.length ? `<div class="group-head"><h3>Set up</h3><span class="t3">${setUp.length}</span></div><div class="list-rows">${setUp.map(row).join("")}</div>` : ""}
        ${other.length ? `<div class="group-head"><h3>Other supported games</h3><span class="t3">locate the install folder</span></div><div class="list-rows">${other.map(row).join("")}</div>` : ""}
        <p class="t3" style="margin-top:24px">Missing a game? <a href="#" id="to-plugins">Install its plugin from the marketplace</a>.</p>`
      : `<div class="empty">${icon("gamepad", "xl")}<h3>No game plugins installed</h3><p>Loom learns each game from a small plugin. Install the ones you play from the marketplace.</p><div class="row"><button class="btn primary" id="to-plugins">${icon("plug")}Browse the marketplace</button></div></div>`}
    </div></div>`;
    const added = async (id: string, path?: string) => {
      if ((await attempt(() => api.gameAdd(id, path))) !== undefined) {
        toast("Game added", "ok");
        await refreshSidebar();
        selectGame(id);
      }
    };
    el.querySelectorAll<HTMLElement>("[data-add]").forEach((b) => b.addEventListener("click", () => busy(b, () => added(b.dataset.add!))));
    el.querySelectorAll<HTMLElement>("[data-open]").forEach((b) => b.addEventListener("click", () => selectGame(b.dataset.open!)));
    el.querySelectorAll<HTMLElement>("[data-pick]").forEach((b) => b.addEventListener("click", async () => {
      const dir = await open({ directory: true, title: "Game folder" });
      if (typeof dir === "string") added(b.dataset.pick!, dir);
    }));
    el.querySelector("#to-plugins")?.addEventListener("click", (e) => { e.preventDefault(); go("plugins"); });
  },
};
