import { api, type NexusStatus } from "../api";
import { attempt, busy, errorText, esc, toast } from "../dom";
import { icon } from "../icons";
import { renderAgentsSection } from "../agents";
import type { Page } from "../state";
import { resetNexusStatus } from "./nexus";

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

function account(st: NexusStatus | null, sessionSet: boolean, keySet: boolean): { title: string; help: string; ok: boolean } {
  const tier = st?.user ? (st.user.is_premium ? "Premium" : st.user.is_supporter ? "Supporter" : "Free account") : "";
  if (st?.problem && st.mode === "none") return { title: "Not signed in", help: "Sign in once to download mods. A free account is enough.", ok: false };
  if (st?.problem) return { title: "Needs attention", help: st.problem, ok: false };
  if (st?.mode === "session" || st?.session || sessionSet) return { title: st?.user ? `${st.user.name} · ${tier}` : "Signed in with the browser", help: "Downloads use your browser session. Loom keeps it fresh while the app is open.", ok: true };
  if (st?.mode === "api-key" || (!st && keySet)) return { title: st?.user ? `${st.user.name} · ${tier}` : "Using your API key", help: st?.user && !st.user.is_premium ? "API keys only download on Premium. Sign in with the browser to download on this account." : "Downloads go through the official API.", ok: !!st?.user?.is_premium || !st };
  return { title: "Not signed in", help: "Sign in once to download mods. A free account is enough.", ok: false };
}

export const settingsPage: Page = {
  needsGame: false,
  title: () => "Settings",
  leave() { hide(); host = null; },
  async render(el) {
    hide();
    host = null;
    const s = await api.settings();
    el.innerHTML = `<div class="scroll" id="settings-scroll"><div class="wrap-narrow settings">
      <h2>Nexus Mods</h2>
      <div class="setting">
        <div class="account">
          <span class="avatar" id="acct-icon">${icon("user")}</span>
          <div><div class="label" id="acct-title">${s.nexus_session_set || s.nexus_api_key_set ? "Checking…" : "Not signed in"}</div><div class="help" id="acct-help"></div></div>
        </div>
        <div class="ctl">
          ${s.nexus_session_set ? `<button class="btn" id="session-refresh" title="Ask nexusmods.com for a fresh Cloudflare clearance now">${icon("refresh")}Refresh</button><button class="btn ghost danger" id="session-clear">Sign out</button>`
            : `<button class="btn primary" id="session-connect">${icon("login")}Sign in</button>`}
        </div>
      </div>
      <div class="setting block hidden" id="signin">
        <div class="row"><span class="t2" style="flex:1">Sign in on nexusmods.com below, then press <b>I'm signed in</b>. Loom saves the session cookies on this PC only.</span>
          <button class="btn ghost" id="session-cancel">Cancel</button><button class="btn primary" id="session-capture">${icon("check")}I'm signed in</button></div>
        <div id="webhost" class="webhost-inline"></div>
      </div>
      ${s.nexus_session_set ? `<div class="setting"><div><div class="label">Switch account</div><div class="help">Sign in again with another Nexus Mods account.</div></div><div class="ctl"><button class="btn" id="session-connect">${icon("login")}Sign in again</button></div></div>` : ""}
      <form class="setting" id="nexus-form">
        <div><div class="label">Personal API key</div><div class="help">Optional, for Premium accounts. Find it on nexusmods.com under Site preferences, API keys.</div></div>
        <div class="ctl">
          <input class="input" name="key" type="password" style="width:220px" placeholder="${s.nexus_api_key_set ? "Saved. Paste to replace" : "Paste your key"}" autocomplete="off">
          <button class="btn">Save</button>
          ${s.nexus_api_key_set ? `<button class="btn ghost danger" type="button" id="key-clear">Forget</button>` : ""}
        </div>
      </form>
      <div class="setting">
        <div><div class="label">Mod Manager Download links</div><div class="help">Open nxm:// links from nexusmods.com in Loom, from any browser.</div></div>
        <div class="ctl"><button class="btn" id="nxm-reg">${icon("link")}Handle nxm:// links</button></div>
      </div>

      <h2>Running games</h2>
      <div class="setting">
        <div><div class="label">How mods reach the game</div><div class="help">${s.mount_available ? "Mount shows the modded folder to every program. Hook only redirects the game itself." : `Hook only redirects the game itself. Install WinFsp for the more compatible mount mode: <span class="mono">winget install WinFsp.WinFsp</span>`}</div></div>
        <div class="ctl">
          <select class="input" id="mode">
            <option value="auto">Automatic (${s.mount_available ? "mount" : "hook"})</option>
            <option value="mount"${s.mount_available ? "" : " disabled"}>Mount with WinFsp</option>
            <option value="hook">Hook, no driver</option>
          </select>
        </div>
      </div>

      <h2>AI agents</h2>
      <div id="agents"></div>

      <h2>Library</h2>
      <div class="setting"><div><div class="label">Folder</div><div class="path">${esc(s.home)}</div></div><div class="ctl"></div></div>
      <div class="setting"><div><div class="label">Plugin marketplace</div><div class="path">${esc(s.marketplace)}</div></div><div class="ctl"></div></div>
    </div></div>`;
    renderAgentsSection(el.querySelector<HTMLElement>("#agents")!);

    const showAccount = (st: NexusStatus | null) => {
      const a = account(st, s.nexus_session_set, s.nexus_api_key_set);
      el.querySelector("#acct-title")!.textContent = a.title;
      el.querySelector("#acct-help")!.textContent = a.help;
      el.querySelector("#acct-icon")!.innerHTML = icon(a.ok ? "circle-check" : "user", a.ok ? "ok-c" : "");
    };
    showAccount(null);
    api.nexusStatus().then(showAccount).catch(() => {});

    host = el.querySelector<HTMLElement>("#webhost")!;
    const signin = el.querySelector<HTMLElement>("#signin")!;
    el.querySelectorAll("#session-connect").forEach((b) => b.addEventListener("click", async () => {
      signin.classList.remove("hidden");
      shown = true;
      signin.scrollIntoView({ block: "nearest" });
      await attempt(() => api.browserNavigate(LOGIN_URL));
      place();
    }));
    el.querySelector("#session-cancel")!.addEventListener("click", () => { hide(); signin.classList.add("hidden"); });
    const capture = el.querySelector<HTMLElement>("#session-capture")!;
    capture.addEventListener("click", () => busy(capture, async () => {
      const r = await attempt(() => api.nexusSessionCapture(navigator.userAgent));
      if (!r) return;
      hide();
      resetNexusStatus();
      toast(
        r.has_cf ? "Signed in. Downloads are ready." : "Signed in, but Cloudflare's clearance is missing. Reload the page in the window and press I'm signed in again.",
        r.has_cf ? "ok" : "info",
        r.has_cf ? 4500 : 9000,
      );
      settingsPage.render(el);
    }));
    const refresh = el.querySelector<HTMLElement>("#session-refresh");
    refresh?.addEventListener("click", () => busy(refresh, async () => {
      const r = await attempt(() => api.nexusSessionRefresh());
      if (r) toast(r.changed ? "Session refreshed" : "The saved session is still accepted", "ok");
    }));
    el.querySelector("#session-clear")?.addEventListener("click", async () => {
      try {
        await api.nexusSessionClear();
        resetNexusStatus();
        toast("Signed out of Nexus Mods", "ok");
      } catch (e) {
        toast(errorText(e), "error");
      }
      settingsPage.render(el);
    });
    el.querySelector("#nxm-reg")!.addEventListener("click", async () => {
      const m = await attempt(() => api.registerNxm());
      if (m) toast(m, "ok");
    });

    const mode = el.querySelector<HTMLSelectElement>("#mode")!;
    mode.value = s.launch_mode ?? "auto";
    mode.addEventListener("change", async () => { if ((await attempt(() => api.settingsSet("launch_mode", mode.value))) !== undefined) toast("Saved", "ok", 1800); });
    el.querySelector<HTMLFormElement>("#nexus-form")!.addEventListener("submit", async (e) => {
      e.preventDefault();
      const key = new FormData(e.target as HTMLFormElement).get("key") as string;
      if (!key.trim()) return;
      if (await attempt(() => api.settingsSet("nexus_api_key", key.trim())) !== undefined) {
        resetNexusStatus();
        const st = await attempt(() => api.nexusStatus());
        if (st?.problem) toast(st.problem, "error");
        else if (st?.user) toast(`Key accepted for ${st.user.name}${st.user.is_premium ? "" : ". It's not a Premium account, so sign in with the browser to download"}`, st.user.is_premium ? "ok" : "info", 8000);
        else toast("API key saved", "ok");
      }
      settingsPage.render(el);
    });
    el.querySelector("#key-clear")?.addEventListener("click", async () => { await attempt(() => api.settingsSet("nexus_api_key", null)); resetNexusStatus(); settingsPage.render(el); });
  },
};
