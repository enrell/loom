#!/usr/bin/env node
// Opens a throwaway Edge at the Nexus Mods login, waits for the user to sign
// in, refreshes the www Cloudflare clearance, and dumps UA + cookies to an env
// file (gitignored; cookie values never reach stdout).
//
// The profile is deleted on exit; the user's real browser is untouched.
//
// Usage: node edge-login.mjs [out.env]
// Env:   EDGE_EXE, CDP_PORT, LOGIN_URL, LOGIN_TIMEOUT_S

import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Cdp, findPageTarget, launchEdge, readSession, shutdown, sleep } from "./cdp.mjs";

const PORT = Number(process.env.CDP_PORT ?? 9224);
const OUT = process.argv[2] ?? "cf-login.env";
const LOGIN_URL = process.env.LOGIN_URL ?? "https://users.nexusmods.com/auth/sign_in";
const TIMEOUT_S = Number(process.env.LOGIN_TIMEOUT_S ?? 360);

const profile = mkdtempSync(join(tmpdir(), "edge-login-"));
console.log(`profile: ${profile} (throwaway)`);
const edge = launchEdge(profile, PORT);
let cdp;
let exitCode = 1;
try {
  cdp = await Cdp.connect(await findPageTarget(PORT));
  await cdp.send("Page.enable");
  await cdp.send("Network.enable");
  await cdp.send("Browser.setDownloadBehavior", { behavior: "deny", eventsEnabled: false });

  console.log(`→ ${LOGIN_URL}`);
  await cdp.send("Page.navigate", { url: LOGIN_URL });
  console.log(`sign in with your Nexus Mods account (free is enough). Waiting up to ${TIMEOUT_S}s...`);

  let session = null;
  let misses = 0;
  const until = Date.now() + TIMEOUT_S * 1000;
  while (Date.now() < until) {
    try {
      const { cookies } = await cdp.send("Network.getCookies");
      session = cookies.find((c) => c.name === "nexusmods_session");
      if (session) break;
      misses = 0;
    } catch {
      if (++misses >= 3) throw new Error("browser window went away before sign-in");
    }
    await sleep(2000);
  }
  if (!session) throw new Error(`no nexusmods_session after ${TIMEOUT_S}s`);

  console.log(`signed in (session cookie domain=${session.domain}); refreshing www clearance...`);
  await cdp.send("Page.navigate", { url: "https://www.nexusmods.com/skyrimspecialedition/mods/12604" });
  await sleep(6000);

  const s = await readSession(cdp);
  console.log(`ua: ${s.ua}`);
  console.log(`www-applicable cookies: ${s.applicable.map((c) => c.name).join(", ")}`);
  const hasCf = s.cookieHeader.includes("cf_clearance=");
  const hasSession = s.cookieHeader.includes("nexusmods_session=");
  console.log(`cf_clearance: ${hasCf ? "yes" : "NO"} | nexusmods_session: ${hasSession ? "yes" : "NO"} | premium-ish extras: ${s.nexus.filter((c) => !/^(_|cf_|__cf)/.test(c.name)).map((c) => c.name).join(", ")}`);

  writeFileSync(OUT, `COOKIE=${s.cookieHeader}\nUA=${s.ua}\n`, "utf8");
  console.log(`wrote ${OUT} (${s.applicable.length} cookies, header ${s.cookieHeader.length} bytes)`);
  exitCode = hasCf && hasSession ? 0 : 2;
} catch (e) {
  console.error(`error: ${e.message}`);
} finally {
  await shutdown(edge, profile, cdp);
}
process.exit(exitCode);
