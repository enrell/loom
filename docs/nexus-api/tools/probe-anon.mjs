// Probe every Query field anonymously — records which work logged-out vs require auth.
// Usage: node tools/probe-anon.mjs [--write]
// Output (with --write): snapshots/<today>/anon-surface.json
// Verified arg types against nxfe@2026-10-11 schema.

import { writeFile, mkdir } from 'node:fs/promises';
import { gql } from './client.mjs';

const SKYUI_UID = '7318624284988';        // Mod.uid (not file uid)
const SLUG = 'xxsqm4';                    // a listed collection
const MD5 = 'd41d8cd98f00b204e9800998ecf8427e';

// name -> query doc. `{__typename}` satisfies object return types; scalars go bare.
const PROBES = {
  // --- public reads ---
  badges:                  '{ a:badges{__typename} }',
  blockedAuthors:          '{ a:blockedAuthors{__typename} }',
  blockedTags:             '{ a:blockedTags{__typename} }',
  categories:              '{ a:categories(gameId:1704){__typename} }',
  category:                '{ a:category(id:1){__typename} }',
  collection:              `{ a:collection(slug:"${SLUG}"){ id name slug collectionStatus } }`,
  collectionGames:         '{ a:collectionGames{__typename} }',
  collectionRevision:      `{ a:collectionRevision(slug:"${SLUG}",revision:1,viewAdultContent:true){ revisionNumber status modCount } }`,
  collectionRevisionUploadUrl: '{ a:collectionRevisionUploadUrl{__typename} }',
  collectionsV2:           '{ a:collectionsV2(count:1){ totalCount } }',
  comment:                 '{ a:comment(commentId:1){__typename} }',
  commentThread:           '{ a:commentThread(commentThreadId:1){__typename} }',
  csamHashCheck:           `{ a:csamHashCheck(md5Hashes:["${MD5}"]){__typename} }`,
  externalVideo:           '{ a:externalVideo(url:"https://www.youtube.com/watch?v=dQw4w9WgXcQ"){__typename} }',
  fileHash:                `{ a:fileHash(md5:"${MD5}"){__typename} }`,
  fileHashes:              `{ a:fileHashes(md5s:["${MD5}"]){__typename} }`,
  game:                    '{ a:game(domainName:"skyrimspecialedition"){ id name modCount } }',
  games:                   '{ a:games(count:1){ totalCount } }',
  legacyBlockedAuthors:    '{ a:legacyBlockedAuthors{__typename} }',
  legacyMods:              '{ a:legacyMods(ids:[{gameId:1704,modId:12604}]){ totalCount nodes{modId} } }',
  legacyModsByDomain:      '{ a:legacyModsByDomain(ids:[{gameDomain:"skyrimspecialedition",modId:12604}]){ totalCount } }',
  media:                   '{ a:media(count:1){ totalCount } }',
  mod:                     '{ a:mod(modId:"12604",gameId:"1704"){ modId name } }',
  modEndorsers:            `{ a:modEndorsers(modUid:"${SKYUI_UID}",first:1){ __typename } }`,
  modFileContents:         '{ a:modFileContents(count:1){ totalCount } }',
  modFiles:                '{ a:modFiles(modId:"12604",gameId:"1704"){ fileId uid } }',
  modFilesByUid:           '{ a:modFilesByUid(uids:["7318625021427"]){ totalCount } }',
  moderationReason:        '{ a:moderationReason(id:1){__typename} }',
  moderationReasons:       '{ a:moderationReasons{__typename} }',
  mods:                    '{ a:mods(filter:{gameDomainName:[{value:"skyrimspecialedition"}]},count:1){ totalCount } }',
  modsByUid:               `{ a:modsByUid(uids:["${SKYUI_UID}"]){ totalCount nodes{modId} } }`,
  news:                    '{ a:news(count:1){ totalCount } }',
  personalApiKey:          '{ a:personalApiKey{__typename} }',
  privateMessageUrl:       '{ a:privateMessageUrl(id:"1") }',
  requestMediaUploadUrl:   '{ a:requestMediaUploadUrl(mimeType:"image/png"){__typename} }',
  searchComments:          '{ a:searchComments(first:1){__typename} }',
  speedtestUrls:           '{ a:speedtestUrls{__typename} }',
  tag:                     '{ a:tag(id:1){__typename} }',
  tagCategories:           '{ a:tagCategories{__typename} }',
  tagCategory:             '{ a:tagCategory(id:1){__typename} }',
  tags:                    '{ a:tags(gameId:1704){__typename} }',
  user:                    '{ a:user(id:1){__typename} }',
  userByName:              '{ a:userByName(name:"schlangster"){__typename} }',
  users:                   '{ a:users(filter:{nameWildcard:[{value:"schlangster"}]},count:1){ totalCount } }',
  // --- viewer-scoped Mod fields (anonymous values) ---
  modViewerFields:         '{ a:mod(modId:"12604",gameId:"1704"){ viewerEndorsed viewerTracked viewerDownloaded viewerUpdateAvailable } }',
  // --- expected auth walls ---
  ageVerificationInfo:     '{ a:ageVerificationInfo(userId:1){__typename} }',
  applications:            '{ a:applications{__typename} }',
  currentWarnings:         '{ a:currentWarnings{__typename} }',
  favouriteGames:          '{ a:favouriteGames{__typename} }',
  ignoredUsers:            '{ a:ignoredUsers{__typename} }',
  myCollections:           '{ a:myCollections(count:1){ totalCount } }',
  moderationWarnings:      '{ a:moderationWarnings(first:1){__typename} }',
  optedInMods:             '{ a:optedInMods(accountId:1){__typename} }',
  preferences:             '{ a:preferences{__typename} }',
  startAgeVerificationAppealFlow: '{ a:startAgeVerificationAppealFlow{__typename} }',
  startAgeVerificationFlow: '{ a:startAgeVerificationFlow{__typename} }',
  temporalArchiveSearch:   '{ a:temporalArchiveSearch(id:"x"){__typename} }',
  temporalWorkflowInspection: '{ a:temporalWorkflowInspection(uploadId:"x"){__typename} }',
  temporalWorkflowStatus:  '{ a:temporalWorkflowStatus(uploadId:"x"){__typename} }',
  uploads:                 '{ a:uploads(start:0,perPage:1,orderDir:"DESC",orderColumn:"created_at"){__typename} }',
  userDonationPreferences: '{ a:userDonationPreferences{__typename} }',
  userMonthlyReport:       '{ a:userMonthlyReport(accountId:1,year:2024,month:1){__typename} }',
  userMonthlyReportById:   '{ a:userMonthlyReportById(accountId:1,reportId:1){__typename} }',
  userMonthlySummary:      '{ a:userMonthlySummary(accountId:1){__typename} }',
  wallets:                 '{ a:wallets(start:0,perPage:1,orderDir:"DESC",orderColumn:"created_at"){__typename} }',
  // --- adult content anonymous (website requires login+age verify; API?) ---
  modsAdult:               '{ a:mods(filter:{gameDomainName:[{value:"skyrimspecialedition"}],adultContent:[{value:true}]},count:1){ totalCount } }',
};

const MUTATIONS = {
  createModEndorsement: `mutation{ m:createModEndorsement(modUid:"${SKYUI_UID}"){ __typename } }`,
  abstainFromModEndorsement: `mutation{ m:abstainFromModEndorsement(modUid:"${SKYUI_UID}"){ __typename } }`,
  trackMod:              `mutation{ m:trackMod(modUid:"${SKYUI_UID}"){ __typename } }`,
  untrackMod:            `mutation{ m:untrackMod(modUid:"${SKYUI_UID}"){ __typename } }`,
  giveKudos:             'mutation{ m:giveKudos(kudosUserId:1){ __typename } }',
  createCollection:      `mutation{ m:createCollection(collectionData:{adultContent:false,collectionSchemaId:1,collectionManifest:{info:{author:"x",authorUrl:"x",name:"x",summary:"x",description:"x",domainName:"skyrimspecialedition"},mods:[]}},uuid:"11111111-1111-4111-8111-111111111111"){ __typename } }`,
};

export async function probeAll() {
  const results = {};
  for (const [name, query] of Object.entries(PROBES)) {
    try {
      const r = await gql(query);
      const errors = r.json?.errors?.map(e => e.message) ?? null;
      const data = r.json?.data?.a;
      const reached = r.status === 200 && data !== undefined && data !== null && !errors;
      results[name] = {
        status: r.status, accessible: reached,
        value: reached ? summarize(data) : undefined,
        error: errors?.[0]?.slice(0, 140) ?? (r.status !== 200 ? r.text.slice(0, 80) : undefined),
      };
      console.log(`${reached ? 'OK ' : 'ERR'} ${name}  ${results[name].error ?? JSON.stringify(results[name].value)?.slice(0, 90) ?? ''}`);
    } catch (e) { results[name] = { accessible: false, error: String(e) }; }
  }
  console.log('--- mutations ---');
  for (const [name, query] of Object.entries(MUTATIONS)) {
    const r = await gql(query);
    const msg = r.json?.errors?.[0]?.message?.slice(0, 140) ?? (r.json?.data ? 'EXECUTED' : r.text.slice(0, 80));
    results[`mutation:${name}`] = { status: r.status, accessible: false, error: msg };
    console.log(`${r.status} ${name}: ${msg}`);
  }
  return results;
}

function summarize(v) {
  if (v == null) return v;
  if (typeof v !== 'object') return v;
  if ('totalCount' in v) return `totalCount=${v.totalCount}`;
  if (Array.isArray(v)) return `[${v.length} items]`;
  return `{${Object.keys(v).slice(0, 6).join(',')}}`;
}

if (process.argv[1].endsWith('probe-anon.mjs')) {
  const res = await probeAll();
  const ok = Object.values(res).filter(r => r.accessible).length;
  console.log(`\n${ok}/${Object.keys(res).length} accessible anonymously`);
  if (process.argv.includes('--write')) {
    const stamp = new Date().toISOString().slice(0, 10);
    await mkdir(`snapshots/${stamp}`, { recursive: true });
    await writeFile(`snapshots/${stamp}/anon-surface.json`, JSON.stringify(res, null, 2));
    console.log(`written → snapshots/${stamp}/anon-surface.json`);
  }
}
