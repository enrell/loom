# 07 — Endpoints auxiliares

## `api.nexusmods.com` — REST v3

Requer autenticação (401 sem; `application/problem+json`).

```
GET /v3/favourite-games/trending-mods?include_adult=true
GET /v3/favourite-games/popular-collections?include_adult=true
POST /events/track/?verbose=1&ip=1      # telemetria
POST /events/engage/?verbose=1&ip=1     # telemetria
GET  /api/scripts/ads.jplayer.js        # (via www)
```

## `next.nexusmods.com/api/graphql`

BFF do novo frontend (next.*). Introspection aberta; `queryType: Query`.
Usado para páginas da nova experiência (`next.nexusmods.com/notifications/all`,
`?uploadMod=true`).

## `invision-router.nexusmods.com/graphql`

WunderGraph **Cosmo Router** — comunidade/fóruns (Invision Community).
Introspection **desabilitada** (erro explícito do router).
Recebe POST do frontend no load (provavelmente contagem de mensagens/PMs:
o menu tem link `forums.nexusmods.com/messenger/`).

## `notifications.nexusmods.com`

POST no page load (retornou 503 na sessão). Notificações em tempo real.

## `users.nexusmods.com`

| Path | Uso |
|---|---|
| `/auth/sign_in?redirect_url=...` | login |
| `/register?redirect_url=...` | registro |
| `/api/offers` | ofertas ativas da conta (200, JSON) |
| `/account/billing/premium` | checkout Paddle |
| `/users/{userId}` no www | perfil público |

## `www.nexusmods.com/api/*` (Next.js routes + legado)

| Path | Uso |
|---|---|
| `/api/auth/session` | sessão do usuário p/ frontend |
| `/api/onboarding-checklist` | checklist por usuário |
| `/api/files/{uid}/download` | download (doc 06) |
| `/api/files/{fileId}/mark-as-malware` | report |
| `/api/files/{fileId}/rescan` | reescan VT |
| `/api/scripts/*` | ads |
| `/Core/Libs/Common/Widgets/ModEndorsersPopUp?gameId&modId` | widget legado (endorsers) |
| `/Core/Libs/Common/Widgets/DownloadPopUp?...` | widget legado (agora cai na página Next) |

## Estáticos / CDN

| Host | Conteúdo |
|---|---|
| `staticdelivery.nexusmods.com/mods/{gameId}/images/thumbnails/{modId}/{modId}-{ts}-{rand}.{ext}` | thumbs de mods |
| `images.nexusmods.com/images/games/v2/{gameId}/tile.jpg` | tile do jogo |
| `avatars.nexusmods.com/{userId}/100` | avatar |
| `staticstats.nexusmods.com/live_download_counts/mods/{gameId}.csv` | contadores ao vivo |
| `staticstats.nexusmods.com/live_download_counts/files/{gameId}.csv` | idem por arquivo |
| `data.nexusmods.com/file/nexus-data/site-stats.json` | stats do site |

## Cliente HTTP interno ("flamework")

O bundle `web-components-*.js` usa um cliente REST com headers:

```
Application-Name: Nexus Next
Application-Version: <versão>
```

e mutations declarativas tipo `useMutation("post", "/api/files/{fileId}/rescan")`.
