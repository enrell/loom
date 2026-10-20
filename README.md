# NexusMods Frontend API — Reverse Engineering + API Tracking

Projeto de estudo e monitoramento da API interna de frontend do NexusMods — a base de
integração do [Loom](https://github.com/enrell/loom). Três componentes:

- **wiki (`*.md` na raiz)** — documentação RE produzida por análise dinâmica (out/2026):
  introspection, interceptação de rede, web components, testes de auth.
- **`snapshots/`** — capturas versionadas do schema e do comportamento dos endpoints
  (ver [VERSIONING.md](VERSIONING.md)). Identificador de versão: `nxfe@YYYY-MM-DD`.
- **`test/`** — suite de contrato (`npm test`) que falha quando o comportamento observado muda.
  Histórico por versão em [CHANGELOG.md](CHANGELOG.md).

> **Escopo**: API interna consumida pelo frontend (v2 GraphQL, endpoints auxiliares
> REST, fluxo de download). Não é a API pública documentada (v1 REST), embora ela
> também seja referenciada onde se sobrepõe.

## Índice da wiki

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
| [10 — Anônimo vs autenticado](10-anon-vs-auth.md) | Surface deslogado campo a campo, auth walls, adulto sem gate, quirk de error contagion |

## Quickstart (tracking)

```powershell
npm test                          # contract suite — sem auth, precisa de rede
node tools/snapshot.mjs           # captura nova versão → snapshots/<hoje>/
node tools/diff.mjs snapshots/<old> snapshots/<new>
NEXUS_API_KEY=... npm test        # inclui testes autenticados (opcional)
```

Última versão capturada: **`nxfe@2026-10-11`** (baseline, 354 tipos).

## TL;DR

- Endpoint principal: `POST https://api.nexusmods.com/v2/graphql`
- **Leitura pública não exige nada**: só `Content-Type: application/json`. Sem cookie, sem token.
- **Autenticado**: header `apikey: <personal api key>` (mesma key da API v1) **ou** cookie de sessão httpOnly com `credentials: 'include'` no browser.
- CORS aberto em `api.nexusmods.com` — chamável de `http://localhost` direto.
- Introspection **habilitada** em `v2/graphql` e `next.nexusmods.com/api/graphql`.
- Download não é GraphQL: `GET /api/files/{fileUid}/download` → 302 → `<mod-file-download>` resolve URL CDN assinada → download chunked via Worker (`/workers/download-worker.js`). **Exige sessão** (conta free serve, via fluxo `?nmm=1`→`nxm://`) ou apikey (premium). Anônimo: o `Slow download` redireciona para login (`users.nexusmods.com`) e o elemento monta com `#ERROR-download-location-not-found` — o Cloudflare do host `www` é um gate *adicional* (bot detection), mas não o único.
