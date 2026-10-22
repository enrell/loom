import "./style.css";
import { listen as tauriListen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { mockListen } from "./mock";
import { openAgentWizard } from "./agents";
import { api } from "./api";
import { toast } from "./dom";
import { icon } from "./icons";
import { rerender, startNxm } from "./pages/downloads";
import { installFiles } from "./pages/mods";
import { onBrowserNavigated, onDownloadProgress, onDownloadsChanged, openNexusMod } from "./pages/nexus";
import { go, lastGame, mount, refreshSidebar, renderNav, renderPage, selectGame, setRunning } from "./shell";
import { state, type PageId } from "./state";

const MOCK = import.meta.env.MODE === "mock";
const listen: typeof tauriListen = MOCK ? (mockListen as unknown as typeof tauriListen) : tauriListen;

interface Progress { url: string; done: number; total: number | null }
interface Finished {
  url: string;
  error?: string;
  result?: { game: string; archive: string; installed?: { name: string }; dependencies?: { message: string }[] };
}

const ARCHIVE = /\.(zip|7z|rar)$/i;

/** Dropping archives anywhere on the window installs them into the current game. */
async function enableFileDrop(): Promise<void> {
  let zone: HTMLElement | null = null;
  const clear = () => { zone?.remove(); zone = null; };
  await getCurrentWebview().onDragDropEvent(async (e) => {
    const p = e.payload;
    if (p.type === "enter") {
      if (!state.game || !p.paths.some((x) => ARCHIVE.test(x))) return;
      zone = document.createElement("div");
      zone.className = "dropzone";
      zone.innerHTML = `<div>${icon("file-zip", "xl")}<b>Drop to install</b><span>into ${state.overview?.name ?? "the game"}, profile ${state.overview?.profile ?? ""}</span></div>`;
      document.body.appendChild(zone);
    } else if (p.type === "leave") {
      clear();
    } else if (p.type === "drop") {
      clear();
      const files = p.paths.filter((x) => ARCHIVE.test(x));
      if (!files.length) return void toast("Drop .zip, .7z or .rar archives to install them", "info");
      if (await installFiles(files)) {
        await refreshSidebar();
        if (state.page === "mods") renderPage(); else go("mods");
      }
    }
  });
}

async function boot(): Promise<void> {
  mount(document.getElementById("app")!);

  // nxm:// links: from Windows (second instance) or clicked inside the
  // embedded Nexus browser.
  await listen<string>("nxm", (e) => { toast("Download started"); startNxm(e.payload); });
  await listen<Progress>("download-progress", (e) => {
    const d = state.downloads.find((x) => x.url === e.payload.url && x.state === "running");
    if (!d) return;
    d.done = e.payload.done;
    d.total = e.payload.total ?? d.total;
    renderNav();
    rerender();
    onDownloadProgress(d.url);
  });
  await listen<Finished>("download-finished", async (e) => {
    const d = state.downloads.find((x) => x.url === e.payload.url && x.state === "running");
    const installed = e.payload.result?.installed?.name;
    if (d) {
      d.state = e.payload.error ? "error" : "done";
      d.message = e.payload.error ?? (installed ? `Installed as ${installed}` : "Downloaded");
    }
    if (e.payload.error) toast(e.payload.error, "error");
    else toast(installed ? `Installed ${installed}` : "Downloaded", "ok");
    const deps = e.payload.result?.dependencies ?? [];
    if (deps.length) toast(deps.map((d) => d.message).join("\n"), "info", 12000);
    await refreshSidebar();
    rerender();
    if (state.page === "mods") renderPage();
    onDownloadsChanged();
  });
  await listen<string>("browser-nav", (e) => onBrowserNavigated(e.payload));
  await listen<{ game: string; error?: string; report?: { exit_code: number | null; captured: number } }>("launch-finished", async (e) => {
    setRunning(null);
    if (e.payload.error) toast(e.payload.error, "error");
    else toast(`Game closed${e.payload.report?.captured ? `. ${e.payload.report.captured} new file(s) went to overwrite` : ""}`, "ok");
    await refreshSidebar();
  });
  await listen<{ error?: string; report?: { output_mod?: string } }>("tool-finished", async (e) => {
    setRunning(null);
    if (e.payload.error) toast(e.payload.error, "error");
    else toast(`Tool finished${e.payload.report?.output_mod ? `. Output is in ${e.payload.report.output_mod}` : ""}`, "ok");
    await refreshSidebar();
    if (state.page === "mods" || state.page === "tools") renderPage();
  });
  if (!MOCK) enableFileDrop().catch(() => {});

  const lib = await api.library();
  state.library = lib;
  const remembered = lastGame();
  const first = lib.games.find((g) => g.id === remembered && g.ok) ?? lib.games.find((g) => g.ok);
  if (first) await selectGame(first.id);
  else await go(lib.plugins ? "add-game" : "plugins");

  const start = await api.startPage();
  if (start === "agents-wizard" || start === "agents-wizard-choose") {
    openAgentWizard(start.endsWith("choose") ? 1 : 0);
  } else if (start) {
    await go(start as PageId);
  } else if (!(await api.settings()).agents_wizard_seen) {
    // First launch: offer to connect AI agents (once; Settings has it later).
    setTimeout(() => openAgentWizard(), 600);
  }
  const mod = MOCK ? new URLSearchParams(location.search).get("mod") : null;
  if (mod) openNexusMod(Number(mod));
  for (const url of await api.takeNxm()) startNxm(url);
}

boot();
