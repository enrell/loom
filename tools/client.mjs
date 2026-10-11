// Minimal client for api.nexusmods.com (see docs/02-auth.md).
// Public reads need only Content-Type: application/json.
// Authenticated calls accept `apikey` header (NEXUS_API_KEY env).

export const API_V2 = 'https://api.nexusmods.com/v2/graphql';
export const API_NEXT = 'https://next.nexusmods.com/api/graphql';
export const API_INVISION = 'https://invision-router.nexusmods.com/graphql';
export const WWW = 'https://www.nexusmods.com';

export async function gql(query, variables = {}, { apikey = process.env.NEXUS_API_KEY, url = API_V2 } = {}) {
  const headers = { 'Content-Type': 'application/json' };
  if (apikey) headers.apikey = apikey;
  const res = await fetch(url, { method: 'POST', headers, body: JSON.stringify({ query, variables }) });
  const text = await res.text();
  let json = null;
  try { json = JSON.parse(text); } catch { /* non-JSON (challenge, HTML) */ }
  return { status: res.status, json, text };
}

// Full standard introspection query (GraphQL spec).
export const INTROSPECTION_QUERY = `
query IntrospectionQuery {
  __schema {
    queryType { name }
    mutationType { name }
    subscriptionType { name }
    types {
      kind name description
      fields(includeDeprecated: true) {
        name description
        args { name description type { ...TypeRef } defaultValue }
        type { ...TypeRef }
        isDeprecated deprecationReason
      }
      inputFields { name description type { ...TypeRef } defaultValue }
      interfaces { ...TypeRef }
      enumValues(includeDeprecated: true) { name description isDeprecated deprecationReason }
      possibleTypes { ...TypeRef }
    }
    directives {
      name description
      locations
      args { name description type { ...TypeRef } defaultValue }
    }
  }
}
fragment TypeRef on __Type {
  kind name
  ofType { kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name } } } } } } }
}`;
