# Loom roadmap

This document lists the features Loom is expected to gain, in the order they
matter for the product. It is a plan, not a commitment: priorities change with
feedback, and an item moves up as soon as it blocks real setups.

Status reflects the code at the time of writing (October 2026).

## How items are ranked

- **P0**: the absence breaks or limits everyday use. A mod manager without it
  feels incomplete next to MO2 or Vortex.
- **P1**: needed for large setups, sharing, and migration. Workarounds exist but
  are manual or unsafe.
- **P2**: structural or platform work. Valuable, but it either depends on earlier
  items or changes the architecture.

Effort is a rough size, not a schedule:

| Size | Meaning |
|---|---|
| S | days |
| M | one to two weeks |
| L | three to six weeks |
| XL | multi-month or architectural |

Status values:

- **Missing**: no code and no design.
- **Partial**: part of it exists, or detection exists without the action.
- **Planned**: named in the architecture as future work, not started.

## Summary

| # | Feature | Priority | Status | Effort |
|---|---|---|---|---|
| 1 | Mod update checks and updates | P0 | Missing | M |
| 2 | Per-file conflict resolution | P0 | Partial | L |
| 3 | Overwrite folder management | P0 | Partial | S |
| 4 | Undo, trash and backups | P0 | Missing | M |
| 5 | Dependency resolution | P0 | Partial | M |
| 6 | LOOT masterlist sorting | P0 | Planned | L |
| 7 | Collections and modlist export/import | P1 | Planned | XL |
| 8 | Import from MO2 and Vortex | P1 | Missing | L |
| 9 | Save game management per profile | P1 | Missing | L |
| 10 | Per-profile INI and config | P1 | Missing | L |
| 11 | Plugin and Loom updates | P1 | Partial | S |
| 12 | Persistent, cancellable download queue | P1 | Partial | M |
| 13 | Nexus tracking, endorsements and update notices | P1 | Missing | M |
| 14 | Modlist organization: tags, notes, saved filters | P1 | Missing | M |
| 15 | Load order guardrails: limits, ESL, import/export | P1 | Partial | M |
| 16 | Crash diagnostics and support bundle | P1 | Partial | M |
| 17 | Storage management | P1 | Missing | M |
| 18 | Record-level conflict detection | P2 | Missing | XL |
| 19 | Mod merging and BSA packing | P2 | Missing | XL |
| 20 | Linux and macOS launch | P2 | Planned | XL |
| 21 | Localization and accessibility | P2 | Missing | M |
| 22 | Store detection beyond Steam and GOG | P2 | Partial | M |
| 23 | Scheduled background maintenance | P2 | Missing | M |
| 24 | Code plugins (WASM) | P2 | Planned | XL |

---

# P0: everyday use

## 1. Mod update checks and updates

**Why.** Keeping a modlist current is the most common maintenance task. Without
it, every update is a manual reinstall and users silently fall behind on bug
fixes, and agents cannot maintain a setup over time.

**Today.** `ModMeta` records `version`, and Nexus search returns `version` and
`updatedAt`, but nothing compares them. There is no `loom mod update`, no
"updates available" list, and no update-all.

**Scope.**

- Compare each installed mod's Nexus mod id and version with the newest
  compatible file on Nexus.
- Report available updates per game and globally, with old and new versions,
  file id, and whether the file fits the game's runtime.
- Update in place: keep priority, enabled state, and FOMOD answers when the new
  archive still accepts them; report when they no longer apply.
- `--json` output for agents, including the reason a mod cannot be updated
  (removed file, adult flag, no permission, archive gone).
- Policy for pinned mods: a mod can be marked "do not update" in its metadata.

**Notes.** Updating must be reversible. Pair this with item 4 so an update can
be rolled back. A mod installed from a local archive without a Nexus reference
cannot be checked; say so instead of guessing.

**Evidence.** `crates/loom-core/src/mods.rs` (`ModMeta`),
`crates/loom-core/src/nexus/gql.rs` (`updatedAt`, `version`).

## 2. Per-file conflict resolution

**Why.** Priority is global per mod, but real modlists mix files: a texture from
one mod, a mesh from another, a plugin from a third. Today the only fix is
reordering whole mods, which changes everything else they provide.

**Today.** `Conflict { path, winner, losers }` and the mods page show which file
wins, but nothing can override that decision. `doctor` reports file conflicts and
DLL conflicts as information only.

**Scope.**

- A rule store per profile: hide a file from a mod, or force it to win, by exact
  path, folder or glob.
- Apply rules consistently in the virtual view, in `loom mod files`, and in the
  conflict report, so the UI and the game agree.
- A conflict view that groups by mod or by file, shows the effective provider,
  and lets the user create a rule in one action.
- `doctor` reports conflicts that are still unresolved and rules that no longer
  match any file (stale rules).
- CLI and MCP equivalents: list rules, add, remove, preview.

**Notes.** The rule layer belongs to the profile, not to the mod, so switching
profiles keeps the setup intact. This is the feature that makes a 300-mod list
manageable.

**Evidence.** `crates/loom-core/src/mods.rs` (`Conflict`, `conflicts_in`),
`apps/desktop/src/pages/mods.ts`.

## 3. Overwrite folder management

**Why.** Everything the game or a tool writes lands in `overwrite`. It grows
silently, and the only current action is moving all of it into one mod.

**Today.** `loom overwrite to-mod <game> <name>` moves the whole folder. There is
no listing, no deletion, no selective keep, and no UI page.

**Scope.**

- List the overwrite folder as a file tree with sizes and timestamps.
- Delete all, delete selected, or move selected files into an existing or new
  mod.
- Keep files with a note (for example, a generated config the user wants to
  inspect later).
- Show which files came from the game and which from a tool, when the launch or
  tool run can attribute them.
- A `doctor` action that opens the folder in the UI instead of only naming the
  command.

**Notes.** Deleting overwrite files is destructive; it should go through the
same trash mechanism as item 4.

**Evidence.** `crates/loom-core/src/launch.rs` (`overwrite_dir`),
`crates/loom-cli/src/main.rs` (`OverwriteCmd`).

## 4. Undo, trash and backups

**Why.** Loom promises to be reversible, but removal is not. `remove_mod` deletes
the folder, and the UI says so. Agents make this risk larger, not smaller.

**Today.** `remove_dir_all` for mods, profiles, games with `--purge`, and
`downloads clean`. No trash, no snapshot, no undo.

**Scope.**

- Move removed mods and profiles to a trash folder in the library instead of
  deleting them, with a retention window and a restore command.
- `loom trash list`, `loom trash restore`, `loom trash empty`.
- An operation log for destructive actions, so a mistake can be explained and
  reversed.
- Optional backup of profile metadata (mod list, load order, rules) before a
  bulk operation, such as a collection install or an update-all.
- Make the UI confirmation offer "move to trash" by default and a permanent
  delete only as an explicit choice.

**Notes.** Downloads can stay excluded: they are large and re-downloadable.
Mods and profiles cannot.

## 5. Dependency resolution

**Why.** Nexus requirements are visible but not acted upon. Agents currently
read them and install in the right order by hand, which is exactly the kind of
work Loom is supposed to remove.

**Today.** `loom nexus info` and the mod page return `requirements` and
`dlc_requirements`. Installation does not look at them. The skill tells agents to
install frameworks first, manually.

**Scope.**

- On install, resolve required mods from Nexus, excluding what is already
  installed, and present the plan before downloading.
- Install dependencies first, then the requested mod, preserving FOMOD answers.
- Detect cycles and missing files, and report them instead of looping.
- A policy for optional requirements: ask, or list them in the result.
- `loom nexus install <game> <mod> --with-requirements` and an MCP equivalent.
- Record which mod pulled in which dependency, so removal can warn about
  orphans.

**Notes.** Dependencies must be visible in the result, never installed silently.
An agent should be able to say "I installed X, which required Y and Z".

## 6. LOOT masterlist sorting

**Why.** Topological sorting by masters is necessary but not sufficient. Mods
have "load after" relationships, groups and bash tags that masters do not
express. For large Bethesda lists this is the difference between a stable game
and a random crash.

**Today.** `sort_load_order` sorts by masters only, keeping the current order
otherwise. The architecture lists LOOT masterlist sorting as future work.

**Scope.**

- Read the official LOOT masterlist and user metadata (after, before, groups,
  requirements, incompatibilities).
- Apply user rules stored per profile, with a clear precedence order.
- Keep the current order as the tie-breaker, so sorting is deterministic.
- `doctor` reports rules that cannot be satisfied (a required plugin is
  missing, a cycle exists, an "after" target is disabled).
- Import and export order for interoperability (see item 15).
- A dry-run mode that returns the proposed order without applying it.

**Notes.** Vendoring and updating the masterlist is part of the feature; a stale
copy is worse than none. Keep the sort usable offline.

---

# P1: big setups, sharing and migration

## 7. Collections and modlist export/import

**Why.** Sharing a setup is how modlists spread. Today a user cannot reproduce
another person's list, and cannot back up their own in a portable form.

**Today.** Profiles are local TOML files. The architecture lists collections as
future work.

**Scope.**

- Export a profile as a manifest: game id, plugin version, ordered mods, Nexus
  ids and file ids, versions, enabled state, FOMOD answers, conflict rules,
  load order and user metadata.
- Import the manifest, resolving files, reporting what is missing and what
  changed upstream.
- Import Nexus Collections, including their installer choices where the format
  exposes them.
- Keep provenance: an imported mod knows it came from a collection, so a later
  update does not silently diverge.
- Resume an interrupted collection install, and report progress.

**Notes.** This depends on items 1, 2 and 5 to be effective. Without update
checks and per-file rules, a collection cannot be kept consistent after import.

## 8. Import from MO2 and Vortex

**Why.** The first thing a new user wants is their existing setup, not a blank
library. Migration is the largest adoption barrier after platform support.

**Today.** Nothing reads another manager's layout.

**Scope.**

- Detect MO2 instances and Vortex profiles, and offer an import.
- Map mod folders, enabled state, priority, separators, load order, and
  overwrite files into a Loom profile.
- Map per-file conflict rules when the source manager has them.
- Report what cannot be mapped instead of dropping it silently.
- Keep the source installation untouched and make the import reversible.

**Notes.** This is a read-only importer. Do not attempt to sync after the first
import; the two managers diverge immediately.

## 9. Save game management per profile

**Why.** Profiles isolate mods and load order but not saves. Loading a save from
a different profile is the easiest way to corrupt a campaign.

**Today.** Saves live wherever the game puts them, outside Loom's model. The
skill explicitly says save editing is not modeled.

**Scope.**

- Plugins declare save path templates, the same way they declare logs and load
  order files.
- A profile can use the game's saves, or a profile-scoped save folder.
- List saves with character, level, play time and last modified date, when the
  format exposes them.
- Back up a save before a profile switch or a large mod change, and restore it.
- Warn when a save was written under a different load order or profile.

**Notes.** Changing where a game reads saves is a real write outside the virtual
view. It must be explicit, backed up, and reversible, unlike the game folder
itself.

## 10. Per-profile INI and config

**Why.** A profile without its own configuration is half a profile. Graphics,
gameplay and keybind settings differ between a vanilla profile and a heavily
modded one.

**Today.** Game config in Documents or AppData is outside the view. The skill
says Loom does not model INI tweaks.

**Scope.**

- Plugins declare config files and directories with path templates.
- A profile can capture the current config, store its own copy, and switch it
  with the profile.
- A text editor for INI files with validation, search and comments preserved.
- Back up the original file once, and restore it on profile switch or uninstall.
- Detect settings that commonly break mods (archive invalidation, memory
  settings, script extender entries) and offer a fix.

**Notes.** This is the one place where Loom writes outside its library by
design. It needs a clear consent step and a visible backup, because it breaks the
"nothing outside the library changes" promise for config files.

## 11. Plugin and Loom updates

**Why.** Users stay on old plugins without knowing. Loom itself updates only by
re-running the install script.

**Today.** `latest_tag` exists for plugin installs, but there is no
`plugin outdated`, no `plugin update`, and no update notice in the UI.

**Scope.**

- `loom plugin outdated`: installed version against the marketplace's reviewed
  versions and the upstream tag.
- `loom plugin update <id>` with hash verification and a lockfile diff.
- A notice in Settings and in the doctor output when a plugin or Loom has an
  update.
- An update check for Loom itself, with a link to the release and the install
  command; never self-update silently.

**Notes.** Marketplace pins reviewed versions. Prefer those over arbitrary
upstream tags, and show when the marketplace is behind.

## 12. Persistent, cancellable download queue

**Why.** Large lists mean many downloads, sometimes over hours. The page should
survive a restart and let the user stop a download that is stuck.

**Today.** Downloads resume from a `.part` file, which is good. The UI queue
lives in memory (`state.downloads`), there is no cancel, and there is no retry
button.

**Scope.**

- Persist the queue in the library, with state per item: queued, running, paused,
  done, failed.
- Cancel a running download and keep the partial file for a later resume.
- Retry a failed item without re-adding it to the list.
- Bounded concurrency and a per-host delay, so Nexus rate limits are respected.
- Resume after an app restart and report what completed while away.
- Surface disk-space errors before starting, not halfway through.

**Notes.** Downloads are the one place where a background worker is justified.
Keep it in the core, so the CLI and MCP get the same queue.

## 13. Nexus tracking, endorsements and update notices

**Why.** Users expect the app to tell them about updates without checking every
mod page. Tracking and endorsing are part of participating in the community.

**Today.** Loom can search, read, download and install. It cannot track or
endorse, and update notices do not exist.

**Scope.**

- Track and untrack a mod, and endorse it once the user has downloaded it.
- A "tracked mods with updates" list that feeds item 1.
- Respect Nexus rate limits and expose errors instead of retrying blindly.
- Opt-in only: nothing is sent without a user action.

**Notes.** Endorsement has rules (a download must be recent, one per mod). Read
them from the API rather than hard-coding.

## 14. Modlist organization: tags, notes and saved filters

**Why.** A 500-mod list is unmanageable without grouping. The current filter is a
substring match and the views are fixed.

**Today.** The mods page has a text filter and three views. Mod metadata stores
provenance, not user organization.

**Scope.**

- Tags and categories per mod, stored in the mod's sidecar metadata.
- Free-form notes per mod, shown in the details panel and searched by the filter.
- Favorites and a "recently changed" view.
- Saved filters, for example "conflicts", "updates available", "disabled",
  "generated", "missing files".
- Filter by source (Nexus, local archive, generated), by tag, and by conflict
  state.
- Sort by name, priority, size, install date and update date.

**Notes.** Keep tags local and free-form. Do not import Nexus categories as
tags automatically; they are too coarse and change upstream.

## 15. Load order guardrails: limits, ESL and import/export

**Why.** Users discover the plugin limit when the game fails to start. ESL flags
and order import/export are routine maintenance for Bethesda games.

**Today.** `doctor` reports an error only after the limit is exceeded. There is
no near-limit warning, no ESL conversion, and no order import/export beyond Loom's
own file.

**Scope.**

- Warn at a configurable threshold before `max_plugins`, and show the count in
  the order page.
- Convert a plugin to ESL where it is safe (header flags, form id range), with a
  backup and a clear report of what changes.
- Import and export `plugins.txt`/`loadorder.txt` and a neutral CSV/JSON format.
- Compare the current order with an imported one and show the diff before
  applying.
- Report plugins that are active but provide no files, and files that are
  plugins but never activate.

**Notes.** ESL conversion rewrites the plugin header. It must be reversible and
must never touch the game folder, only the mod copy in the library.

## 16. Crash diagnostics and support bundle

**Why.** "The game crashes" is the most common support request. Loom already
reads logs at launch; the next step is to collect the evidence in one place.

**Today.** `launch` returns logs modified during the run with lines that look
like problems. There is no crash dump parsing and no export.

**Scope.**

- Detect crash dumps and crash logs written during a launch, and parse the
  useful parts (faulting module, stack summary, last log lines).
- Correlate a faulting DLL with the mod that provides it, reusing the provider
  map from `doctor`.
- Export a support bundle: `doctor` output, versions, enabled mods, load order,
  relevant logs, with paths and secrets redacted.
- A stable machine-readable bundle format, so an agent can attach it to an issue.

**Notes.** Never include `config.toml`, API keys or cookies. Redaction is part of
the feature, not a follow-up.

## 17. Storage management

**Why.** Mod libraries reach hundreds of gigabytes. Users need to know where the
space went and how to reclaim it without breaking a profile.

**Today.** `downloads usage` (and the desktop's Downloads page) shows what the
mods, archives and overwrite folder take, and `downloads clean` deletes every
archive. A Nexus archive is deleted once its mod is installed, unless
`keep_downloads` is set or its FOMOD answers were guessed. Downloads are
refused up front when the drive can't hold them. There is no per-mod size view
and no library move.

**Scope.**

- Per-game and per-mod size, with the largest mods and archives first.
- Move the library to another drive, with progress and a rollback on failure.
- Deduplicate identical archives by content hash across games.
- Preflight free-space check before a download or an install.
- Delete archives that no installed mod needs, with a preview.
- Report mods whose files are missing or empty (partially covered by `doctor`).

**Notes.** Moving the library interacts with running games and the virtual view.
Refuse to move while a game is running.

---

# P2: structural and platform work

## 18. Record-level conflict detection

**Why.** File conflicts are only half the story. Two plugins can edit the same
record, and the winner depends on load order, not on mod priority. This is what
xEdit exists for.

**Today.** Loom reads plugin headers for masters and flags. It does not read
records.

**Scope.**

- Parse the record structure of the supported plugin formats, at least enough to
  list which plugins touch which records.
- Report record conflicts and the winning plugin, grouped by record type.
- Link a conflict to the mods that provide the plugins, so the user can act.
- Integrate with xEdit output before reimplementing its conflict resolution.

**Notes.** This is the largest data-model addition in the list. Start with
detection and reporting; do not attempt automatic patching early.

## 19. Mod merging and BSA packing

**Why.** Merging reduces the plugin count, and packing assets into BSA/BA2
improves load times. Both are standard for very large Bethesda setups.

**Today.** Loom installs and projects files as they are.

**Scope.**

- Merge a set of plugins into one, with a map back to the source mods, and keep
  the sources disabled rather than deleted.
- Pack a mod's assets into an archive where the game supports it, with a
  reversible generated mod.
- Report when a merge breaks a dependent plugin or a script extender plugin.

**Notes.** These are advanced tools. They should run through the tool workflow
that produces generated mods, as translators already do, and never implicitly.

## 20. Linux and macOS launch

**Why.** The CLI already runs on Linux and in WSL, but games can only be launched
on Windows because the openvfs backends are Windows-only.

**Today.** The README states this limitation. The architecture lists Linux as
future work.

**Scope.**

- A VFS backend for Linux (FUSE or a mount namespace) and for macOS where
  feasible.
- Game detection for the native stores and Proton prefixes.
- A launch path that works with Steam Proton, including the script extender.
- Keep the same library layout, so a library can be shared across platforms.

**Notes.** This is a platform project, not a feature. It needs its own design
document and a spike per backend before it enters a milestone.

## 21. Localization and accessibility

**Why.** The app is English-only, and the UI relies on color and pointer
interaction in places.

**Today.** Strings are inline in TypeScript and Rust. There is no translation
layer.

**Scope.**

- Extract user-facing strings from the CLI and the UI into message catalogs.
- A language setting, with English as the source and fallback.
- Keyboard navigation for every action, visible focus, and screen-reader labels
  for icon-only buttons.
- Respect reduced motion and high-contrast settings.
- Keep agent-facing JSON and skill text in English regardless of locale.

**Notes.** Machine-readable output must not be translated. Agents depend on stable
keys and messages.

## 22. Store detection beyond Steam and GOG

**Why.** Epic, Xbox and EA libraries are common, and a game installed there is
currently invisible to automatic detection.

**Today.** `detect.rs` covers Steam libraries, GOG registry entries, configured
registry hints and well-known folders. `Store::Epic` exists only to report the
runtime version.

**Scope.**

- Epic: read the launcher's manifest files.
- Xbox/Game Pass: detect installs where permissions allow, and explain when they
  do not.
- EA and Ubisoft: registry and manifest-based detection.
- Report the store in `game info`, so version checks and script extenders pick
  the right build.
- Never require the launcher to be running.

**Notes.** Microsoft Store installs may be protected. Detection can fail; make
that a clear message with a manual path option, not a silent miss.

## 23. Scheduled background maintenance

**Why.** Update checks, doctor and cleanup are periodic tasks. Doing them only
when the user opens the app means stale lists and surprise disk usage.

**Today.** Everything is on demand.

**Scope.**

- A background worker or tray process that can check for mod, plugin and Loom
  updates.
- Configurable schedule, and a "check now" action.
- Notifications that lead to the relevant page, not modal interruptions.
- Never install or delete anything automatically without an explicit opt-in
  policy.
- Respect metered connections and offline mode.

**Notes.** Start with update checks only. Automatic cleanup is a later, separate
decision.

## 24. Code plugins (WASM)

**Why.** Data-only plugins are safe and reviewable, but some games need code for
detection, installation or tooling that TOML cannot express.

**Today.** The architecture lists WASM plugins as future work. The marketplace
review is built around data-only plugins.

**Scope.**

- A sandboxed WASM runtime with a capability model (read files, run tools,
  network), granted per plugin and visible to the user.
- A stable host API and versioning, so plugins do not break on every release.
- Marketplace review changes: code review, reproducible builds, hash pinning and
  a permission list on the plugin page.
- A migration path for existing data plugins, which must keep working unchanged.

**Notes.** This weakens the "installing a plugin can never run anything"
guarantee. That trade-off needs an explicit decision and a design document
before implementation.

---

# CLI and MCP parity

The architecture promises that everything the app does is available to agents.
These commands exist in the CLI and have no MCP tool:

| Area | CLI command | MCP |
|---|---|---|
| Games | `loom game remove` | missing |
| Games | `loom game set-path` | missing |
| Plugins | `loom plugin verify` | missing |
| Plugins | `loom plugin check` | missing |
| Marketplace | `loom market validate` | missing |
| Profiles | `loom profile remove` | missing |
| Mods | `loom mod rename` | missing |
| Load order | `loom order deploy` | missing |
| Config | `loom config get` / `set` | missing |
| Agents | `loom agents list` / `setup` / `remove` / `skill` | missing |

Missing from both surfaces:

- `mod update` (item 1)
- `overwrite list` / `clean` (item 3)
- `trash list` / `restore` / `empty` (item 4)
- `plugin outdated` / `update` (item 11)
- `downloads cancel` / `retry` (item 12)
- `profile rename` / `export` / `import` (item 7)

Parity is a bug, not a feature request: the skill promises agents the same
operations as the app. Close this gap as part of the item that touches each
area, rather than in a separate sweep.

---

# Suggested sequence

**Milestone 1: everyday maintenance**

Items 1, 3, 4 and 11. These are small, independent, and remove the most common
manual work: knowing about updates, cleaning overwrite, undoing a mistake, and
keeping plugins current. They also make agents safer.

**Milestone 2: stable large setups**

Items 2, 5, 6 and 15. These turn a large list from "hope it works" into
something that can be inspected and repaired: per-file rules, dependencies,
LOOT sorting, and limit guardrails.

**Milestone 3: sharing and migration**

Items 7, 8, 9 and 10. These require profile schema changes and a careful story
for writes outside the library. They unlock sharing, importing existing setups,
and per-profile saves and config.

**Milestone 4: long term**

Items 12 to 24, in the order feedback justifies. Items 18, 19, 20 and 24 each
need a design document before they enter a milestone.

---

# Non-goals for now

- Writing into the game folder. The virtual view is the product.
- Automatically installing or deleting mods without user consent.
- A hosted mod repository. Loom distributes links, plugins and metadata, not
  files.
- Telemetry. Any diagnostic sharing is explicit and user-initiated.

---

# Contributing

Pick an item that matches its status and size, and open an issue before starting
anything larger than S. Keep the change reversible, keep the CLI and MCP in
sync, and finish with `loom doctor` and the tests described in
[CONTRIBUTING.md](../CONTRIBUTING.md).
