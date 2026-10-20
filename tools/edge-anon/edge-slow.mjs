#!/usr/bin/env node
// Follows the anonymous manual-download hop step by step (stock Edge).
//
// Phase A: files tab -> click row-1 "Manual download" -> dump the Fast/Slow
//          hrefs -> click "Slow download" -> dump the landing page (login?).
// Phase B: click the row-1 "Mod manager download" link (?...&nmm=1) and dump
//          what the page does for an anonymous user.
//
// Usage: node edge-slow.mjs [mod-url]
// Env:   EDGE_EXE, CDP_PORT

import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Cdp, clearCloudflare, dismissConsent, findPageTarget, launchEdge, shutdown, sleep } from "./cdp.mjs";

const PORT = Number(process.env.CDP_PORT ?? 9223);
const MOD_URL = process.argv[2] ?? "https://www.nexusmods.com/skyrimspecialedition/mods/12604";
const FILES_URL = `${MOD_URL}?tab=files`;

/** Anchors to users.nexusmods.com: text -> host+path?params (short values). */
const USERS_HREFS = `(() => {
  const out = [];
  for (const a of document.querySelectorAll("a")) {
    const h = a.getAttribute("href") || "";
    if (!/users\\.nexusmods\\.com/.test(h)) continue;
    try {
      const u = new URL(h, location.href);
      const params = [...u.searchParams.entries()].map(([k, v]) => k + "=" + (v.length > 60 ? "<" + v.length + "ch>" : v));
      out.push((a.textContent || "").trim().slice(0, 24) + " -> " + u.host + u.pathname + (params.length ? "?" + params.join("&") : ""));
    } catch {}
  }
  return out;
})()`;

/** Clicks the first visible <a> whose href contains `frag`. */
function clickLinkJs(frag) {
  return `(() => {
    for (const a of document.querySelectorAll("a")) {
      const h = a.getAttribute("href") || "";
      if (!h.includes(${JSON.stringify(frag)})) continue;
      const r = a.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) continue;
      a.click();
      return h.slice(0, 140);
    }
    return null;
  })()`;
}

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
    out[0].el.click();
    return out[0].text.slice(0, 80);
  })()`;
}

const LANDING = `(() => {
  const u = new URL(location.href);
  const params = [...u.searchParams.entries()].map(([k, v]) => k + "=" + (v.length > 60 ? "<" + v.length + "ch>" : v));
  return {
    title: document.title,
    url: u.host + u.pathname + (params.length ? "?" + params.join("&") : ""),
    passwordInputs: document.querySelectorAll("input[type=password]").length,
    emailInputs: document.querySelectorAll("input[type=email], input[name*=email i]").length,
    bodyHead: (document.body.innerText || "").replace(/\\s+/g, " ").slice(0, 320),
  };
})()`;

const ELEMENT_STATE = `(() => {
  const el = document.querySelector("mod-file-download");
  if (!el) return null;
  const u = el.getAttribute("download-url") || "";
  return {
    "download-url": u.startsWith("nxm") ? "nxm://" + new URL(u.replace("nxm://", "https://")).host + "..." : u.startsWith("http") ? new URL(u).host : u.slice(0, 70),
    "is-nmm-download": el.getAttribute("is-nmm-download"),
    "user-is-logged-in": el.getAttribute("user-is-logged-in"),
    "user-is-premium": el.getAttribute("user-is-premium"),
    "timeout-seconds": el.getAttribute("timeout-seconds"),
    "download-speed": el.getAttribute("download-speed"),
    "file-uri": el.getAttribute("file-uri"),
  };
})()`;

const REMOVE_COOKIEBOT = `(() => {
  let n = 0;
  for (const el of document.querySelectorAll("[id^=CybotCookiebotDialog], [id^=CybotCookiebotDialogBodyUnderlay]")) { el.remove(); n++; }
  return n;
})()`;

const profile = mkdtempSync(join(tmpdir(), "edge-slow-"));
console.log(`profile: ${profile} (throwaway)`);
const edge = launchEdge(profile, PORT);
let cdp;
try {
  cdp = await Cdp.connect(await findPageTarget(PORT));
  await cdp.send("Page.enable");
  await cdp.send("Network.enable");
  await cdp.send("Browser.setDownloadBehavior", { behavior: "deny", eventsEnabled: true });
  cdp.on("Browser.downloadWillBegin", (p) => console.log(`  [download attempt denied] ${p.suggestedFilename ?? ""}`));

  await clearCloudflare(cdp, MOD_URL);
  await dismissConsent(cdp);

  console.log(`\n=== Phase A: manual download (anonymous) ===`);
  await cdp.send("Page.navigate", { url: FILES_URL });
  await sleep(4000);
  await cdp.eval(REMOVE_COOKIEBOT);

  const clicked = await cdp.eval(clickJs("^manual download$"));
  console.log(`click "Manual download" -> ${clicked ?? "NOT FOUND"}`);
  await sleep(3500);
  console.log(`users.* links now: ${JSON.stringify(await cdp.eval(USERS_HREFS), null, 1)}`);
  console.log(`mod-file-download: ${JSON.stringify(await cdp.eval(ELEMENT_STATE))}`);

  const slow = await cdp.eval(clickJs("^slow download$"));
  console.log(`click "Slow download" -> ${slow ?? "NOT FOUND"}`);
  await sleep(6000);
  console.log(`landing: ${JSON.stringify(await cdp.eval(LANDING), null, 1)}`);

  console.log(`\n=== Phase B: mod manager download (?nmm=1, anonymous) ===`);
  await cdp.send("Page.navigate", { url: FILES_URL });
  await sleep(4000);
  await cdp.eval(REMOVE_COOKIEBOT);
  const nmm = await cdp.eval(clickLinkJs("nmm=1"));
  console.log(`click nmm link -> ${nmm ?? "NOT FOUND"}`);
  await sleep(5000);
  console.log(`landing: ${JSON.stringify(await cdp.eval(LANDING), null, 1)}`);
  console.log(`mod-file-download: ${JSON.stringify(await cdp.eval(ELEMENT_STATE))}`);
} catch (e) {
  console.error(`error: ${e.message}`);
} finally {
  await shutdown(edge, profile, cdp);
}
