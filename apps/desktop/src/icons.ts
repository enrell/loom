// Tabler Icons (MIT, tabler.io/icons): only the icons the UI uses are bundled.
import alertCircle from "@tabler/icons/outline/alert-circle.svg?raw";
import alertTriangle from "@tabler/icons/outline/alert-triangle.svg?raw";
import arrowBarToDown from "@tabler/icons/outline/arrow-bar-to-down.svg?raw";
import arrowBarToUp from "@tabler/icons/outline/arrow-bar-to-up.svg?raw";
import arrowLeft from "@tabler/icons/outline/arrow-left.svg?raw";
import arrowRight from "@tabler/icons/outline/arrow-right.svg?raw";
import arrowsExchange from "@tabler/icons/outline/arrows-exchange.svg?raw";
import arrowsSort from "@tabler/icons/outline/arrows-sort.svg?raw";
import box from "@tabler/icons/outline/box.svg?raw";
import calendar from "@tabler/icons/outline/calendar.svg?raw";
import check from "@tabler/icons/outline/check.svg?raw";
import chevronDown from "@tabler/icons/outline/chevron-down.svg?raw";
import chevronRight from "@tabler/icons/outline/chevron-right.svg?raw";
import circleCheck from "@tabler/icons/outline/circle-check.svg?raw";
import circleCheckFilled from "@tabler/icons/filled/circle-check.svg?raw";
import clock from "@tabler/icons/outline/clock.svg?raw";
import cloudDownload from "@tabler/icons/outline/cloud-download.svg?raw";
import copy from "@tabler/icons/outline/copy.svg?raw";
import deviceGamepad from "@tabler/icons/outline/device-gamepad-2.svg?raw";
import disc from "@tabler/icons/outline/disc.svg?raw";
import download from "@tabler/icons/outline/download.svg?raw";
import externalLink from "@tabler/icons/outline/external-link.svg?raw";
import fileZip from "@tabler/icons/outline/file-zip.svg?raw";
import filter from "@tabler/icons/outline/filter.svg?raw";
import folder from "@tabler/icons/outline/folder.svg?raw";
import folderSearch from "@tabler/icons/outline/folder-search.svg?raw";
import gripVertical from "@tabler/icons/outline/grip-vertical.svg?raw";
import helpCircle from "@tabler/icons/outline/help-circle.svg?raw";
import home from "@tabler/icons/outline/home.svg?raw";
import infoCircle from "@tabler/icons/outline/info-circle.svg?raw";
import key from "@tabler/icons/outline/key.svg?raw";
import link from "@tabler/icons/outline/link.svg?raw";
import listNumbers from "@tabler/icons/outline/list-numbers.svg?raw";
import loader from "@tabler/icons/outline/loader-2.svg?raw";
import lock from "@tabler/icons/outline/lock.svg?raw";
import login from "@tabler/icons/outline/login.svg?raw";
import packages from "@tabler/icons/outline/packages.svg?raw";
import playerPlay from "@tabler/icons/filled/player-play.svg?raw";
import plug from "@tabler/icons/outline/plug.svg?raw";
import plus from "@tabler/icons/outline/plus.svg?raw";
import puzzle from "@tabler/icons/outline/puzzle.svg?raw";
import refresh from "@tabler/icons/outline/refresh.svg?raw";
import robot from "@tabler/icons/outline/robot.svg?raw";
import search from "@tabler/icons/outline/search.svg?raw";
import selector from "@tabler/icons/outline/selector.svg?raw";
import settings from "@tabler/icons/outline/settings.svg?raw";
import stethoscope from "@tabler/icons/outline/stethoscope.svg?raw";
import tag from "@tabler/icons/outline/tag.svg?raw";
import terminal from "@tabler/icons/outline/terminal-2.svg?raw";
import thumbUp from "@tabler/icons/outline/thumb-up.svg?raw";
import tool from "@tabler/icons/outline/tool.svg?raw";
import trash from "@tabler/icons/outline/trash.svg?raw";
import user from "@tabler/icons/outline/user.svg?raw";
import wand from "@tabler/icons/outline/wand.svg?raw";
import world from "@tabler/icons/outline/world.svg?raw";
import worldSearch from "@tabler/icons/outline/world-search.svg?raw";
import x from "@tabler/icons/outline/x.svg?raw";

const RAW = {
  "alert-circle": alertCircle, "alert-triangle": alertTriangle, "arrow-bar-to-down": arrowBarToDown, "arrow-bar-to-up": arrowBarToUp,
  "arrow-left": arrowLeft, "arrow-right": arrowRight, "arrows-exchange": arrowsExchange, "arrows-sort": arrowsSort, box, calendar, check,
  "chevron-down": chevronDown, "chevron-right": chevronRight, "circle-check": circleCheck, "circle-check-filled": circleCheckFilled, clock,
  "cloud-download": cloudDownload, copy, gamepad: deviceGamepad, disc, download, "external-link": externalLink, "file-zip": fileZip, filter, folder,
  "folder-search": folderSearch, grip: gripVertical, "help-circle": helpCircle, home, info: infoCircle, key, link, "list-numbers": listNumbers, loader, lock, login,
  packages, play: playerPlay, plug, plus, puzzle, refresh, robot, search, selector, settings, stethoscope, tag, terminal, "thumb-up": thumbUp,
  tool, trash, user, wand, world, "world-search": worldSearch, x,
} as const;

export type IconName = keyof typeof RAW;

const cache = new Map<string, string>();

/** Inline SVG markup for an icon (inherits `currentColor`, sized by CSS). */
export function icon(name: IconName, cls = ""): string {
  const k = `${name}|${cls}`;
  let svg = cache.get(k);
  if (!svg) {
    svg = RAW[name]
      .replace(/\s(width|height|class)="[^"]*"/g, "")
      .replace("<svg", `<svg class="i${cls ? " " + cls : ""}" aria-hidden="true"`)
      .replace(/\n\s*/g, " ");
    cache.set(k, svg);
  }
  return svg;
}
