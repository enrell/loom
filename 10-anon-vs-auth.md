# 10 — Anonymous vs authenticated surface

What `api.nexusmods.com/v2/graphql` allows logged-out vs logged-in, field by field.
Method: every `Query` field + a mutation sample probed anonymously from Node
(`snapshots/2026-10-11/anon-surface.json`), auth-walled fields re-probed with the
site session cookie via browser `fetch(credentials:'include')`.
Baseline: `nxfe@2026-10-11`.

## TL;DR

- **~85% of reads are fully anonymous** — every mod/collection/game search, files,
  comments, users, tags, news, media, file-hash lookup, even presigned upload URLs.
- **Adult content is NOT gated in the API.** `adultContent` mods and
  `viewAdultContent` collection revisions work logged-out — the site UI hides it
  behind login+age verification, the API doesn't check.
- **Auth walls exist only for *your-own-data* fields** (preferences, favouriteGames,
  myCollections, warnings, uploads…) and role-scoped fields (wallets, temporal,
  monthly reports).
- **Every write mutation hits a permission check** — except `createCollection`,
  which runs the whole validation pipeline and dies at S3 upload lookup (see below).
- **`viewer*` fields** on `Mod` return null-ish values anonymously and real state
  logged-in.

## Accessible anonymously (43/67 Query fields probed)

| Area | Fields |
|---|---|
| Mods | `mods`, `mod`, `modsByUid`, `legacyMods`, `legacyModsByDomain`, `modFiles`, `modFilesByUid`, `modFileContents`, `modEndorsers` |
| Collections | `collectionsV2`, `collection`, `collectionRevision`, `collectionGames` |
| Games/tags/cats | `games`, `game`, `categories`, `category`, `tags`, `tag`, `tagCategories`, `tagCategory`, `legacyTags` |
| Users | `users`, `user`, `userByName` |
| Content | `media`, `news`, `comment`, `commentThread`, `searchComments`, `externalVideo`, `badges`, `moderationReasons` |
| Files/infra | `fileHash`/`fileHashes` (MD5→mod lookup, 497 hits for empty-md5!), `csamHashCheck`, `speedtestUrls`, `privateMessageUrl` |
| **Uploads (surprising)** | `collectionRevisionUploadUrl`, `requestMediaUploadUrl` — presigned S3 URLs issued **without auth** |
| Lists (empty for anon) | `blockedAuthors`, `blockedTags`, `ignoredUsers`, `legacyBlockedAuthors` — all return `[]` |
| `personalApiKey` | returns `null` (executes fine — just no key to give) |

`moderationReason(1)`, `tag(1)`, `tagCategory(1)`, `userMonthlyReportById(accountId:1,reportId:1)`
return "not found" errors — i.e. the query **executes** anonymously, the record just
doesn't exist. Reachable, not walled.

## Auth walls (require session or `apikey`)

| Field | Anonymous error | Logged-in result |
|---|---|---|
| `applications` | "You must be logged in to view applications" | list of user's API applications |
| `favouriteGames` | "You must be logged in to view your favourite games" | user's games |
| `preferences` | "You must be logged in to retrieve user preferences" | `Preference` object |
| `myCollections` | "not allowed to get_my_collections? this Class" | works (`totalCount`) |
| `currentWarnings` | "You must be logged in to view your warnings" | `UserWarnings` |
| `moderationWarnings` | "You must be logged in to retrieve moderation warnings" | `ModerationWarningConnection` |
| `uploads` | "Authentication required to view uploads" | `UploadList` |
| `userDonationPreferences` | "Not authorized to access this resource" | `LegacyUserDonationPreferences` |
| `ageVerificationInfo` | "You must be logged in to view your age verification info" | works for *own* userId only |
| `startAgeVerificationFlow`/`AppealFlow` | "You must be logged in to age verify" | "already age verified" if verified |

## Role-scoped (denied even logged-in, unless own-account/admin)

| Field | Logged-in error |
|---|---|
| `wallets` | "An object of type WalletList was hidden due to permissions" |
| `userMonthlyReport`/`Summary` | "hidden due to permissions" (own accountId presumably OK) |
| `optedInMods` | "hidden due to permissions" (own accountId presumably OK) |
| `temporalArchiveSearch`/`WorkflowInspection`/`Status` | "Only admins can …" / "no permission" |

Error taxonomy: `"You must be logged in…"` / `"Authentication required"` = auth wall;
`"hidden due to permissions"` / `"Only admins"` = role wall; `UNAUTHORIZED` extension
code on both kinds.

## Mutations — anonymous

| Mutation | Result |
|---|---|
| `createModEndorsement`, `abstainFromModEndorsement` | `not allowed to endorse? this Mod` |
| `trackMod`, `untrackMod` | `not allowed to track? this Class` |
| `giveKudos` | `You must be logged in to give kudos` |
| `createCollection` | **`Aws::S3::Errors::NotFound`** — passed validation AND auth gate, died looking up the uploaded manifest. The pipeline runs anonymously; combined with the anonymously-issued `collectionRevisionUploadUrl`, anonymous collection creation looks reachable. Not fully verified (would create real data). |

## `viewer*` fields on `Mod`

| Field | Anonymous | Logged-in (same mod) |
|---|---|---|
| `viewerEndorsed` | `null` | `null` / bool per user state |
| `viewerTracked` | `false` | `false`/`true` |
| `viewerDownloaded` | `null` | `"2026-08-19T19:36:09Z"` timestamp |
| `viewerUpdateAvailable` | `null` | `false`/`true` |

Anonymous values are *defaults*, not hidden — same query works, just neutral values.

## Adult content

- `mods(filter:{adultContent:[{value:true}]})` → **19,448 results anonymous** (Skyrim SE).
- `collectionRevision(viewAdultContent:true)` → **works anonymous** (returns revision
  data of an adult collection; without the flag → `"Adult content blocked"`).
- The website requires login + age-verified account to even list these. **The API
  does not enforce it.** For Loom: no auth needed for adult mods metadata; downloads
  may still differ (CDN links are generated site-side).

## Quirk: error contagion

Batching walled fields with public ones in a single request returned
`"data": null` for **everything** — permission errors null the whole response at
the gateway, not just their field. Isolate auth-dependent fields into their own
requests when mixing with public data.

## What this means for Loom

| Feature | Auth needed? |
|---|---|
| Browse/search mods, collections, files, facets | No |
| Mod file metadata (uids, versions, sizes) | No |
| Adult content metadata | No |
| Endorse/track/download-state of the user | Yes (apikey or cookie) |
| User's collections/profile/preferences | Yes |
| Any mutation | Yes (except the createCollection gap above — untested end-to-end) |
| Actual file download (`www/api/files/*/download`) | **Yes** — conta free serve. Re-teste 2026-10-17 (Edge stock, deslogado): `Slow download` → login (`users.nexusmods.com`), `?nmm=1` → `download-url=""`, manual → `#ERROR`. O CF do `www` é gate adicional (TLS fingerprint): `wreq` Chrome/Edge + cookies de browser stock replayam (Node falha; CloakBrowser não). **Headless pipeline proven**: `nexusmods_session` + wreq → `?nmm=1` → nxm key → v1 `download_link` → CDN bytes (ver docs/06). |
