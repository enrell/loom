# 08 — Referência de enums e inputs reutilizáveis

## Enums

```graphql
enum FilterLogicalOperator { AND OR }

enum FilterComparisonOperator {
  EQUALS NOT_EQUALS MATCHES WILDCARD GT GTE LT LTE
}
enum FilterComparisonOperatorEqualsWildcard { EQUALS NOT_EQUALS WILDCARD }
enum FilterComparisonOperatorEqualsMatches  { EQUALS NOT_EQUALS MATCHES }

enum SortDirection { ASC DESC }

enum ModFileCategory {
  MAIN UPDATE OPTIONAL OLD_VERSION MISCELLANEOUS REMOVED ARCHIVED
}

enum VirusScanStatus {
  NOT_SCANNED QUEUED WAITING_REPORT VERIFIED INTERNALLY_VERIFIED
  QUARANTINED MANUALLY_VERIFIED MOD_DOES_NOT_EXIST FILE_NOT_FOUND
  REPORT_ERROR TOO_LARGE PARTIAL
}

enum CollectionStatus { listed unlisted under_moderation discarded }
enum BugReportClosureReason { none resolved not_a_bug wont_fix }
enum RatingOptions { positive negative abstained }
enum ReorderLocation { BEFORE AFTER }
enum ModerationWarningCategoryEnum { ... }  # moderação
```

## Inputs de valor de filtro (compartilhados por todos os *Filter)

```graphql
input BaseFilterValue  { value: String!,  op: FilterComparisonOperator }
input IntFilterValue   { value: Int!,     op: FilterComparisonOperator }
input FloatFilterValue { value: Float!,   op: FilterComparisonOperator }
input BooleanFilterValue { value: Boolean!, op: FilterComparisonOperator }
input BaseFilterValueNumeric { value: ..., op: FilterComparisonOperator }
input BaseFilterValueEqualsWildcard { value: String!, op: FilterComparisonOperatorEqualsWildcard }
input BaseFilterValueEqualsMatches  { value: String!, op: FilterComparisonOperatorEqualsMatches }
input ExistsFilter     { ... }            # presença/ausência
input BaseSortValue    { direction: SortDirection! }
input RandomSortValue  { ... }            # sort aleatório (seed?)
```

## Inputs de identificação

```graphql
input CompositeIdInput           { gameId: Int!, modId: Int! }
input CompositeDomainWithIdInput { gameDomain: String!, modId: Int! }
```

## Objetos de página (padrão comum)

```graphql
# ModPage / CollectionPage / ModFilePage / ModFileContentPage — mesmo shape:
{
  facets: [NodesFacet!]
  facetsData: JSON
  nodes: [T!]!
  nodesCount: Int!
  nodesFacets: [NodesFacet!]
  nodesFilter: String
  totalCount: Int!
}

type NodesFacet { count: Int, facet: String, value: String }
```

## Queries fora do escopo mods/collections (para referência)

`ageVerificationInfo, applications, badges, blockedTags, categories, category,
comment, commentThread, csamDeletionRequests, csamHashCheck, currentWarnings,
externalVideo, favouriteGames, fileHash, fileHashes, game, gameArtwork, games,
ignoredUsers, legacyTags, media, moderationReason(s), moderationWarnings, news,
personalApiKey, preferences, privateMessageUrl, requestMediaUploadUrl,
searchComments, speedtestUrls, startAgeVerification(Appeal)Flow, tag(s),
tagCategories, temporalArchiveSearch, temporalWorkflowInspection/Status,
uploads, user, userByName, userDonationPreferences, userMonthlyReport(Summary),
users`

## Mutations fora do escopo (referência)

`acceptModerationFix, blockTag/unblockTag, clearCommentModerationStatus(+Thread),
createApiKey, createChangelog, createComment, createCsamDeletionRequest,
createMessage, createNoteAboutUser, createTag, deleteApiKey,
deletePersonalApiKey, discardComment, discardTag, giveKudos/removeKudos,
hideComment, ignoreUser/unignoreUser, issueWarningToUser, likeComment/
removeCommentLike, lockComment(Thread), pinComment/unpinComment,
reorderPinnedComments, replayTemporalArchiveHistory/Workflow,
restartUploadProcessing, restoreComment, startTemporalArchiveSearch,
submitModerationFix, trackUser/untrackUser, unblockAuthor, updateAboutMe,
updateChangelog, updateComment, updateCountry, updateCsamDeletionRequest,
updateGame, updateModerationWarning, updatePreferences, updateTag,
updateUserDonationPreferences, uploadGameArtworkV2,
writeFullPageNotificationToUser`
