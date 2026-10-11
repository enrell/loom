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
| Manual (browser) | `/api/files/{uid}/download` | 302 → página com `<mod-file-download>` → countdown → worker baixa do CDN |
| Vortex/NMM | `/api/files/{uid}/download?nmm=1` | resposta dispara `nxm://` (protocolo registrado pelo manager) |
| Premium + apikey | `GET /v1/games/{game}/mods/{modId}/files/{fileId}/download_link.json` | JSON com URLs CDN assinadas (API pública v1; **requer Premium**) |
| **nxm key (verificado)** | `?nmm=1` + sessão → HTML com `nxm://{domain}/mods/{modId}/files/{fileId}?key={K}&expires={E}&user_id={U}` | trocar na v1 abaixo |
| Coleções | `CollectionRevision.downloadLink` (GraphQL) | link direto da revisão |

## Autenticação: **não é necessária**

Correção de entendimento (teste manual 2026-10-11, conta deslogada + cookies
limpos): **o download manual funciona 100% anônimo**. O que o fluxo exige não é
login, é **passar no Cloudflare do host `www`**:

- O site não checa conta para downloads manuais — usuário free **e anônimo**
  baixam (diferença: `download-speed` + `timeout-seconds` no countdown).
- O 403 que clientes não-browser (Node `fetch`) recebem é **bot-detection
  Cloudflare**, não auth wall. Um browser real resolve o challenge
  transparentemente e recebe `cf_clearance` — nenhum cookie de conta entra
  em jogo.
- Cookies de sessão **só afetam**: velocidade (`download-speed: standard|premium`),
  o countdown (`timeout-seconds`), e o tracking `viewerDownloaded`.

## Observações de RE

- Navegar para `/api/files/{uid}/download` **sem a flag correta** pode cair no
  challenge Cloudflare ("Um momento…") em clientes detectados como bot.
- Na nossa sessão automatizada, `download-url` veio `#ERROR-download-location-not-found` —
  a resolução da URL CDN é server-side por request e falhou (sinal anti-bot
  residual; em browser normal resolve).
- O fluxo manual funciona **também deslogado** em browser normal.
- Endpoints auxiliares vistos no bundle: `POST /api/files/{fileId}/mark-as-malware`,
  `POST /api/files/{fileId}/rescan` (cliente "flamework" com headers
  `Application-Name: Nexus Next`, `Application-Version`).

## Replay de `cf_clearance` em cliente HTTP

**Node `fetch` puro: falha (403)** — CF valida fingerprint TLS (JA3/JA4); Node ≠ Chrome.

**`wreq` (Rust) com `Emulation::Chrome146`: funciona (verificado 2026-10-11)** —
mesmos cookies + UA, fingerprint TLS idêntico ao Chrome → `www` responde 200/302
em vez de 403. Deps: `wreq 6.0.0-rc.31` + `wreq-util 3.0.0-rc.14`
(`tools/wreq-probe/`). Equivale em outras linguagens: `curl_cffi` (Python),
`tls-client` (Go). Cookies necessários: `cf_clearance` (+`__cf_bm`/`__cflb`),
UA idêntico ao do browser que gerou o clearance.

Cookies de domínio vistos: `cf_clearance`, `__cf_bm`, `__cflb` (Cloudflare),
`nexusmods_session`, `nexusmods_session_refresh` (sessão httpOnly — nome real
capturado), resto tracking.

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
- O fluxo **manual** (sem `nmm=1`) devolveu `#ERROR-download-location-not-found`
  até com sessão — mas o download anônimo manual funciona em browser real; o
  gerador de location tem heurística própria. O caminho nxm+session é o que fecha.
- `download_link` respondeu a `supporter-files.nexus-cdn.com` (CDN de supporters)
  mesmo para conta free — o nome do CDN pode variar; trate o array inteiro.

## Para um mod manager local

1. `modFiles()` → `uid`. (anônimo, `api` host)
2. **Pipeline headless (verificado):** passos 2–4 da seção acima —
   wreq Chrome-TLS pro hop `www` + nxm key → v1 `download_link` → CDN sem auth.
   Precisa: `nexusmods_session` + `cf_clearance`+`__cf_bm`+`__cflb`+UA do browser.
3. Alternativa premium+apikey: v1 `download_link.json` direto — headless sem wreq.
4. Alternativa anônima: fluxo manual em browser real (funciona, mas
   `download-url` server-side recusou resolver pra clientes automatizados —
   `#ERROR-download-location-not-found`; heurística não mapeada).
5. `viewerDownloaded` só é marcado para usuários logados.
