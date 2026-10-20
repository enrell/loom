// AI agents: the setup wizard (shown once, on first launch, and from
// Settings) and the Settings section to add or remove agents later.
import { openUrl } from "@tauri-apps/plugin-opener";
import { open } from "@tauri-apps/plugin-dialog";
import { api, type Agent, type AgentResult } from "./api";
import { attempt, busy, copyText, esc, toast } from "./dom";
import { icon } from "./icons";

const EXAMPLES = [
  "Check my Skyrim setup and fix any problems.",
  "Make Skyrim look more realistic without changing gameplay.",
  "Install the mods in my Downloads folder and sort the load order.",
];

function status(a: Agent): string {
  if (!a.installed) return `<span class="t3">Not installed</span>`;
  if (a.mcp) return `<span class="row ok-c" style="gap:4px">${icon("check", "sm")}Connected</span>${a.skill === false ? ` <span class="chip warn" title="Update to add the Loom skill">skill missing</span>` : ""}`;
  return `<span class="t2">Installed, not connected</span>`;
}

/** Identifies one agent in one place: the same agent can run on both. */
function key(a: Agent): string {
  return `${a.id}|${a.location}`;
}

/** Buttons for an agent that isn't installed yet. */
function getIt(a: Agent): string {
  return `<button class="btn sm ghost" data-home="${esc(a.homepage)}">${icon("external-link", "sm")}Get it</button>
    <button class="btn sm ghost icon" data-copy="${esc(a.install)}" title="Copy the install command: ${esc(a.install)}">${icon("copy", "sm")}</button>`;
}

function wireCommon(root: HTMLElement): void {
  root.querySelectorAll<HTMLElement>("[data-home]").forEach((b) => b.addEventListener("click", () => openUrl(b.dataset.home!)));
  root.querySelectorAll<HTMLElement>("[data-copy]").forEach((b) => b.addEventListener("click", () => copyText(b.dataset.copy!)));
}

// ---------------------------------------------------------------- wizard

/** Opens the setup wizard (at `step` 0 or 1); resolves when it closes. */
export function openAgentWizard(step = 0): Promise<void> {
  return new Promise((resolve) => {
    const overlay = document.createElement("div");
    overlay.className = "overlay";
    overlay.innerHTML = `<div class="modal wizard" role="dialog" aria-modal="true"></div>`;
    document.body.appendChild(overlay);
    const box = overlay.querySelector<HTMLElement>(".wizard")!;
    let agents: Agent[] = [];
    let chosen = new Set<string>();
    let results: AgentResult[] = [];

    const close = () => {
      overlay.remove();
      document.removeEventListener("keydown", onKey, true);
      api.agentsWizardSeen().catch(() => {});
      resolve();
    };
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") close(); };
    document.addEventListener("keydown", onKey, true);

    const intro = () => {
      box.innerHTML = `
        <h2>Let an AI agent manage your mods</h2>
        <p>Connect a coding agent you already use, like Claude Code, Codex or Cursor. Then ask it things like “make the game look better without changing gameplay”, and it does the work in Loom:</p>
        <ul>
          <li><b>Finds and installs mods</b> from Nexus Mods, reading each mod's requirements and instructions.</li>
          <li><b>Sorts the load order</b>, resolves conflicts and fixes what the Problems page reports.</li>
          <li><b>Runs tools</b> like translators inside the game's virtual view.</li>
        </ul>
        <p style="margin-top:12px" class="t3">Everything runs on your PC. The agent acts only when you ask, and Loom never touches your game folder.</p>
        <div class="actions"><button class="btn ghost" data-skip>Not now</button><button class="btn primary" data-next>Choose agents${icon("arrow-right", "sm")}</button></div>`;
      box.querySelector("[data-skip]")!.addEventListener("click", close);
      box.querySelector("[data-next]")!.addEventListener("click", choose);
    };

    const choose = async () => {
      box.innerHTML = `<h2>Choose agents</h2><div class="loading" style="padding:20px 0">${icon("loader", "spin")}Looking for agents on this PC…</div>`;
      agents = (await attempt(() => api.agentsList())) ?? [];
      chosen = new Set(agents.filter((a) => a.installed && !a.mcp).map((a) => key(a)));
      const anyInstalled = agents.some((a) => a.installed);
      const groups = new Map<string, Agent[]>();
      for (const a of agents) {
        const g = groups.get(a.location) ?? [];
        g.push(a);
        groups.set(a.location, g);
      }
      box.innerHTML = `
        <h2>Choose agents</h2>
        <p>${anyInstalled ? "Agents found on this PC are selected. You can connect others later from Settings." : "No agent found on this PC. Install one, then connect it from Settings."}</p>
        <div class="agent-list">
          ${[...groups].map(([loc, list]) => `
            ${groups.size > 1 ? `<div class="t3" style="margin:10px 0 4px">${esc(loc)}</div>` : ""}
            ${list.map((a) => `
            <div class="agent${a.installed ? "" : " missing"}">
              <label><input type="checkbox" value="${esc(key(a))}" ${chosen.has(key(a)) ? "checked" : ""} ${a.installed ? "" : "disabled"}><span class="ellipsis"><b>${esc(a.name)}</b></span></label>
              ${a.installed ? status(a) : getIt(a)}
            </div>`).join("")}`).join("")}
        </div>
        <div class="actions"><button class="btn ghost" data-back>${icon("arrow-left", "sm")}Back</button><span class="spacer"></span><button class="btn ghost" data-skip>Later</button><button class="btn primary" data-go>Connect</button></div>`;
      wireCommon(box);
      const go = box.querySelector<HTMLButtonElement>("[data-go]")!;
      const refreshGo = () => { go.disabled = chosen.size === 0; };
      box.querySelectorAll<HTMLInputElement>("input[type=checkbox]").forEach((c) => c.addEventListener("change", () => {
        if (c.checked) chosen.add(c.value); else chosen.delete(c.value);
        refreshGo();
      }));
      refreshGo();
      box.querySelector("[data-back]")!.addEventListener("click", intro);
      box.querySelector("[data-skip]")!.addEventListener("click", close);
      go.addEventListener("click", () => busy(go, async () => {
        results = [];
        for (const pick of chosen) {
          const [id, loc] = pick.split("|");
          const r = await attempt(() => api.agentsSetup([id], loc));
          results.push(...(r ?? []));
        }
        done();
      }));
    };

    const done = () => {
      const name = (id: string, loc: string) => agents.find((a) => a.id === id && a.location === loc)?.name ?? id;
      const ok = results.filter((r) => r.ok);
      box.innerHTML = `
        <h2>${ok.length ? "Loom is connected" : "Nothing was connected"}</h2>
        <div class="agent-list">
          ${results.map((r) => `<div class="agent"><div style="flex:1;min-width:0"><b>${esc(name(r.id, r.location))}</b>
            <div class="t3 mono ellipsis" style="margin-top:2px" title="${esc(r.ok ? r.report?.config_path : r.error)}">${esc(r.ok ? r.report?.config_path : r.error)}</div></div>
            ${r.ok ? `<span class="row ok-c" style="gap:4px">${icon("check", "sm")}Connected</span>` : `<span class="row danger-c" style="gap:4px">${icon("alert-circle", "sm")}Failed</span>`}</div>`).join("")}
        </div>
        ${ok.length ? `<p style="margin-top:16px">Restart ${ok.length > 1 ? "the agents" : "it"}, then try asking:</p>
          <div class="examples">${EXAMPLES.map((e) => `<button class="example" data-copy="${esc(e)}" title="Copy">“${esc(e)}”${icon("copy", "sm")}</button>`).join("")}</div>` : ""}
        <div class="actions"><button class="btn primary" data-close>Done</button></div>`;
      wireCommon(box);
      box.querySelector("[data-close]")!.addEventListener("click", close);
    };

    if (step === 1) choose(); else intro();
  });
}

// ---------------------------------------------------------------- settings section

/** Renders the Settings → AI agents rows into `el`. */
export async function renderAgentsSection(el: HTMLElement): Promise<void> {
  const agents = (await attempt(() => api.agentsList())) ?? [];
  const groups = new Map<string, Agent[]>();
  for (const a of agents) {
    const g = groups.get(a.location) ?? [];
    g.push(a);
    groups.set(a.location, g);
  }
  el.innerHTML = `
    <p class="t2" style="margin:12px 0 4px;max-width:620px">Connected agents get Loom's MCP server, and where supported the Loom skill, so they can manage mods for you. Any other MCP client can run <span class="mono">loom mcp</span>.</p>
    ${[...groups].map(([loc, list]) => `
      ${groups.size > 1 ? `<div class="t3" style="margin:14px 0 4px">${esc(loc)}</div>` : ""}
      ${list.map((a) => `
      <div class="setting">
        <div class="row" style="gap:12px"><span class="avatar" style="width:30px;height:30px">${icon("robot", "sm")}</span><div><div class="label">${esc(a.name)}</div><div class="help" style="font-size:12px">${status(a)}</div></div></div>
        <div class="ctl">${
          !a.installed ? getIt(a)
          : a.mcp ? `<button class="btn sm" data-setup="${esc(key(a))}">Update</button><button class="btn sm ghost danger" data-remove="${esc(key(a))}">Disconnect</button>`
          : `<button class="btn sm primary" data-setup="${esc(key(a))}">Connect</button>`
        }</div>
      </div>`).join("")}`).join("")}
    <div class="row wrap" style="margin-top:12px">
      <button class="btn sm ghost" data-refresh>${icon("refresh", "sm")}Check again</button>
      <button class="btn sm ghost" data-wizard>${icon("robot", "sm")}Setup guide</button>
      <button class="btn sm ghost" data-export>${icon("folder", "sm")}Export the skill</button>
    </div>`;
  wireCommon(el);
  el.querySelectorAll<HTMLElement>("[data-setup]").forEach((b) => b.addEventListener("click", () => busy(b, async () => {
    const [id, loc] = b.dataset.setup!.split("|");
    const [r] = (await attempt(() => api.agentsSetup([id], loc))) ?? [];
    if (r?.ok) toast("Connected. Restart the agent to use Loom.", "ok"); else if (r) toast(r.error ?? "Failed", "error");
    renderAgentsSection(el);
  })));
  el.querySelectorAll<HTMLElement>("[data-remove]").forEach((b) => b.addEventListener("click", async () => {
    const [id, loc] = b.dataset.remove!.split("|");
    await attempt(() => api.agentsRemove(id, loc));
    renderAgentsSection(el);
  }));
  el.querySelector("[data-refresh]")!.addEventListener("click", () => renderAgentsSection(el));
  el.querySelector("[data-wizard]")!.addEventListener("click", async () => { await openAgentWizard(); renderAgentsSection(el); });
  el.querySelector("[data-export]")!.addEventListener("click", async () => {
    const dir = await open({ directory: true, title: "Where to save the Loom skill" });
    if (typeof dir === "string") {
      const p = await attempt(() => api.agentsExportSkill(dir));
      if (p) toast(`Saved ${p}`, "ok");
    }
  });
}
