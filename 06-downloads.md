# 06 — Fluxo de download

> A GraphQL v2 **não expõe** URL de download. `ModFile.uri` é só o nome do
> arquivo. O download é orquestrado por endpoints HTTP + web components + Worker.

## Visão do fluxo

```
GraphQL: modFiles → uid (ex.: 7318625021427), fileId, uri, modUid
        │
        ▼
GET https://www.nexusmods.com/api/files/{uid}/download         ← Manual
GET https://www.nexusmods.com/api/files/{uid}/download?nmm=1   ← Vortex/NMM
        │  302
        ▼
/{game}/mods/{modId}?tab=files&file_id={fileId}
        │  monta
        ▼
<mod-file-download download-url={CDN assinada} timeout-seconds=5 ...>
        │  resolve/valida localização
        ▼
download-worker.js → GET Range chunks → .part → .meta.json → arquivo final
```

## O que o site injeta no DOM

### `<mod-download-modal>` (atributo `file` — JSON)

```json
{
  "name": "SkyUI",
  "uid": 7318625021427,
  "category": 1,
  "downloadUrl": "https://www.nexusmods.com/api/files/7318625021427/download",
  "vortexDownloadUrl": "https://www.nexusmods.com/api/files/7318625021427/download?nmm=1"
}
```

`dependencies` carrega o mesmo formato por arquivo (SKSE, requirements) com
`mod.name`, `mod.url`, `mod.thumbnailUrl`, `mod.adultContent`.

### `<mod-file-download>` (elemento que executa)

Atributos observados:

| Attr | Exemplo | Significado |
|---|---|---|
| `file-id`, `game-id`, `game-domain`, `game-name` | `749043`, `1704` | IDs do contexto |
| `file-uri` | `SkyUI-12604-6-11-1778020881.zip` | nome final do arquivo |
| `filesize-bytes` | `2693120` | tamanho |
| `download-url` | `#ERROR-download-location-not-found` | **CDN assinada** — resolvida server-side; erro quando indisponível |
| `timeout-seconds` | `5` | countdown free user |
| `download-speed` | `standard` / `reduced` | throttle vs premium |
| `user-is-logged-in`, `user-is-premium` | `true`/`false` | gating |
| `is-managed-download-enabled` | `true` | usa worker chunked |
| `is-opfs-managed-download-enabled` | `false` | variante OPFS |
| `is-nmm-download` | `false` | fluxo nxm:// |
| `collection-id` | `0` | contexto de coleção |

## Download worker (`/workers/download-worker.js`)

- Worker module; API via Comlink (`WC(this.worker)`).
- Download **resumível em chunks**: `Range` requests, flush de 4 MiB ou 250 ms,
  progresso a cada 100 ms, heartbeat 5 s.
- Estado em arquivos `.part` + `.meta.json`; coordenação por
  `BroadcastChannel("resumable-downloads")`.
- Suporta pause/resume/restart entre sessões.

## Variações do fluxo

| Fluxo | Entrada | Resultado |
|---|---|---|
| Manual (browser) | `Manual download` (link `?tab=files&file_id=…`) | modal Fast/Slow; `Slow download` → conta obrigatória (anônimo → login); free logado → countdown/ad em `users.nexusmods.com` |
| Vortex/NMM | `Mod manager download` (`?tab=files&file_id=…&nmm=1`) | página monta `<mod-file-download is-nmm-download=true>` com `download-url="nxm://…"` (**sessão**) ou `""` (anônimo) |
| Premium + apikey | `GET /v1/games/{game}/mods/{modId}/files/{fileId}/download_link.json` | JSON com URLs CDN assinadas (API pública v1; **requer Premium**) |
| **nxm key (verificado)** | `?nmm=1` + sessão → HTML com `nxm://{domain}/mods/{modId}/files/{fileId}?key={K}&expires={E}&user_id={U}` | trocar na v1 abaixo |
| Coleções | `CollectionRevision.downloadLink` (GraphQL) | link direto da revisão |

## Autenticação: **necessária** (re-teste 2026-10-17)

> **Correção** — a versão anterior deste doc (2026-10-11) afirmava "download manual
> funciona 100% anônimo". Re-tested em **2026-10-17** com Edge stock (155) em perfil
> descartável, 100% deslogado (`tools/edge-anon/edge-slow.mjs`): **anônimo NÃO baixa**.
> O teste de 2026-10-11 provavelmente rodou num perfil com sessão residual.

Evidência (2026-10-17):

- **Manual anônimo**: `Manual download` → modal → `Slow download` → redirect para
  `users.nexusmods.com/?redirect_url=…` → página **"You need to log in before
  continuing"** (form de login).
- **`?nmm=1` anônimo**: `<mod-file-download>` monta com `download-url=""` — a key
  nxm assinada não é gerada sem sessão.
- **`/api/files/{uid}/download` anônimo**: elemento monta com
  `#ERROR-download-location-not-found` (`download-speed=reduced`, `timeout-seconds=5`).

O que o site checa é **conta** (free serve). O Cloudflare do host `www` é um gate
*adicional* (bot detection) que um browser real resolve transparentemente — mas não
substitui a sessão. Caminhos de download válidos para um manager local:

- **Premium + apikey** (v1 `download_link.json`) — headless, sem browser. Sem os
  parâmetros do link, a v1 fica Premium-only: supporter/free recebem 403.
- **Conta free/supporter/premium + sessão** (fluxo `?nmm=1` → `nxm://` → troca em
  `api.nexusmods.com/v1/.../download_link?key=&expires=`) — pipeline verificado
  **e executado live** (2026-10-19, SkyUI 6.11, `via=session` no Loom); a troca v1
  aceitou `apikey`+`key+expires` para conta supporter.

Metadata (GraphQL v2) continua 100% anônima; o gate é só na hora de baixar.

## Observações de RE

- Navegar para `/api/files/{uid}/download` **sem a flag correta** pode cair no
  challenge Cloudflare ("Um momento…") em clientes detectados como bot.
- **Anônimo** (Edge stock, deslogado, 2026-10-17): `download-url` veio
  `#ERROR-download-location-not-found` e o `Slow download` manda pro login. O
  `#ERROR` não é anti-bot — é o servidor recusando resolver location sem conta.
- Com **sessão** (free), o fluxo manual também devolveu `#ERROR` (2026-10-11) — o
  caminho que resolve é o `?nmm=1` (key nxm) ou premium. O botão `Slow download` de
  usuário logado vai para `users.nexusmods.com` (fluxo countdown/ad), não para o
  elemento.
- Endpoints auxiliares vistos no bundle: `POST /api/files/{fileId}/mark-as-malware`,
  `POST /api/files/{fileId}/rescan` (cliente "flamework" com headers
  `Application-Name: Nexus Next`, `Application-Version`).

## Replay de `cf_clearance` em cliente HTTP

**Node `fetch` puro: falha (403)** — CF valida fingerprint TLS (JA3/JA4); Node ≠ Chrome.

**`wreq` (Rust) com emulação Chrome/Edge: funciona (verificado 2026-10-11 e 2026-10-17)** —
mesmos cookies + UA, fingerprint TLS de Chromium → `www` responde 200/302 em vez de
403. Deps: `wreq 6.0.0-rc.31` + `wreq-util 3.0.0-rc.14` (`tools/wreq-probe/`).
Equivale em outras linguagens: `curl_cffi` (Python), `tls-client` (Go). Cookies
necessários: `cf_clearance` (+`__cf_bm`/`__cflb`), UA do browser que gerou o clearance.

Atualização 2026-10-17 (matriz de emulações em `tools/wreq-probe/`, `CF_EMU`):

- Cookies anônimos do **Edge 155 stock** replayam com `chrome146`, `chrome149` **e**
  `edge148` — todos 200/302, sem challenge. A versão do perfil btls **não** precisa
  bater com a UA exata (UA é header; a validação CF foi satisfeita com qualquer um).
- Cookies do **CloakBrowser NÃO replayam** (403 "Just a moment…" com qualquer perfil):
  o fingerprint/headers dele não são Chromium-stock coerentes. **Fonte do capture
  precisa ser browser stock** (browser do usuário ou WebView2 — mesmo motor Edge).

Cookies de domínio vistos: `cf_clearance`, `__cf_bm`, `__cflb` (Cloudflare),
`nexusmods_session`, `nexusmods_session_refresh` (sessão httpOnly — nome real
capturado), resto tracking.

### Idade do clearance não é sinal confiável (2026-10-17 ↔ 2026-10-19)

Um conjunto capturado há ~25 min levou 400 e depois 403-challenge em todos os
perfis testados; outro, com ~7 h de idade, respondeu 200 e mintou `?nmm=1` sem
challenge (live, Loom). Idade sozinha não explica — pode ser estado/cookie
individual. Prática: **provar a sessão com um GET barato e renovar quando o CF
recusar**, em vez de confiar em heurística de idade (no Loom: "warm session" —
probe wreq a cada 60 s + renovação por webview embutido 1x1, challenge
resolvido automaticamente; ver `CHANGELOG.md` 2026-10-19).

## Pipeline headless COMPLETO — verificado end-to-end (2026-10-11)

Requer **uma** credencial: `nexusmods_session` (login uma vez num browser; vale
enquanto a sessão durar). Todo o resto é programável:

```
1. api.nexusmods.com/v2/graphql                      [anônimo, qualquer client]
   modFiles(modId, gameId) → file uid
2. GET www.nexusmods.com/api/files/{uid}/download?nmm=1     [wreq Chrome-TLS + session + cf cookies]
   → 302 → GET {location} (mod page server-rendered)
   → parse do HTML: <mod-file-download download-url="nxm://{domain}/mods/{modId}/files/{fileId}?key={K}&expires={E}&user_id={U}">
3. GET api.nexusmods.com/v1/games/{domain}/mods/{modId}/files/{fileId}/download_link?key={K}&expires={E}
   Cookie: nexusmods_session={session}               [funciona sem apikey!]
   → 200 [{ "name": "Nexus CDN", "URI": "https://supporter-files.nexus-cdn.com/.../file.zip?expires=...&md5=...&user_id=..." }]
4. GET {CDN URI}                                     [zero auth, zero cookies — Node HEAD deu 200 + content-length]
   → bytes; usar Range p/ resume como o worker faz
```

Prova real: SkyUI `12604`/`749043` → URI `supporter-files.nexus-cdn.com/1704/12604/SkyUI-12604-6-11-1778020881.zip` → HEAD 200, 2.69 MB.

**Observações:**
- Sem `nexusmods_session`, o `?nmm=1` renderiza `download-url=""` — a key assinada
  exige sessão (o `user_id` é embutido na nxm://).
- O fluxo **manual** (sem `nmm=1`) devolve `#ERROR-download-location-not-found`
  (anônimo ou logado) — o location só é resolvido pelos caminhos nxm/premium. Para
  free logado, o botão `Slow download` cai num fluxo de countdown em
  `users.nexusmods.com` (com ads); o caminho nxm+session é o que fecha headless.
- `download_link` respondeu a `supporter-files.nexus-cdn.com` (CDN de supporters)
  mesmo para conta free — o nome do CDN pode variar; trate o array inteiro.

## Para um mod manager local

1. `modFiles()` → `uid`. (anônimo, `api` host)
2. **Pipeline headless (verificado):** passos 2–4 da seção acima —
   wreq Chromium-TLS pro hop `www` + nxm key → v1 `download_link` → CDN sem auth.
   Precisa: `nexusmods_session` + `cf_clearance`+`__cf_bm`+`__cflb`+UA do browser.
   O capture tem que vir de **browser stock** (CloakBrowser não replaya — ver
   seção de replay); WebView2 do app serve (mesmo motor Edge).
3. Alternativa premium+apikey: v1 `download_link.json` direto — headless sem wreq.
4. ~~Alternativa anônima~~: **não existe** (re-teste 2026-10-17) — download exige
   conta; anônimo só tem metadata.
5. `viewerDownloaded` só é marcado para usuários logados.
