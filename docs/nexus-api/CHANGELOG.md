# CHANGELOG — NexusMods frontend API surface

Snapshot-versioned history. Each entry = one captured state of the live API.
Identifier format: `nxfe@YYYY-MM-DD`.

## 2026-10-19 — fluxo de sessão verificado live (Loom, WebView2)

Verificação **live** com o Loom: conta **supporter** (`is_premium:false`),
sessão capturada pelo próprio app (WebView2 Edge 155, cookies www+users+api + UA):

- **Fluxo headless de sessão funciona end-to-end**: GraphQL anônimo →
  `www/api/files/{uid}/download?nmm=1` com wreq + cookies capturados →
  `nxm://…key=&expires=` → `v1 download_link?key=&expires=` → CDN
  `supporter-files.nexus-cdn.com`. SkyUI 6.11 (2,7 MB) baixado e instalado com
  `via=session`.
- **A troca v1 com `key+expires` não exige Premium**: aceitou `apikey` + par do
  link para a conta supporter — Address Library (mod 32444, arquivo 795954)
  baixado e instalado com `via=nxm` (clique em "Mod Manager Download" no
  navegador do usuário).
- `download_link.json` **sem** `key+expires` continua Premium-only (403) —
  conta supporter não baixa headless por essa porta; o hop `www` (mint) segue
  necessário para contas non-premium.
- **Idade do `cf_clearance` não é sinal confiável**: conjunto com ~25 min levou
  400→403-challenge (2026-10-17 17:41–17:50); outro com ~7 h respondeu 200 e
  mintou sem challenge (2026-10-19 ~00:3x). Prática: **testar, não adivinhar** —
  no Loom virou "warm session": o app prova a sessão a cada 60 s (wreq) e, quando
  o CF recusa, renova o clearance num webview embutido 1x1 (challenge automático)
  e re-salva os cookies; `ua_ping` re-sincroniza o UA quando o runtime WebView2
  atualiza (o clearance é amarrado ao UA).

## 2026-10-17 — correções (probes com Edge stock; sem novo snapshot)

Documentação corrigida por re-testes com Edge 155 stock em perfis descartáveis
(`tools/edge-anon/`); não é mudança de API observada, é correção de conclusão:

- **Download exige login** (conta free serve). Anônimo: `Slow download` →
  `users.nexusmods.com/?redirect_url=…` → "You need to log in before continuing";
  `?nmm=1` renderiza `download-url=""`; `/api/files/{uid}/download` monta
  `#ERROR-download-location-not-found`. A entrada `nxfe@2026-10-11` que dizia
  "download requires NO auth" fica **[historical — refutada 2026-10-17]**.
- **Replay de `cf_clearance` com cookies de browser stock funciona com vários
  perfis**: Edge 155 anônimo → 200/302 com `chrome146`, `chrome149` e `edge148`
  (a matriz está em `tools/wreq-probe/`, env `CF_EMU`). A versão do perfil não
  precisa bater com a UA.
- **Cookies do CloakBrowser NÃO replayam** (403 challenge com qualquer perfil) —
  fingerprint não-stock. Fonte do capture deve ser browser stock; o WebView2 do
  app (mesmo motor Edge) é candidato.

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
- ~~**Download requires NO auth** (manual verification, logged-out + cookies cleared):
  `www` gating is Cloudflare bot-detection only — `cf_clearance`, not account cookies.
  Earlier docs claiming "session needed" corrected in 06/10/README.~~
  **[historical — refutada 2026-10-17]** Re-teste com Edge stock deslogado mostrou
  login wall no fluxo `Slow download` e `#ERROR`/"" nos fluxos automáticos. Ver
  entrada 2026-10-17 acima.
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
