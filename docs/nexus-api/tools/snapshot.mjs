// Capture a full snapshot of the NexusMods frontend API surface.
// Usage: node tools/snapshot.mjs [label]
// Output: snapshots/<YYYY-MM-DD>[-label]/
//   schema.json        full introspection result
//   schema.graphql     SDL rendered from introspection
//   probes.json        status of every known endpoint
//   samples/*.json     real query results (mods, collections, games, mod file)

import { mkdir, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gql, INTROSPECTION_QUERY, API_V2, API_NEXT, API_INVISION, WWW } from './client.mjs';
import { schemaToSDL } from './sdl.mjs';

const ROOT = join(fileURLToPath(new URL('.', import.meta.url)).replace(/\/$/, ''), '..');
const label = process.argv[2] ? `-${process.argv[2]}` : '';
const stamp = `${new Date().toISOString().slice(0, 10)}${label}`;
const dir = join(ROOT, 'snapshots', stamp);

const PROBES = {
  'v2/graphql': () => gql('{ __typename }', {}, { url: API_V2 }),
  'next/api/graphql': () => gql('{ __typename }', {}, { url: API_NEXT }),
  'invision graphql (introspection blocked?)': async () => {
    const r = await gql('{ __schema { queryType { name } } }', {}, { url: API_INVISION });
    return { status: r.status, introspectionDisabled: JSON.stringify(r.json).includes('introspection is disabled') };
  },
  'v3 favourite-games (unauth → expect 401)': async () => {
    const r = await fetch('https://api.nexusmods.com/v3/favourite-games/trending-mods?include_adult=true');
    return { status: r.status };
  },
  'www /api/files/{uid}/download (expect 3xx redirect)': async () => {
    const r = await fetch(`${WWW}/api/files/7318625021427/download`, { redirect: 'manual' });
    return { status: r.status, location: r.headers.get('location') };
  },
  'www mod page (CF check)': async () => {
    const r = await fetch(`${WWW}/skyrimspecialedition/mods/12604`);
    return { status: r.status };
  },
};

const SAMPLES = {
  'games-top10': ['{ games(sort: [{ name: { direction: ASC } }], count: 10) { totalCount nodes { id name domainName modCount } } }'],
  'mods-skyrimse-top5': [`query($f: ModsFilter){ mods(filter:$f, count:5, sort:[{endorsements:{direction:DESC}}]){ totalCount nodes { modId uid name endorsements downloads } } }`,
    { f: { gameDomainName: [{ value: 'skyrimspecialedition' }] } }],
  'mods-facets-quirk': [`query($f: ModsFilter){ mods(filter:$f, facets:{categoryName:["*"]}, count:2){ totalCount nodes{name} facets{facet value count} } }`,
    { f: { gameDomainName: [{ value: 'skyrimspecialedition' }] } }],
  'modfiles-skyui': ['{ modFiles(modId: "12604", gameId: "1704") { fileId uid name version category sizeInBytes scannedV2 } }'],
  'collections-top5': ['{ collectionsV2(count:5, sort:[{endorsements:{direction:DESC}}]) { totalCount nodes { name slug endorsements overallRating game { domainName } } } }'],
  'query-fields': ['{ __type(name:"Query") { fields { name } } }'],
  'mutation-fields': ['{ __type(name:"Mutation") { fields { name } } }'],
};

console.log(`Snapshotting to snapshots/${stamp}/`);
await mkdir(join(dir, 'samples'), { recursive: true });

// 1. Full introspection
const intro = await gql(INTROSPECTION_QUERY);
if (!intro.json?.data?.__schema) {
  console.error('Introspection failed:', intro.status, intro.text.slice(0, 300));
  process.exit(1);
}
await writeFile(join(dir, 'schema.json'), JSON.stringify(intro.json.data.__schema, null, 2));
await writeFile(join(dir, 'schema.graphql'), schemaToSDL(intro.json.data.__schema));
console.log(`  schema: ${intro.json.data.__schema.types.length} types`);

// 2. Endpoint probes
const probes = {};
for (const [name, fn] of Object.entries(PROBES)) {
  try { probes[name] = { ...(await fn()), ok: true }; }
  catch (e) { probes[name] = { ok: false, error: String(e) }; }
  console.log(`  probe ${name}: ${JSON.stringify(probes[name]).slice(0, 110)}`);
}
await writeFile(join(dir, 'probes.json'), JSON.stringify(probes, null, 2));

// 3. Sample queries
for (const [name, [query, variables]] of Object.entries(SAMPLES)) {
  try {
    const r = await gql(query, variables ?? {});
    await writeFile(join(dir, 'samples', `${name}.json`), JSON.stringify(r.json ?? { status: r.status, text: r.text.slice(0, 500) }, null, 2));
    console.log(`  sample ${name}: ${r.status} ${r.json?.errors ? 'ERR ' + r.json.errors[0].message.slice(0, 60) : 'ok'}`);
  } catch (e) {
    console.log(`  sample ${name}: FAILED ${e}`);
  }
}

console.log(`Done → snapshots/${stamp}/`);
