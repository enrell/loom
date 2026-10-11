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

## Observações de RE

- Navegar para `/api/files/{uid}/download` **sem a flag correta** pode cair no
  challenge Cloudflare ("Um momento…") em clientes detectados como bot.
- Na nossa sessão, `download-url` veio `#ERROR-download-location-not-found` —
  indica que a resolução da URL CDN é feita server-side por request e falhou
  (provável gating adicional, possivelmente premium/cf_clearance).
- Ainda assim o fluxo manual funciona para usuário free logado em browser normal
  (a página resolve o `download-url` no server render).
- Endpoints auxiliares vistos no bundle: `POST /api/files/{fileId}/mark-as-malware`,
  `POST /api/files/{fileId}/rescan` (cliente "flamework" com headers
  `Application-Name: Nexus Next`, `Application-Version`).

## Para um mod manager local

1. Liste arquivos via `modFiles()` → pegue `uid`.
2. Opção A (sessão): GET `/api/files/{uid}/download?nmm=1` com cookie — segue o
   fluxo `nxm://` (implemente um handler como Vortex).
3. Opção B (premium): `apikey` header → v1 `download_link.json` → baixe o CDN
   direto (com `Range` para resume, como o worker faz).
4. Marque progresso no `viewerDownloaded` — o próprio site registra o download.
