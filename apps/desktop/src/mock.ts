// Mock backend for headless UI work (`npm run build:mock`): answers the
// Tauri commands from fixtures recorded with the real `loom --json` CLI
// (scripts/ui-fixtures.py), so the UI renders in any browser — including
// headless Edge for screenshots and UI tests — without opening the app.
import fixtures from "../mock/fixtures.json";

interface MockMod { name: string; priority: number; enabled: boolean }
interface MockConflict { path: string; winner: string; losers: string[] }

const data = fixtures as Record<string, unknown>;
const store = data as { mods: MockMod[]; conflicts: MockConflict[] };
/** Conflicts as recorded, before any mod was enabled, moved or removed. */
const recordedConflicts = structuredClone(store.conflicts);

/** Drop disabled providers and let priority decide each file's winner. */
function syncConflicts(): void {
  const enabled = new Map(store.mods.filter((m) => m.enabled).map((m) => [m.name, m.priority]));
  store.conflicts = recordedConflicts
    .map((c) => {
      const providers = [c.winner, ...c.losers]
        .filter((n) => enabled.has(n))
        .sort((a, b) => enabled.get(a)! - enabled.get(b)!);
      const winner = providers[0];
      return winner ? { path: c.path, winner, losers: providers.slice(1) } : null;
    })
    .filter((c): c is MockConflict => !!c && c.losers.length > 0);
}

/** The list order is the priority order. */
const renumber = () => store.mods.forEach((m, i) => { m.priority = i; });

/** A few mod commands change the fixtures so the demo stays interactive. */
function mutateMods(cmd: string, args: Record<string, unknown>): void {
  if (cmd === "mod_set_enabled") {
    const name = args.name as string;
    const mod = store.mods.find((m) => m.name === name);
    if (mod) mod.enabled = args.enabled as boolean;
  } else if (cmd === "mod_move") {
    const name = args.name as string;
    const at = store.mods.findIndex((m) => m.name === name);
    if (at >= 0) {
      const [mod] = store.mods.splice(at, 1);
      store.mods.splice(Math.max(0, Math.min(store.mods.length, args.index as number)), 0, mod);
    }
    renumber();
  } else if (cmd === "mod_remove") {
    const name = args.name as string;
    const at = store.mods.findIndex((m) => m.name === name);
    if (at >= 0) store.mods.splice(at, 1);
    renumber();
  } else return;
  syncConflicts();
}

export async function mockInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (cmd === "start_page") return (new URLSearchParams(location.search).get("page") ?? null) as T;
  if (cmd === "take_nxm") return [] as T;
  mutateMods(cmd, args ?? {});
  if (cmd in data) return structuredClone(data[cmd]) as T;
  // Every other mutation succeeds and changes nothing. Tauri resolves unit
  // commands with null (not undefined), which pages use to tell success from a
  // failure.
  return null as T;
}

export async function mockListen(): Promise<() => void> {
  return () => {};
}
