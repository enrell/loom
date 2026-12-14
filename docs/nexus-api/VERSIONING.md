# Versioning & Snapshot Policy

How this repo tracks the NexusMods frontend API over time, so Loom always knows what it is coding against.

## Layout

```
snapshots/
  2026-10-11/               # one dir per capture
    schema.json             # full introspection result (354 types)
    schema.graphql          # SDL rendered from introspection — diffable
    probes.json             # status of every known endpoint
    samples/*.json          # real query results (mods, games, collections…)
    DIFF-<prev>.md          # generated when comparing to previous snapshot
docs/*.md                   # curated wiki (human-written RE notes)
test/contract.test.mjs      # behavior Loom depends on — fails when API changes
tools/                      # client.mjs / snapshot.mjs / diff.mjs / sdl.mjs
```

## Capturing a snapshot

```powershell
node tools/snapshot.mjs            # → snapshots/<today>/
node tools/snapshot.mjs hotfix     # → snapshots/<today>-hotfix/ (same day, twice)
```

Requires: Node ≥ 20, network. **No auth** — everything captured is anonymous-public.
Set `NEXUS_API_KEY` env to also exercise authenticated paths (never committed — keep out of samples).

## Comparing snapshots

```powershell
node tools/diff.mjs snapshots/<old> snapshots/<new>
```

Writes `DIFF-<old>.md` inside the newer snapshot dir and prints the diff: added/removed types,
added/removed/retitled fields, enum changes. Commit the diff file with the snapshot.

## Release cadence

- **On demand**: run a snapshot before touching NexusMod-facing code in Loom.
- **On suspicion**: if a Loom flow against the live API misbehaves, snapshot + diff against the last known-good.
- **Routine**: weekly/monthly — the schema is internal and can change without notice.

## When a contract test fails

`npm test` encodes *observed* behavior, not spec. A red test = the API changed. Then:

1. Snapshot (`node tools/snapshot.mjs`) and diff.
2. Update the wiki doc that documented the old behavior — keep the old note marked `[historical]`
   with the snapshot date where it held.
3. Fix the test to the new contract.
4. Note it in `CHANGELOG.md` under the new snapshot heading.
5. If Loom code depends on it, bump/fix there too.

## Snapshot naming = API version

The API has no version header (`/v2/graphql` never bumps). **The snapshot dir name IS the version
identifier** — date-based, e.g. `2026-10-11`. Refer to it in Loom issues/PRs as
`nxfe@2026-10-11`.

## Known client constraints (from probes)

| Host | Node/fetch | Browser |
|---|---|---|
| `api.nexusmods.com` (v2, v3) | ✅ open | ✅ |
| `next.nexusmods.com` (BFF) | ❌ 403 CF challenge | ✅ |
| `www.nexusmods.com` (mod pages, `/api/files/*/download`) | ❌ 403 CF challenge | ✅ |
| `invision-router.nexusmods.com` | ✅ (introspection disabled) | ✅ |

So: **Loom can query the GraphQL API headlessly**, but must route `www` calls (real downloads)
through a real browser context or handle Cloudflare.
