// The "Game folder and programs" dialog: where the game is, and the programs
// that start inside its virtual view next to the game (a second launcher, a
// patcher, LOOT when Loom did not find it).
import { open } from "@tauri-apps/plugin-dialog";
import { api } from "./api";
import { attempt, esc, modal, toast } from "./dom";
import { icon } from "./icons";
import { refreshSidebar } from "./shell";
import { state } from "./state";

export async function openPrograms(): Promise<void> {
  const game = state.game;
  const o = state.overview;
  if (!game || !o) return;
  const programs = o.programs ?? [];
  const row = (p: (typeof programs)[number]) => `
    <label class="prog-row" title="${esc(p.path)}"><input type="checkbox" name="rm-${esc(p.id)}"><span class="body ellipsis"><b>${esc(p.name)}</b> <span class="t3 mono">${esc(p.path)}</span></span><span class="t3">Remove</span></label>`;
  const picker = (name: string, value: string, placeholder: string, what: string) => `
    <div class="row" style="gap:8px"><input class="input" name="${name}" value="${esc(value)}" placeholder="${esc(placeholder)}" spellcheck="false" style="flex:1"><button type="button" class="btn" data-pick="${name}" data-what="${what}">${icon("folder-search")}Browse</button></div>`;
  const done = modal("Game folder and programs", `
    <p>Programs start in the same virtual view as the game, so they see your mods. They show up in the Play menu.</p>
    <div class="field"><label>Game folder</label>${picker("game_path", o.path, "Folder with the game's executable", "dir")}</div>
    ${programs.length ? `<div class="field"><label>Your programs</label>${programs.map(row).join("")}</div>` : ""}
    <div class="field"><label>Add a program</label>
      <input class="input" name="name" placeholder="Name, e.g. LOOT" spellcheck="false">
      ${picker("path", "", "Path of the program (.exe)", "file")}
      <input class="input" name="args" placeholder="Arguments (optional)" spellcheck="false"></div>`, "Save");
  const overlay = [...document.querySelectorAll<HTMLElement>(".overlay")].pop();
  overlay?.querySelectorAll<HTMLElement>("[data-pick]").forEach((b) => b.addEventListener("click", async () => {
    const dir = b.dataset.what === "dir";
    const picked = await open(dir ? { directory: true, title: "Game folder" } : { title: "Program", filters: [{ name: "Programs", extensions: ["exe", "bat", "cmd"] }] });
    if (typeof picked !== "string") return;
    const input = overlay.querySelector<HTMLInputElement>(`input[name="${b.dataset.pick}"]`)!;
    input.value = picked;
    if (!dir) {
      const name = overlay.querySelector<HTMLInputElement>('input[name="name"]')!;
      if (!name.value.trim()) name.value = picked.split(/[\\/]/).pop()!.replace(/\.[^.]+$/, "");
    }
  }));
  const v = await done;
  if (!v) return;
  const gamePath = v.game_path.trim();
  if (gamePath && gamePath !== o.path && (await attempt(() => api.gameSetPath(game, gamePath))) === undefined) return;
  for (const p of programs) {
    if (v[`rm-${p.id}`] && (await attempt(() => api.programRemove(game, p.id))) === undefined) return;
  }
  const path = v.path.trim();
  if (path) {
    const name = v.name.trim() || path.split(/[\\/]/).pop()!.replace(/\.[^.]+$/, "");
    if ((await attempt(() => api.programAdd(game, name, path, v.args.trim()))) === undefined) return;
    toast(`${name} is in the Play menu`, "ok");
  }
  await refreshSidebar();
}
