// The app frame: sidebar (game + profile switcher, sections), top bar
// (title, Play) and navigation between pages.
import { api } from "./api";
import { attempt, esc, initials, menu, modal, toast, type MenuEntry } from "./dom";
import { icon, type IconName } from "./icons";
import { addGamePage } from "./pages/addgame";
import { downloadsPage } from "./pages/downloads";
import { modsPage } from "./pages/mods";
import { nexusPage } from "./pages/nexus";
import { orderPage } from "./pages/order";
import { pluginsPage } from "./pages/plugins";
import { problemsPage } from "./pages/problems";
import { settingsPage } from "./pages/settings";
import { toolsPage } from "./pages/tools";
import { state, type Page, type PageId } from "./state";

// Built on first use: the pages import this module too, so they aren't
// initialized yet while it loads.
let pages: Record<PageId, Page> | null = null;
function PAGE(id: PageId): Page {
  pages ??= {
    mods: modsPage, order: orderPage, problems: problemsPage, downloads: downloadsPage, nexus: nexusPage,
    tools: toolsPage, plugins: pluginsPage, settings: settingsPage, "add-game": addGamePage,
  };
  return pages[id];
}

const LAST_GAME = "loom.lastGame";
const exeKey = (game: string) => `loom.exe.${game}`;

export function mount(root: HTMLElement): void {
  root.innerHTML = `
    <div class="app">
      <aside class="side">
        <button class="switcher" id="switcher" aria-haspopup="menu"></button>
        <nav class="nav" id="nav"></nav>
        <div class="side-foot">
          <button class="nav-item" data-page="plugins">${icon("plug")}<span class="label">Plugins</span></button>
          <button class="nav-item" data-page="settings">${icon("settings")}<span class="label">Settings</span></button>
        </div>
      </aside>
      <main class="main">
        <header class="topbar" id="topbar"></header>
        <section class="page" id="page"></section>
      </main>
    </div>`;
  root.querySelector(".side")!.addEventListener("click", (e) => {
    const item = (e.target as HTMLElement).closest<HTMLElement>("[data-page]");
    if (item) go(item.dataset.page as PageId);
  });
  root.querySelector<HTMLElement>("#switcher")!.addEventListener("click", (e) => openSwitcher(e.currentTarget as HTMLElement));
  document.addEventListener("keydown", (e) => {
    if (!e.ctrlKey || e.altKey || e.shiftKey) return;
    const order: PageId[] = ["mods", "order", "problems", "tools", "nexus", "downloads"];
    const n = Number(e.key);
    if (n >= 1 && n <= order.length && (state.game || n > 4)) { e.preventDefault(); go(order[n - 1]); }
  });
}

function openSwitcher(anchor: HTMLElement): void {
  const lib = state.library;
  const o = state.overview;
  const entries: MenuEntry[] = [{ head: "Games" }];
  for (const g of lib?.games ?? []) {
    entries.push({ label: g.name, icon: g.ok ? "gamepad" : "alert-triangle", checked: g.id === state.game, run: () => selectGame(g.id) });
  }
  entries.push({ label: "Add a game", icon: "plus", run: () => go("add-game") });
  if (o) {
    entries.push("sep", { head: "Profile" });
    for (const p of o.profiles) entries.push({ label: p, checked: p === o.profile, run: () => switchProfile(p) });
    entries.push({ label: "New profile…", icon: "plus", run: newProfile });
  }
  menu(anchor, entries);
}

async function switchProfile(name: string): Promise<void> {
  if ((await attempt(() => api.profileSwitch(state.game!, name))) === undefined) return;
  toast(`Switched to profile ${name}`, "ok", 2500);
  await refreshSidebar();
  renderPage();
}

async function newProfile(): Promise<void> {
  const o = state.overview!;
  const v = await modal("New profile", `
    <p>A profile is its own set of enabled mods and load order. Mods are shared, so nothing is copied.</p>
    <div class="field"><label>Name</label><input class="input" name="name" required placeholder="e.g. Survival"></div>
    <div class="field"><label>Start from</label><select class="input" name="from"><option value="">Nothing enabled</option>${o.profiles.map((p) => `<option value="${esc(p)}"${p === o.profile ? " selected" : ""}>A copy of ${esc(p)}</option>`).join("")}</select></div>`, "Create profile");
  if (!v?.name) return;
  if ((await attempt(() => api.profileCreate(state.game!, v.name, v.from || undefined))) !== undefined) await switchProfile(v.name);
}

export async function refreshSidebar(): Promise<void> {
  state.library = await api.library();
  if (state.game) {
    const [overview, problems, mods] = await Promise.all([
      api.overview(state.game).catch(() => null),
      api.doctor(state.game).catch(() => []),
      api.mods(state.game).catch(() => []),
    ]);
    state.overview = overview;
    state.mods = mods;
    state.errors = problems.filter((p) => p.severity === "error").length;
    state.warnings = problems.filter((p) => p.severity === "warning").length;
  }
  renderSwitcher();
  renderNav();
  renderTopbar();
}

function renderSwitcher(): void {
  const el = document.getElementById("switcher")!;
  const o = state.overview;
  el.innerHTML = o
    ? `<span class="tile">${esc(initials(o.name))}</span><span class="who"><b title="${esc(o.name)}">${esc(o.name.replace(/^The Elder Scrolls V: /, ""))}</b><span>${esc(o.profile)}</span></span>${icon("selector")}`
    : `<span class="tile">${icon("plus")}</span><span class="who"><b>Add a game</b><span>to start modding</span></span>`;
}

/** Re-renders only the sidebar sections (cheap; used for download progress). */
export function renderNav(): void {
  const nav = document.getElementById("nav");
  if (!nav) return;
  const item = (page: PageId, ic: IconName, label: string, extra = "") =>
    `<button class="nav-item${state.page === page ? " active" : ""}" data-page="${page}">${icon(ic)}<span class="label">${label}</span>${extra}</button>`;
  const o = state.overview;
  const enabled = state.mods.filter((m) => m.enabled).length;
  const running = state.downloads.filter((d) => d.state === "running");
  let bar = "";
  if (running.length) {
    const total = running.reduce((a, d) => a + (d.total ?? 0), 0);
    const done = running.reduce((a, d) => a + d.done, 0);
    bar = `<span class="count">${running.length}</span><span class="bar"><div style="width:${total ? Math.round((done / total) * 100) : 8}%"></div></span>`;
  }
  nav.innerHTML = `
    ${state.game && o ? `
      ${item("mods", "packages", "Mods", state.mods.length ? `<span class="count">${enabled}/${state.mods.length}</span>` : "")}
      ${o.has_load_order ? item("order", "list-numbers", "Load order") : ""}
      ${item("problems", "stethoscope", "Problems", state.errors ? `<span class="count err" title="${state.errors} error(s)">${state.errors}</span>` : state.warnings ? `<span class="count">${state.warnings}</span>` : "")}
      ${item("tools", "tool", "Tools")}` : ""}
    <div class="nav-head">Nexus Mods</div>
    ${item("nexus", "world-search", "Browse")}
    ${item("downloads", "download", "Downloads", bar)}`;
  document.querySelectorAll<HTMLElement>(".side-foot .nav-item").forEach((b) => b.classList.toggle("active", b.dataset.page === state.page));
}

function renderTopbar(): void {
  const bar = document.getElementById("topbar")!;
  const page = PAGE(state.page);
  const o = state.overview;
  const exes = o?.executables ?? [];
  const chosen = o ? (exes.find((e) => e.id === localStorage.getItem(exeKey(o.id))) ?? exes.find((e) => e.default) ?? exes[0]) : undefined;
  const sub = page.subtitle?.() ?? "";
  bar.innerHTML = `
    <h1>${esc(page.title())}</h1>
    ${sub ? `<span class="sub">${esc(sub)}</span>` : ""}
    <span class="spacer"></span>
    ${o && chosen ? `
      <div class="split-btn">
        <button class="btn primary${state.running ? " busy" : ""}" id="launch" title="Start ${esc(chosen.name)} with profile ${esc(o.profile)}">${state.running ? icon("loader") : icon("play", "sm")}${state.running ? `${esc(state.running)} is running` : `Play ${esc(exes.length > 1 ? chosen.name : "")}`.trim()}</button>
        ${exes.length > 1 ? `<button class="btn primary" id="exe" title="Choose what to start" aria-haspopup="menu">${icon("chevron-down", "sm")}</button>` : ""}
      </div>` : ""}`;
  bar.querySelector("#exe")?.addEventListener("click", (e) => {
    menu(e.currentTarget as HTMLElement, [{ head: "Start" }, ...exes.map((x) => ({
      label: x.name, hint: x.path.split(/[\\/]/).pop(), checked: x.id === chosen?.id,
      run: () => { localStorage.setItem(exeKey(o!.id), x.id); renderTopbar(); },
    }))], "right");
  });
  bar.querySelector("#launch")?.addEventListener("click", async () => {
    if ((await attempt(() => api.launch(state.game!, chosen?.id))) !== undefined) {
      setRunning(chosen?.name ?? o!.name);
      toast(`Starting ${chosen?.name ?? o!.name} with profile ${o!.profile}`);
    }
  });
}

export function setRunning(what: string | null): void {
  state.running = what;
  renderTopbar();
}

/** Re-renders the title bar (pages call it when their subtitle changes). */
export function refreshTitle(): void {
  renderTopbar();
}

let rendering = 0;
export async function renderPage(): Promise<void> {
  const el = document.getElementById("page")!;
  const page = PAGE(state.page);
  const token = ++rendering;
  if (page.needsGame && !state.game) {
    state.page = "add-game";
    return go("add-game");
  }
  try {
    await page.render(el);
    if (token === rendering) renderTopbar();
  } catch (e) {
    if (token === rendering) {
      el.innerHTML = `<div class="empty center">${icon("alert-triangle", "xl")}<h3>This page couldn't load</h3><p class="mono">${esc(String(e))}</p><div class="row"><button class="btn" id="retry">${icon("refresh")}Try again</button></div></div>`;
      el.querySelector("#retry")?.addEventListener("click", () => renderPage());
    }
  }
}

export async function go(page: PageId): Promise<void> {
  if (state.page !== page) PAGE(state.page).leave?.();
  state.page = page;
  await refreshSidebar();
  await renderPage();
}

export async function selectGame(id: string): Promise<void> {
  state.game = id;
  try { localStorage.setItem(LAST_GAME, id); } catch { /* storage unavailable */ }
  const page = PAGE(state.page).needsGame || state.page === "add-game" ? "mods" : state.page;
  await go(page);
}

export function lastGame(): string | null {
  try { return localStorage.getItem(LAST_GAME); } catch { return null; }
}
