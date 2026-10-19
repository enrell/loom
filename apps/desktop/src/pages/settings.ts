import { api, type NexusStatus, type Settings } from "../api";
import { attempt, errorText, esc, toast } from "../dom";
import { renderAgentsCard } from "../agents";
import type { Page } from "../state";

const LOGIN_URL = "https://users.nexusmods.com/auth/sign_in";

// The embedded Nexus browser is a native webview drawn over the page; these
// helpers keep it aligned with the placeholder while the settings page runs.
let host: HTMLElement | null = null;
let shown = false;

function place(): void {
  if (!shown || !host?.isConnected) return;
  const r = host.getBoundingClientRect();
  if (r.width < 40 || r.height < 40) return;
  api.browserShow({ x: Math.round(r.left), y: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height) });
}

function hide(): void {
  shown = false;
  api.browserHide().catch(() => {});
}

window.addEventListener("resize", place);
document.addEventListener("scroll", place, { capture: true, passive: true });

function statusText(st: NexusStatus): string {
  const who = st.user ? ` as ${st.user.name}${st.user.is_premium ? " (premium)" : st.user.is_supporter ? " (supporter)" : " (free account)"}` : "";
  if (st.mode === "api-key") return st.problem ?? `Nexus: using the saved API key${who}.`;
  if (st.mode === "session") return st.problem ?? "Nexus: using the captured browser session.";
  return st.problem ?? "Nexus: downloads are not set up — add an API key or a browser session.";
}

function statusFallback(s: Settings): string {
  if (s.nexus_api_key_set) return "Nexus: using the saved API key.";
  if (s.nexus_session_set) return "Nexus: using the captured browser session.";
  return "Nexus: downloads are not set up — add an API key or a browser session.";
}

export const settingsPage: Page = {
  needsGame: false,
  title: () => "Settings",
  leave() { hide(); host = null; },
  async render(el) {
    hide();
    host = null;
    const s = await api.settings();
    el.innerHTML = `
      <div class="content">
        <div class="card">
          <h3>Nexus Mods</h3>
          <div class="dim" id="nexus-state">${esc(statusFallback(s))}</div>
          <form id="nexus-form" style="margin-top:14px">
            <div><b>API key (premium account)</b></div>
            <div class="dim">Your personal API key (nexusmods.com → Site preferences → API) downloads through the official API. Stored in your library's config.toml.</div>
            <div class="row" style="margin-top:8px">
              <input class="input grow" name="key" type="password" placeholder="${s.nexus_api_key_set ? "A key is saved — paste a new one to replace it" : "Paste your API key"}" autocomplete="off">
              <button class="btn primary">Save</button>
              ${s.nexus_api_key_set ? '<button class="btn danger" type="button" id="key-clear">Forget</button>' : ""}
            </div>
          </form>
          <details style="margin-top:14px">
            <summary class="dim" style="cursor:pointer">Advanced — free accounts: browser session (experimental)</summary>
            <div class="dim" style="margin-top:8px">Sign in once in the window below. Loom captures the session (cookies + user agent) and keeps talking to nexusmods.com by itself — downloads stop needing the browser.</div>
            <div class="row" style="margin-top:8px">
              <button class="btn" id="session-connect">Sign in with browser</button>
              <button class="btn primary" id="session-capture" style="display:none">Capture session</button>
              <button class="btn" type="button" id="session-refresh">Refresh now</button>
              ${s.nexus_session_set ? '<button class="btn danger" type="button" id="session-clear">Forget session</button>' : ""}
            </div>
            <div class="dim" id="session-note" style="margin-top:8px"></div>
            <div id="webhost" style="display:none;height:420px;margin-top:10px;border:1px solid var(--border);border-radius:var(--radius)"></div>
          </details>
        </div>
        <div class="card">
          <h3>Running games</h3>
          <div class="row">
            <select class="input" id="mode">
              <option value="auto">Automatic (${s.mount_available ? "mount — WinFsp found" : "hook — WinFsp not found"})</option>
              <option value="mount">Mount (WinFsp): every process sees the mods</option>
              <option value="hook">Hook (no driver): only the game process</option>
            </select>
          </div>
          ${s.mount_available ? "" : `<div class="dim" style="margin-top:8px">Install WinFsp for the most compatible mode: <span class="mono">winget install WinFsp.WinFsp</span></div>`}
        </div>
        <div class="card"><h3>Library</h3><div class="kv"><span class="k">Folder</span><span class="mono">${esc(s.home)}</span><span class="k">Marketplace</span><span class="mono">${esc(s.marketplace)}</span></div></div>
        <div class="card" id="agents-card"></div>
      </div>`;
    renderAgentsCard(el.querySelector<HTMLElement>("#agents-card")!);

    const stateEl = el.querySelector<HTMLElement>("#nexus-state")!;
    api.nexusStatus().then((st) => { if (st) stateEl.textContent = statusText(st); }).catch(() => {});

    host = el.querySelector<HTMLElement>("#webhost")!;
    const note = el.querySelector<HTMLElement>("#session-note")!;
    const capture = el.querySelector<HTMLButtonElement>("#session-capture")!;
    el.querySelector<HTMLButtonElement>("#session-connect")!.addEventListener("click", async () => {
      host!.style.display = "block";
      shown = true;
      note.textContent = "Sign in on the page above, then click “Capture session”.";
      capture.style.display = "";
      await attempt(() => api.browserNavigate(LOGIN_URL));
      place();
    });
    capture.addEventListener("click", async () => {
      capture.disabled = true;
      note.textContent = "Capturing…";
      const r = await attempt(() => api.nexusSessionCapture(navigator.userAgent));
      capture.disabled = false;
      if (!r) {
        note.textContent = "Sign in on the page above, then click “Capture session”.";
        return;
      }
      hide();
      host!.style.display = "none";
      note.textContent = "";
      capture.style.display = "none";
      toast(
        r.has_cf ? `Browser session saved (${r.cookies} cookies).` : "Session saved, but Cloudflare's clearance is missing — reload the site in the window and capture again.",
        r.has_cf ? "ok" : "info",
        r.has_cf ? 4500 : 9000,
      );
      settingsPage.render(el);
    });
    el.querySelector("#session-refresh")?.addEventListener("click", async () => {
      const r = await attempt(() => api.nexusSessionRefresh());
      if (r) {
        toast(
          r.changed ? `Session refreshed (${r.cookies} cookies)` : "No new clearance minted — the saved session was accepted",
          r.changed ? "ok" : "info",
        );
      }
    });
    el.querySelector("#session-clear")?.addEventListener("click", async () => {
      try {
        await api.nexusSessionClear();
        toast("Browser session forgotten", "ok");
      } catch (e) {
        toast(errorText(e), "error");
      }
      settingsPage.render(el);
    });

    const mode = el.querySelector<HTMLSelectElement>("#mode")!;
    mode.value = s.launch_mode ?? "auto";
    mode.addEventListener("change", async () => { await attempt(() => api.settingsSet("launch_mode", mode.value)); toast("Saved", "ok"); });
    el.querySelector<HTMLFormElement>("#nexus-form")!.addEventListener("submit", async (e) => {
      e.preventDefault();
      const key = new FormData(e.target as HTMLFormElement).get("key") as string;
      if (!key.trim()) return;
      if (await attempt(() => api.settingsSet("nexus_api_key", key.trim())) !== undefined) {
        const st = await attempt(() => api.nexusStatus());
        if (st?.problem) toast(st.problem, "error");
        else if (st?.user) toast(`Key accepted — ${st.user.name}${st.user.is_premium ? " (premium)" : " (free account — use the browser session to download)"}`, st.user.is_premium ? "ok" : "info");
        else toast("Nexus API key saved", "ok");
      }
      settingsPage.render(el);
    });
    el.querySelector("#key-clear")?.addEventListener("click", async () => { await attempt(() => api.settingsSet("nexus_api_key", null)); settingsPage.render(el); });
  },
};
