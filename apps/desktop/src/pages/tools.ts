import { openUrl } from "@tauri-apps/plugin-opener";
import { api } from "../api";
import { attempt, esc, toast } from "../dom";
import { icon } from "../icons";
import { state, type Page } from "../state";
import { go, setRunning } from "../shell";

export const toolsPage: Page = {
  needsGame: true,
  title: () => "Tools",
  subtitle: () => "Run inside the modded game's virtual view",
  async render(el) {
    const tools = await api.tools(state.game!);
    const found = tools.filter((t) => t.found);
    const missing = tools.filter((t) => !t.found);
    const row = (t: (typeof tools)[number]) => `
      <div class="item">
        <span class="tile">${icon(t.found ? "tool" : "download")}</span>
        <div class="body">
          <div class="title">${esc(t.name)}</div>
          <div class="desc">${esc(t.description)}</div>
          ${t.homepage ? `<a class="tool-link" href="${esc(t.homepage)}" data-get="${esc(t.homepage)}">${esc(t.homepage)}</a>` : ""}
          ${t.found ? `<div class="t3 mono ellipsis" style="margin-top:4px" title="${esc(t.found)}">${esc(t.found)}</div>` : ""}
        </div>
        ${t.found ? `<button class="btn primary" data-run="${esc(t.id)}"${state.running ? " disabled" : ""}>${icon("play", "sm")}Run</button>`
          : t.homepage ? `<button class="btn" data-get="${esc(t.homepage)}">${icon("external-link")}Get it</button>` : ""}
      </div>`;
    el.innerHTML = `<div class="scroll"><div class="wrap-narrow">
      ${tools.length ? `
        <p class="t2" style="margin:0 0 20px;max-width:620px">A tool sees the game exactly as modded. Whatever it writes lands in a <b>Generated</b> mod you can reorder, disable or delete, so your game folder and your other mods stay untouched.</p>
        ${found.length ? `<div class="group-head"><h3>Ready</h3><span class="t3">${found.length}</span></div><div class="list-rows">${found.map(row).join("")}</div>` : ""}
        ${missing.length ? `<div class="group-head"><h3>Not installed</h3><span class="t3">Loom finds them once installed</span></div><div class="list-rows">${missing.map(row).join("")}</div>` : ""}`
      : `<div class="empty">${icon("tool", "xl")}<h3>No tools for this game</h3><p>Tools come from plugins. A tools plugin from the marketplace can add some.</p><div class="row"><button class="btn" id="to-plugins">${icon("plug")}Open plugins</button></div></div>`}
    </div></div>`;
    el.querySelectorAll<HTMLElement>("[data-run]").forEach((b) => b.addEventListener("click", async () => {
      const id = b.dataset.run!;
      if (await attempt(() => api.toolRun(state.game!, id)) !== undefined) {
        setRunning(tools.find((t) => t.id === id)?.name ?? id);
        toast("Running in the virtual view. Close the tool when you're done.");
        toolsPage.render(el);
      }
    }));
    el.querySelectorAll<HTMLElement>("[data-get]").forEach((b) => b.addEventListener("click", (e) => {
      e.preventDefault();
      openUrl(b.dataset.get!);
    }));
    el.querySelector("#to-plugins")?.addEventListener("click", () => go("plugins"));
  },
};
