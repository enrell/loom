// Shared helpers for the stock-Edge CDP probes (edge-anon.mjs, edge-click.mjs).
// No dependencies: raw CDP over the WebSocket built into Node >= 22.
import { spawn } from "node:child_process";
import { rmSync } from "node:fs";

export const EDGE = process.env.EDGE_EXE ?? "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe";

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Minimal CDP client. */
export class Cdp {
  #ws;
  #id = 0;
  #pending = new Map();
  #handlers = new Map();

  static connect(url) {
    const c = new Cdp();
    return new Promise((ok, bad) => {
      const ws = new WebSocket(url);
      c.#ws = ws;
      ws.onopen = () => ok(c);
      ws.onerror = () => bad(new Error("CDP websocket failed"));
      ws.onmessage = (ev) => {
        const m = JSON.parse(ev.data);
        if (m.id && c.#pending.has(m.id)) {
          const { ok, bad } = c.#pending.get(m.id);
          c.#pending.delete(m.id);
          m.error ? bad(new Error(m.error.message)) : ok(m.result);
        } else if (m.method && c.#handlers.has(m.method)) {
          for (const fn of c.#handlers.get(m.method)) fn(m.params);
        }
      };
    });
  }

  send(method, params = {}) {
    const id = ++this.#id;
    return new Promise((ok, bad) => {
      this.#pending.set(id, { ok, bad });
      this.#ws.send(JSON.stringify({ id, method, params }));
    });
  }

  on(event, fn) {
    if (!this.#handlers.has(event)) this.#handlers.set(event, []);
    this.#handlers.get(event).push(fn);
  }

  async eval(expression) {
    const r = await this.send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
    return r.result?.value;
  }

  close() {
    try {
      this.#ws.close();
    } catch {}
  }
}

export async function findPageTarget(port) {
  for (let i = 0; i < 120; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      const page = list.find((t) => t.type === "page" && t.webSocketDebuggerUrl);
      if (page) return page.webSocketDebuggerUrl;
    } catch {}
    await sleep(500);
  }
  throw new Error("Edge CDP endpoint did not come up");
}

export async function listTargets(port) {
  try {
    return await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  } catch {
    return [];
  }
}

/** Polls `fn` until it returns something truthy (or times out -> null). */
export async function waitFor(fn, timeoutMs, what) {
  const until = Date.now() + timeoutMs;
  while (Date.now() < until) {
    try {
      const v = await fn();
      if (v) return v;
    } catch {}
    await sleep(500);
  }
  console.warn(`  ! timed out waiting for ${what}`);
  return null;
}

/** Launches Edge on a throwaway profile with CDP enabled. */
export function launchEdge(profile, port, extraArgs = []) {
  return spawn(EDGE, [
    `--user-data-dir=${profile}`,
    `--remote-debugging-port=${port}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-features=msEdgeWelcomePage,msEdgeFirstRunExperience",
    "--window-size=1440,900",
    "--window-position=40,40",
    ...extraArgs,
    "about:blank",
  ], { stdio: "ignore" });
}

/** Dismisses the Cookiebot consent dialog if present (click "Deny"). */
export async function dismissConsent(cdp) {
  const clicked = await cdp.eval(`(() => {
    const btn = document.querySelector("#CybotCookiebotDialogBodyButtonDecline")
      || [...document.querySelectorAll("button")].find((b) => (b.textContent || "").trim() === "Deny");
    if (!btn) return null;
    btn.click();
    return (btn.textContent || "").trim().slice(0, 20);
  })()`);
  if (clicked) console.log(`  consent dismissed ("${clicked}")`);
  return Boolean(clicked);
}

/** Navigates to `url` and waits for the Cloudflare challenge to clear. */
export async function clearCloudflare(cdp, url) {
  console.log(`→ ${url}`);
  await cdp.send("Page.navigate", { url });
  const cleared = await waitFor(async () => {
    const cookies = await cdp.send("Network.getCookies");
    const cf = cookies.cookies.some((c) => c.name === "cf_clearance");
    const title = await cdp.eval("document.title");
    return cf && title && !/just a moment|um momento/i.test(title) ? { title } : null;
  }, 90_000, "cloudflare clearance");
  const title = await cdp.eval("document.title");
  console.log(`  cloudflare: ${cleared ? "cleared" : "STILL CHALLENGED"} | title: ${title}`);
  return Boolean(cleared);
}

/** Reads UA + nexusmods.com cookies; returns the www-applicable replay set. */
export async function readSession(cdp) {
  const ua = await cdp.eval("navigator.userAgent");
  const { cookies } = await cdp.send("Network.getCookies");
  const nexus = cookies.filter((c) => /(^|\.)nexusmods\.com$/i.test(c.domain));
  const applicable = nexus
    .filter((c) => [".nexusmods.com", ".www.nexusmods.com", "www.nexusmods.com"].includes(c.domain.toLowerCase()))
    .sort((a, b) => b.path.length - a.path.length);
  return {
    ua,
    nexus,
    applicable,
    cookieHeader: applicable.map((c) => `${c.name}=${c.value}`).join("; "),
    session: nexus.some((c) => c.name.startsWith("nexusmods_session")),
  };
}

/** taskkill the Edge process tree; then best-effort remove the profile dir. */
export async function shutdown(edge, profile, cdp) {
  cdp?.close();
  await new Promise((ok) => {
    const p = spawn("taskkill", ["/pid", String(edge.pid), "/T", "/F"], { stdio: "ignore" });
    p.on("exit", ok);
    p.on("error", ok);
  });
  for (let i = 0; i < 10; i++) {
    try {
      rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
      break;
    } catch {
      await sleep(300);
    }
  }
  console.log("edge closed, profile removed");
}
