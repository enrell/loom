// Browse Nexus Mods natively (search, mod pages with README, requirements and
// files, one-click install), with the real website one click away.
import { openUrl } from "@tauri-apps/plugin-opener";
import { api, type NexusFile, type NexusModPage, type NexusModSummary, type NexusSearch, type NexusStatus } from "../api";
import { bbcode } from "../bbcode";
import { ago, compact, debounce, errorText, esc, size, toast } from "../dom";
import { icon } from "../icons";
import { go, refreshTitle } from "../shell";
import { installedFromNexus, state, type Page } from "../state";
import { downloadKey, percent, running, startModDownload } from "./downloads";

type Mode = { kind: "search" } | { kind: "mod"; id: number } | { kind: "web"; url: string };

let mode: Mode = { kind: "search" };
let query = "";
let results: { game: string; query: string; data: NexusSearch } | null = null;
const pages = new Map<string, NexusModPage>();
let status: NexusStatus | null = null;
/** A Nexus account is saved, so the adult-image switch may be shown. */
let accountSaved = false;
/** Account is saved and the user turned the blur off. */
let revealAdult = false;
let readmeOpen = false;
let showOld = false;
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

async function renderSearch(el: HTMLElement): Promise<void> {
  const game = state.game;
  await loadAdultPref();
  el.innerHTML = `
    <div class="browse-bar">
      <label class="search">${icon("search")}<input class="input" id="nq" placeholder="${game ? `Search ${esc(state.overview?.name.replace(/^The Elder Scrolls V: /, "") ?? "")} mods` : "Search mods"}" value="${esc(query)}" spellcheck="false" ${game ? "" : "disabled"}><kbd>Ctrl F</kbd></label>
      <span class="t3 num" id="ncount"></span>
      <span class="spacer"></span>
      ${adultToggle()}
      <button class="btn ghost" id="to-web" title="Open nexusmods.com inside Loom">${icon("world")}Website</button>
    </div>
    <div class="scroll" id="nres"></div>`;
  el.querySelector("#to-web")!.addEventListener("click", () => openNexus(webHome()));
  bindAdultToggle(el);
  const box = el.querySelector<HTMLElement>("#nres")!;
  if (!game || !state.overview?.nexus_domain) {
    box.innerHTML = `<div class="empty">${icon("world-search", "xl")}<h3>${game ? "This game isn't on Nexus Mods" : "Add a game to browse its mods"}</h3><p>${game ? "Its plugin doesn't name a Nexus Mods domain. You can still use the website." : "Browse shows mods for the selected game."}</p></div>`;
    return;
  }
  const input = el.querySelector<HTMLInputElement>("#nq")!;
  const count = el.querySelector<HTMLElement>("#ncount")!;
  let seq = 0;
  const load = async (q: string) => {
    const my = ++seq;
    if (!(results && results.game === game && results.query === q)) {
      box.innerHTML = `<div class="loading" style="padding-left:24px">${icon("loader", "spin")}${q ? `Searching for “${esc(q)}”…` : "Loading the most endorsed mods…"}</div>`;
      try {
        const data = await api.nexusSearch(game, q);
        if (my !== seq) return;
        results = { game, query: q, data };
      } catch (e) {
        if (my !== seq) return;
        box.innerHTML = `<div class="empty">${icon("alert-triangle", "xl")}<h3>Couldn't reach Nexus Mods</h3><p class="mono">${esc(String(e))}</p><div class="row"><button class="btn" id="retry">${icon("refresh")}Try again</button></div></div>`;
        box.querySelector("#retry")!.addEventListener("click", () => load(q));
        return;
      }
    }
    const mine = installedFromNexus();
    const { data } = results!;
    count.textContent = data.total ? `${data.total.toLocaleString()} mod${data.total > 1 ? "s" : ""}${q ? "" : ", most endorsed first"}` : "";
    box.innerHTML = data.mods.length
      ? `<div class="mod-grid">${data.mods.map((m) => tile(m, mine.has(m.mod_id))).join("")}</div>`
      : `<div class="empty"><h3>Nothing found for “${esc(q)}”</h3><p>Try fewer words, or the mod's exact name.</p></div>`;
  };
  const later = debounce((q: string) => load(q), 350);
  input.addEventListener("input", () => { query = input.value.trim(); later(query); });
  input.addEventListener("keydown", (e) => { if (e.key === "Enter") { query = input.value.trim(); load(query); } });
  box.addEventListener("click", (e) => {
    const t = (e.target as HTMLElement).closest<HTMLElement>("[data-mod]");
    if (t) openNexusMod(Number(t.dataset.mod));
  });
  await load(query);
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
  const main = files.find((f) => f.category === "MAIN") ?? files.find((f) => !["OLD_VERSION", "ARCHIVED", "REMOVED"].includes(f.category));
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
          ${main ? fileButton(p, main, true, signedIn) : `<span class="t3">No downloadable files</span>`}
          ${main ? `<span class="t3">${esc(main.name)}${main.version ? ` ${esc(main.version)}` : ""}${main.size ? ` · ${size(main.size)}` : ""}</span>` : ""}
        </div>
        ${local ? `<div class="row t2" style="margin-top:10px">${icon("circle-check", "ok-c")}<span>Installed as <b>${esc(local.name)}</b>${local.meta.version ? ` (${esc(local.meta.version)})` : ""}${local.enabled ? "" : ", disabled in this profile"}</span></div>` : ""}
        ${missingReqs.length ? `<div class="row warn-c" style="margin-top:10px;align-items:flex-start">${icon("alert-triangle")}<span>Needs ${missingReqs.map((r) => esc(r.name)).join(", ")}, which ${missingReqs.length > 1 ? "aren't" : "isn't"} installed.</span></div>` : ""}

        <div class="files">
          ${cats.filter((c) => showOld || !["OLD_VERSION", "ARCHIVED"].includes(c)).map((c) => `
            <div class="group-head"><h3>${esc(CATEGORY_LABEL[c] ?? c)}</h3><span class="t3">${byCat.get(c)!.length}</span></div>
            ${byCat.get(c)!.map((f) => `
              <div class="file">
                <div class="fn">${esc(f.name)}${f.version ? ` <span class="t3" style="font-weight:400">${esc(f.version)}</span>` : ""}</div>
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
    if (mode.kind === "mod") return renderMod(el, mode.id);
    return renderSearch(el);
  },
  leave() {
    api.browserHide().catch(() => {});
    root = null;
  },
};
