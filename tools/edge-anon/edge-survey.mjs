#!/usr/bin/env node
// Stock-Edge UI survey: screenshot + structure dump of the mod files tab, to
// find how the real manual-download button is wired (shadow DOM? plain link?).
//
// Usage: node edge-survey.mjs [mod-url]
// Env:   EDGE_EXE, CDP_PORT

import { mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Cdp, clearCloudflare, dismissConsent, findPageTarget, launchEdge, shutdown, sleep } from "./cdp.mjs";

const PORT = Number(process.env.CDP_PORT ?? 9223);
const MOD_URL = process.argv[2] ?? "https://www.nexusmods.com/skyrimspecialedition/mods/12604";
const SHOTS = join(import.meta.dirname, "shots");

/** Visible interactive elements matching /download|file/i (skip nav noise). */
const VISIBLE = `(() => {
  const out = [];
  for (const el of document.querySelectorAll("button, a, [role=button], input[type=submit], .btn")) {
    const text = (el.textContent || el.value || "").trim().replace(/\\s+/g, " ");
    if (!/download|file/i.test(text)) continue;
    if (el.closest("nav, .nav-mobile-menu, header")) continue;
    const r = el.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) continue;
    out.push(el.tagName.toLowerCase() + " | " + (el.className || "").toString().slice(0, 40) + " | " + text.slice(0, 60));
    if (out.length >= 40) break;
  }
  return out;
})()`;

/** Elements carrying any download-ish attribute (incl. web components). */
const ATTRS = `(() => {
  const out = [];
  for (const el of document.querySelectorAll("*")) {
    for (const a of el.attributes || []) {
      if (!/download/i.test(a.name)) continue;
      const v = a.value || "";
      out.push(el.tagName.toLowerCase() + " [" + a.name + "=" + (v.startsWith("http") ? new URL(v).host : v.slice(0, 90)) + "]");
    }
    if (out.length >= 25) break;
  }
  return out;
})()`;

/** mod-download-modal JSON payloads (downloadUrl etc.). */
const MODALS = `[...document.querySelectorAll("mod-download-modal")].slice(0, 3).map((el) => (el.getAttribute("file") || "").slice(0, 260))`;

async function shot(cdp, name) {
  mkdirSync(SHOTS, { recursive: true });
  const png = await cdp.send("Page.captureScreenshot", { format: "png" });
  writeFileSync(join(SHOTS, name), Buffer.from(png.data, "base64"));
  console.log(`  shot: shots/${name}`);
}

const profile = mkdtempSync(join(tmpdir(), "edge-survey-"));
console.log(`profile: ${profile} (throwaway)`);
const edge = launchEdge(profile, PORT);
let cdp;
try {
  cdp = await Cdp.connect(await findPageTarget(PORT));
  await cdp.send("Page.enable");
  await cdp.send("Network.enable");
  await cdp.send("Browser.setDownloadBehavior", { behavior: "deny", eventsEnabled: true });
  await clearCloudflare(cdp, MOD_URL);
  await dismissConsent(cdp);
  await sleep(1000);

  for (const [name, url] of [
    ["files", `${MOD_URL}?tab=files`],
    ["files-file", `${MOD_URL}?tab=files&file_id=749043`],
  ]) {
    console.log(`→ ${url}`);
    await cdp.send("Page.navigate", { url });
    await sleep(5000);
    console.log(`  href: ${await cdp.eval("location.href.replace(/[?#].*/, '')")} | ready: ${await cdp.eval("document.readyState")}`);
    console.log(`  visible: ${JSON.stringify(await cdp.eval(VISIBLE)).slice(0, 1200)}`);
    console.log(`  download attrs: ${JSON.stringify(await cdp.eval(ATTRS)).slice(0, 900)}`);
    console.log(`  modals: ${JSON.stringify(await cdp.eval(MODALS)).slice(0, 700)}`);
    await shot(cdp, `${name}.png`);
  }
} catch (e) {
  console.error(`error: ${e.message}`);
} finally {
  await shutdown(edge, profile, cdp);
}
