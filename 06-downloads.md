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

## Replay de `cf_clearance` em cliente HTTP: **não funciona** (testado)

Teste real (2026-10-11): extraídos `cf_clearance` + `__cf_bm` + `__cflb` de uma
sessão browser válida e replicados de Node `fetch` com **o mesmo User-Agent** →
ainda **403 challenge**. Cloudflare valida fingerprint TLS (JA3/JA4) além do
cookie — Node tem fingerprint diferente de Chrome. Consequências:

- Cookie replay só funciona de um cliente que **imita o TLS do Chrome** —
  ex.: `curl_cffi` (Python), `tls-client`/bogdanfinn (Go). Node puro falha.
- Alternativa: mini-browser embutido (Playwright/FlareSolverr-like) só para o
  salto `www` — resolve challenge e entrega o redirect/URL.
- Alternativa limpa: **apikey + Premium** → v1 `download_link.json` no host
  `api` (sem CF gate) → totalmente headless.

Cookies vistos no browser: `cf_clearance`, `__cf_bm`, `__cflb` (Cloudflare),
`nexusmods_session`, `nexusmods_session_refresh` (sessão httpOnly — nome real
capturado), resto tracking.

## Para um mod manager local

1. Liste arquivos via `modFiles()` → pegue `uid`. (anônimo, `api` host)
2. O único passo que precisa de "browser": resolver o `download-url` —
   `GET /api/files/{uid}/download` exige contexto que passe CF **com fingerprint
   TLS de Chrome** (browser embutido ou cliente TLS-imitating; cookie sozinho
   não basta — ver seção acima).
3. Depois disso os bytes vêm de URL CDN assinada que **provavelmente é
   baixável de qualquer HTTP client** (host CDN ≠ www — confirmar o host real
   numa sessão onde `download-url` resolve).
4. Alternativa manager: `GET /api/files/{uid}/download?nmm=1` → fluxo `nxm://`
   (implemente um handler como Vortex/MO2).
5. Alternativa premium+apikey: v1 `download_link.json` → CDN direto com `Range`
   para resume, como o worker faz — **único caminho 100% headless**.
6. `viewerDownloaded` só é marcado para usuários logados — anônimo baixa sem
   registro (e sem velocidade premium).
