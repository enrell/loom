# NexusMods Frontend API — Reverse Engineering Wiki

Documentação produzida por análise dinâmica do frontend do NexusMods (out/2026):
introspection da GraphQL, interceptação de rede, inspeção de web components
(`<mod-download-modal>`, `<mod-file-download>`) e testes de autenticação.

> **Escopo**: API interna consumida pelo frontend (v2 GraphQL, endpoints auxiliares
> REST, fluxo de download). Não é a API pública documentada (v1 REST), embora ela
> também seja referenciada onde se sobrepõe.

## Índice

| Doc | Conteúdo |
|---|---|
| [01 — Visão geral e hosts](01-overview.md) | Arquitetura do site, mapa de todos os domínios/endpoints observados |
| [02 — Autenticação e transporte](02-auth.md) | Cookies necessários/desnecessários, header `apikey`, sessão, CORS, testes |
| [03 — GraphQL v2: Mods](03-graphql-mods.md) | Schema completo de queries/mutations/tipos de mods e arquivos |
| [04 — GraphQL v2: Collections](04-graphql-collections.md) | Schema de collections, revisions, manifest e ciclo de vida |
| [05 — Search engine: filtros, sort e facets](05-search.md) | `ModsFilter`/`CollectionsSearchFilter`, operadores, quirks importantes |
| [06 — Fluxo de download](06-downloads.md) | `/api/files/{uid}/download`, web components, worker de chunks, `nxm://`, v1 premium |
| [07 — Endpoints auxiliares](07-aux-endpoints.md) | REST v3, Invision GraphQL, notifications, events, estáticos |
| [08 — Referência de enums e inputs](08-types-reference.md) | Enums e input objects reutilizáveis |
| [09 — POC de referência](09-poc.md) | App de exemplo consumindo a API (`nexus-poc/index.html`) |

## TL;DR

- Endpoint principal: `POST https://api.nexusmods.com/v2/graphql`
- **Leitura pública não exige nada**: só `Content-Type: application/json`. Sem cookie, sem token.
- **Autenticado**: header `apikey: <personal api key>` (mesma key da API v1) **ou** cookie de sessão httpOnly com `credentials: 'include'` no browser.
- CORS aberto em `api.nexusmods.com` — chamável de `http://localhost` direto.
- Introspection **habilitada** em `v2/graphql` e `next.nexusmods.com/api/graphql`.
- Download não é GraphQL: `GET /api/files/{fileUid}/download` → 302 → `<mod-file-download>` resolve URL CDN assinada → download chunked via Worker (`/workers/download-worker.js`).
