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
