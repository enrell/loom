#!/usr/bin/env node
// Stock-Edge anonymous UI-click probe (Loom / nexusmods-frontend-api).
//
// Drives the REAL manual-download UI on a throwaway Edge profile (anonymous)
// and captures the network calls the site makes to mint the signed CDN url —
// the piece the bare /api/files/<uid>/download navigation never resolves.
//
// Usage: node edge-click.mjs [mod-url]
// Env:   EDGE_EXE, CDP_PORT, WATCH_SECONDS

import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Cdp, clearCloudflare, dismissConsent, findPageTarget, launchEdge, listTargets, shutdown, sleep } from "./cdp.mjs";

const PORT = Number(process.env.CDP_PORT ?? 9223);
const MOD_URL = process.argv[2] ?? "https://www.nexusmods.com/skyrimspecialedition/mods/12604";
const FILES_URL = `${MOD_URL}?tab=files`;

/** Visible download-ish clickables, light+shadow DOM, with hrefs. */
const DUMP = `(() => {
  const re = /download|file/i;
  const out = [];
  const walk = (root) => {
    for (const el of root.querySelectorAll("button, a, [role=button], input[type=submit]")) {
      const text = (el.textContent || el.value || "").trim().replace(/\\s+/g, " ");
      if (!re.test(text) || el.closest("nav, header")) continue;
      const r = el.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) continue;
      const href = el.getAttribute("href") || "";
      out.push(el.tagName.toLowerCase() + " | " + text.slice(0, 50) + (href ? " | href=" + (href.startsWith("http") ? href.split("?")[0] : href).slice(0, 90) : ""));
      if (out.length >= 40) break;
    }
    for (const el of root.querySelectorAll("*")) if (el.shadowRoot) walk(el.shadowRoot);
  };
  walk(document);
  return out;
})()`;

/** Clicks the first visible element (light+shadow DOM) whose text matches. */
function clickJs(pattern) {
  return `(() => {
    const re = new RegExp(${JSON.stringify(pattern)}, "i");
    const out = [];
    const walk = (root) => {
      for (const el of root.querySelectorAll("button, a, [role=button], input[type=submit]")) {
        const text = (el.textContent || el.value || "").trim().replace(/\\s+/g, " ");
        if (!re.test(text)) continue;
        const r = el.getBoundingClientRect();
        if (r.width === 0 || r.height === 0) continue;
        out.push({ el, text });
      }
      for (const el of root.querySelectorAll("*")) if (el.shadowRoot) walk(el.shadowRoot);
    };
    walk(document);
    if (!out.length) return null;
    const { el, text } = out[0];
    el.click();
    return text.slice(0, 80);
  })()`;
}

/** Page state: [download-url] elements (host-only) + toasts + title/href. */
const STATE = `(() => {
  const urls = [];
  const walk = (root) => {
    for (const el of root.querySelectorAll("[download-url]")) {
      const u = el.getAttribute("download-url") || "";
      urls.push(el.tagName.toLowerCase() + "=" + (u.startsWith("http") ? new URL(u).host : u.slice(0, 70)));
    }
    for (const el of root.querySelectorAll("*")) if (el.shadowRoot) walk(el.shadowRoot);
  };
  walk(document);
  const toast = [...document.querySelectorAll("[class*=toast], [class*=alert], [role=alert]")].map((el) => el.textContent.trim().replace(/\\s+/g, " ").slice(0, 110)).filter(Boolean).slice(0, 4);
  return { urls, toast, title: document.title, href: location.href.split("?")[0] };
})()`;

const REMOVE_COOKIEBOT = `(() => {
  let n = 0;
  for (const el of document.querySelectorAll("[id^=CybotCookiebotDialog], [id^=CybotCookiebotDialogBodyUnderlay]")) { el.remove(); n++; }
  return n;
})()`;

const profile = mkdtempSync(join(tmpdir(), "edge-click-"));
console.log(`profile: ${profile} (throwaway)`);
const edge = launchEdge(profile, PORT);
let cdp;
try {
  cdp = await Cdp.connect(await findPageTarget(PORT));
  await cdp.send("Page.enable");
  await cdp.send("Network.enable");
  await cdp.send("Browser.setDownloadBehavior", { behavior: "deny", eventsEnabled: true });

  let downloadAttempt = null;
  cdp.on("Browser.downloadWillBegin", (p) => (downloadAttempt ??= p.suggestedFilename ?? p.url?.slice(0, 80)));
  const net = [];
  cdp.on("Network.responseReceived", (p) => net.push([p.response?.status, p.type, p.response?.url ?? ""]));
  const apiReqs = [];
  cdp.on("Network.requestWillBeSent", (p) => {
    if (/\/api\/files\/|download/i.test(p.request.url) && !/\/(assets|scripts)\//.test(p.request.url)) {
      apiReqs.push([p.request.method, p.request.url, Boolean(p.request.hasPostData)]);
    }
  });

  console.log(`browser: ${(await cdp.send("Browser.getVersion")).product}`);
  await clearCloudflare(cdp, MOD_URL);
  await dismissConsent(cdp);

  console.log(`→ files tab: ${FILES_URL}`);
  await cdp.send("Page.navigate", { url: FILES_URL });
  await sleep(4000);
  console.log(`  cookiebot removed: ${await cdp.eval(REMOVE_COOKIEBOT)}`);
  console.log(`  candidates: ${JSON.stringify(await cdp.eval(DUMP)).slice(0, 1200)}`);

  const seenTargets = new Set((await listTargets(PORT)).map((t) => t.id));
  const startedAt = Date.now();

  // Round 1: the file-row "Manual download" button.
  const clicked1 = await cdp.eval(clickJs("^manual download$"));
  console.log(`round 1: click "Manual download" -> ${clicked1 ?? "NOT FOUND"}`);
  await sleep(3000);
  console.log(`  state: ${JSON.stringify(await cdp.eval(STATE)).slice(0, 400)}`);
  console.log(`  now visible: ${JSON.stringify(await cdp.eval(DUMP)).slice(0, 700)}`);

  // Round 2: the modal's slow/free download button (shadow DOM).
  if (!downloadAttempt) {
    const clicked2 = await cdp.eval(clickJs("slow|free"));
    console.log(`round 2: click slow/free -> ${clicked2 ?? "NOT FOUND"}`);
    await sleep(3000);
    console.log(`  state: ${JSON.stringify(await cdp.eval(STATE)).slice(0, 400)}`);
    console.log(`  now visible: ${JSON.stringify(await cdp.eval(DUMP)).slice(0, 700)}`);
  }

  // Watch for the download to actually start (countdown runs client-side).
  const watch = Number(process.env.WATCH_SECONDS ?? 20);
  const until = Date.now() + watch * 1000;
  let lastHref = null;
  while (Date.now() < until) {
    const st = await cdp.eval(STATE);
    const key = JSON.stringify(st).slice(0, 200);
    if (key !== lastHref) {
      lastHref = key;
      console.log(`  [${Math.floor((Date.now() - startedAt) / 1000)}s] ${JSON.stringify(st).slice(0, 320)}`);
    }
    if (downloadAttempt || net.some(([, , u]) => /cdn|filedelivery/i.test(u))) break;
    await sleep(1000);
  }

  console.log(`download attempt: ${downloadAttempt ? `YES ${downloadAttempt}` : "none"}`);
  for (const t of await listTargets(PORT)) {
    if (!seenTargets.has(t.id)) {
      seenTargets.add(t.id);
      console.log(`new target: ${t.type} ${t.url.slice(0, 110)}`);
    }
  }
  console.log("requests (api/download-ish):");
  for (const [method, url, body] of apiReqs.slice(0, 25)) console.log(`  ${method}${body ? "+body" : ""} ${url.split("?")[0].slice(0, 130)}`);
  const interesting = [...new Map(net.filter(([, , u]) => /\/api\/|cdn|filedelivery/i.test(u)).map((e) => [e[2].split("?")[0], e])).values()];
  console.log("responses:");
  for (const [status, type, u] of interesting.slice(0, 25)) console.log(`  ${status} ${type} ${u.split("?")[0].slice(0, 130)}`);
  console.log(`final state: ${JSON.stringify(await cdp.eval(STATE)).slice(0, 400)}`);
} catch (e) {
  console.error(`error: ${e.message}`);
} finally {
  await shutdown(edge, profile, cdp);
}
