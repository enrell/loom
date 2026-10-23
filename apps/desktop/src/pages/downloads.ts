import { api, type NexusFile } from "../api";
import { ago, attempt, esc, size, toast } from "../dom";
import { icon } from "../icons";
import { go, renderNav } from "../shell";
import { state, type Download, type Page } from "../state";

function begin(d: Omit<Download, "done" | "state" | "started"> & { total: number | null }): boolean {
  if (state.downloads.some((x) => x.url === d.url && x.state === "running")) return false;
  state.downloads.unshift({ ...d, done: 0, state: "running", started: Date.now() });
  renderNav();
  rerender();
  return true;
}

function failed(url: string, message: string): void {
  const d = state.downloads.find((x) => x.url === url && x.state === "running");
  if (d) { d.state = "error"; d.message = message; }
  renderNav();
  rerender();
}

/** Starts downloading an nxm:// link (progress arrives through events). */
export async function startNxm(url: string): Promise<void> {
  if (!begin({ url, total: null })) return;
  if ((await attempt(() => api.nxmDownload(url))) === undefined) failed(url, "Couldn't start");
}

export const downloadKey = (modUrl: string, fileId: number) => `${modUrl}#${fileId}`;

/** Downloads and installs a file from a Nexus mod page (the signed link is made automatically). */
export async function startModDownload(modUrl: string, modName: string, file: NexusFile): Promise<void> {
  const key = downloadKey(modUrl, file.file_id);
  if (!begin({ url: key, total: file.size ?? null, label: modName, file: `${file.name}${file.version ? ` ${file.version}` : ""}` })) return;
  toast(`Downloading ${modName}`, "info", 2500);
  if ((await attempt(() => api.nexusUrlDownload(key, modUrl, file.file_id))) === undefined) failed(key, "Couldn't start");
}

/** A running download for `key`, if any. */
export function running(key: string): Download | undefined {
  return state.downloads.find((d) => d.url === key && d.state === "running");
}

export function percent(d: Download): number | null {
  return d.total ? Math.min(100, Math.round((d.done / d.total) * 100)) : null;
}

let current: HTMLElement | null = null;
export function rerender(): void {
  if (current?.isConnected) renderList(current);
}

/** Where the selected game's space goes, with the archives it can free. */
async function renderDisk(el: HTMLElement): Promise<void> {
  const box = el.querySelector<HTMLElement>("#dl-disk");
  const game = state.game;
  if (!box || !game) return;
  box.innerHTML = `<div class="item disk">
    <span class="tile">${icon("disc")}</span>
    <div class="body"><div class="title">Disk space</div><div class="desc">Measuring…</div></div></div>`;
  const u = await attempt(() => api.diskUsage(game));
  if (!u || !box.isConnected) return;
  const parts = [`Mods ${size(u.mods)}`];
  if (u.downloads) parts.push(`Downloaded archives ${size(u.downloads)}`);
  if (u.overwrite) parts.push(`Written by the game ${size(u.overwrite)}`);
  const free = u.free === undefined ? "" : ` · ${size(u.free)} free on the drive`;
  box.innerHTML = `<div class="item disk">
    <span class="tile">${icon("disc")}</span>
    <div class="body">
      <div class="title">Loom uses ${size(u.mods + u.downloads + u.overwrite)}${free}</div>
      <div class="desc">${parts.join(" · ")}. ${u.downloads ? "Installed mods don't need their archives." : "Nothing to clean up."}</div>
    </div>
    ${u.downloads ? `<button class="btn" id="dl-clean">${icon("trash")}Free ${size(u.downloads)}</button>` : ""}
  </div>`;
  box.querySelector("#dl-clean")?.addEventListener("click", async () => {
    const r = await attempt(() => api.downloadsClean(game));
    if (r) toast(`Freed ${size(r.bytes)}`, "ok");
    renderDisk(el);
  });
}

function describe(d: Download): { title: string; sub: string } {
  if (d.label) return { title: d.label, sub: d.file ?? "" };
  const m = /^nxm:\/\/([^/]+)\/mods\/(\d+)\/files\/(\d+)/i.exec(d.url);
  return m ? { title: `Mod ${m[2]}`, sub: `${m[1]} · file ${m[3]}` } : { title: d.url, sub: "" };
}

function renderList(el: HTMLElement): void {
  const list = el.querySelector<HTMLElement>("#dl-list");
  if (!list) return;
  if (!state.downloads.length) {
    list.innerHTML = `<div class="empty center">${icon("cloud-download", "xl")}<h3>No downloads yet</h3><p>Install mods from Browse, paste a link above, or click “Mod Manager Download” on nexusmods.com once Loom handles nxm:// links.</p><div class="row"><button class="btn primary" id="to-browse">${icon("world-search")}Browse Nexus Mods</button></div></div>`;
    list.querySelector("#to-browse")!.addEventListener("click", () => go("nexus"));
    return;
  }
  list.innerHTML = state.downloads.map((d) => {
    const { title, sub } = describe(d);
    const pct = percent(d);
    return `
      <div class="dl">
        ${d.state === "running" ? icon("loader", "lg spin t2") : d.state === "done" ? icon("circle-check-filled", "lg ok-c") : icon("alert-circle", "lg danger-c")}
        <div style="min-width:0">
          <div class="title" title="${esc(title)}">${esc(title)}</div>
          <div class="sub" title="${esc(d.message ?? sub)}">${esc(d.state === "running" ? sub : d.message ?? sub)}</div>
        </div>
        <div>
          ${d.state === "running" ? `<div class="progress${pct === null ? " indeterminate" : ""}"><div style="width:${pct ?? 0}%"></div></div>
            <div class="t3 num" style="font-size:12px;margin-top:5px">${d.done ? size(d.done) : "Preparing"}${d.total ? ` of ${size(d.total)}` : ""}</div>`
            : `<span class="t3" style="font-size:12px">${esc(ago(d.started / 1000))}</span>`}
        </div>
        <span class="t3 num" style="width:40px;text-align:right">${d.state === "running" && pct !== null ? `${pct}%` : ""}</span>
      </div>`;
  }).join("");
}

export const downloadsPage: Page = {
  needsGame: false,
  title: () => "Downloads",
  async render(el) {
    current = el;
    const settings = await api.settings();
    const ready = settings.nexus_api_key_set || settings.nexus_session_set;
    el.innerHTML = `<div class="scroll"><div class="wrap-narrow">
      ${ready ? "" : `<div class="item" style="margin-bottom:20px;border-bottom:none;padding:12px 14px;background:var(--raised);border-radius:var(--r)">
        <span class="tile">${icon("login")}</span>
        <div class="body"><div class="title">Sign in to Nexus Mods to download</div><div class="desc">A free account is enough. Sign in once and Loom keeps the session.</div></div>
        <button class="btn primary" id="to-settings">Sign in</button></div>`}
      <div class="paste">
        <label class="search">${icon("link")}<input class="input" id="nxm-url" placeholder="Paste a Nexus mod page or nxm:// link" spellcheck="false"></label>
        <button class="btn primary" id="nxm-go">${icon("download")}Download</button>
        <button class="btn ghost" id="nxm-reg" title="Make “Mod Manager Download” on nexusmods.com open Loom">${icon("link")}Handle nxm:// links</button>
      </div>
      <div id="dl-disk"></div>
      <div id="dl-list"></div>
    </div></div>`;
    renderList(el);
    renderDisk(el);
    const input = el.querySelector<HTMLInputElement>("#nxm-url")!;
    const start = () => {
      const v = input.value.trim();
      if (!v) return;
      if (/^nxm:\/\//i.test(v)) startNxm(v);
      else if (/nexusmods\.com\/[^/]+\/mods\/\d+/i.test(v)) {
        const name = `Mod ${/mods\/(\d+)/.exec(v)![1]}`;
        if (begin({ url: v, total: null, label: name, file: "Newest main file" })) attempt(() => api.nexusUrlDownload(v, v)).then((r) => { if (r === undefined) failed(v, "Couldn't start"); });
      } else return toast("That isn't a Nexus mod page or an nxm:// link", "error");
      input.value = "";
    };
    el.querySelector("#nxm-go")!.addEventListener("click", start);
    input.addEventListener("keydown", (e) => { if (e.key === "Enter") start(); });
    el.querySelector("#to-settings")?.addEventListener("click", () => go("settings"));
    el.querySelector("#nxm-reg")!.addEventListener("click", async () => {
      const m = await attempt(() => api.registerNxm());
      if (m) toast(m, "ok");
    });
  },
  leave() { current = null; },
};
