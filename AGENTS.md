# AGENTS.md

Tasks live in the `Justfile` (`just` lists them): `just check` (fmt, clippy, tests, desktop typecheck), `just install` (release build + user install), `just dev`, `just shots`.

## Agent skill

`crates/loom-core/assets/skill/` (`SKILL.md` + `references/*.md`) is what Loom installs into users' agents. Keep it in English, `SKILL.md` short (routing table, rules), details in `references/`. Adding a CLI command or MCP tool means updating the matching reference. New reference files go in `SKILL_FILES` (`crates/loom-core/src/agents.rs`) and in the table in `SKILL.md`.

## Desktop UI (apps/desktop)

- Vanilla TypeScript + Vite, no framework. Icons: Tabler Icons (`@tabler/icons`), imported one by one in `src/icons.ts` (`?raw`); add new icons there.
- Design rules: one accent (amber `--accent`), status colors only for status, no nested cards or decorative badges, no em dashes in UI copy.
- Verify:
  - `cd apps/desktop && npm run check && npm run build`
  - `cd apps/desktop/src-tauri && cargo check`
  - Headless screenshots from mock data: `cd apps/desktop && npm run build:mock`, then `python scripts/ui-shots.py [out-dir]` (default `docs/screenshots`). `?page=<id>` and `?page=nexus&mod=<id>` pick the screen.
- Mock fixtures: `apps/desktop/mock/fixtures.json` (recorded with `scripts/ui-fixtures.py`).
