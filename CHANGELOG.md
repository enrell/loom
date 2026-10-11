# CHANGELOG — NexusMods frontend API surface

Snapshot-versioned history. Each entry = one captured state of the live API.
Identifier format: `nxfe@YYYY-MM-DD`.

## nxfe@2026-10-11 — baseline

First full capture. Establishes the documented surface.

### GraphQL (api.nexusmods.com/v2/graphql)
- 354 types in introspection (open, anonymous).
- `Query` — mods/collections/games/files/users surface per docs/03 + docs/04.
- `Mutation` — full collection lifecycle + endorse/track/kudos + key management.
- Anonymous reads require only `Content-Type: application/json`.
- Auth: `apikey` header (personal key) or httpOnly session cookie. `Authorization: Bearer/OAuth` → 401.

### Confirmed quirks (pinned by contract tests)
- `mods(filter, facets: {...})` → `nodes` empty; facets populated. Alias workaround required (docs/05).
- Flat multi-field `ModsFilter` can return 0 nodes; `op:"AND"` + nested `filter:{}` works.

### Endpoint reachability (from Node, no cookies)
- `api.nexusmods.com` → 200 open.
- `api.nexusmods.com/v3/*` → 401 (needs auth).
- `next.nexusmods.com/api/graphql` → 403 CF (browser-only).
- `www.nexusmods.com` + `/api/files/{uid}/download` → 403 CF (browser-only; 302 in browser).
- `invision-router.nexusmods.com` → 200, introspection disabled.

### Samples captured
games-top10, mods-skyrimse-top5, mods-facets-quirk, modfiles-skyui, collections-top5,
query-fields, mutation-fields — see `snapshots/2026-10-11/samples/`.

### Anonymous-surface probe (`anon-surface.json`, docs/10)
- 43/67 Query fields fully anonymous; own-data fields walled; role-scoped fields
  denied even logged-in (wallets, temporal, monthly reports).
- **Adult content not gated** — `adultContent` filter + `viewAdultContent` work logged-out.
- Presigned upload URLs (`collectionRevisionUploadUrl`, `requestMediaUploadUrl`) issued anonymously.
- `createCollection` mutation passes validation+auth anonymously, dies at S3 lookup — potential gap.
- All other mutations hit permission walls (`not allowed to …`/`must be logged in`).
- `viewer*` fields return defaults anonymously; real values via session cookie.
- Error contagion: a permission error in a batched request nulls the entire `data`.
- **Download requires NO auth** (manual verification, logged-out + cookies cleared):
  `www` gating is Cloudflare bot-detection only — `cf_clearance`, not account cookies.
  Earlier docs claiming "session needed" corrected in 06/10/README.
- **cf_clearance replay fails from Node** (tested): same cookies + same UA → 403.
  CF validates TLS fingerprint.
- **cf_clearance replay WORKS via `wreq` + `Emulation::Chrome146`** (verified):
  `www` → 200/302. Tooling: `tools/wreq-probe/` (Rust, boring TLS).
- **Full headless download pipeline PROVEN end-to-end**: GraphQL uid → wreq
  `?nmm=1` → server-rendered `nxm://` URL with signed `key`+`expires`+`user_id`
  → v1 `download_link?key&expires` + `nexusmods_session` cookie → signed CDN
  URIs → plain `GET` downloads bytes (HEAD 200). See docs/06.
- Session cookie name captured: `nexusmods_session` (+ `_refresh`), httpOnly —
  accepted as auth on `api.nexusmods.com` v1 (no apikey needed).
