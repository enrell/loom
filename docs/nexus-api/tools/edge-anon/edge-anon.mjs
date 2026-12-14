#!/usr/bin/env node
// Stock-Edge anonymous Cloudflare probe (Loom / nexusmods-frontend-api).
//
// Opens a throwaway Edge profile (the user's real profile and Downloads are
// untouched), lets the REAL browser pass Cloudflare on www.nexusmods.com, then:
//   1. dumps UA + nexusmods.com cookies        -> <out.env> (gitignored)
//   2. navigates the anonymous manual-download flow
//      /api/files/<uid>/download and reports whether the page resolves a
//      signed CDN url (download-url) or #ERROR-download-location-not-found
//   3. same for ?nmm=1 (expected: empty — signed nxm keys need a session)
//
// Stdout is redacted: cookie values and signed urls never appear.
//
// Usage: node edge-anon.mjs [mod-url] [out.env]
// Env:   EDGE_EXE, CDP_PORT, FILE_UID, WATCH_SECONDS

import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Cdp, clearCloudflare, findPageTarget, launchEdge, readSession, shutdown, sleep, waitFor } from "./cdp.mjs";

const PORT = Number(process.env.CDP_PORT ?? 9223);
const MOD_URL = process.argv[2] ?? "https://www.nexusmods.com/skyrimspecialedition/mods/12604";
const OUT = process.argv[3] ?? "cf-edge.env";
const UID = process.env.FILE_UID ?? "7318625021427";

/** Reads the state of the server-rendered <mod-file-download> element. */
const READ_ELEMENT = `(() => {
  const el = document.querySelector("mod-file-download");
  if (!el) return null;
  const pick = (k) => el.getAttribute(k);
  const url = pick("download-url") || "";
  return JSON.stringify({
    "download-url": url.startsWith("http") ? "cdn-url" : (url || "empty"),
    "cdn-host": url.startsWith("http") ? new URL(url).host : null,
    "timeout-seconds": pick("timeout-seconds"),
    "download-speed": pick("download-speed"),
    "user-is-logged-in": pick("user-is-logged-in"),
    "is-nmm-download": pick("is-nmm-download"),
    "file-uri": pick("file-uri"),
    "filesize-bytes": pick("filesize-bytes"),
    "title": document.title,
    "href": location.href,
  });
})()`;

const profile = mkdtempSync(join(tmpdir(), "edge-cf-"));
console.log(`profile: ${profile} (throwaway)`);
const edge = launchEdge(profile, PORT);
let cdp;
let exitCode = 1;
try {
  cdp = await Cdp.connect(await findPageTarget(PORT));
  await cdp.send("Page.enable");
  await cdp.send("Network.enable");
  // Never write files to the user's Downloads folder; still log the attempt.
  await cdp.send("Browser.setDownloadBehavior", { behavior: "deny", eventsEnabled: true });
  cdp.on("Browser.downloadWillBegin", (p) => console.log(`  [download attempt denied] ${p.suggestedFilename ?? p.url?.slice(0, 60)}`));

  const ver = await cdp.send("Browser.getVersion");
  console.log(`browser: ${ver.product}`);

  const cleared = await clearCloudflare(cdp, MOD_URL);

  const s = await readSession(cdp);
  console.log(`ua: ${s.ua}`);
  console.log(`cookies (${s.nexus.length}):`);
  for (const c of s.nexus) {
    console.log(`  ${c.name}${c.httpOnly ? "*" : ""}  domain=${c.domain} path=${c.path} secure=${c.secure}`);
  }
  console.log(`www-applicable cookies: ${s.applicable.map((c) => c.name).join(", ")} | nexusmods_session: ${s.session ? "present" : "absent (anonymous)"}`);

  for (const [label, url] of [
    ["manual (anonymous)", `https://www.nexusmods.com/api/files/${UID}/download`],
    ["nmm (needs session)", `https://www.nexusmods.com/api/files/${UID}/download?nmm=1`],
  ]) {
    console.log(`→ ${label}: /api/files/${UID}/download${url.includes("nmm") ? "?nmm=1" : ""}`);
    const net = [];
    cdp.on("Network.responseReceived", (p) => net.push([p.response?.status, p.type, p.response?.url ?? ""]));
    await cdp.send("Page.navigate", { url });
    const watch = Number(process.env.WATCH_SECONDS ?? (url.includes("nmm") ? 3 : 12));
    let last = null;
    let seen = null;
    const until = Date.now() + watch * 1000;
    while (Date.now() < until) {
      seen = await waitFor(() => cdp.eval(READ_ELEMENT), 2500, "element");
      if (seen && seen !== last) {
        last = seen;
        const e = JSON.parse(seen);
        console.log(`  [${new Date().toISOString().slice(14, 19)}] download-url: ${e["download-url"]}${e["cdn-host"] ? ` (host ${e["cdn-host"]})` : ""} | speed=${e["download-speed"]} timeout=${e["timeout-seconds"]}s`);
      }
      if (seen && JSON.parse(seen)["download-url"] === "cdn-url") break;
      await sleep(1000);
    }
    if (seen) {
      const e = JSON.parse(seen);
      console.log(`  final: download-url=${e["download-url"]}${e["cdn-host"] ? ` (host ${e["cdn-host"]})` : ""} file=${e["file-uri"]} size=${e["filesize-bytes"]}`);
    } else {
      console.log(`  no element | title: ${await cdp.eval("document.title")} | href: ${await cdp.eval("location.href")}`);
    }
    const interesting = net.filter(([, , u]) => /\/api\/|cdn|filedelivery/i.test(u));
    for (const [status, type, u] of interesting.slice(0, 15)) {
      console.log(`  net ${status} ${type} ${u.split("?")[0].slice(0, 110)}`);
    }
  }

  writeFileSync(OUT, `COOKIE=${s.cookieHeader}\nUA=${s.ua}\n`, "utf8");
  console.log(`wrote ${OUT} (${s.applicable.length} cookies, header ${s.cookieHeader.length} bytes)`);
  exitCode = cleared && s.cookieHeader.includes("cf_clearance=") ? 0 : 1;
} catch (e) {
  console.error(`error: ${e.message}`);
} finally {
  await shutdown(edge, profile, cdp);
}
process.exit(exitCode);
