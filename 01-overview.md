# 01 — Visão geral e hosts

## Arquitetura do site

- **App**: Next.js (App Router / Turbopack) servido de `www.nexusmods.com`.
- Sem `__NEXT_DATA__` clássico; o conteúdo é hidratado via RSC/flight e web components.
- Vários web components customizados encapsulam features (`<mod-download-modal>`,
  `<mod-file-download>`, `<quick-search>`, `<upload-modal-button>`,
  `<create-draft-mod-modal>`, `<free-trial-banner>`...).
- Dados chegam de backends separados por subdomínio.

## Mapa de endpoints observados (via `performance.getEntriesByType('resource')`)

| URL | Tipo | Função |
|---|---|---|
| `api.nexusmods.com/v2/graphql` | GraphQL POST | **API principal** do frontend: mods, games, collections, users, comments, tags, news |
| `api.nexusmods.com/v3/...` | REST | Endpoints pontuais. Ex.: `/v3/favourite-games/trending-mods?include_adult=true`, `/v3/favourite-games/popular-collections`. Requer auth (401 sem) |
| `api.nexusmods.com/events/track/?verbose=1&ip=1` | POST | Telemetria/analytics |
| `api.nexusmods.com/events/engage/?verbose=1&ip=1` | POST | Telemetria de engajamento |
| `next.nexusmods.com/api/graphql` | GraphQL POST | BFF do "novo" frontend (next.*); introspection aberta |
| `invision-router.nexusmods.com/graphql` | GraphQL POST | WunderGraph **Cosmo Router** — comunidade/fóruns (Invision). Introspection desabilitada |
| `notifications.nexusmods.com/` | POST (fetch no load) | Serviço de notificações em tempo real |
| `users.nexusmods.com/api/offers` | GET | Ofertas/billing (Paddle) |
| `users.nexusmods.com/auth/sign_in` | GET | Login (redirect_url param) |
| `www.nexusmods.com/api/auth/session` | GET | Sessão do usuário para o frontend |
| `www.nexusmods.com/api/onboarding-checklist` | GET | Checklist de onboarding por usuário |
| `www.nexusmods.com/api/files/{uid}/download` | GET → 302 | **Entrada do download** (ver doc 06) |
| `www.nexusmods.com/api/files/{fileId}/mark-as-malware` | POST | Reportar malware |
| `www.nexusmods.com/api/files/{fileId}/rescan` | POST | Reescan VirusTotal (via flamework client) |
| `www.nexusmods.com/api/scripts/ads.jplayer.js` | GET | Scripts de ads |
| `www.nexusmods.com/workers/download-worker.js` | Worker | Downloader chunked com resume (ver doc 06) |
| `staticstats.nexusmods.com/live_download_counts/{mods,files}/{gameId}.csv` | GET CSV | Contadores de download ao vivo por jogo |
| `data.nexusmods.com/file/nexus-data/site-stats.json` | GET | Stats globais do site |
| `staticdelivery.nexusmods.com/mods/{gameId}/images/thumbnails/{modId}/...` | CDN | Thumbnails de mods |
| `images.nexusmods.com/images/games/v2/{gameId}/tile.jpg` | CDN | Tiles de jogos |
| `avatars.nexusmods.com/{userId}/100` | CDN | Avatares |
| `file.nexusmods.com` / `data.nexusmods.com` | CDN | Arquivos estáticos diversos |

## Endpoints de terceiros (ignorar para a API)

Cookiebot (consent), Playwire/wknd.ai/bounceexchange (ads), Mixpanel, Hotjar
(`_hj*`), Reddit pixel (`_rdt_uuid`), Criteo, PubMatic, Profitwell/Paddle
(`users.nexusmods.com` billing), quantserve.

## Proteção

- **Cloudflare** protege `www.nexusmods.com` — HTML e assets `/_next/*` retornam
  403 para clientes detectados como bot (observado: assets bloqueados renderizando
  HTML sem CSS). O GraphQL `api.nexusmods.com` **não** passa pelo mesmo desafio.
- Sessão autenticada: cookie httpOnly (ver doc 02).

## Convenções gerais da v2 GraphQL

- Queries de listagem usam o padrão **Page**: `{ nodes: [T!]!, totalCount,
  nodesCount, facets/nodesFacets: [NodesFacet!], facetsData: JSON, nodesFilter }`.
- `NodesFacet = { count: Int, facet: String, value: String }` — contagens por valor
  para sidebars de filtro.
- Filtros: `filter` + `postFilter` (tipo `*Filter`), `sort: [*Sort!]`,
  `offset: Int`, `count: Int`. Ver quirks em doc 05.
- Mutations retornam `*MutationPayload` (campos de resultado + erros).
- IDs: `modId`/`fileId` inteiros (visíveis na UI) vs `uid: ID` opaco usado por
  download/mutations vs `sqid` (string curta, ex. `xDLPwfeLO`).
