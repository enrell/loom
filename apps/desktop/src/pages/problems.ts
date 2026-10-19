import { api, type Problem } from "../api";
import { busy, copyText, esc } from "../dom";
import { icon, type IconName } from "../icons";
import { go, refreshSidebar } from "../shell";
import { state, type Page } from "../state";

const SEV: Record<Problem["severity"], { icon: IconName; cls: string; label: string }> = {
  error: { icon: "alert-circle", cls: "danger-c", label: "Errors" },
  warning: { icon: "alert-triangle", cls: "warn-c", label: "Warnings" },
  info: { icon: "info", cls: "t2", label: "Notes" },
};

let checked = 0;

export const problemsPage: Page = {
  needsGame: true,
  title: () => "Problems",
  subtitle: () => (checked ? `Checked ${new Date(checked).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}` : ""),
  async render(el) {
    const problems = await api.doctor(state.game!);
    checked = Date.now();
    const groups = (["error", "warning", "info"] as const).map((s) => [s, problems.filter((p) => p.severity === s)] as const).filter(([, ps]) => ps.length);
    const errors = problems.filter((p) => p.severity === "error").length;

    el.innerHTML = `<div class="scroll"><div class="wrap-narrow">
      ${!problems.length ? `
        <div class="empty center">
          ${icon("circle-check", "xl ok-c")}
          <h3>No problems found</h3>
          <p>Every enabled mod is in place, masters are present and in order, and nothing is broken.</p>
          <div class="row"><button class="btn" id="recheck">${icon("refresh")}Check again</button></div>
        </div>` : `
        <div class="summary-line">
          <span>${errors ? `<b class="danger-c">${errors} error${errors > 1 ? "s" : ""}</b> will likely stop the game from starting or cause crashes.` : "Nothing here stops the game from starting."}</span>
          <span class="spacer"></span>
          <button class="btn sm" id="recheck">${icon("refresh", "sm")}Check again</button>
        </div>
        ${groups.map(([sev, ps]) => `
          <div class="group-head"><h3>${SEV[sev].label}</h3><span class="t3">${ps.length}</span></div>
          ${ps.map((p) => `
            <div class="problem">
              ${icon(SEV[sev].icon, SEV[sev].cls)}
              <div style="min-width:0">
                <div class="msg">${esc(p.message)}</div>
                ${p.fix ? `<div class="cmd" title="Run in a terminal, or ask your AI agent to fix it"><code>${esc(p.fix)}</code><button class="btn sm ghost icon" data-copy="${esc(p.fix)}" title="Copy command">${icon("copy", "sm")}</button></div>` : ""}
              </div>
              <span class="code">${esc(p.code)}</span>
            </div>`).join("")}`).join("")}
        <p class="t3" style="margin-top:24px">${icon("robot", "sm")} An agent connected to Loom can run this same check and apply the fixes for you. <a href="#" id="to-agents">Connect one</a></p>`}
    </div></div>`;

    el.querySelectorAll<HTMLElement>("[data-copy]").forEach((b) => b.addEventListener("click", () => copyText(b.dataset.copy!)));
    const re = el.querySelector<HTMLElement>("#recheck")!;
    re.addEventListener("click", () => busy(re, async () => { await problemsPage.render(el); await refreshSidebar(); }));
    el.querySelector("#to-agents")?.addEventListener("click", (e) => { e.preventDefault(); go("settings"); });
  },
};
