# 09 — POC de referência

App de exemplo: **`C:\Users\enrell\nexus-poc\index.html`** — arquivo único, sem
dependências, consumindo `api.nexusmods.com/v2/graphql` direto do browser
(CORS aberto em api.nexusmods.com; servido de `http://localhost:8765`).

## Features implementadas

| Feature | API usada |
|---|---|
| Seletor de jogos | `games(sort, count)` + `game(domainName)` |
| Busca de mods | `mods()` — `list` + `fc` com alias (quirk doc 05) |
| Sidebar de categorias | `facets: {categoryName: ["*"]}` → `NodesFacet` |
| Busca textual | `name: [{value, op: WILDCARD}]` no filter |
| Sort/paginação | `ModsSort`, `offset`/`count` |
| Painel de detalhe | `mod()` + `modFiles()` |
| "Em coleções" | `collectionsV2(filter: {modUid: [{value: uid}]})` |
| Botões de download | `/api/files/{uid}/download` e `?nmm=1` |
| Viewer-state | header `apikey` opcional → badges endorsed/downloaded/tracked/update |

## Snippet central (cliente mínimo)

```js
const API = 'https://api.nexusmods.com/v2/graphql';
async function gql(query, variables = {}, apikey) {
  const headers = { 'Content-Type': 'application/json' };
  if (apikey) headers['apikey'] = apikey;
  const r = await fetch(API, { method: 'POST', headers,
    body: JSON.stringify({ query, variables }) });
  const j = await r.json();
  if (j.errors) throw new Error(j.errors[0].message);
  return j.data;
}
```

## Estrutura de filtro que funciona

```js
const filter = {
  op: 'AND',
  filter: {
    gameDomainName: [{ value: game }],
    categoryName:   [{ value: cat }],                       // opcional
    name:           [{ value: q, op: 'WILDCARD' }]          // opcional
  }
};
// campo único pode ir flat: { gameDomainName: [{ value: game }] }
```

## Query da listagem (workaround do quirk facets/nodes)

```graphql
query($f: ModsFilter, $sort: [ModsSort!], $offset: Int, $count: Int) {
  list: mods(filter: $f, sort: $sort, offset: $offset, count: $count) {
    totalCount
    nodes { modId uid name summary version author endorsements downloads
            adultContent thumbnailUrl updatedAt modCategory { name }
            viewerEndorsed viewerTracked viewerDownloaded }
  }
  fc: mods(filter: $f, facets: { categoryName: ["*"] }, count: 0) {
    facets { facet value count }
  }
}
```

## Links de download gerados

```js
`https://www.nexusmods.com/api/files/${file.uid}/download`        // manual
`https://www.nexusmods.com/api/files/${file.uid}/download?nmm=1`  // NMM/nxm://
```

## Roadmap para um mod manager real

1. **Auth**: input de apikey (já feito) ou login via cookie de sessão
2. **Download real**: handler `nxm://` ou `download_link.json` v1 (premium);
   chunked `Range` como o `download-worker.js`
3. **Escrita**: `createModEndorsement`, `trackMod`, `giveKudos` (mutations prontas)
4. **Collections**: importar/exportar via `collection()` +
   `CollectionManifest`/`CollectionPayload`
5. **Notificações de update**: `viewerUpdateAvailable` + polling em `updatedAt`
