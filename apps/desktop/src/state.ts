// App state shared by the pages.
import type { Library, ModInfo, Overview } from "./api";

export type PageId = "mods" | "order" | "problems" | "downloads" | "nexus" | "tools" | "plugins" | "settings" | "add-game";

export interface Download {
  /** nxm:// link, or `<mod page url>#<file id>` for downloads started in Browse. */
  url: string;
  done: number;
  total: number | null;
  state: "running" | "done" | "error";
  message?: string;
  /** Mod name and file, when known. */
  label?: string;
  file?: string;
  started: number;
}

export const state = {
  library: null as Library | null,
  game: null as string | null,
  overview: null as Overview | null,
  mods: [] as ModInfo[],
  page: "mods" as PageId,
  errors: 0,
  warnings: 0,
  downloads: [] as Download[],
  running: null as string | null, // what is running (game or tool)
};

/** Local mods installed from Nexus, by Nexus mod id. */
export function installedFromNexus(): Map<number, ModInfo> {
  return new Map(state.mods.filter((m) => m.meta.nexus).map((m) => [m.meta.nexus!.mod_id, m]));
}

/** Pages implement this; `render` fills the page element. */
export interface Page {
  title: () => string;
  /** Short context shown next to the title. */
  subtitle?: () => string;
  render: (el: HTMLElement) => Promise<void> | void;
  /** Called when the page is left (e.g. to hide the embedded browser). */
  leave?: () => void;
  /** Needs a game to be selected. */
  needsGame: boolean;
}
