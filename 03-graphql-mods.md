# 03 — GraphQL v2: Mods

Base: `POST https://api.nexusmods.com/v2/graphql`. Introspection aberta.

## Queries relacionadas a mods

```graphql
mod(modId: ID!, gameId: ID!): Mod!
mods(
  viewUploaderHidden: Boolean
  viewUserBlockedContent: Boolean
  facets: ModsFacet
  filter: ModsFilter
  postFilter: ModsFilter
  sort: [ModsSort!]
  offset: Int
  count: Int
): ModPage!
modsByUid(uids: [ID!]!, offset: Int, count: Int): ModPage!
legacyMods(ids: [CompositeIdInput!]!, offset: Int, count: Int): ModPage!
legacyModsByDomain(ids: [CompositeDomainWithIdInput!]!, offset: Int, count: Int): ModPage!
modFiles(modId: ID!, gameId: ID!): [ModFile!]!
modFilesByUid(uids: [ID!]!, offset: Int, count: Int): ModFilePage!
modFileContents(
  filter: ModFileContentSearchFilter
  sort: [ModFileContentSearchSort!]
  offset: Int, count: Int
): ModFileContentPage!
modEndorsers(modUid: ID!, after: String, before: String, first: Int, last: Int): ModEndorserConnection!
optedInMods(accountId: Int!): OptedInMods!
```

Auxiliares de contexto: `game(id, domainName)`, `games(facets, filter, postFilter,
sort, offset, count)`, `categories(gameId, global)`, `tags(gameId, categoryId,
includeGlobal, includeDiscarded)`, `legacyTags`, `media(...)`.

## Mutations relacionadas a mods

| Mutation | Args |
|---|---|
| `createModEndorsement` | `modUid: String!` |
| `abstainFromModEndorsement` | `modUid: String!` |
| `trackMod` / `untrackMod` | `modUid: ID!` |
| `updateModDirectDownloadEnabled` | `modUid: ID!, directDownloadEnabled: Boolean!` |
| `blockModsFromEarningDp` / `unblockModsFromEarningDp` | `userId: ID` |
| `rescanVirusTotal` | (reescan do arquivo) |
| `trackAppMetric` | telemetria |

## Tipo `Mod` (campos completos, via introspection)

```graphql
type Mod {
  adultContent: Boolean
  author: String
  category: String!
  createdAt: DateTime!
  description: String!
  directDownloadEnabled: Boolean!
  downloads: Int!
  endorsements: Int!
  fileSize: Int
  game: Game!
  gameId: Int!
  id: ID!
  isBlockedFromEarningDp: Boolean
  legacyModRequirementsEnabled: Boolean!
  mirrors: [ModMirror!]
  modCategory: ModCategory
  modId: Int!
  modRequirements: ModRequirements!
  name: String!
  pictureUrl: String
  status: String!
  summary: String!
  supportsVortex: Boolean!
  tags: [LegacyTag!]!
  thumbnailBlurredUrl: String
  thumbnailLargeBlurredUrl: String
  thumbnailLargeUrl: String
  thumbnailUrl: String
  uid: ID!
  updatedAt: DateTime!
  uploader: User!
  version: String!
  viewerBlocked: Boolean!
  viewerDownloaded: DateTime       # auth-only
  viewerEndorsed: Boolean          # auth-only
  viewerIsBlocked: Boolean         # auth-only
  viewerTracked: Boolean!
  viewerUpdateAvailable: Boolean   # auth-only
}
```

## Tipo `ModFile`

```graphql
type ModFile {
  category: ModFileCategory!   # MAIN|UPDATE|OPTIONAL|OLD_VERSION|MISCELLANEOUS|REMOVED|ARCHIVED
  categoryId: Int!
  changelogText: [String!]!
  count: Int!
  date: Int!                   # unix timestamp
  description: String
  detectedFileExtension: String
  fileId: Int!
  game: Game!
  groupId: Int
  id: ID!
  manager: Int!
  mod: Mod!
  modId: Int!
  modUid: ID!
  name: String!
  owner: User!
  primary: Int!
  reportLink: String!          # URL VirusTotal
  requirementsAlert: Int!
  scanned: Int!
  scannedV2: VirusScanStatus!
  size: Int!
  sizeInBytes: BigInt
  sqid: String!                # id curto (ex.: xDLPwfeLO)
  totalDownloads: Int!
  uCount: Int!
  uid: ID!                     # usado em /api/files/{uid}/download
  uniqueDownloads: Int!
  uri: String!                 # nome do arquivo, ex.: SkyUI-12604-6-11-1778020881.zip
  version: String
}
```

## Tipo `ModPage` (padrão de todas as buscas)

```graphql
type ModPage {
  facets: [NodesFacet!]
  facetsData: JSON
  nodes: [Mod!]!
  nodesCount: Int!
  nodesFacets: [NodesFacet!]
  nodesFilter: String
  totalCount: Int!
}
type NodesFacet { count: Int, facet: String, value: String }
```

## Inputs auxiliares

```graphql
input CompositeIdInput           { gameId: Int!, modId: Int! }
input CompositeDomainWithIdInput { gameDomain: String!, modId: Int! }
input ModFileContentSearchFilter {
  filter: [ModFileContentSearchFilter!], op: FilterLogicalOperator
  fileId: [IntFilterValue!], modId: [IntFilterValue!], gameId: [IntFilterValue!]
  filePathWildcard: [BaseFilterValueEqualsWildcard!]
  filePathPartsExact: [BaseFilterValueEqualsMatches!]
  fileNameWildcard: [BaseFilterValueEqualsWildcard!]
  fileExtensionExact: [BaseFilterValueEqualsMatches!]
  fileSize: [BaseFilterValueNumeric!]
}
input ModFileContentSearchSort { gameId: BaseSortValue, modId: BaseSortValue, fileId: BaseSortValue }
```

> `ModsFilter`, `ModsSort`, `ModsFacet`: detalhados e com quirks em [05-search.md](05-search.md).

## Exemplo — página de um mod (equivale à tab Files do site)

```graphql
query($modId: ID!, $gameId: ID!) {
  mod(modId: $modId, gameId: $gameId) {
    name summary description version author status createdAt updatedAt
    endorsements downloads fileSize adultContent supportsVortex pictureUrl
    game { name domainName } uploader { name memberId } modCategory { name }
    tags { name } viewerEndorsed viewerTracked viewerDownloaded
  }
  modFiles(modId: $modId, gameId: $gameId) {
    fileId uid name version category sizeInBytes date
    totalDownloads uniqueDownloads uri scannedV2
  }
}
```
