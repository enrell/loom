// Diff two schema snapshots → report added/removed/changed types & fields.
// Usage: node tools/diff.mjs snapshots/<old> snapshots/<new>
// Writes <new>/DIFF-<old>.md for the changelog record.

import { readFile, readdir, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { basename } from 'node:path';

const [aDir, bDir] = process.argv.slice(2).map(d => resolve(d));
if (!aDir || !bDir) {
  console.log('usage: node tools/diff.mjs <old-snapshot-dir> <new-snapshot-dir>');
  const snaps = (await readdir('snapshots', { withFileTypes: true }).catch(() => [])).filter(d => d.isDirectory()).map(d => d.name);
  if (snaps.length >= 2) console.log(`latest two: ${snaps.at(-2)} ${snaps.at(-1)}`);
  process.exit(0);
}

const load = async d => new Map(JSON.parse(await readFile(join(d, 'schema.json'), 'utf8')).types.map(t => [t.name, t]));
const [A, B] = [await load(aDir), await load(bDir)];
const aName = basename(aDir), bName = basename(bDir);

function typeRef(t) {
  if (!t) return '?';
  if (t.kind === 'NON_NULL') return `${typeRef(t.ofType)}!`;
  if (t.kind === 'LIST') return `[${typeRef(t.ofType)}]`;
  return t.name ?? '?';
}
const fieldSig = f => `${f.name}${(f.args ?? []).map(a => `${a.name}:${typeRef(a.type)}`).join(',')}:${typeRef(f.type)}`;

const lines = [`# API diff: \`${aName}\` → \`${bName}\``, ''];
let changes = 0;

// Added / removed types
const addedTypes = [...B.keys()].filter(k => !A.has(k) && !k.startsWith('__'));
const removedTypes = [...A.keys()].filter(k => !B.has(k) && !k.startsWith('__'));
if (addedTypes.length) { lines.push(`## Types added (${addedTypes.length})`, '', ...addedTypes.map(t => `- \`${t}\``), ''); }
if (removedTypes.length) { lines.push(`## Types removed (${removedTypes.length})`, '', ...removedTypes.map(t => `- \`${t}\``), ''); }

// Field-level changes on common types
const typeChanges = [];
for (const [name, tb] of B) {
  const ta = A.get(name);
  if (!ta || name.startsWith('__')) continue;
  const detail = [];
  for (const k of ['fields', 'inputFields']) {
    const fa = new Map((ta[k] ?? []).map(f => [f.name, f]));
    const fb = new Map((tb[k] ?? []).map(f => [f.name, f]));
    for (const [fn, f] of fb) {
      if (!fa.has(fn)) detail.push(`  + \`${fn}\``);
      else if (fieldSig(fa.get(fn)) !== fieldSig(f)) detail.push(`  ~ \`${fn}\`  ${fieldSig(fa.get(fn))} → ${fieldSig(f)}`);
    }
    for (const fn of fa.keys()) if (!fb.has(fn)) detail.push(`  - \`${fn}\``);
  }
  const ea = new Set((ta.enumValues ?? []).map(e => e.name));
  const eb = new Set((tb.enumValues ?? []).map(e => e.name));
  for (const e of eb) if (!ea.has(e)) detail.push(`  + enum \`${e}\``);
  for (const e of ea) if (!eb.has(e)) detail.push(`  - enum \`${e}\``);
  if (detail.length) typeChanges.push(`### \`${name}\``, ...detail, '');
}
if (typeChanges.length) { lines.push(`## Type changes (${typeChanges.filter(l => l.startsWith('###')).length})`, '', ...typeChanges); }
changes = addedTypes.length + removedTypes.length + typeChanges.length;
lines.push(changes ? `**Total sections changed: see above.**` : '**No changes detected — API surface identical.**');

const out = lines.join('\n');
const file = join(bDir, `DIFF-${aName}.md`);
await writeFile(file, out);
console.log(out.slice(0, 3000));
console.log(`\nWritten → ${file}`);
