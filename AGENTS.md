# AGENTS.md — nexusmods-frontend-api

Entry point for CLI agents working in this repo. Read `README.md` + `VERSIONING.md` first.

## What this repo is

Study + tracking of the **internal frontend API** of NexusMods (`api.nexusmods.com/v2/graphql`
and friends). Feeds [Loom](https://github.com/enrell/loom). Not the public v1 REST API.

## Commands

```powershell
npm test                      # contract suite (network, no auth)
node tools/snapshot.mjs       # capture new API version -> snapshots/<date>/
node tools/diff.mjs snapshots/<old> snapshots/<new>
NEXUS_API_KEY=... npm test    # authenticated tests (optional; never commit keys)
```

## Rules

1. **Snapshots are the version history.** Never edit `snapshots/<date>/` after committing —
   it is an immutable record of the API at that time. New state = new dir.
2. **Tests pin observed behavior, not spec.** A failing test = the API changed. Then:
   snapshot + diff, update the wiki (mark old behavior `[historical]` with the last
   snapshot where it held), fix the test, note in `CHANGELOG.md`, flag for Loom.
3. **Never commit credentials.** API keys, session cookies, or headers captured from a
   logged-in browser must not land in `samples/`, `probes.json`, or any doc. Redact.
4. **Wiki docs cite evidence.** Every claim should trace to a snapshot sample, probe,
   or a documented manual test (mark which snapshot date).
5. `git` / `gh` may not be on PATH on this machine:
   `C:\Program Files\Git\cmd\git.exe`, `C:\Program Files\GitHub CLI\gh.exe`.

## Reachability cheat sheet (verified `nxfe@2026-10-11`)

| Host | Node/fetch | Real browser |
|---|---|---|
| `api.nexusmods.com` (v2 GraphQL, v3 REST) | yes | yes |
| `next.nexusmods.com/api/graphql` (BFF) | 403 CF | yes |
| `www.nexusmods.com` (pages, `/api/files/*/download`) | 403 CF | yes |
| `invision-router.nexusmods.com/graphql` | yes, introspection off | yes |

Consequence: **Node covers schema/samples/probes for `api.*`. Anything on `www` or
`next` (real download URLs, page payloads, session-cookie behavior) requires a real
browser — that's what CloakBrowser is for.**

---

# CloakBrowser + CloakBrowser MCP — usage

CloakBrowser is the anti-bot-resilient Chromium used via the `cloakbrowser` MCP server
(forwards Playwright MCP tools). It is how we observe the frontend *inside* a real
browser session — Cloudflare clearance, httpOnly session cookie, executed JS.

## Configuration (Devin Desktop)

`%APPDATA%\Devin\mcp_config.json`:

```json
"cloakbrowser": {
  "command": "npx",
  "args": ["-y", "cloakbrowser-mcp@latest"],
  "transport": "stdio",
  "env": { "PLAYWRIGHT_MCP_HEADLESS": "false" }
}
```

Gotchas learned the hard way:

- **Headless is on by default** — `PLAYWRIGHT_MCP_HEADLESS` defaults to `true` inside
  the package (`dist/bridge/config.js`: `options.headless ?? envBool(env,'PLAYWRIGHT_MCP_HEADLESS',true)`).
  There is **no `--headless` CLI flag**; control is only via env.
- **`"false"` = visible window**, which passes more Cloudflare checks. Headless got
  403 on all `/_next/static` assets on nexusmods.com (HTML only, no CSS/JS).
- Changes need an **MCP/session restart** to apply.
- `cloakbrowser_bridge_info` / `cloakbrowser_binary_info` = bridge diagnostics.

## Tool workflow

1. `browser_navigate` → URL
2. **`browser_snapshot` before interacting** (accessibility tree with refs; required
   on unfamiliar pages — don't click blind)
3. Interact: `browser_click`, `browser_type`, `browser_fill_form`,
   `browser_select_option`, `browser_hover`, `browser_drag`/`browser_drop`
4. Observe: `browser_take_screenshot`, `browser_console_messages`, `browser_evaluate`
5. Misc: `browser_tabs`, `browser_navigate_back`, `browser_resize`,
   `browser_emulate_media`, `browser_file_upload`, `browser_handle_dialog`,
   `browser_close`

## Patterns for this repo

### Inspecting page data (Next.js hydration, web components)

```js
// browser_evaluate — runs in page context, sees window.__NEXT_DATA__, custom elements
() => document.querySelector('mod-download-modal')?.getAttribute('data-download-options')
```

Page globals are reachable; app JS objects aren't always — probe with `typeof`, `Object.keys`.

### Capturing the real GraphQL payloads the frontend sends

```js
// patch fetch early, then trigger UI actions (navigation resets the patch!)
() => { window.__reqs = []; const f = window.fetch;
  window.fetch = (...a) => { try { window.__reqs.push({url:a[0], body:a[1]?.body}) } catch {};
    return f.apply(this, a) }; 'patched' }
```

Caveat: some chunks hold a reference to the original `fetch` before patching — if
`__reqs` stays empty, check `window.__next_f`/`__NEXT_DATA__` or use DevTools-style
network tools if the MCP exposes them in your session.

### Browser-only endpoints (the CF-gated ones)

From inside the page, `fetch('/api/files/{uid}/download')` passes Cloudflare —
do RE there, not from Node (403 challenge). **Downloads need a login** (free
account is enough) — anonymous gets `#ERROR-download-location-not-found` and the
`Slow download` button redirects to `users.nexusmods.com` login (re-tested
2026-10-17, `tools/edge-anon/`). The session cookie is **httpOnly**: invisible to
`document.cookie`, but applied automatically to same-origin requests — use
`credentials: 'include'` for cross-origin fetches from the page context.

### Auth for RE

- Public GraphQL: nothing needed, even from Node.
- Authenticated in-browser: just navigate logged in — cookie applies.
- `personalApiKey` query returns the user's key in page context. **Treat any key seen
  in tool output as compromised — never paste into files/samples, tell the user to
  regenerate.**

### Download-flow RE (docs/06-downloads.md)

- `mod-download-modal` JSON carries `downloadUrl` = `/api/files/{fileUid}/download`.
- After the 302, `<mod-file-download download-url="…signed CDN…">` mounts — read
  `download-url`, `is-managed-download-enabled`, `timeout-seconds`, `is-nmm-download`.
- Managed downloads run in `/workers/download-worker.js` (Range chunks, `.part` +
  `.meta.json`, `BroadcastChannel("resumable-downloads")`).

### Cloudflare failure signature

HTML 200 + all `/_next/static/*` 403 → page renders unstyled, console shows
MIME-type errors. Means CF didn't clear the session — try non-headless, reload,
or a warmed profile. Don't conclude the endpoint is dead.
