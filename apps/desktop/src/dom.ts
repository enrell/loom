// Tiny DOM helpers: escaping, formatting, toasts, modals and menus.
import { icon, type IconName } from "./icons";

export function esc(v: unknown): string {
  return String(v ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
}

export function $(sel: string, root: ParentNode = document): HTMLElement {
  const el = root.querySelector<HTMLElement>(sel);
  if (!el) throw new Error(`missing element ${sel}`);
  return el;
}

export function size(bytes: number): string {
  const mb = bytes / 1048576;
  return mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : mb >= 1 ? `${mb.toFixed(1)} MB` : `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

const compactFmt = new Intl.NumberFormat(undefined, { notation: "compact", maximumFractionDigits: 1 });
export function compact(n: number): string {
  return compactFmt.format(n);
}

const rtf = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });
/** "3 days ago" for a unix-seconds or ISO timestamp. */
export function ago(t: number | string | undefined | null): string {
  if (t === undefined || t === null || t === "") return "";
  const ms = typeof t === "number" ? t * 1000 : Date.parse(t);
  if (!Number.isFinite(ms)) return "";
  const s = (ms - Date.now()) / 1000;
  const steps: [Intl.RelativeTimeFormatUnit, number][] = [["year", 31536000], ["month", 2592000], ["week", 604800], ["day", 86400], ["hour", 3600], ["minute", 60]];
  for (const [unit, secs] of steps) if (Math.abs(s) >= secs) return rtf.format(Math.round(s / secs), unit);
  return "just now";
}

export function initials(name: string): string {
  const words = name.replace(/^the\s+/i, "").replace(/[^\p{L}\p{N}\s]/gu, " ").split(/\s+/).filter(Boolean);
  const caps = words.filter((w) => /^[A-Z0-9]/.test(w) && !/^(of|the|and|V|IV|III|II)$/.test(w));
  return (caps.length >= 2 ? caps : words).slice(0, 2).map((w) => w[0]).join("").toUpperCase() || "?";
}

export function debounce<A extends unknown[]>(f: (...a: A) => void, ms: number): (...a: A) => void {
  let t: ReturnType<typeof setTimeout> | undefined;
  return (...a) => { clearTimeout(t); t = setTimeout(() => f(...a), ms); };
}

let toasts: HTMLElement | null = null;
const TOAST_ICON: Record<string, IconName> = { info: "info", ok: "circle-check", error: "alert-circle" };
export function toast(message: string, kind: "info" | "ok" | "error" = "info", ms = 4500): void {
  if (!toasts) {
    toasts = document.createElement("div");
    toasts.className = "toasts";
    toasts.setAttribute("role", "status");
    document.body.appendChild(toasts);
  }
  const t = document.createElement("div");
  t.className = `toast ${kind}`;
  t.innerHTML = `${icon(TOAST_ICON[kind])}<span>${esc(message)}</span><button class="x" title="Dismiss">${icon("x", "sm")}</button>`;
  t.querySelector(".x")!.addEventListener("click", () => t.remove());
  toasts.appendChild(t);
  setTimeout(() => t.remove(), kind === "error" ? ms * 2 : ms);
}

export function errorText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e);
}

/** Runs `f`, shows its error as a toast, returns undefined on failure. */
export async function attempt<T>(f: () => Promise<T>): Promise<T | undefined> {
  try {
    return await f();
  } catch (e) {
    toast(errorText(e), "error");
    return undefined;
  }
}

export async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    toast("Copied", "ok", 1800);
  } catch {
    toast(text);
  }
}

/** Shows `el` busy (spinner, disabled) while `f` runs. */
export async function busy<T>(el: HTMLElement, f: () => Promise<T>): Promise<T> {
  el.classList.add("busy");
  try { return await f(); } finally { el.classList.remove("busy"); }
}

export interface ModalOptions { ok?: string; danger?: boolean; cancel?: string | null; wide?: boolean }

/** A modal with a form; resolves with the field values or null when cancelled. */
export function modal(title: string, body: string, opts: ModalOptions | string = {}): Promise<Record<string, string> | null> {
  const o: ModalOptions = typeof opts === "string" ? { ok: opts } : opts;
  return new Promise((resolve) => {
    const overlay = document.createElement("div");
    overlay.className = "overlay";
    overlay.innerHTML = `<form class="modal" role="dialog" aria-modal="true"><h2>${esc(title)}</h2>${body}
      <div class="actions">${o.cancel === null ? "" : `<button type="button" class="btn ghost" data-cancel>${esc(o.cancel ?? "Cancel")}</button>`}
      <button class="btn ${o.danger ? "danger" : "primary"}">${esc(o.ok ?? "OK")}</button></div></form>`;
    document.body.appendChild(overlay);
    const form = overlay.querySelector("form")!;
    const close = (v: Record<string, string> | null) => { overlay.remove(); document.removeEventListener("keydown", onKey, true); resolve(v); };
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); close(null); } };
    document.addEventListener("keydown", onKey, true);
    form.querySelector("[data-cancel]")?.addEventListener("click", () => close(null));
    overlay.addEventListener("mousedown", (e) => { if (e.target === overlay) close(null); });
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      close(Object.fromEntries(new FormData(form).entries()) as Record<string, string>);
    });
    (form.querySelector<HTMLElement>("input, select") ?? form.querySelector<HTMLElement>(".actions .btn:last-child"))?.focus();
  });
}

export function confirmBox(title: string, message: string, ok = "Confirm", danger = false): Promise<boolean> {
  return modal(title, `<p>${esc(message)}</p>`, { ok, danger }).then((v) => v !== null);
}

export interface MenuItem { label: string; icon?: IconName; checked?: boolean; hint?: string; danger?: boolean; run: () => void }
export type MenuEntry = MenuItem | "sep" | { head: string };

/** A dropdown menu under `anchor`; closes on pick, outside click or Escape. */
export function menu(anchor: HTMLElement, entries: MenuEntry[], align: "left" | "right" = "left"): void {
  document.querySelector(".pop")?.remove();
  const pop = document.createElement("div");
  pop.className = "pop";
  pop.setAttribute("role", "menu");
  const items: MenuItem[] = [];
  pop.innerHTML = entries.map((e) => {
    if (e === "sep") return `<div class="sep"></div>`;
    if ("head" in e) return `<div class="head">${esc(e.head)}</div>`;
    items.push(e);
    return `<button class="opt${e.danger ? " danger-c" : ""}" role="menuitem" data-i="${items.length - 1}">${e.icon ? icon(e.icon) : ""}<span class="ellipsis">${esc(e.label)}</span>${e.hint ? `<span class="t3">${esc(e.hint)}</span>` : ""}${e.checked ? icon("check", "tick") : ""}</button>`;
  }).join("");
  document.body.appendChild(pop);
  const r = anchor.getBoundingClientRect();
  const w = Math.max(pop.offsetWidth, align === "left" ? r.width : 0);
  pop.style.minWidth = `${w}px`;
  pop.style.top = `${Math.min(r.bottom + 4, window.innerHeight - pop.offsetHeight - 8)}px`;
  pop.style.left = `${align === "left" ? r.left : Math.max(8, r.right - pop.offsetWidth)}px`;
  const close = () => { pop.remove(); document.removeEventListener("mousedown", outside, true); document.removeEventListener("keydown", onKey, true); };
  const outside = (e: MouseEvent) => { if (!pop.contains(e.target as Node) && !anchor.contains(e.target as Node)) close(); };
  const onKey = (e: KeyboardEvent) => {
    const opts = [...pop.querySelectorAll<HTMLElement>(".opt")];
    const at = opts.indexOf(document.activeElement as HTMLElement);
    if (e.key === "Escape") { e.stopPropagation(); close(); anchor.focus(); }
    else if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); opts[(at + (e.key === "ArrowDown" ? 1 : -1) + opts.length) % opts.length]?.focus(); }
  };
  setTimeout(() => document.addEventListener("mousedown", outside, true));
  document.addEventListener("keydown", onKey, true);
  pop.addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-i]");
    if (!b) return;
    close();
    items[Number(b.dataset.i)].run();
  });
}
