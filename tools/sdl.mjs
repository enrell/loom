// Convert a GraphQL introspection result (__schema) into SDL.
// Dependency-free printer — sufficient for diffing schema snapshots.

const BUILTIN = new Set(['String', 'Int', 'Float', 'Boolean', 'ID']);
const INTROSPECTION = /^__/;

function typeRef(t) {
  if (!t) return '?';
  if (t.kind === 'NON_NULL') return `${typeRef(t.ofType)}!`;
  if (t.kind === 'LIST') return `[${typeRef(t.ofType)}]`;
  return t.name ?? '?';
}

function fmtDefault(v) {
  if (v == null) return '';
  return ` = ${v}`;
}

function printArgs(args = []) {
  if (!args.length) return '';
  const inner = args.map(a => `${a.name}: ${typeRef(a.type)}${fmtDefault(a.defaultValue)}`).join(', ');
  return inner.length > 80 ? `(\n    ${args.map(a => `${a.name}: ${typeRef(a.type)}${fmtDefault(a.defaultValue)}`).join('\n    ')}\n  )` : `(${inner})`;
}

function desc(s, indent = '') {
  return s ? `${indent}"""${s.replace(/"""/g, '\\"\\"\\"')}"""\n` : '';
}

export function schemaToSDL(schema) {
  const out = [];
  const qt = schema.queryType?.name ?? 'Query';
  const mt = schema.mutationType?.name ?? 'Mutation';
  const st = schema.subscriptionType?.name;
  out.push(`schema {\n  query: ${qt}${mt ? `\n  mutation: ${mt}` : ''}${st ? `\n  subscription: ${st}` : ''}\n}`);

  for (const d of schema.directives ?? []) {
    const args = printArgs(d.args);
    out.push(`directive @${d.name}${args} on ${d.locations.join(' | ')}`);
  }

  const types = [...(schema.types ?? [])]
    .filter(t => t.name && !INTROSPECTION.test(t.name))
    .sort((a, b) => a.name.localeCompare(b.name));

  for (const t of types) {
    switch (t.kind) {
      case 'SCALAR':
        if (BUILTIN.has(t.name)) break;
        out.push(`${desc(t.description)}scalar ${t.name}`);
        break;
      case 'ENUM':
        out.push(`${desc(t.description)}enum ${t.name} {\n${(t.enumValues ?? []).map(e => `  ${e.name}`).join('\n')}\n}`);
        break;
      case 'INPUT_OBJECT':
        out.push(`${desc(t.description)}input ${t.name} {\n${(t.inputFields ?? []).map(f => `  ${f.name}: ${typeRef(f.type)}${fmtDefault(f.defaultValue)}`).join('\n')}\n}`);
        break;
      case 'INTERFACE': {
        const fields = (t.fields ?? []).map(f => `  ${f.name}${printArgs(f.args)}: ${typeRef(f.type)}`).join('\n');
        out.push(`${desc(t.description)}interface ${t.name} {\n${fields}\n}`);
        break;
      }
      case 'UNION':
        out.push(`union ${t.name} = ${(t.possibleTypes ?? []).map(p => p.name).join(' | ')}`);
        break;
      case 'OBJECT': {
        const impl = (t.interfaces ?? []).map(i => i.name).filter(Boolean);
        const fields = (t.fields ?? []).map(f => `  ${f.name}${printArgs(f.args)}: ${typeRef(f.type)}`).join('\n');
        out.push(`${desc(t.description)}type ${t.name}${impl.length ? ` implements ${impl.join(' & ')}` : ''} {\n${fields}\n}`);
        break;
      }
    }
  }
  return out.join('\n\n') + '\n';
}
