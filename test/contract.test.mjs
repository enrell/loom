// Contract tests — pin the behavior Loom depends on (see docs/05-search.md, 06-downloads.md).
// Run: npm test   (needs network; no auth required)
// With NEXUS_API_KEY set, viewer-state tests also run.

import { test, describe } from 'node:test';
import assert from 'node:assert/strict';
import { gql, API_V2, API_NEXT, API_INVISION, WWW } from '../tools/client.mjs';

const SKYRIM = 'skyrimspecialedition';
const SKYUI_UID = '7318625021427'; // see docs/06-downloads.md

describe('anonymous access (no cookies, no auth)', () => {
  test('v2/graphql accepts bare POST with Content-Type only', async () => {
    const r = await fetch(API_V2, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ query: '{ __typename }' }) });
    assert.equal(r.status, 200);
    assert.equal((await r.json()).data.__typename, 'Query');
  });

  test('missing Content-Type → "No query string was present"', async () => {
    const r = await fetch(API_V2, { method: 'POST', body: JSON.stringify({ query: '{ __typename }' }) });
    assert.match(await r.text(), /No query string was present/i);
  });

  test('introspection is enabled', async () => {
    const r = await gql('{ __schema { queryType { name } mutationType { name } } }');
    assert.equal(r.json.data.__schema.queryType.name, 'Query');
  });
});

describe('schema surface used by Loom', () => {
  const fields = async type =>
    new Set((await gql(`{ __type(name:"${type}") { fields { name } } }`)).json.data.__type.fields.map(f => f.name));

  test('Query has mods/collections entry points', async () => {
    const f = await fields('Query');
    for (const expected of ['mods', 'mod', 'modFiles', 'modFilesByUid', 'collectionsV2', 'collection', 'collectionRevision', 'games', 'legacyMods'])
      assert.ok(f.has(expected), `Query.${expected} missing`);
  });

  test('Mutation has endorse/track/collection lifecycle', async () => {
    const f = await fields('Mutation');
    for (const expected of ['createModEndorsement', 'trackMod', 'untrackMod', 'createCollection', 'createOrUpdateRevision', 'publishRevision'])
      assert.ok(f.has(expected), `Mutation.${expected} missing`);
  });

  test('ModFile exposes uid (key to download endpoint)', async () => {
    const f = await fields('ModFile');
    for (const expected of ['fileId', 'uid', 'name', 'version', 'category', 'sizeInBytes'])
      assert.ok(f.has(expected), `ModFile.${expected} missing`);
  });
});

describe('mods search semantics', () => {
  const f = { gameDomainName: [{ value: SKYRIM }] };

  test('filter+sort returns real mods', async () => {
    const r = await gql('query($f: ModsFilter){ mods(filter:$f, count:3, sort:[{endorsements:{direction:DESC}}]){ totalCount nodes { modId name } } }', { f });
    assert.ok(r.json.data.mods.totalCount > 100000);
    assert.equal(r.json.data.mods.nodes.length, 3);
  });

  test('QUIRK: facets arg empties nodes (docs/05-search.md)', async () => {
    const r = await gql('query($f: ModsFilter){ mods(filter:$f, facets:{categoryName:["*"]}, count:3){ totalCount nodes{modId} facets{value count} } }', { f });
    const { nodes, facets } = r.json.data.mods;
    // If this ever changes, the workaround in docs/05-search.md is obsolete — update wiki.
    assert.equal(nodes.length, 0, 'facets quirk changed! Update docs/05-search.md');
    assert.ok(facets.length > 0);
  });

  test('alias workaround returns list + facets in one request', async () => {
    const r = await gql(`query($f: ModsFilter){
      list: mods(filter:$f, count:2){ nodes{modId} }
      fc: mods(filter:$f, facets:{categoryName:["*"]}, count:0){ facets{value count} }
    }`, { f });
    assert.equal(r.json.data.list.nodes.length, 2);
    assert.ok(r.json.data.fc.facets.length > 0);
  });
});

describe('download endpoint', () => {
  // From a browser (with clearance): 302 redirect. From a headless client: 403 CF challenge.
  // Loom must either present a browser-obtained cookie or handle the challenge — see docs/06-downloads.md.
  test('/api/files/{uid}/download → 302 (browser) or 403 (CF challenge)', async () => {
    const r = await fetch(`${WWW}/api/files/${SKYUI_UID}/download`, { redirect: 'manual' });
    if (r.status === 302 || r.status === 301) {
      const loc = r.headers.get('location');
      assert.ok(loc && /nexusmods\.com/.test(loc), `unexpected location: ${loc}`);
    } else {
      assert.equal(r.status, 403, `expected 302 or CF 403, got ${r.status}`);
    }
  });

  test('nmm=1 variant: not a 5xx', async () => {
    const r = await fetch(`${WWW}/api/files/${SKYUI_UID}/download?nmm=1`, { redirect: 'manual' });
    assert.ok(r.status < 500, `got ${r.status}`);
  });
});

describe('other endpoints', () => {
  test('v3 REST requires auth (401 anonymous)', async () => {
    const r = await fetch('https://api.nexusmods.com/v3/favourite-games/trending-mods?include_adult=true');
    assert.equal(r.status, 401);
  });

  test('next.nexusmods.com BFF: responds (browser) or 403 CF (node)', async () => {
    const r = await gql('{ __typename }', {}, { url: API_NEXT });
    assert.ok(r.json?.data?.__typename === 'Query' || r.status === 403, `status ${r.status}`);
  });

  test('invision graphql introspection disabled', async () => {
    const r = await gql('{ __schema { queryType { name } } }', {}, { url: API_INVISION });
    assert.ok(!r.json?.data?.__schema, 'invision introspection now enabled — document it');
  });
});

describe('anonymous surface (docs/10-anon-vs-auth.md)', () => {
  test('adult content is NOT auth-gated in the API', async () => {
    const r = await gql('{ mods(filter:{gameDomainName:[{value:"skyrimspecialedition"}],adultContent:[{value:true}]},count:1){ totalCount } }');
    assert.ok(r.json.data.mods.totalCount > 0, 'adult mods now require auth — update docs/10');
  });

  test('viewer* fields return defaults (not errors) anonymously', async () => {
    const r = await gql('{ mod(modId:"12604",gameId:"1704"){ viewerTracked viewerDownloaded } }');
    assert.equal(r.json.data.mod.viewerTracked, false);
    assert.equal(r.json.data.mod.viewerDownloaded, null);
  });

  test('own-data fields are walled anonymously', async () => {
    for (const q of ['{ favouriteGames { id } }', '{ preferences { __typename } }', '{ uploads(start:0,perPage:1,orderDir:"DESC",orderColumn:"x"){ __typename } }']) {
      const r = await gql(q);
      assert.ok(r.json.errors?.length || r.json.data == null, `expected auth wall for ${q.slice(0, 40)}`);
    }
  });

  test('mutations are walled anonymously', async () => {
    const r = await gql('mutation { trackMod(modUid:"7318624284988"){ __typename } }');
    assert.ok(r.json.errors?.length, 'trackMod succeeded anonymously — investigate');
  });

  test('presigned upload URLs are issued anonymously', async () => {
    const r = await gql('{ collectionRevisionUploadUrl { url } }');
    assert.ok(r.json.data.collectionRevisionUploadUrl, 'now requires auth — update docs/10');
  });
});

describe('authenticated (NEXUS_API_KEY)', { skip: !process.env.NEXUS_API_KEY && 'no NEXUS_API_KEY' }, () => {
  test('apikey header unlocks viewer state', async () => {
    const r = await gql('{ viewer { userId } }');
    assert.ok(r.json?.data?.viewer?.userId ?? r.json?.data?.currentUser, 'no viewer state returned');
  });
});
