# 05 — Search engine: filtros, sort e facets

Aplicável a `mods()`, `collectionsV2()`, `media()`, `games()`, `users()` etc.

## `ModsFilter`

```graphql
input ModsFilter {
  filter: ModsFilter                 # aninhamento recursivo
  op: FilterLogicalOperator          # AND | OR

  name: BaseFilterValueEqualsWildcard
  nameStemmed: BaseFilterValue
  modId: BaseFilterValue
  id: BaseFilterValue
  gameId: BaseFilterValue
  gameDomainName: BaseFilterValue
  createdAt: BaseFilterValue
  updatedAt: BaseFilterValue
  hasUpdated: BooleanFilterValue
  uploaderId: BaseFilterValue
  adultContent: BooleanFilterValue
  fileSize: IntFilterValue
  downloads: IntFilterValue
  endorsements: IntFilterValue
  tag: BaseFilterValue
  description: BaseFilterValueEqualsMatches
  author: BaseFilterValue
  uploader: BaseFilterValue
  supportsVortex: BooleanFilterValue
  languageName: BaseFilterValue
  categoryName: BaseFilterValue
  status: BaseFilterValue
  gameName: BaseFilterValue
  primaryImage: BaseFilterValue
  directDownloadEnabled: BooleanFilterValue
}
```

### Valores de filtro

```graphql
# aceita objeto simples OU lista de objetos
{ value: String!,  op: FilterComparisonOperator }   # BaseFilterValue
{ value: Int!,     op: FilterComparisonOperator }   # IntFilterValue
{ value: Boolean!, op: FilterComparisonOperator }   # BooleanFilterValue

FilterComparisonOperator: EQUALS | NOT_EQUALS | MATCHES | WILDCARD | GT | GTE | LT | LTE
FilterComparisonOperatorEqualsWildcard: EQUALS | NOT_EQUALS | WILDCARD
FilterComparisonOperatorEqualsMatches:  EQUALS | NOT_EQUALS | MATCHES
```

## `ModsSort` — `{ campo: { direction: ASC|DESC } }`

`relevance, name, downloads, uniqueDownloads, endorsements, random, createdAt,
updatedAt, size, lastComment` — lista (`[ModsSort!]`), múltiplas chaves.

`random` usa `RandomSortValue` (provavelmente `{ direction, seed }`).

## `ModsFacet`

`gameDomainName, gameName, gameId, adult, languageName, status, categoryName, tag`
— cada um recebe `[String!]` (valores a contar; `["*"]` = todos). Retorno em
`mods.facets: [NodesFacet!]` onde `NodesFacet = { facet, value, count }`.

## ⚠️ QUIRKS descobertos por teste

### 1. `facets` + `nodes` na mesma seleção = nodes vazios

Pedir `facets` numa chamada `mods()` faz `nodes`/`totalCount` retornarem **vazio/0**
em todas as combinações testadas (`filter`, `postFilter`, ambos). Os facets em si
respeitam o `filter` normalmente.

**Solução (a que o site usa)**: duas seleções com alias no mesmo POST:

```graphql
query($f: ModsFilter) {
  list: mods(filter: $f, sort: [...], offset: 0, count: 20) {
    totalCount nodes { ... }
  }
  fc: mods(filter: $f, facets: { categoryName: ["*"] }, count: 0) {
    facets { facet value count }
  }
}
```

### 2. Combinar campos de filtro

Campos no mesmo nível de `ModsFilter` são aplicados como AND na prática
(`gameDomainName + categoryName` flat → 2.849 resultados ✓). Para lógica explícita
use `op` + `filter` aninhado:

```json
{ "op": "AND", "filter": {
    "gameDomainName": [{ "value": "skyrimspecialedition" }],
    "categoryName":   [{ "value": "Animation" }],
    "name":           [{ "value": "skyui", "op": "WILDCARD" }]
} }
```

Observação: em Collections o `filter` aninhado é **lista**
(`[CollectionsSearchFilter!]`), em Mods é objeto único (`ModsFilter`).

### 3. `postFilter` sozinho não filtra nodes

`mods(postFilter: {gameDomainName...})` sem `filter` retornou o universo inteiro
(953k mods, todos os jogos). `postFilter` parece ser um refinamento posterior —
sempre passe o critério principal em `filter`.

### 4. Paginação

`offset` + `count` (sem cursor). `totalCount` vem junto. O site usa páginas de ~20.

## Query de referência (busca do site reproduzida)

```graphql
query($filter: ModsFilter, $sort: [ModsSort!], $offset: Int, $count: Int) {
  list: mods(filter: $filter, sort: $sort, offset: $offset, count: $count) {
    totalCount
    nodes {
      modId uid name summary version author endorsements downloads adultContent
      thumbnailUrl updatedAt modCategory { name }
      viewerEndorsed viewerTracked viewerDownloaded   # auth-only
    }
  }
  fc: mods(filter: $filter, facets: { categoryName: ["*"] }, count: 0) {
    facets { facet value count }
  }
}
# variables:
# { "filter": { "gameDomainName": [{"value":"skyrimspecialedition"}] },
#   "sort": [{"endorsements":{"direction":"DESC"}}], "offset":0, "count":20 }
```

Validado: retorna `totalCount = 141.702` e top = SkyUI/USSEP/MO2 — idêntico ao site.
