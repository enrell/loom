import { api, type NexusStatus } from "../api";
import { attempt, busy, errorText, esc, toast } from "../dom";
import { icon } from "../icons";
import { renderAgentsSection } from "../agents";
import type { Page } from "../state";
import { resetNexusStatus } from "./nexus";

function account(st: NexusStatus | null, sessionSet: boolean, keySet: boolean): { title: string; help: string; ok: boolean } {
  const tier = st?.user ? (st.user.is_premium ? "Premium" : st.user.is_supporter ? "Supporter" : "Free account") : "";
  if (st?.problem && st.mode === "none") return { title: "Not signed in", help: "Sign in once to download mods. A free account is enough. Loom opens a guest browser window; your own browser and saved passwords are not used.", ok: false };
  if (st?.problem) return { title: "Needs attention", help: st.problem, ok: false };
  if (st?.mode === "session" || st?.session || sessionSet) return { title: st?.user ? `${st.user.name} · ${tier}` : "Signed in with the browser", help: "Downloads use the browser session saved on this PC.", ok: true };
  if (st?.mode === "api-key" || (!st && keySet)) return { title: st?.user ? `${st.user.name} · ${tier}` : "Using your API key", help: st?.user && !st.user.is_premium ? "API keys only download on Premium. Sign in with the browser to download on this account." : "Downloads go through the official API.", ok: !!st?.user?.is_premium || !st };
  return { title: "Not signed in", help: "Sign in once to download mods. A free account is enough. Loom opens a guest browser window; your own browser and saved passwords are not used.", ok: false };
}

export const settingsPage: Page = {
  needsGame: false,
  title: () => "Settings",
  leave() {},
  async render(el) {
    const s = await api.settings();
    el.innerHTML = `<div class="scroll" id="settings-scroll"><div class="wrap-narrow settings">
      <h2>Nexus Mods</h2>
      <div class="setting">
        <div class="account">
          <span class="avatar" id="acct-icon">${icon("user")}</span>
          <div><div class="label" id="acct-title">${s.nexus_session_set || s.nexus_api_key_set ? "Checking…" : "Not signed in"}</div><div class="help" id="acct-help"></div></div>
        </div>
        <div class="ctl">
          ${s.nexus_session_set ? `<button class="btn" id="session-refresh" title="If Cloudflare is refusing the saved session, open a guest window and ask for a new clearance. No password.">${icon("refresh")}Refresh</button><button class="btn ghost danger" id="session-clear">Sign out</button>`
            : `<button class="btn primary" id="session-connect">${icon("login")}Sign in</button>`}
        </div>
      </div>
      ${s.nexus_session_set || s.nexus_api_key_set ? `<div class="setting">
        <div><div class="label">Adult images</div><div class="help">Mods Nexus marks as adult stay blurred in Browse until you turn this on. The 18+ mark stays.</div></div>
        <div class="ctl"><span class="switch${s.show_adult_images ? " on" : ""}" id="adult-switch" role="switch" aria-checked="${s.show_adult_images ? "true" : "false"}" title="Show adult images"></span></div>
      </div>` : ""}
      ${s.nexus_session_set ? `<div class="setting"><div><div class="label">Switch account</div><div class="help">Opens the sign-in form in a guest window, even though an account is already saved. Your own browser and saved passwords are not used.</div></div><div class="ctl"><button class="btn" id="session-switch">${icon("login")}Sign in again</button></div></div>` : ""}
      <form class="setting" id="nexus-form">
        <div><div class="label">Personal API key</div><div class="help">Optional, for Premium accounts. Find it on nexusmods.com under Site preferences, API keys.</div></div>
        <div class="ctl">
          <input class="input" name="key" type="password" style="width:220px" placeholder="${s.nexus_api_key_set ? "Saved. Paste to replace" : "Paste your key"}" autocomplete="off">
          <button class="btn">Save</button>
          ${s.nexus_api_key_set ? `<button class="btn ghost danger" type="button" id="key-clear">Forget</button>` : ""}
        </div>
      </form>
      <div class="setting">
        <div><div class="label">Keep downloaded archives</div><div class="help">Off: once a mod from Nexus Mods is installed, its archive is deleted, so the mod doesn't take space twice. It is downloaded again if the mod is ever reinstalled.</div></div>
        <div class="ctl"><span class="switch${s.keep_downloads ? " on" : ""}" id="keep-dl-switch" role="switch" aria-checked="${s.keep_downloads ? "true" : "false"}" title="Keep downloaded archives"></span></div>
      </div>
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

    let signing = false;
    const signIn = (button: HTMLElement) => {
      if (signing) return;
      signing = true;
      busy(button, async () => {
        const r = await attempt(() => api.nexusLogin(button.id === "session-switch"));
        if (!r) return;
        resetNexusStatus();
        const text = r.renewed
          ? (r.live ? "Cloudflare clearance refreshed. Downloads are ready." : "The account is still signed in, but Cloudflare refused the session just now. Try again.")
          : (r.live ? "Signed in. Downloads are ready." : "Signed in, but Cloudflare refused the session just now. Try again.");
        toast(text, r.live ? "ok" : "info", r.live ? 4500 : 9000);
        settingsPage.render(el);
      }).finally(() => { signing = false; });
    };
    el.querySelectorAll<HTMLElement>("#session-connect, #session-switch").forEach((b) => b.addEventListener("click", () => signIn(b)));
    const refresh = el.querySelector<HTMLElement>("#session-refresh");
    refresh?.addEventListener("click", () => busy(refresh, async () => {
      const probe = await attempt(() => api.nexusSessionRefresh());
      if (!probe) return;
      if (probe.live) {
        toast("The saved session is still accepted", "ok", 4500);
        return;
      }
      const r = await attempt(() => api.nexusRenew());
      if (!r) return;
      resetNexusStatus();
      toast(
        r.live ? "Cloudflare clearance refreshed. Downloads are ready." : "Cloudflare did not accept the renewed session. Try again.",
        r.live ? "ok" : "info",
        r.live ? 4500 : 8000,
      );
      settingsPage.render(el);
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
    const keep = el.querySelector<HTMLElement>("#keep-dl-switch")!;
    keep.addEventListener("click", async () => {
      const next = !keep.classList.contains("on");
      keep.classList.toggle("on", next);
      keep.setAttribute("aria-checked", String(next));
      if ((await attempt(() => api.settingsSet("keep_downloads", next ? "true" : "false"))) === undefined) {
        keep.classList.toggle("on", !next);
        keep.setAttribute("aria-checked", String(!next));
      }
    });
    const adult = el.querySelector<HTMLElement>("#adult-switch");
    adult?.addEventListener("click", async () => {
      const next = !adult.classList.contains("on");
      adult.classList.toggle("on", next);
      adult.setAttribute("aria-checked", String(next));
      if ((await attempt(() => api.settingsSet("show_adult_images", next ? "true" : "false"))) === undefined) {
        adult.classList.toggle("on", !next);
        adult.setAttribute("aria-checked", String(!next));
      }
    });
  },
};
