# 04 — GraphQL v2: Collections

Base: `POST https://api.nexusmods.com/v2/graphql`.

## Queries

```graphql
collection(
  slug: String
  viewAdultContent: Boolean
  domainName: String
): Collection!

collectionRevision(
  slug: String
  revision: Int
  viewAdultContent: Boolean
  domainName: String
): CollectionRevision!

collectionsV2(
  facets: CollectionsFacet
  viewUserBlockedContent: Boolean
  filter: CollectionsSearchFilter
  postFilter: CollectionsSearchFilter
  sort: [CollectionsSearchSort!]
  offset: Int
  count: Int
): CollectionPage!

collectionGames: [Game!]
collectionRevisionUploadUrl: PresignedUrl!
```

## Mutations (ciclo de vida completo)

| Mutation | Args | Uso |
|---|---|---|
| `createCollection` | `collectionData: CollectionPayload!, uuid: String!` | Criar (draft) |
| `editCollection` | `collectionId: Int!, name, summary, description, categoryId, allowUserMedia, manuallyVerifyMedia` | Metadados |
| `createOrUpdateRevision` | `collectionData: CollectionPayload!, collectionId: Int!, uuid: String!` | Envia manifest da revisão |
| `updateRevision` | `revisionId: Int!, installationInfo, adultContent` | Editar revisão |
| `publishRevision` | `revisionId: ID!, collectionStatus, hasAdultResources` | Publicar |
| `retractRevision` | `revisionId: ID!, reason: String!` | Retirar revisão publicada |
| `discardRevision` | `collectionId: ID!, revisionNumber: Int!, reason` | Descartar rascunho |
| `discardCollection` | `collectionId: ID!, reason: String!` | Descartar coleção |
| `listCollection` / `unlistCollection` | `collectionId` | Visibilidade |
| `addBadgeToCollection` / `removeBadgeFromCollection` | `badgeId: ID!, collectionId: Int!` | Badges |
| `closeCollectionBugReport` | `bugReportId: ID!, closureReason: none\|resolved\|not_a_bug\|wont_fix` | Bug reports |
| `reorderItem` | `id: ID!, targetId: ID!, location: BEFORE\|AFTER` | Ordenar itens da coleção |
| `uploadAttachment` | `file: Upload!` | Mídia/anexos |
| `createChangelog` / `updateChangelog` | | Changelogs de revisão |

## Payload de criação — o manifest

```graphql
input CollectionPayload {
  adultContent: Boolean!
  collectionManifest: CollectionManifest!
  collectionSchemaId: Int!
}

input CollectionManifest {
  info: CollectionManifestInfo!
  mods: [CollectionManifestMod!]!
}

input CollectionManifestMod {
  name: String!
  version: String!
  optional: Boolean!
  domainName: String!
  author: String
  source: CollectionManifestModSource!
}

input CollectionManifestModSource {
  type: ModSource!           # nexus | external ...
  modId: Int
  fileId: Int
  md5: String
  fileSize: Int
  updatePolicy: UpdatePolicy
  logicalFilename: String
  fileExpression: String
  url: String
  adultContent: Boolean
}
```

## Tipo `Collection` (campos completos)

```graphql
type Collection {
  id: Int!, slug: String!
  name: String!, summary: String!, description: String!
  user: User!, userId: Int!, game: Game!, gameId: Int!
  category: Category
  collectionStatus: CollectionStatus   # listed|unlisted|under_moderation|discarded
  discardReason: CollectionDiscardReason, discardedAt: DateTime
  endorsements: Int!
  totalDownloads: Int!, uniqueDownloads: Int!
  overallRating: String, overallRatingCount: Int
  recentRating: String, recentRatingCount: Int
  latestPublishedRevisionRating: String
  revisions: [CollectionRevision!]!
  latestPublishedRevision: CollectionRevision
  publicRevisions: [PublicCollectionRevision!]
  draftRevisionNumber: Int
  tags: [Tag!]!, badges: [Badge!]
  media: [CollectionMediaUnion!]!
  headerImage: CollectionImage, tileImage: CollectionImage
  bugReport: CollectionBugReport!
  bugReports: CollectionBugReportConnection!
  commentThread: CommentThread!, commentLink: String
  collectionChangelogs: [CollectionChangelog!]
  moderations: [Moderation!], moderationJwt: String!
  permissions: [Permission!], editors: [User!]
  allowUserMedia: Boolean, manuallyVerifyMedia: Boolean
  metadata: CollectionMetadata { downloadedAt, endorsementValue, latestDownloadedRevisionNumber }
  viewerHasIgnored: Boolean!, viewerIsBlocked: Boolean
  createdAt: DateTime!, updatedAt: DateTime!
  firstPublishedAt: DateTime, lastPublishedAt: DateTime, listedAt: DateTime
}
```

## Tipo `CollectionRevision`

```graphql
type CollectionRevision {
  id: Int!, collectionId: Int!, collection: Collection!
  revisionNumber: Int!, status: String!, revisionStatus: String!
  latest: Boolean!, adultContent: Boolean!
  modCount: Int!
  modFiles: [CollectionRevisionMod!]!
  externalResources: [ExternalResource!]!
  downloadLink: String!
  contentPreviewLink: String!
  assetsSizeBytes: BigInt!, totalSize: BigInt!
  gameVersions: [GameVersion!]
  collectionSchema: CollectionSchema!, collectionSchemaId: Int!
  collectionChangelog: CollectionChangelog
  modAuthors: UserConnection!
  badges: [Badge!]!
  overallRating: String, overallRatingCount: Int
  totalDownloads: Int!, uniqueDownloads: Int!
  installationInfo: String
  retractionReason: RetractionReason, discardedAt: DateTime
  metadata: CollectionRevisionMetadata { downloadedAt, ratingValue: RatingOptions }
  createdAt: DateTime!, updatedAt: DateTime!
}

type CollectionRevisionMod {
  collectionRevisionId: Int!
  file: ModFile        # resolvido quando é arquivo Nexus
  fileId: Int!, gameId: Int!
  optional: Boolean!
  updatePolicy: String!
  version: String
}

type ExternalResource {
  id: Int!, collectionRevisionId: Int!
  name: String!, resourceUrl: String, resourceType: String!
  fileExpression: String!
  author: String, version: String, optional: Boolean!
}
```

## Filtro de busca — `CollectionsSearchFilter`

```graphql
input CollectionsSearchFilter {
  filter: [CollectionsSearchFilter!]    # aninhamento recursivo (lista!)
  op: FilterLogicalOperator
  userId, name, collectionRating, createdAt, updatedAt,
  collectionStatus, gameId, gameDomain, gameName,
  categoryId, categoryName, gameVersion, modUid, tag: [BaseFilterValue!]
  recentRating: [FloatFilterValue!], recentRatingCount: [IntFilterValue!]
  adultContent, hasDraftRevision, hasPublishedRevision: [BooleanFilterValue!]
  schemaId: [IntFilterValue!]
  badges: [ExistsFilter!]
  generalSearch: [CollectionGeneralSearchFilterValue!]
}
```

Sort: `relevance | createdAt | updatedAt | endorsements | downloads | rating | recentRating`

Facets: `adultContent, categoryName, collectionRating, collectionStatus,
gameName, gameIds, gameVersion, tag, badges, schemaId`

> `modUid` no filtro permite achar **todas as coleções que contêm um mod** —
> usado na POC (`collectionsV2(filter: {modUid: [{value: uid}]})` → SkyUI aparece
> em 3.642 coleções).
