# 02 — Autenticação e transporte

## Mínimo absoluto (leitura pública)

```http
POST https://api.nexusmods.com/v2/graphql
Content-Type: application/json

{"query": "{ game(domainName: \"skyrimspecialedition\") { id name } }"}
```

**Confirmado por teste:**

| Cenário | Resultado |
|---|---|
| `credentials: 'omit'` (zero cookies) | ✅ 200 + data |
| Sem `Content-Type: application/json` | ❌ `"No query string was present"` |
| Cookies de tracking presentes ou ausentes | Indiferente |

Cookies visíveis na página (`document.cookie`) — **todos dispensáveis**:
`_hjSession_*`, `_hjSessionUser_*`, `_hjHasCachedUserAttributes`, `CookieConsent`,
`bounceClientVisit8621v`, `mp_*_mixpanel`, `_rdt_uuid`, `_awl`.

## Autenticado — 2 métodos

### A) Header `apikey` (recomendado para clientes fora do browser)

```
apikey: <chave pessoal>
```

- A chave é a mesma da **API pública v1** (Settings → API no site, ou via query
  `personalApiKey { key }` quando logado).
- **Confirmado**: retorna viewer-state completo (`viewerDownloaded`,
  `viewerTracked`, `viewerEndorsed`, `viewerUpdateAvailable`) sem nenhum cookie.
- Funciona tanto em `v2/graphql` quanto na REST v1 oficial
  (`/v1/games/{game}/mods/{id}/files/{fileId}/download_link.json` — requer Premium).

### B) Cookie de sessão (o que o frontend usa)

- Cookie **httpOnly** no domínio — invisível para `document.cookie`.
- No browser: `fetch(url, { credentials: 'include' })`. Sem `include` (padrão
  `same-origin` → cross-origin omite), a request é tratada como anônima.
- Dá acesso a tudo do apikey + queries de conta: `personalApiKey`, `preferences`,
  `favouriteGames`, `ignoredUsers`, `uploads`, etc.
- Endpoint de sessão do frontend: `GET https://www.nexusmods.com/api/auth/session`.

### O que NÃO funciona

| Tentativa | Resultado |
|---|---|
| `Authorization: OAuth <key>` / `Bearer <key>` / `<key>` | 401 |
| JWT em localStorage/sessionStorage | Não existe — storage só tem analytics |

## Comparação anônimo × autenticado

```graphql
{ mods(filter: { gameDomainName: [{ value: "skyrimspecialedition" }] }, count: 1,
       sort: [{ endorsements: { direction: DESC } }]) {
  nodes { name viewerEndorsed viewerTracked viewerDownloaded }
} }
```

- `credentials: 'omit'`: `viewerDownloaded: null`, `viewerTracked: false`
- `credentials: 'include'` ou `apikey` header: `viewerDownloaded: "2026-08-19T19:36:09Z"` (real)

## Endpoints que exigem auth

- REST v3 (`/v3/favourite-games/*`): `401 {"title":"Unauthorized","detail":"Please provide an authentication method"}` (RFC 9457 problem+json)
- Mutations (toda escrita): requerem sessão ou apikey
- REST v1 `download_link.json`: apikey + conta **Premium**

## CORS

- `api.nexusmods.com`: CORS aberto — chamável de `http://localhost:PORT` e de
  `file://` sem proxy. Response headers: `cache-control: private`, `content-type: application/json`.
- `www.nexusmods.com`: **sem** CORS — fetch de outra origem falha. Cookies de
  sessão só vão com `credentials: 'include'` e são httpOnly.

## Rate limiting

Nenhum header `x-ratelimit-*` observado nas respostas do v2/graphql.
